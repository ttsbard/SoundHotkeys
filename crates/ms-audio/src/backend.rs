//! The audio engine: the [`AudioBackend`] of the application, on top of the [`Mixer`].
//!
//! What `audioPlayer.ts` of the fork left to the browser is done here:
//!
//! * A **host thread** owns the streams of the output devices (a `cpal::Stream` cannot leave
//!   the thread that opened it). It opens the devices a launch needs, watches them, drains
//!   what the mixer reports and tells the [`EventSink`].
//! * A **decoder thread** fills the buffer of every file that was not decoded yet, while the
//!   copies of the file may already play from it.
//! * Files that were decoded are **kept** for a while, so that a sound played again starts at
//!   once.
//!
//! Everything the threads share is the state behind one lock, and nobody holds it for long:
//! a callback mixes its frames under it, a decoder appends one packet under it.

use std::{
    any::Any,
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, RecvTimeoutError, SyncSender},
        Arc, Mutex, MutexGuard, PoisonError, Weak,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use log::{info, warn};
use ms_core::{
    playback::{AudioDeviceConfig, AudioLaunchItem, DeviceSlot, OutputTargets, PlaybackEvent},
    ports::{AppEvent, AudioBackend, CoreError, EventSink},
};

use crate::{
    cache::{FileKey, PcmCache},
    decoder::{DecodeError, PcmBuffer, PcmDecoder},
    devices::DEFAULT_DEVICE_ID,
    mixer::{BusFormat, Mixer, StoppedTrack, BUS_COUNT, MAIN, SECONDARY},
};

/// What the cache holds at most, decoded.
const CACHE_BUDGET_BYTES: usize = 64 << 20;
/// The longest file the cache keeps: about twenty seconds of stereo.
const LONGEST_CACHED_BYTES: usize = 8 << 20;
/// How often the host thread looks at the streams and at what the mixer reports.
const TICK: Duration = Duration::from_millis(10);
/// How often the seekbars are told where the copies are; `timeupdate` of an `<audio>` element
/// fires four times a second.
const PROGRESS_PERIOD: Duration = Duration::from_millis(100);

/// A device opened for one of the two slots of the engine.
pub(crate) struct OpenedOutput {
    /// What its stream asks of the mixer.
    pub format: BusFormat,
    /// Set when the stream failed; the host thread takes the device off then.
    pub broken: Arc<AtomicBool>,
    /// Set when the stream has to be silent from now on, because it is about to be dropped.
    pub retired: Arc<AtomicBool>,
    /// The stream. It lives as long as this does, and it cannot leave the thread that opened
    /// it: the host thread.
    pub stream: Box<dyn Any>,
}

/// Opens the device an id stands for, to be rendered by the engine. It runs on the host
/// thread; [`crate::devices::output_opener`] is the one for the devices of the machine.
pub(crate) type OutputOpener =
    Arc<dyn Fn(&Arc<Shared>, usize, &str) -> Result<OpenedOutput, String> + Send + Sync>;

/// A device the host thread has open, as the other threads see it.
#[derive(Debug, Clone)]
struct OpenDevice {
    /// The id that was asked for.
    requested_id: String,
    /// Whether that is the device that was opened, and not the default one in its place.
    exact: bool,
    broken: Arc<AtomicBool>,
}

impl OpenDevice {
    fn is_broken(&self) -> bool {
        self.broken.load(Ordering::Acquire)
    }
}

/// What the threads share: the mixer, and what is being done for it.
#[derive(Default)]
struct State {
    mixer: Mixer,
    /// The buffer a decoder is filling, by file, for the copies that start meanwhile.
    loading: HashMap<PathBuf, Weak<PcmBuffer>>,
    /// What is open on the two device slots.
    devices: [Option<OpenDevice>; BUS_COUNT],
}

/// The state behind its lock, shared by every thread of the engine.
pub(crate) struct Shared {
    state: Mutex<State>,
}

impl Shared {
    pub(crate) fn new() -> Self {
        Self {
            state: Mutex::new(State::default()),
        }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// What the stream of a device asks for next: `out` gets what `bus` plays, interleaved
    /// for `format`.
    pub(crate) fn render(&self, bus: usize, format: BusFormat, out: &mut [f32]) {
        self.lock().mixer.render(bus, format, out);
    }
}

/// What the engine asks of the host thread.
enum Command {
    /// Makes sure the devices of a launch are open, and answers whether the main one is.
    OpenDevices {
        targets: OutputTargets,
        reply: SyncSender<Result<(), String>>,
    },
}

/// The audio engine: [`AudioBackend`] on the devices of the machine.
///
/// It is `Send + Sync`, and none of its calls waits for sound: a launch comes back once its
/// copies are on the mixer, and everything about them arrives as [`PlaybackEvent`]s.
pub struct AudioEngine {
    shared: Arc<Shared>,
    sink: Arc<dyn EventSink>,
    cache: Arc<PcmCache>,
    commands: Option<SyncSender<Command>>,
    host: Option<JoinHandle<()>>,
}

impl AudioEngine {
    /// The engine that plays on the output devices of the machine.
    pub fn new(sink: Arc<dyn EventSink>) -> Self {
        Self::start(sink, crate::devices::output_opener())
    }

    /// The engine on whatever opens the devices: a stand-in in tests.
    fn start(sink: Arc<dyn EventSink>, opener: OutputOpener) -> Self {
        let shared = Arc::new(Shared::new());
        let cache = Arc::new(PcmCache::new(CACHE_BUDGET_BYTES, LONGEST_CACHED_BYTES));
        let (commands, receiver) = mpsc::sync_channel(1);
        let host = Host::spawn(shared.clone(), sink.clone(), opener, receiver);
        Self {
            shared,
            sink,
            cache,
            commands: Some(commands),
            host: Some(host),
        }
    }

    /// The buffer a copy of `item` plays from: the one decoded before, the one a decoder is
    /// filling for a copy that started earlier, or a new one with a decoder of its own.
    fn buffer_for(&self, item: &AudioLaunchItem) -> Result<Arc<PcmBuffer>, String> {
        let path = item.path.clone();
        if let Some(pcm) = self.cache.get(&FileKey::of(&path)) {
            return Ok(pcm);
        }
        let loading = self
            .shared
            .lock()
            .loading
            .get(&path)
            .and_then(Weak::upgrade)
            .filter(|pcm| !pcm.is_complete());
        if let Some(pcm) = loading {
            return Ok(pcm);
        }

        // Probed outside the lock: a file on a slow disk must not hold the mixer up.
        let (decoder, buffer) = PcmDecoder::open(&path).map_err(|error| error.to_string())?;
        let pcm = Arc::new(buffer);
        self.shared
            .lock()
            .loading
            .insert(path.clone(), Arc::downgrade(&pcm));

        let (shared, cache, key) = (self.shared.clone(), self.cache.clone(), FileKey::of(&path));
        let decoding = pcm.clone();
        thread::Builder::new()
            .name("ms-audio-decode".to_owned())
            .spawn(move || decode_to_end(decoder, decoding, shared, cache, key, path.clone()))
            .map_err(|error| format!("cannot start a decoder: {error}"))?;
        Ok(pcm)
    }

    /// Makes sure the devices of a launch are open. `Err` when the main one is not, and the
    /// default one in its place is not either.
    ///
    /// The devices are looked at here, launch by launch, and nowhere else: the devices the
    /// settings come to name are opened by the next launch, not by the change itself.
    fn open_devices(&self, targets: &OutputTargets) -> Result<(), CoreError> {
        if self.devices_are_current(targets) {
            return Ok(());
        }
        let (reply, answer) = mpsc::sync_channel(1);
        let asked = self
            .commands
            .as_ref()
            .expect("the engine is borrowed, so it is not dropped")
            .send(Command::OpenDevices {
                targets: targets.clone(),
                reply,
            });
        if asked.is_err() {
            return Err(CoreError::Audio("the audio host thread is gone".to_owned()));
        }
        match answer.recv() {
            Ok(Ok(())) => Ok(()),
            Ok(Err(reason)) => Err(CoreError::Audio(reason)),
            Err(_) => Err(CoreError::Audio(
                "the audio host thread stopped answering".to_owned(),
            )),
        }
    }

    /// Whether the devices that are open are the ones the launch asks for.
    fn devices_are_current(&self, targets: &OutputTargets) -> bool {
        let state = self.shared.lock();
        let current = |bus: usize, config: &AudioDeviceConfig| {
            state.devices[bus].as_ref().is_some_and(|device| {
                device.exact && device.requested_id == config.id && !device.is_broken()
            })
        };
        current(MAIN, &targets.main)
            && match &targets.secondary {
                Some(secondary) => current(SECONDARY, secondary),
                None => state.devices[SECONDARY].is_none(),
            }
    }

    /// A stopped copy leaves its decoder nothing to do when nothing else waits for the file,
    /// whether the copy played or not: the frames it played are no reason to decode the rest
    /// of a file that nothing will hear.
    fn stop_decoder(&self, stopped: StoppedTrack) {
        let StoppedTrack { pcm, .. } = stopped;
        // This is one reference, and the decoder thread is the other.
        if !pcm.is_complete() && Arc::strong_count(&pcm) <= 2 {
            pcm.cancel();
        }
    }
}

impl AudioBackend for AudioEngine {
    /// Starts every copy on the devices of the launch, and returns. A copy that cannot start
    /// is reported as failed, the others play.
    fn play_batch(
        &self,
        items: Vec<AudioLaunchItem>,
        devices: OutputTargets,
        looped: bool,
    ) -> Result<(), CoreError> {
        if items.is_empty() {
            return Ok(());
        }
        self.open_devices(&devices)?;

        let mut failed = Vec::new();
        let mut tracks = Vec::new();
        for item in items {
            let buffer = self.buffer_for(&item);
            let AudioLaunchItem {
                instance_id,
                volume,
                ..
            } = item;
            match buffer {
                Ok(pcm) => tracks.push((instance_id, pcm, volume)),
                Err(reason) => failed.push(PlaybackEvent::Failed {
                    instance_id,
                    reason,
                }),
            }
        }

        {
            let mut state = self.shared.lock();
            // The devices start from the volumes of the launch.
            state.mixer.set_bus_volume(MAIN, devices.main.volume);
            if let Some(secondary) = &devices.secondary {
                state.mixer.set_bus_volume(SECONDARY, secondary.volume);
            }
            for (instance_id, pcm, volume) in tracks {
                state.mixer.add_track(instance_id, pcm, volume, looped);
            }
        }
        // Each failed copy is its own report: the launch goes on with the others.
        for event in failed {
            self.sink.emit(AppEvent::Playback(event));
        }
        Ok(())
    }

    fn stop_instance(&self, instance_id: &str) {
        let stopped = self.shared.lock().mixer.stop_instance(instance_id);
        if let Some(stopped) = stopped {
            self.stop_decoder(stopped);
        }
    }

    fn stop_all(&self) {
        let stopped = self.shared.lock().mixer.stop_all();
        for track in stopped {
            self.stop_decoder(track);
        }
    }

    fn set_loop(&self, looped: bool) {
        self.shared.lock().mixer.set_loop(looped);
    }

    fn update_device_volume(&self, target: DeviceSlot, volume: f32) {
        let bus = match target {
            DeviceSlot::Main => MAIN,
            DeviceSlot::Secondary => SECONDARY,
        };
        self.shared.lock().mixer.set_bus_volume(bus, volume);
    }

    fn seek(&self, instance_id: &str, position_ms: u64) {
        self.shared.lock().mixer.seek(instance_id, position_ms);
    }

    fn list_output_devices(&self) -> Result<Vec<ms_core::playback::AudioDeviceInfo>, CoreError> {
        crate::devices::list_output_devices()
    }
}

impl Drop for AudioEngine {
    fn drop(&mut self) {
        // With the last command channel gone the host thread stops, and the streams with it.
        drop(self.commands.take());
        if let Some(host) = self.host.take() {
            let _ = host.join();
        }
    }
}

/// Decodes a file into its buffer, packet by packet, while copies of the file may already
/// play from it; then keeps it in the cache if it is a short one.
fn decode_to_end(
    mut decoder: PcmDecoder,
    pcm: Arc<PcmBuffer>,
    shared: Arc<Shared>,
    cache: Arc<PcmCache>,
    key: FileKey,
    path: PathBuf,
) {
    let mut packet = Vec::new();
    let outcome = loop {
        match decoder.decode_packet(&mut packet) {
            Ok(true) => {
                let mut state = shared.lock();
                if !pcm.push_if_active(&packet) {
                    forget(&mut state, &path, &pcm);
                    return;
                }
                drop(state);
            }
            Ok(false) => break Ok(()),
            Err(error) => break Err(error),
        }
    };

    let mut state = shared.lock();
    forget(&mut state, &path, &pcm);
    match outcome {
        Ok(()) if pcm.frames() == 0 => pcm.fail(DecodeError::NoAudio.to_string()),
        Ok(()) => pcm.finish(),
        // As in `decode_audio`: what was decoded plays. Nothing was: the user hears why.
        Err(error) if pcm.frames() == 0 => pcm.fail(error.to_string()),
        Err(error) => {
            warn!("{}: {}", path.display(), error);
            pcm.finish();
        }
    }
    drop(state);
    cache.insert(key, &pcm);
    log::debug!(
        "{} decoded ({}); the cache keeps {} files, {} bytes",
        path.display(),
        if pcm.is_decoded() { "whole" } else { "partly" },
        cache.len(),
        cache.bytes()
    );
}

/// Forgets the buffer a decoder was filling for a file, if it is still the one it knows.
fn forget(state: &mut State, path: &Path, pcm: &PcmBuffer) {
    let known = state
        .loading
        .get(path)
        .is_some_and(|loading| loading.as_ptr() == std::ptr::from_ref(pcm));
    if known {
        state.loading.remove(path);
    }
}

/// What the host thread owns: the streams, and what it tells the sink.
struct Host {
    shared: Arc<Shared>,
    sink: Arc<dyn EventSink>,
    opener: OutputOpener,
    /// The device of every slot; the stream lives here, on this thread.
    devices: [Option<Device>; BUS_COUNT],
    /// When the seekbars were told where the copies are.
    last_progress: Instant,
}

struct Device {
    open: OpenDevice,
    output: OpenedOutput,
}

impl Host {
    fn spawn(
        shared: Arc<Shared>,
        sink: Arc<dyn EventSink>,
        opener: OutputOpener,
        commands: Receiver<Command>,
    ) -> JoinHandle<()> {
        thread::Builder::new()
            .name("ms-audio-host".to_owned())
            .spawn(move || {
                let mut host = Self {
                    shared,
                    sink,
                    opener,
                    devices: [None, None],
                    last_progress: Instant::now(),
                };
                host.run(commands);
            })
            .expect("cannot start the audio host thread")
    }

    fn run(&mut self, commands: Receiver<Command>) {
        loop {
            match commands.recv_timeout(TICK) {
                Ok(command) => self.handle(command),
                Err(RecvTimeoutError::Timeout) => {}
                // The engine is gone.
                Err(RecvTimeoutError::Disconnected) => break,
            }
            self.take_failed_devices();
            self.report();
        }
        // The streams stop with `self`, here on the thread that opened them.
    }

    fn handle(&mut self, command: Command) {
        match command {
            Command::OpenDevices { targets, reply } => {
                let _ = reply.send(self.open_devices(&targets));
            }
        }
    }

    /// Opens the devices of a launch; `Err` when the main one could not be opened, not even
    /// the default one in its place.
    fn open_devices(&mut self, targets: &OutputTargets) -> Result<(), String> {
        // A copy has to play somewhere (`AudioInstance.create`): the main device falls back
        // on the default one...
        let main = self.open_device(MAIN, &targets.main, true);
        // ...and the secondary one is done without.
        if let Some(secondary) = &targets.secondary {
            let _ = self.open_device(SECONDARY, secondary, false);
        } else {
            self.close(SECONDARY);
        }
        main
    }

    /// Puts the device a launch asks for on a slot. The main one (`default_instead`) falls
    /// back on the default device when the one asked for will not open.
    fn open_device(
        &mut self,
        bus: usize,
        config: &AudioDeviceConfig,
        default_instead: bool,
    ) -> Result<(), String> {
        // The device asked for is open, and it is the one that was asked for: nothing to do.
        let open = self.devices[bus]
            .as_ref()
            .filter(|device| !device.open.is_broken());
        if open.is_some_and(|device| device.open.exact && device.open.requested_id == config.id) {
            return Ok(());
        }

        // Otherwise it is tried again: a device that was gone may be back.
        let asked = match (self.opener)(&self.shared, bus, &config.id) {
            Ok(output) => {
                self.replace(bus, config.id.clone(), true, output);
                return Ok(());
            }
            Err(error) => error,
        };
        if !default_instead {
            // The secondary device is done without: a copy has the main one
            // (`AudioInstance.create`). What was open there is closed, so that no copy goes
            // on playing on a device that is no longer the one asked for.
            self.close(bus);
            warn!(
                "the secondary output device '{}' will not open: {asked}; secondary output closed",
                config.id
            );
            return Err(asked);
        }
        if config.id == DEFAULT_DEVICE_ID {
            self.close(bus);
            return Err(asked);
        }
        // The default device that stands in for this one goes on standing in: it is not opened
        // a second time. (A device that is open and asked for by its own id was returned
        // above, so what stands in is the default one.)
        if open.is_some_and(|device| device.open.requested_id == config.id) {
            info!("the output device '{}' is still gone: {asked}; the default device that stands in goes on", config.id);
            return Ok(());
        }

        // As with `setSinkId`, the default device plays instead...
        match (self.opener)(&self.shared, bus, DEFAULT_DEVICE_ID) {
            Ok(output) => {
                warn!("the output device '{}' will not open: {asked}; the default device plays instead", config.id);
                self.replace(bus, config.id.clone(), false, output);
                Ok(())
            }
            // ...unless it will not either.
            Err(error) => {
                // Nothing plays on the main device; what played there is over.
                self.close(bus);
                Err(format!(
                    "{asked}; the default device will not open either: {error}"
                ))
            }
        }
    }

    /// Puts a freshly opened device on a slot, in place of whatever was there. The copies that
    /// play on the slot go on on the new device from where they are: a position is the mixer's,
    /// not the stream's, and the stream that takes over renders the same bus.
    fn replace(&mut self, bus: usize, requested_id: String, exact: bool, output: OpenedOutput) {
        let format = output.format;
        let open = OpenDevice {
            requested_id,
            exact,
            broken: output.broken.clone(),
        };
        // The old stream goes silent before the new one can play a frame twice.
        if let Some(old) = &self.devices[bus] {
            old.output.retired.store(true, Ordering::Release);
        }
        self.devices[bus] = Some(Device { open, output });

        let mut state = self.shared.lock();
        state.devices[bus] = self.devices[bus].as_ref().map(|device| device.open.clone());
        state.mixer.activate_bus(bus, format);
    }

    /// Takes the device off a slot: what only played there is over.
    fn close(&mut self, bus: usize) {
        let Some(device) = self.devices[bus].take() else {
            return;
        };
        device.output.retired.store(true, Ordering::Release);
        {
            let mut state = self.shared.lock();
            state.devices[bus] = None;
            state.mixer.deactivate_bus(bus);
        }
        // The stream stops when it is dropped, here on the thread that opened it.
        let Device {
            output: OpenedOutput { stream, .. },
            ..
        } = device;
        drop(stream);
    }

    /// Takes off the devices whose streams failed.
    fn take_failed_devices(&mut self) {
        for bus in 0..BUS_COUNT {
            if self.devices[bus]
                .as_ref()
                .is_some_and(|device| device.open.is_broken())
            {
                log::error!("the output device on slot {bus} failed; it is taken off");
                self.close(bus);
            }
        }
    }

    /// Tells the sink what happened to the copies, and where they are.
    fn report(&mut self) {
        let (events, progress) = {
            let mut state = self.shared.lock();
            (
                state.mixer.take_events(),
                state.mixer.progress().collect::<Vec<_>>(),
            )
        };

        for event in &events {
            self.sink.emit(AppEvent::Playback(event.clone()));
            // A copy that starts tells the seekbar how long it is.
            if let PlaybackEvent::Started { instance_id } = event {
                if let Some(track) = progress
                    .iter()
                    .find(|track| &track.instance_id == instance_id)
                {
                    self.sink.emit(AppEvent::Playback(track.event()));
                }
            }
        }
        if self.last_progress.elapsed() >= PROGRESS_PERIOD {
            self.last_progress = Instant::now();
            for track in &progress {
                self.sink.emit(AppEvent::Playback(track.event()));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use ms_core::{
        playback::{AudioDeviceConfig, InstanceId, PlayableUuid},
        ports::RecordingSink,
    };

    use super::*;

    /// The stream of a fake device: 48 kHz stereo.
    const STEREO_48: BusFormat = BusFormat {
        sample_rate: 48_000,
        channels: 2,
    };

    fn id(name: &str) -> InstanceId {
        InstanceId(name.to_owned())
    }

    /// A launched copy named `name` of the file at `path`, at `volume`.
    fn item_at(name: &str, path: &Path, volume: f32) -> AudioLaunchItem {
        AudioLaunchItem {
            uuid: PlayableUuid("sound".to_owned()),
            instance_id: id(name),
            path: path.to_path_buf(),
            volume,
        }
    }

    fn item(name: &str, path: &Path) -> AudioLaunchItem {
        item_at(name, path, 1.0)
    }

    fn device(id: &str) -> AudioDeviceConfig {
        AudioDeviceConfig {
            id: id.to_owned(),
            volume: 1.0,
        }
    }

    /// A launch on the main device alone.
    fn on_main(id: &str) -> OutputTargets {
        OutputTargets::new(device(id), None)
    }

    /// A 16-bit stereo WAV at 48 kHz: `frames` frames that all play `value`.
    fn wav(frames: usize, value: i16) -> Vec<u8> {
        let data: Vec<u8> = std::iter::repeat_n(value.to_le_bytes(), frames * 2)
            .flatten()
            .collect();
        let mut bytes = Vec::new();
        bytes.extend_from_slice(b"RIFF");
        bytes.extend_from_slice(&u32::to_le_bytes(36 + data.len() as u32));
        bytes.extend_from_slice(b"WAVEfmt ");
        bytes.extend_from_slice(&16u32.to_le_bytes());
        bytes.extend_from_slice(&1u16.to_le_bytes());
        bytes.extend_from_slice(&2u16.to_le_bytes());
        bytes.extend_from_slice(&48_000u32.to_le_bytes());
        bytes.extend_from_slice(&192_000u32.to_le_bytes());
        bytes.extend_from_slice(&4u16.to_le_bytes());
        bytes.extend_from_slice(&16u16.to_le_bytes());
        bytes.extend_from_slice(b"data");
        bytes.extend_from_slice(&u32::to_le_bytes(data.len() as u32));
        bytes.extend_from_slice(&data);
        bytes
    }

    /// A sound of its own in the temporary directory: `ms` milliseconds at `value`.
    fn sound(ms: usize, value: i16) -> tempfile::NamedTempFile {
        let file = tempfile::Builder::new().suffix(".wav").tempfile().unwrap();
        std::fs::write(file.path(), wav(48 * ms, value)).unwrap();
        file
    }

    /// Stands in for the devices of the machine.
    #[derive(Default)]
    struct FakeDevices {
        /// The devices asked for so far, with their slot.
        calls: Mutex<Vec<(usize, String)>>,
        /// The devices that will not open.
        failing: Mutex<Vec<String>>,
        /// The failure switch of the device opened last.
        last: Mutex<Option<Arc<AtomicBool>>>,
    }

    impl FakeDevices {
        fn fail(&self, id: &str) {
            self.failing.lock().unwrap().push(id.to_owned());
        }

        fn allow(&self, id: &str) {
            self.failing.lock().unwrap().retain(|failing| failing != id);
        }

        fn calls(&self) -> Vec<(usize, String)> {
            self.calls.lock().unwrap().clone()
        }

        /// Makes the device opened last fail, the way an unplugged one does.
        fn break_last(&self) {
            self.last
                .lock()
                .unwrap()
                .as_ref()
                .expect("a device was opened")
                .store(true, Ordering::Release);
        }
    }

    fn fake_opener(devices: Arc<FakeDevices>) -> OutputOpener {
        Arc::new(move |_: &Arc<Shared>, bus, id| {
            devices.calls.lock().unwrap().push((bus, id.to_owned()));
            if devices
                .failing
                .lock()
                .unwrap()
                .iter()
                .any(|failing| failing == id)
            {
                return Err(format!("the output device '{id}' will not open"));
            }
            let broken = Arc::new(AtomicBool::new(false));
            *devices.last.lock().unwrap() = Some(broken.clone());
            Ok(OpenedOutput {
                format: STEREO_48,
                broken,
                retired: Arc::new(AtomicBool::new(false)),
                stream: Box::new(()),
            })
        })
    }

    /// An engine on fake devices.
    fn engine() -> (AudioEngine, Arc<RecordingSink>, Arc<FakeDevices>) {
        let devices = Arc::new(FakeDevices::default());
        let sink = Arc::new(RecordingSink::new());
        let engine = AudioEngine::start(sink.clone(), fake_opener(devices.clone()));
        (engine, sink, devices)
    }

    /// One callback of a device: the ten milliseconds it plays.
    fn callback(engine: &AudioEngine, bus: usize) -> Vec<f32> {
        let mut out = vec![0.0; 480 * 2];
        engine.shared.render(bus, STEREO_48, &mut out);
        out
    }

    /// Runs `probe` every few milliseconds until it has something, for five seconds at most.
    fn waited_for<T>(mut probe: impl FnMut() -> Option<T>) -> T {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            if let Some(found) = probe() {
                return found;
            }
            assert!(
                Instant::now() < deadline,
                "nothing came of it in five seconds"
            );
            thread::sleep(Duration::from_millis(2));
        }
    }

    /// The reports of the engine that reached the sink so far.
    fn reports(sink: &RecordingSink) -> Vec<PlaybackEvent> {
        sink.events()
            .into_iter()
            .filter_map(|event| match event {
                AppEvent::Playback(event) => Some(event),
                _ => None,
            })
            .collect()
    }

    /// The reports once `condition` holds for them.
    fn reports_when(
        sink: &RecordingSink,
        condition: impl Fn(&[PlaybackEvent]) -> bool,
    ) -> Vec<PlaybackEvent> {
        waited_for(|| {
            let events = reports(sink);
            condition(&events).then_some(events)
        })
    }

    /// The reports once a copy is over.
    fn reports_ending(sink: &RecordingSink, instance: &str) -> Vec<PlaybackEvent> {
        reports_when(sink, |events| {
            events.iter().any(|event| {
                matches!(event, PlaybackEvent::Ended { instance_id } if instance_id.as_str() == instance)
            })
        })
    }

    /// Where a copy is, in milliseconds.
    fn position_of(engine: &AudioEngine, instance: &str) -> u64 {
        engine
            .shared
            .lock()
            .mixer
            .progress()
            .find(|track| track.instance_id.as_str() == instance)
            .expect("the copy plays")
            .position_ms
    }

    /// What the reports say, one line each.
    fn describe(events: &[PlaybackEvent]) -> Vec<String> {
        events
            .iter()
            .map(|event| match event {
                PlaybackEvent::Started { instance_id } => format!("started {instance_id}"),
                PlaybackEvent::Ended { instance_id } => format!("ended {instance_id}"),
                PlaybackEvent::Failed {
                    instance_id,
                    reason,
                } => {
                    format!("failed {instance_id}: {reason}")
                }
                PlaybackEvent::Progress {
                    instance_id,
                    position_ms,
                    duration_ms,
                } => format!("progress {instance_id} {position_ms}/{duration_ms}ms"),
            })
            .collect()
    }

    /// Plays a device of the engine until every copy is over, and gives what it heard.
    fn play_out(engine: &AudioEngine, bus: usize) -> Vec<f32> {
        let mut heard = Vec::new();
        waited_for(|| {
            heard.extend(callback(engine, bus));
            engine.shared.lock().mixer.is_empty().then_some(())
        });
        heard
    }

    /// Plays a device of the engine until it has nothing left to play, and gives what it heard.
    /// A copy that still has another device to play on is not waited for.
    fn play_until_silent(engine: &AudioEngine, bus: usize) -> Vec<f32> {
        let mut heard = Vec::new();
        let mut audible = false;
        waited_for(|| {
            let out = callback(engine, bus);
            let silent = loudest(&out) == 0.0;
            audible |= !silent;
            heard.extend(out);
            (audible && silent).then_some(())
        });
        heard
    }

    fn loudest(samples: &[f32]) -> f32 {
        samples
            .iter()
            .fold(0.0f32, |loudest, sample| loudest.max(sample.abs()))
    }

    #[test]
    fn a_launch_is_reported_from_start_to_end() {
        let (engine, sink, devices) = engine();
        // A quarter of the full scale, for 300 ms.
        let sound = sound(300, 16_384);
        engine
            .play_batch(vec![item("copy", sound.path())], on_main("default"), false)
            .unwrap();
        assert_eq!(devices.calls(), vec![(MAIN, "default".to_owned())]);

        // The device asks for its frames, and hears the sound at its level.
        let heard = play_out(&engine, MAIN);
        let audible: Vec<f32> = heard.into_iter().filter(|sample| *sample != 0.0).collect();
        assert_eq!(audible.len(), 14_400 * 2);
        assert!(audible.iter().all(|sample| (sample - 0.5).abs() < 1e-6));

        // The copy is announced when it starts, together with how long it is, and once more
        // when it is over.
        let reports = reports_ending(&sink, "copy");
        let described = describe(&reports);
        assert_eq!(described[0], "started copy");
        assert!(
            described[1].starts_with("progress copy ") && described[1].ends_with("/300ms"),
            "{}",
            described[1]
        );
        assert_eq!(described.last().unwrap(), "ended copy");
        assert!(
            described
                .iter()
                .all(|line| line.ends_with(" copy") || line.starts_with("progress copy ")),
            "{described:?}"
        );
    }

    #[test]
    fn a_file_that_is_not_there_fails_its_copies_and_only_them() {
        let (engine, sink, _) = engine();
        let sound = sound(100, 8192);
        let gone = Path::new(r"Z:\definitely\missing\sound.wav");
        let items = vec![
            item("gone", gone),
            item("there", sound.path()),
            item("gone too", gone),
        ];
        engine.play_batch(items, on_main("default"), false).unwrap();
        play_out(&engine, MAIN);

        let reports = reports_ending(&sink, "there");
        let failed: Vec<String> = reports
            .iter()
            .filter_map(|event| match event {
                PlaybackEvent::Failed {
                    instance_id,
                    reason,
                } => {
                    assert!(reason.starts_with("cannot open the file: "), "{reason}");
                    Some(instance_id.to_string())
                }
                _ => None,
            })
            .collect();
        assert_eq!(failed, ["gone", "gone too"]);
        assert!(describe(&reports)
            .iter()
            .any(|line| line == "started there"));
    }

    #[test]
    fn a_copy_that_is_stopped_is_reported_as_ended_and_its_neighbour_plays_on() {
        let (engine, sink, _) = engine();
        let sound = sound(500, 8192);
        let items = vec![item("a", sound.path()), item("b", sound.path())];
        engine.play_batch(items, on_main("default"), false).unwrap();
        waited_for(|| {
            callback(&engine, MAIN);
            (!engine
                .shared
                .lock()
                .mixer
                .progress()
                .collect::<Vec<_>>()
                .is_empty())
            .then_some(())
        });

        engine.stop_instance("a");
        let reports = reports_ending(&sink, "a");
        let described = describe(&reports);
        assert!(described.contains(&"started a".to_owned()));
        assert!(!described.contains(&"ended b".to_owned()), "{described:?}");
        assert!(engine.shared.lock().mixer.has_track("b"));

        // Stopping what is not playing changes nothing.
        engine.stop_instance("a");
        engine.stop_instance("never was");
        assert!(play_out(&engine, MAIN).iter().any(|sample| *sample != 0.0));
        reports_ending(&sink, "b");
    }

    #[test]
    fn stop_all_ends_every_copy() {
        let (engine, sink, _) = engine();
        let sound = sound(500, 8192);
        let items = vec![item("a", sound.path()), item("b", sound.path())];
        engine.play_batch(items, on_main("default"), false).unwrap();
        waited_for(|| {
            callback(&engine, MAIN);
            (!engine
                .shared
                .lock()
                .mixer
                .progress()
                .collect::<Vec<_>>()
                .is_empty())
            .then_some(())
        });

        engine.stop_all();
        let reports = reports_when(&sink, |events| {
            ["a", "b"].iter().all(|name| {
                events.iter().any(|event| {
                    matches!(event, PlaybackEvent::Ended { instance_id } if instance_id.as_str() == *name)
                })
            })
        });
        let described = describe(&reports);
        assert_eq!(
            described
                .iter()
                .filter(|line| line.starts_with("ended "))
                .collect::<Vec<_>>(),
            ["ended a", "ended b"]
        );
        assert!(engine.shared.lock().mixer.is_empty());
        assert!(play_out(&engine, MAIN).iter().all(|sample| *sample == 0.0));
    }

    #[test]
    fn a_main_device_that_will_not_open_falls_back_on_the_default_one() {
        let (engine, _sink, devices) = engine();
        devices.fail("speakers");
        let sound = sound(100, 8192);

        engine
            .play_batch(vec![item("copy", sound.path())], on_main("speakers"), false)
            .unwrap();
        assert_eq!(
            devices.calls(),
            [(MAIN, "speakers".to_owned()), (MAIN, "default".to_owned())]
        );
        play_out(&engine, MAIN);

        // The device asked for may come back, so it is tried again every time; the default
        // device that stands in is not opened a second time.
        engine
            .play_batch(vec![item("copy", sound.path())], on_main("speakers"), false)
            .unwrap();
        assert_eq!(devices.calls()[2..], [(MAIN, "speakers".to_owned())]);
        play_out(&engine, MAIN);

        // Back at last: from now on it is the one that plays, and nobody asks again.
        devices.allow("speakers");
        engine
            .play_batch(vec![item("copy", sound.path())], on_main("speakers"), false)
            .unwrap();
        assert_eq!(devices.calls()[3..], [(MAIN, "speakers".to_owned())]);
        play_out(&engine, MAIN);
        engine
            .play_batch(vec![item("copy", sound.path())], on_main("speakers"), false)
            .unwrap();
        assert_eq!(devices.calls().len(), 4);
        play_out(&engine, MAIN);
    }

    #[test]
    fn when_no_main_device_opens_nothing_is_started() {
        let (engine, sink, devices) = engine();
        devices.fail("speakers");
        devices.fail("default");
        let sound = sound(100, 8192);

        let refused =
            engine.play_batch(vec![item("copy", sound.path())], on_main("speakers"), false);
        assert_eq!(
            refused.unwrap_err().to_string(),
            "audio error: the output device 'speakers' will not open; the default device will not open either: the output device 'default' will not open"
        );
        assert!(engine.shared.lock().mixer.is_empty());
        assert!(engine.shared.lock().devices[MAIN].is_none());
        assert!(sink.take_events().is_empty());
        assert_eq!(
            devices.calls(),
            [(MAIN, "speakers".to_owned()), (MAIN, "default".to_owned())]
        );

        // Asked for by name, the default device gets no second chance either.
        assert!(engine
            .play_batch(vec![item("copy", sound.path())], on_main("default"), false)
            .is_err());
    }

    #[test]
    fn a_secondary_device_that_will_not_open_is_done_without() {
        let (engine, sink, devices) = engine();
        devices.fail("mic");
        let sound = sound(100, 8192);
        let targets = OutputTargets::new(device("default"), Some(device("mic")));

        engine
            .play_batch(vec![item("copy", sound.path())], targets, false)
            .unwrap();
        assert_eq!(
            devices.calls(),
            [(MAIN, "default".to_owned()), (SECONDARY, "mic".to_owned())]
        );
        assert!(!engine.shared.lock().mixer.is_bus_active(SECONDARY));

        // The copy plays on the main device all the same.
        assert!(play_out(&engine, MAIN).iter().any(|sample| *sample != 0.0));
        assert!(describe(&reports_ending(&sink, "copy")).contains(&"started copy".to_owned()));
    }

    #[test]
    fn failed_secondary_switch_does_not_feed_old_output() {
        let (engine, _sink, devices) = engine();
        let sound = sound(100, 8192);
        let targets = OutputTargets::new(device("default"), Some(device("old")));
        engine
            .play_batch(vec![item("first", sound.path())], targets, false)
            .unwrap();
        engine.stop_all();
        devices.fail("gone");
        let targets = OutputTargets::new(device("default"), Some(device("gone")));
        engine
            .play_batch(vec![item("second", sound.path())], targets, false)
            .unwrap();
        waited_for(|| (engine.cache.len() == 1).then_some(()));
        assert!(callback(&engine, MAIN).iter().any(|s| *s != 0.0));
        assert!(callback(&engine, SECONDARY).iter().all(|s| *s == 0.0));
    }

    #[test]
    fn a_secondary_device_that_comes_back_plays_again() {
        let (engine, _sink, devices) = engine();
        let sound = sound(100, 8192);
        let old = OutputTargets::new(device("default"), Some(device("old")));
        let gone = OutputTargets::new(device("default"), Some(device("gone")));
        engine
            .play_batch(vec![item("first", sound.path())], old, false)
            .unwrap();
        engine.stop_all();
        devices.fail("gone");
        engine
            .play_batch(vec![item("second", sound.path())], gone.clone(), false)
            .unwrap();
        waited_for(|| (engine.cache.len() == 1).then_some(()));
        // The secondary device is closed: nothing plays there.
        assert!(callback(&engine, SECONDARY).iter().all(|s| *s == 0.0));

        // The device asked for is back, and the launch comes while the last copy still plays.
        devices.allow("gone");
        engine
            .play_batch(vec![item("third", sound.path())], gone, false)
            .unwrap();
        assert!(devices.calls().contains(&(SECONDARY, "gone".to_owned())));
        waited_for(|| {
            callback(&engine, SECONDARY)
                .iter()
                .any(|s| *s != 0.0)
                .then_some(())
        });
        assert!(callback(&engine, MAIN).iter().any(|s| *s != 0.0));
    }

    #[test]
    fn a_copy_plays_on_both_devices_and_is_over_once_both_played_it() {
        let (engine, sink, devices) = engine();
        let sound = sound(100, 8192);
        let targets = OutputTargets::new(device("default"), Some(device("mic")));

        engine
            .play_batch(vec![item("copy", sound.path())], targets, false)
            .unwrap();
        assert_eq!(
            devices.calls(),
            [(MAIN, "default".to_owned()), (SECONDARY, "mic".to_owned())]
        );

        // The file is whole before the devices play: neither has to wait for its decoder.
        waited_for(|| (engine.cache.len() == 1).then_some(()));

        // The main device plays the copy to its end: the secondary one still has it.
        let heard = play_until_silent(&engine, MAIN);
        assert_eq!(
            heard.iter().filter(|sample| **sample != 0.0).count(),
            4800 * 2
        );
        assert!(engine.shared.lock().mixer.has_track("copy"));

        let reports = reports_when(&sink, |events| {
            events
                .iter()
                .any(|event| matches!(event, PlaybackEvent::Started { .. }))
        });
        assert!(!describe(&reports).iter().any(|line| line == "ended copy"));

        play_out(&engine, SECONDARY);
        reports_ending(&sink, "copy");
    }

    #[test]
    fn a_launch_without_a_secondary_device_takes_the_one_open_off() {
        let (engine, _sink, _devices) = engine();
        let sound = sound(100, 8192);
        let targets = OutputTargets::new(device("default"), Some(device("mic")));
        engine
            .play_batch(vec![item("copy", sound.path())], targets, false)
            .unwrap();
        assert!(engine.shared.lock().mixer.is_bus_active(SECONDARY));

        engine
            .play_batch(vec![item("copy", sound.path())], on_main("default"), false)
            .unwrap();
        let state = engine.shared.lock();
        assert!(state.devices[SECONDARY].is_none());
        assert!(!state.mixer.is_bus_active(SECONDARY));
    }

    /// The main device is changed while a copy plays, and the next launch opens the new one:
    /// the copy is not started over and not stopped — it goes on on the new device from where
    /// it was.
    #[test]
    fn a_device_swapped_by_a_launch_carries_the_copies_playing_over_from_where_they_are() {
        let (engine, sink, devices) = engine();
        // Five seconds, on the device "first".
        let sound = sound(5000, 8192);
        engine
            .play_batch(vec![item("long", sound.path())], on_main("first"), false)
            .unwrap();
        waited_for(|| (engine.cache.len() == 1).then_some(()));
        for _ in 0..100 {
            callback(&engine, MAIN);
        }
        assert_eq!(position_of(&engine, "long"), 1000);

        // Another main device, and a sound launched: the launch is what opens the devices, so
        // the new one takes the slot over...
        engine
            .play_batch(vec![item("next", sound.path())], on_main("second"), false)
            .unwrap();
        assert_eq!(
            devices.calls(),
            [(MAIN, "first".to_owned()), (MAIN, "second".to_owned())]
        );
        let state = engine.shared.lock();
        let open = state.devices[MAIN]
            .as_ref()
            .expect("a device is open on the main slot");
        assert!(open.exact && open.requested_id == "second");
        drop(state);

        // ...and the copy that played on the old one goes on on the new one from where it was.
        callback(&engine, MAIN);
        assert_eq!(position_of(&engine, "long"), 1010);
        assert_eq!(position_of(&engine, "next"), 10);
        assert!(!describe(&reports(&sink)).contains(&"ended long".to_owned()));
    }

    /// The secondary device is switched off while a copy plays on both, and the next launch
    /// takes it off: the copy is over on that output alone, and goes on on the main one.
    #[test]
    fn a_secondary_device_taken_off_by_a_launch_leaves_its_copies_on_the_main_one() {
        let (engine, _sink, _devices) = engine();
        let sound = sound(1000, 8192);
        let both = OutputTargets::new(device("first"), Some(device("mic")));
        engine
            .play_batch(vec![item("copy", sound.path())], both, false)
            .unwrap();
        waited_for(|| (engine.cache.len() == 1).then_some(()));
        // Both devices play the copy, as they do at once.
        for _ in 0..50 {
            callback(&engine, MAIN);
            callback(&engine, SECONDARY);
        }
        assert_eq!(position_of(&engine, "copy"), 500);

        // No secondary device any more, and a sound launched: the device is taken off...
        engine
            .play_batch(vec![item("next", sound.path())], on_main("first"), false)
            .unwrap();
        let state = engine.shared.lock();
        assert!(state.devices[SECONDARY].is_none());
        assert!(!state.mixer.is_bus_active(SECONDARY));
        assert!(state.mixer.has_track("copy"));
        drop(state);

        // ...and the copy goes on on the main one, from where it is; nothing plays there anymore.
        assert!(callback(&engine, SECONDARY).iter().all(|s| *s == 0.0));
        callback(&engine, MAIN);
        assert_eq!(position_of(&engine, "copy"), 510);
    }

    #[test]
    fn a_device_that_fails_takes_its_copies_with_it_and_comes_back() {
        let (engine, sink, devices) = engine();
        let sound = sound(5000, 8192);
        engine
            .play_batch(vec![item("copy", sound.path())], on_main("default"), false)
            .unwrap();
        waited_for(|| (loudest(&callback(&engine, MAIN)) > 0.0).then_some(()));

        // The device is unplugged.
        devices.break_last();
        reports_ending(&sink, "copy");
        // The lock is let go of before the engine is asked for anything: the engine takes it.
        {
            let state = engine.shared.lock();
            assert!(state.devices[MAIN].is_none());
            assert!(state.mixer.is_empty());
        }

        // The next launch opens the device again.
        engine
            .play_batch(vec![item("again", sound.path())], on_main("default"), false)
            .unwrap();
        assert_eq!(devices.calls().last(), Some(&(MAIN, "default".to_owned())));
        assert!(loudest(&play_out(&engine, MAIN)) > 0.0);
        reports_ending(&sink, "again");
    }

    #[test]
    fn a_file_is_kept_decoded_after_it_played() {
        let (engine, _sink, _) = engine();
        let sound = sound(100, 8192);
        engine
            .play_batch(vec![item("first", sound.path())], on_main("default"), false)
            .unwrap();
        play_out(&engine, MAIN);
        waited_for(|| (engine.cache.len() == 1).then_some(()));
        let kept = engine.cache.get(&FileKey::of(sound.path())).unwrap();
        assert!(kept.is_decoded());
        assert_eq!(kept.duration_ms(), 100);

        // The next launch plays from it, with no decoder in between.
        engine
            .play_batch(
                vec![item("second", sound.path())],
                on_main("default"),
                false,
            )
            .unwrap();
        let buffer = engine
            .shared
            .lock()
            .mixer
            .buffer_of("second")
            .unwrap()
            .clone();
        assert!(Arc::ptr_eq(&buffer, &kept));
        assert!(engine.shared.lock().loading.is_empty());
        play_out(&engine, MAIN);
    }

    #[test]
    fn copies_of_a_file_being_decoded_share_it() {
        let (engine, _sink, _) = engine();
        // Fifteen seconds: a decoder is at the file for a while.
        let sound = sound(15_000, 4096);
        engine
            .play_batch(vec![item("first", sound.path())], on_main("default"), false)
            .unwrap();
        engine
            .play_batch(
                vec![item("second", sound.path())],
                on_main("default"),
                false,
            )
            .unwrap();

        let mut state = engine.shared.lock();
        let first = state.mixer.buffer_of("first").unwrap().clone();
        let second = state.mixer.buffer_of("second").unwrap().clone();
        drop(state);
        assert!(Arc::ptr_eq(&first, &second));
        engine.stop_all();
    }

    #[test]
    fn stopping_a_copy_before_it_plays_stops_its_decoder() {
        let (engine, _sink, _) = engine();
        // Fifteen seconds: a decoder is at the file for a while, and it is short enough to
        // be kept.
        let sound = sound(15_000, 4096);
        engine
            .play_batch(vec![item("copy", sound.path())], on_main("default"), false)
            .unwrap();
        engine.stop_instance("copy");
        waited_for(|| engine.shared.lock().loading.is_empty().then_some(()));
        thread::sleep(Duration::from_millis(50));
        assert_eq!(
            engine.cache.len(),
            0,
            "a decoder that was stopped keeps nothing"
        );

        // Left alone, the decoder keeps the file once it is through.
        engine
            .play_batch(vec![item("copy", sound.path())], on_main("default"), false)
            .unwrap();
        waited_for(|| (engine.cache.len() == 1).then_some(()));
        // The entire clip is buffered. Drive the fake device without a sleep per
        // callback: 1500 Windows timer ticks can exceed the polling deadline.
        for _ in 0..1500 {
            callback(&engine, MAIN);
        }
        play_out(&engine, MAIN);
    }

    #[test]
    fn stopping_a_copy_that_played_stops_its_decoder() {
        let (engine, sink, _) = engine();
        // Fifteen seconds: a decoder is at the file for a while, and it is short enough to
        // be kept if it is decoded to the end.
        let sound = sound(15_000, 4096);
        engine
            .play_batch(vec![item("copy", sound.path())], on_main("default"), false)
            .unwrap();

        // The copy begins as soon as the decoder has decoded enough for a device to play.
        // The stop has to land while the decoder is still in the middle of the file, and the
        // decoder races to the end of it, so this does not wait between its looks.
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            callback(&engine, MAIN);
            assert!(Instant::now() < deadline, "the copy never began");
            if engine
                .shared
                .lock()
                .mixer
                .progress()
                .any(|track| track.instance_id.as_str() == "copy")
            {
                break;
            }
        }
        engine.stop_instance("copy");

        waited_for(|| engine.shared.lock().loading.is_empty().then_some(()));
        thread::sleep(Duration::from_millis(50));
        assert_eq!(
            engine.cache.len(),
            0,
            "the decoder of a copy stopped after it began keeps nothing"
        );

        // What played is reported as any stopped copy is: it began, and stopping it ended it.
        let described = describe(&reports_ending(&sink, "copy"));
        assert!(described.contains(&"started copy".to_owned()));
    }

    #[test]
    fn the_engine_goes_down_while_a_file_is_being_decoded() {
        let (engine, _sink, _) = engine();
        // A minute of sound, 11 MB of it.
        let long = sound(60_000, 4096);
        engine
            .play_batch(vec![item("copy", long.path())], on_main("default"), false)
            .unwrap();

        let before = Instant::now();
        drop(engine);
        assert!(before.elapsed() < Duration::from_secs(2));
    }

    #[test]
    fn the_volume_of_a_device_follows_its_setting_while_a_copy_plays() {
        let (engine, _sink, _) = engine();
        let sound = sound(1000, 32_767);
        let half = AudioDeviceConfig {
            id: "default".to_owned(),
            volume: 0.5,
        };
        let items = vec![item_at("copy", sound.path(), 0.5)];
        engine
            .play_batch(items, OutputTargets::new(half, None), false)
            .unwrap();

        // The square of the volume of the device times the volume of the sound.
        waited_for(|| (loudest(&callback(&engine, MAIN)) > 0.0).then_some(()));
        assert!((loudest(&callback(&engine, MAIN)) - 0.0625).abs() < 1e-4);

        engine.update_device_volume(DeviceSlot::Main, 1.0);
        assert!((loudest(&callback(&engine, MAIN)) - 0.25).abs() < 1e-4);

        // The other device has nothing playing.
        engine.update_device_volume(DeviceSlot::Secondary, 1.0);
    }

    #[test]
    fn looping_switches_on_and_off_while_a_copy_plays() {
        let (engine, sink, _) = engine();
        let sound = sound(100, 8192);
        engine
            .play_batch(vec![item("copy", sound.path())], on_main("default"), false)
            .unwrap();
        // The synthetic callbacks below run faster than real time. Start with
        // the complete clip so a decoder underrun cannot masquerade as EOF.
        waited_for(|| (engine.cache.len() == 1).then_some(()));
        assert!(loudest(&callback(&engine, MAIN)) > 0.0);

        // Three times past its end, and it is still going.
        engine.set_loop(true);
        let heard: Vec<f32> = (0..30).flat_map(|_| callback(&engine, MAIN)).collect();
        assert!(loudest(&heard[heard.len() - 960..]) > 0.0);
        assert!(engine.shared.lock().mixer.has_track("copy"));

        engine.set_loop(false);
        assert!(play_out(&engine, MAIN).iter().any(|sample| *sample != 0.0));
        reports_ending(&sink, "copy");
    }

    #[test]
    fn seeking_moves_a_copy_the_engine_plays() {
        let (engine, _sink, _) = engine();
        let sound = sound(1000, 8192);
        engine
            .play_batch(vec![item("copy", sound.path())], on_main("default"), false)
            .unwrap();
        waited_for(|| (loudest(&callback(&engine, MAIN)) > 0.0).then_some(()));

        engine.seek("copy", 500);
        let state = engine.shared.lock();
        let progress = state.mixer.progress().next().unwrap();
        assert_eq!((progress.position_ms, progress.duration_ms), (500, 1000));
        drop(state);

        // Past the end is the end.
        engine.seek("copy", 99_999);
        assert!(play_out(&engine, MAIN).iter().any(|sample| *sample != 0.0));
    }

    #[test]
    fn an_engine_can_be_asked_for_the_devices_of_the_machine() {
        let (engine, _sink, _) = engine();
        let devices = engine.list_output_devices();
        eprintln!("output devices: {devices:#?}");
        assert!(devices.is_ok());
    }

    /// Plays on the real devices of the machine, a quarter of the full scale turned down to
    /// -86 dB: nothing to hear, and the whole way of a launch is taken.
    #[test]
    #[ignore = "plays on the output devices of the machine, inaudibly: cargo test -p ms-audio -- --ignored --nocapture"]
    fn the_devices_of_the_machine_play() {
        let sink = Arc::new(RecordingSink::new());
        let engine = AudioEngine::new(sink.clone());
        eprintln!("{:#?}", engine.list_output_devices().unwrap());

        let sound = sound(300, 16_384);
        let whisper = OutputTargets::new(
            AudioDeviceConfig {
                id: DEFAULT_DEVICE_ID.to_owned(),
                volume: 0.01,
            },
            None,
        );
        let launched = Instant::now();
        engine
            .play_batch(vec![item("copy", sound.path())], whisper, false)
            .unwrap();
        let reports = reports_ending(&sink, "copy");
        eprintln!("{:#?}", describe(&reports));

        assert_eq!(describe(&reports)[0], "started copy");
        let played = launched.elapsed();
        assert!(
            Duration::from_millis(250) <= played && played < Duration::from_secs(4),
            "{played:?} for 300 ms of sound"
        );
    }
}
