//! The polyphonic mixer: every launched copy of a sound is a track, the tracks play on one or
//! two output devices at once, and every device gets the sum of the tracks on it.
//!
//! This is `audioPlayer.ts` and `models/audioInstance.ts` of the fork without `<audio>`
//! elements: an `AudioInstance` there is a track here, its elements are the devices the track
//! is attached to, and a copy is over once it ran out on all of them. A track reads the file
//! from its own position on every device, so the devices do not hold each other up: one that
//! fails or is taken away leaves the others playing.
//!
//! [`Mixer::render`] runs in the audio callback of a device, so nothing in it allocates or
//! waits: a track whose decoder is behind plays what was decoded and stays silent for the rest
//! of the callback. What happens to the tracks comes out of [`Mixer::take_events`].

use std::{collections::HashMap, sync::Arc};

use ms_core::playback::{InstanceId, PlaybackEvent};

use crate::{
    decoder::PcmBuffer,
    resample::{self, SincTable},
};

/// The main output device.
pub const MAIN: usize = 0;
/// The secondary output device.
pub const SECONDARY: usize = 1;
/// The devices a sound can play on at once.
pub const BUS_COUNT: usize = 2;

/// What a device told the stream that renders it: how many frames a second, and how many
/// channels a frame has.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BusFormat {
    pub sample_rate: u32,
    pub channels: usize,
}

/// Where a track is on one device.
#[derive(Debug, Clone)]
struct Cursor {
    /// Whether the device plays the track.
    attached: bool,
    /// The track ran out on the device.
    done: bool,
    /// The position in the track, in frames of the file.
    position: f64,
    /// Frames of the file per frame of the device.
    step: f64,
    /// The kernel between the rate of the file and that of the device; `None` when they are
    /// the same.
    table: Option<Arc<SincTable>>,
}

impl Cursor {
    /// The frames of the file past its position that a frame of the device reads.
    fn lookahead(&self) -> usize {
        self.table.as_ref().map_or(0, |table| table.half())
    }
}

/// One output device.
#[derive(Debug, Clone)]
struct Bus {
    /// Whether a stream renders the device.
    active: bool,
    /// The volume the user set on the device.
    volume: f32,
    format: BusFormat,
}

/// One launched copy of a sound: an `AudioInstance`.
#[derive(Debug)]
struct Track {
    id: InstanceId,
    pcm: Arc<PcmBuffer>,
    /// The effective volume of the sound: its own times those of its parents.
    volume: f32,
    looped: bool,
    /// Whether the track has played on a device yet.
    started: bool,
    cursors: [Cursor; BUS_COUNT],
}

/// Where a track is, for the seekbar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrackProgress {
    pub instance_id: InstanceId,
    pub position_ms: u64,
    pub duration_ms: u64,
}

impl TrackProgress {
    /// The report of it, for the seekbar.
    pub fn event(&self) -> PlaybackEvent {
        PlaybackEvent::Progress {
            instance_id: self.instance_id.clone(),
            position_ms: self.position_ms,
            duration_ms: self.duration_ms,
        }
    }
}

/// A track that was stopped, for the engine to stop its decoder if nothing else waits for it.
#[derive(Debug)]
pub struct StoppedTrack {
    /// Whether the track had played.
    pub started: bool,
    pub(crate) pcm: Arc<PcmBuffer>,
}

/// The buffers [`render_cursor`] works in.
#[derive(Debug, Default)]
struct Scratch {
    /// The frames of the file the kernel reads.
    window: Vec<f32>,
    /// What the kernel makes of them: frames of the file at the rate of the device.
    resampled: Vec<f32>,
}

/// The tracks on the devices, and what became of them.
#[derive(Debug)]
pub struct Mixer {
    buses: [Bus; BUS_COUNT],
    tracks: Vec<Track>,
    /// A resampling kernel per pair of rates.
    tables: HashMap<(u32, u32), Arc<SincTable>>,
    events: Vec<PlaybackEvent>,
    /// Scratch space of `render`, so that it does not allocate.
    finished: Vec<usize>,
    scratch: Scratch,
}

impl Mixer {
    pub fn new() -> Self {
        Self {
            buses: std::array::from_fn(|_| Bus {
                active: false,
                volume: 1.0,
                format: BusFormat {
                    sample_rate: 48_000,
                    channels: 2,
                },
            }),
            tracks: Vec::new(),
            tables: HashMap::new(),
            events: Vec::new(),
            finished: Vec::new(),
            scratch: Scratch::default(),
        }
    }

    /// Makes a stream in `format` render `bus`. The tracks that already play are not sent to
    /// the device: as in the fork, a copy keeps the devices it was started on.
    pub fn activate_bus(&mut self, bus: usize, format: BusFormat) {
        self.buses[bus].active = true;
        self.buses[bus].format = format;
        let Self { tracks, tables, .. } = self;
        for track in tracks {
            tune(&track.pcm, format, &mut track.cursors[bus], tables);
        }
    }

    /// Takes the device off `bus`. A copy that has no device left ends: the ones that played
    /// are reported as ended, the others as failed.
    pub fn deactivate_bus(&mut self, bus: usize) {
        self.buses[bus].active = false;
        let Self { tracks, events, .. } = self;
        for track in tracks.iter_mut() {
            track.cursors[bus].attached = false;
        }
        tracks.retain(|track| {
            if track.cursors.iter().any(|cursor| cursor.attached) {
                return true;
            }
            events.push(end_of(track, DEVICE_LOST));
            false
        });
    }

    /// The device of `bus` now renders in `format`: the tracks go on from where they are.
    pub fn set_bus_format(&mut self, bus: usize, format: BusFormat) {
        self.buses[bus].format = format;
        let Self { tracks, tables, .. } = self;
        for track in tracks {
            tune(&track.pcm, format, &mut track.cursors[bus], tables);
        }
    }

    /// The volume the user set on a device; the tracks on it pick it up on the next callback.
    pub fn set_bus_volume(&mut self, bus: usize, volume: f32) {
        self.buses[bus].volume = volume;
    }

    pub fn is_bus_active(&self, bus: usize) -> bool {
        self.buses[bus].active
    }

    /// Starts a copy of a sound on every device that plays.
    pub fn add_track(&mut self, id: InstanceId, pcm: Arc<PcmBuffer>, volume: f32, looped: bool) {
        let mut track = Track {
            id,
            pcm,
            volume,
            looped,
            started: false,
            cursors: std::array::from_fn(|bus| Cursor {
                attached: self.buses[bus].active,
                done: false,
                position: 0.0,
                step: 1.0,
                table: None,
            }),
        };
        for bus in 0..BUS_COUNT {
            let format = self.buses[bus].format;
            tune(
                &track.pcm,
                format,
                &mut track.cursors[bus],
                &mut self.tables,
            );
        }
        self.tracks.push(track);
    }

    /// Fills `out`, interleaved for `format`, with what `bus` plays next.
    pub fn render(&mut self, bus: usize, format: BusFormat, out: &mut [f32]) {
        out.fill(0.0);
        if !self.buses[bus].active {
            return;
        }
        if self.buses[bus].format != format {
            self.set_bus_format(bus, format);
        }

        let device_volume = self.buses[bus].volume;
        let out_channels = format.channels;
        let Self {
            tracks,
            finished,
            scratch,
            events,
            ..
        } = self;

        finished.clear();
        for (index, track) in tracks.iter_mut().enumerate() {
            let cursor = &mut track.cursors[bus];
            if !cursor.attached || cursor.done {
                continue;
            }

            let Track {
                pcm,
                volume,
                looped,
                started,
                ..
            } = track;
            let gain = gain(device_volume, *volume);
            let played = render_cursor(cursor, pcm, *looped, out_channels, gain, scratch, out);
            let done = cursor.done;

            if played && !*started {
                *started = true;
                events.push(PlaybackEvent::Started {
                    instance_id: track.id.clone(),
                });
            }
            // The copy is over once every device that plays it is through.
            if done
                && track
                    .cursors
                    .iter()
                    .all(|cursor| !cursor.attached || cursor.done)
            {
                finished.push(index);
            }
        }
        for &index in finished.iter().rev() {
            let track = tracks.remove(index);
            events.push(end_of(&track, NO_AUDIO));
        }

        for sample in out.iter_mut() {
            *sample = limit(*sample);
        }
    }

    /// Stops one launched copy and gives it back. The other copies of the sound go on playing.
    ///
    /// A copy that played is reported as ended, as `stop` in the fork settles it; one that
    /// never started is not reported at all.
    pub fn stop_instance(&mut self, id: &str) -> Option<StoppedTrack> {
        let index = self
            .tracks
            .iter()
            .position(|track| track.id.as_str() == id)?;
        let track = self.tracks.remove(index);
        if track.started {
            self.events.push(ended_of(&track.id));
        }
        Some(StoppedTrack {
            started: track.started,
            pcm: track.pcm,
        })
    }

    /// Stops every copy and gives them back; see [`Mixer::stop_instance`].
    pub fn stop_all(&mut self) -> Vec<StoppedTrack> {
        let tracks = std::mem::take(&mut self.tracks);
        for track in tracks.iter().filter(|track| track.started) {
            self.events.push(ended_of(&track.id));
        }
        tracks
            .into_iter()
            .map(|track| StoppedTrack {
                started: track.started,
                pcm: track.pcm,
            })
            .collect()
    }

    /// Sets the copy back to a position, on every device it plays on.
    pub fn seek(&mut self, id: &str, position_ms: u64) -> bool {
        let Some(track) = self.tracks.iter_mut().find(|track| track.id.as_str() == id) else {
            return false;
        };
        let rate = f64::from(track.pcm.sample_rate());
        let mut position = position_ms as f64 * rate / 1000.0;
        // As with an `<audio>` element, the position stays inside the sound.
        if let Some(length) = track.pcm.length() {
            position = position.min(length.saturating_sub(1) as f64);
        }
        for cursor in &mut track.cursors {
            if cursor.attached {
                cursor.position = position;
                cursor.done = false;
            }
        }
        true
    }

    /// Whether the copies that play, and the ones that start, loop.
    pub fn set_loop(&mut self, looped: bool) {
        for track in &mut self.tracks {
            track.looped = looped;
        }
    }

    /// What happened to the tracks since the last call, in the order it happened.
    ///
    /// A file that could not be decoded fails every copy of it that has not played yet.
    pub fn take_events(&mut self) -> Vec<PlaybackEvent> {
        let Self { tracks, events, .. } = self;
        tracks.retain(|track| match track.pcm.failure() {
            Some(reason) if !track.started => {
                events.push(PlaybackEvent::Failed {
                    instance_id: track.id.clone(),
                    reason: reason.to_owned(),
                });
                false
            }
            _ => true,
        });
        std::mem::take(events)
    }

    /// Where the copies that play are.
    pub fn progress(&self) -> impl Iterator<Item = TrackProgress> + '_ {
        self.tracks
            .iter()
            .filter(|track| track.started)
            .map(|track| {
                // The devices are always close together: any of them tells the position.
                let cursor = track
                    .cursors
                    .iter()
                    .find(|cursor| cursor.attached)
                    .unwrap_or(&track.cursors[MAIN]);
                let rate = f64::from(track.pcm.sample_rate());
                TrackProgress {
                    instance_id: track.id.clone(),
                    position_ms: (cursor.position / rate * 1000.0) as u64,
                    duration_ms: track.pcm.duration_ms(),
                }
            })
    }

    /// The copies on the mixer, playing or still waiting for their file.
    pub fn track_count(&self) -> usize {
        self.tracks.len()
    }

    /// Whether the mixer still has a copy: playing, or waiting for its file.
    pub fn has_track(&self, id: &str) -> bool {
        self.tracks.iter().any(|track| track.id.as_str() == id)
    }

    pub fn is_empty(&self) -> bool {
        self.tracks.is_empty()
    }

    /// The decoded file of a track, for a test that changes it under the mixer.
    #[cfg(test)]
    pub(crate) fn buffer_of(&mut self, id: &str) -> Option<&mut Arc<PcmBuffer>> {
        self.tracks
            .iter_mut()
            .find(|track| track.id.as_str() == id)
            .map(|track| &mut track.pcm)
    }
}

impl Default for Mixer {
    fn default() -> Self {
        Self::new()
    }
}

/// Why a copy fails that lost its last device before it played.
const DEVICE_LOST: &str = "the audio device is gone";
/// Why a copy fails whose file gave it nothing to play.
const NO_AUDIO: &str = "the file has no audio";

/// The report that ends a track: a copy that played ended, one that never could failed with
/// `reason`.
fn end_of(track: &Track, reason: &str) -> PlaybackEvent {
    if track.started {
        ended_of(&track.id)
    } else {
        PlaybackEvent::Failed {
            instance_id: track.id.clone(),
            reason: reason.to_owned(),
        }
    }
}

/// The report that a copy that played is over.
fn ended_of(id: &InstanceId) -> PlaybackEvent {
    PlaybackEvent::Ended {
        instance_id: id.clone(),
    }
}

/// The volume a copy plays at on a device: the square of the volume of the device times the
/// volume of the sound (`audioInstance.ts`).
fn gain(device_volume: f32, sound_volume: f32) -> f32 {
    (device_volume * sound_volume).clamp(0.0, 1.0).powi(2)
}

/// The clipping limiter of a device: the sum of the tracks stays within what it can play. A
/// broken decoder can hand out `NaN` or `±Inf`, and `clamp` keeps `NaN` as it is, so what is
/// not finite is silenced instead of reaching the device.
fn limit(sample: f32) -> f32 {
    if sample.is_finite() {
        sample.clamp(-1.0, 1.0)
    } else {
        0.0
    }
}

/// Fits a cursor between the rate of its file and that of its device.
fn tune(
    pcm: &PcmBuffer,
    format: BusFormat,
    cursor: &mut Cursor,
    tables: &mut HashMap<(u32, u32), Arc<SincTable>>,
) {
    let source = pcm.sample_rate();
    cursor.step = f64::from(source) / f64::from(format.sample_rate);
    cursor.table =
        (source != format.sample_rate).then(|| table_for(source, format.sample_rate, tables));
}

/// The kernel between two rates, built the first time the pair comes up.
fn table_for(
    source: u32,
    target: u32,
    tables: &mut HashMap<(u32, u32), Arc<SincTable>>,
) -> Arc<SincTable> {
    tables
        .entry((source, target))
        .or_insert_with(|| Arc::new(SincTable::new(source, target)))
        .clone()
}

/// Plays a cursor into the output of its device and returns whether it played anything.
fn render_cursor(
    cursor: &mut Cursor,
    pcm: &PcmBuffer,
    looped: bool,
    out_channels: usize,
    gain: f32,
    scratch: &mut Scratch,
    out: &mut [f32],
) -> bool {
    let Scratch { window, resampled } = scratch;
    let channels = pcm.channels();
    let out_frames = out.len() / out_channels;
    let mut out_frame = 0;
    let mut played = false;

    while out_frame < out_frames {
        let written = pcm.frames();
        let settled = pcm.is_complete();
        let position = cursor.position;

        // A position within a millionth of a frame of the end is at the end: the arithmetic
        // of the steps rounds, and one frame of a file is not worth telling apart.
        if position >= written as f64 - 1e-6 {
            if settled {
                // A looping copy starts over; anything else is through.
                if looped && written > 0 {
                    cursor.position = if position >= 2.0 * written as f64 {
                        0.0
                    } else {
                        position - written as f64
                    };
                    continue;
                }
                cursor.done = true;
            }
            break;
        }

        // While a decoder is behind, the kernel is kept inside what it decoded.
        let lookahead = cursor.lookahead();
        let limit = if settled {
            written
        } else {
            written.saturating_sub(lookahead)
        } as f64;
        let room = limit - position;
        if room <= 0.0 {
            break;
        }

        // The last of `count` frames has to stay short of the limit.
        let count = (room / cursor.step).ceil() as usize;
        let count = count.min(out_frames - out_frame);
        let first = position.floor() as usize;
        let last = (position + (count - 1) as f64 * cursor.step).floor() as usize;

        resampled.clear();
        match cursor.table.as_deref() {
            // The file has the rate of the device: its frames go out as they are.
            None => {
                pcm.copy_frames(first, last + 1, resampled);
                // A position that rounds up to the end of the file repeats its last frame.
                while resampled.len() < count * channels {
                    let tail = resampled.len() - channels;
                    resampled.extend_from_within(tail..);
                }
            }
            Some(table) => {
                window.clear();
                let from = first.saturating_sub(table.half() - 1);
                pcm.copy_frames(from, last + table.half() + 1, window);
                resampled.resize(count * channels, 0.0);
                resample::resample(table, window, channels, from, position, count, resampled);
            }
        }

        let out = &mut out[out_frame * out_channels..][..count * out_channels];
        resample::map_channels(resampled, channels, out_channels, gain, out);

        cursor.position = position + count as f64 * cursor.step;
        out_frame += count;
        played = true;
    }

    // A copy that filled the output with its last frame is through as well: the report of it
    // should not wait for a callback that has nothing left to play.
    if played && !looped && pcm.is_complete() && cursor.position >= pcm.frames() as f64 - 1e-6 {
        cursor.done = true;
    }

    played
}

#[cfg(test)]
mod tests {
    use std::f64::consts::TAU;

    use super::*;

    const STEREO_48: BusFormat = BusFormat {
        sample_rate: 48_000,
        channels: 2,
    };
    const MONO_48: BusFormat = BusFormat {
        sample_rate: 48_000,
        channels: 1,
    };
    const MONO_44_1: BusFormat = BusFormat {
        sample_rate: 44_100,
        channels: 1,
    };

    fn id(name: &str) -> InstanceId {
        InstanceId(name.to_owned())
    }

    fn started(name: &str) -> PlaybackEvent {
        PlaybackEvent::Started {
            instance_id: id(name),
        }
    }

    fn ended(name: &str) -> PlaybackEvent {
        PlaybackEvent::Ended {
            instance_id: id(name),
        }
    }

    fn failed(name: &str, reason: &str) -> PlaybackEvent {
        PlaybackEvent::Failed {
            instance_id: id(name),
            reason: reason.to_owned(),
        }
    }

    fn pcm(samples: Vec<f32>, sample_rate: u32, channels: usize) -> Arc<PcmBuffer> {
        Arc::new(PcmBuffer::from_samples(samples, sample_rate, channels))
    }

    /// A track of `frames` mono frames that all play `sample`.
    fn constant(mixer: &mut Mixer, name: &str, sample: f32, frames: usize) {
        mixer.add_track(id(name), pcm(vec![sample; frames], 48_000, 1), 1.0, false);
    }

    /// A track of 4800 mono frames where frame `f` plays `f / 10000`.
    fn ramp() -> Arc<PcmBuffer> {
        let samples = (0..4800).map(|frame| frame as f32 / 10000.0).collect();
        pcm(samples, 48_000, 1)
    }

    fn render(mixer: &mut Mixer, bus: usize, format: BusFormat, frames: usize) -> Vec<f32> {
        let mut out = vec![0.0; frames * format.channels];
        mixer.render(bus, format, &mut out);
        out
    }

    fn all_are(out: &[f32], expected: f32) -> bool {
        out.iter().all(|sample| (sample - expected).abs() < 1e-5)
    }

    #[test]
    fn two_tracks_are_summed_and_limited() {
        // 0.75 + 0.75 is more than the device can play: the limiter clips it.
        let mut mixer = Mixer::new();
        mixer.activate_bus(MAIN, MONO_48);
        constant(&mut mixer, "a", 0.75, 8);
        constant(&mut mixer, "b", 0.75, 8);
        assert!(all_are(&render(&mut mixer, MAIN, MONO_48, 3), 1.0));

        // 0.3 + 0.3 is not: both are heard as they are.
        let mut mixer = Mixer::new();
        mixer.activate_bus(MAIN, MONO_48);
        constant(&mut mixer, "a", 0.3, 8);
        constant(&mut mixer, "b", 0.3, 8);
        assert!(all_are(&render(&mut mixer, MAIN, MONO_48, 3), 0.6));

        // A single track is clipped at -1 as well as at 1.
        let mut mixer = Mixer::new();
        mixer.activate_bus(MAIN, MONO_48);
        mixer.add_track(
            id("swing"),
            pcm(vec![0.5, -0.5, 1.5, -1.5], 48_000, 1),
            1.0,
            false,
        );
        assert_eq!(
            render(&mut mixer, MAIN, MONO_48, 4),
            vec![0.5, -0.5, 1.0, -1.0]
        );

        // A device without a stream is silent.
        assert!(all_are(&render(&mut mixer, SECONDARY, MONO_48, 4), 0.0));
    }

    #[test]
    fn the_limiter_silences_what_is_not_finite() {
        // `f32::clamp` keeps NaN as it is, so the limiter replaces it with silence.
        assert_eq!(limit(f32::NAN), 0.0);
        assert_eq!(limit(f32::INFINITY), 0.0);
        assert_eq!(limit(f32::NEG_INFINITY), 0.0);

        // The finite ones still clip.
        assert_eq!(limit(1.5), 1.0);
        assert_eq!(limit(-1.5), -1.0);
        assert_eq!(limit(0.5), 0.5);
    }

    #[test]
    fn non_finite_samples_of_a_file_stay_off_the_device() {
        // A broken decoder handed out NaN and Inf: they are summed into the output as they
        // are, and the limiter has to turn them into silence. Built with `push`, since
        // `from_samples` is not to be handed them even in a test.
        let buffer = PcmBuffer::empty(48_000, 1, None);
        buffer.push(&[f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 0.25, -0.25]);
        buffer.finish();
        let mut mixer = Mixer::new();
        mixer.activate_bus(MAIN, MONO_48);
        mixer.add_track(id("broken"), Arc::new(buffer), 1.0, false);

        let out = render(&mut mixer, MAIN, MONO_48, 5);
        assert_eq!(out, vec![0.0, 0.0, 0.0, 0.25, -0.25]);
        assert!(out
            .iter()
            .all(|sample| sample.is_finite() && (-1.0..=1.0).contains(sample)));

        // Summed with a playing track, NaN silences only its own sample: 0.5 and NaN make
        // NaN, and the limiter keeps the output finite.
        let mut mixer = Mixer::new();
        mixer.activate_bus(MAIN, MONO_48);
        constant(&mut mixer, "good", 0.5, 5);
        let buffer = PcmBuffer::empty(48_000, 1, None);
        buffer.push(&[f32::NAN; 5]);
        buffer.finish();
        mixer.add_track(id("nan"), Arc::new(buffer), 1.0, false);
        assert!(all_are(&render(&mut mixer, MAIN, MONO_48, 5), 0.0));
    }

    #[test]
    fn a_track_is_reported_as_started_when_it_first_plays() {
        let mut mixer = Mixer::new();
        mixer.activate_bus(MAIN, MONO_48);
        constant(&mut mixer, "a", 0.5, 100);
        constant(&mut mixer, "b", 0.5, 100);

        assert_eq!(render(&mut mixer, MAIN, MONO_48, 2), vec![1.0; 2]);
        assert_eq!(mixer.take_events(), vec![started("a"), started("b")]);

        // Once is enough.
        assert_eq!(render(&mut mixer, MAIN, MONO_48, 2), vec![1.0; 2]);
        assert!(mixer.take_events().is_empty());
    }

    #[test]
    fn stopping_one_instance_leaves_its_neighbours_playing() {
        let mut mixer = Mixer::new();
        mixer.activate_bus(MAIN, MONO_48);
        constant(&mut mixer, "a", 0.2, 100);
        constant(&mut mixer, "b", 0.4, 100);
        assert!(all_are(&render(&mut mixer, MAIN, MONO_48, 4), 0.6));
        mixer.take_events();

        let stopped = mixer.stop_instance("a").expect("a is on the mixer");
        assert!(stopped.started);
        assert_eq!(mixer.take_events(), vec![ended("a")]);
        assert_eq!(mixer.track_count(), 1);
        assert!(all_are(&render(&mut mixer, MAIN, MONO_48, 4), 0.4));

        // Stopping what does not play changes nothing.
        assert!(mixer.stop_instance("a").is_none());
        assert!(mixer.stop_instance("never was").is_none());
        assert!(mixer.take_events().is_empty());
        assert_eq!(mixer.track_count(), 1);
    }

    #[test]
    fn stopping_one_copy_of_a_sound_keeps_its_other_copy() {
        // With Overlap on, the same sound plays in several copies: only the one asked for stops.
        let mut mixer = Mixer::new();
        mixer.activate_bus(MAIN, MONO_48);
        let sound = pcm(vec![0.3; 100], 48_000, 1);
        mixer.add_track(id("first"), sound.clone(), 1.0, false);
        mixer.add_track(id("second"), sound, 1.0, false);
        assert!(all_are(&render(&mut mixer, MAIN, MONO_48, 4), 0.6));
        assert_eq!(
            mixer.take_events(),
            vec![started("first"), started("second")]
        );

        mixer.stop_instance("second");
        assert_eq!(mixer.take_events(), vec![ended("second")]);
        assert!(all_are(&render(&mut mixer, MAIN, MONO_48, 4), 0.3));
    }

    #[test]
    fn stop_all_clears_everything() {
        let mut mixer = Mixer::new();
        mixer.activate_bus(MAIN, MONO_48);
        constant(&mut mixer, "a", 0.2, 100);
        constant(&mut mixer, "b", 0.4, 100);
        // A copy whose file is still being decoded has not played yet.
        let pending = Arc::new(PcmBuffer::empty(48_000, 1, None));
        mixer.add_track(id("pending"), pending, 1.0, false);
        assert!(all_are(&render(&mut mixer, MAIN, MONO_48, 4), 0.6));
        mixer.take_events();

        let stopped = mixer.stop_all();
        let started: Vec<bool> = stopped.iter().map(|track| track.started).collect();
        assert_eq!(started, vec![true, true, false]);
        // What played is reported as ended; what never started is not reported at all.
        assert_eq!(mixer.take_events(), vec![ended("a"), ended("b")]);
        assert!(mixer.is_empty());
        assert!(all_are(&render(&mut mixer, MAIN, MONO_48, 4), 0.0));

        // Stopping what is already silent is not a report.
        assert!(mixer.stop_all().is_empty());
        assert!(mixer.take_events().is_empty());
    }

    #[test]
    fn seek_moves_the_position() {
        let mut mixer = Mixer::new();
        mixer.activate_bus(MAIN, MONO_48);
        mixer.add_track(id("ramp"), ramp(), 1.0, false);
        let near = |out: &[f32], expected: &[f32]| {
            assert_eq!(out.len(), expected.len());
            for (out, expected) in out.iter().zip(expected) {
                assert!((out - expected).abs() < 1e-6, "{out} vs {expected}");
            }
        };
        near(&render(&mut mixer, MAIN, MONO_48, 2), &[0.0, 0.0001]);
        mixer.take_events();

        // 50 ms in: the ramp goes on from there.
        assert!(mixer.seek("ramp", 50));
        assert_eq!(mixer.progress().next().unwrap().position_ms, 50);
        near(&render(&mut mixer, MAIN, MONO_48, 2), &[0.24, 0.2401]);

        // Back, too.
        assert!(mixer.seek("ramp", 10));
        near(&render(&mut mixer, MAIN, MONO_48, 2), &[0.048, 0.0481]);

        // Past the end is the last frame, and then the copy is over.
        assert!(mixer.seek("ramp", 60_000));
        near(
            &render(&mut mixer, MAIN, MONO_48, 4),
            &[0.4799, 0.0, 0.0, 0.0],
        );
        assert_eq!(mixer.take_events(), vec![ended("ramp")]);

        // What does not play cannot be sought.
        assert!(!mixer.seek("ramp", 0));
        assert!(!mixer.seek("never was", 0));
    }

    #[test]
    fn seek_moves_a_copy_on_every_device() {
        let mut mixer = Mixer::new();
        mixer.activate_bus(MAIN, MONO_48);
        mixer.activate_bus(SECONDARY, MONO_48);
        mixer.add_track(id("ramp"), ramp(), 1.0, false);
        assert_eq!(
            render(&mut mixer, MAIN, MONO_48, 3),
            vec![0.0, 0.0001, 0.0002]
        );
        assert_eq!(render(&mut mixer, SECONDARY, MONO_48, 1), vec![0.0]);

        assert!(mixer.seek("ramp", 20));
        assert_eq!(render(&mut mixer, MAIN, MONO_48, 1), vec![0.096]);
        assert_eq!(render(&mut mixer, SECONDARY, MONO_48, 1), vec![0.096]);
    }

    #[test]
    fn seek_wakes_a_device_that_was_through() {
        // The main device played the copy to the end while the secondary one is still behind.
        let mut mixer = Mixer::new();
        mixer.activate_bus(MAIN, MONO_48);
        mixer.activate_bus(SECONDARY, MONO_48);
        mixer.add_track(id("ramp"), ramp(), 1.0, false);
        assert_eq!(
            render(&mut mixer, MAIN, MONO_48, 4800).last(),
            Some(&0.4799)
        );
        assert_eq!(mixer.take_events(), vec![started("ramp")]);

        // Seeking back puts both devices to the same position again.
        assert!(mixer.seek("ramp", 50));
        assert_eq!(render(&mut mixer, MAIN, MONO_48, 1), vec![0.24]);
        assert_eq!(render(&mut mixer, SECONDARY, MONO_48, 1), vec![0.24]);
    }

    #[test]
    fn loop_restarts_the_buffer() {
        let mut mixer = Mixer::new();
        mixer.activate_bus(MAIN, MONO_48);
        mixer.add_track(
            id("loop"),
            pcm(vec![0.1, 0.2, 0.3, 0.4], 48_000, 1),
            1.0,
            true,
        );

        let out = render(&mut mixer, MAIN, MONO_48, 10);
        assert_eq!(out, vec![0.1, 0.2, 0.3, 0.4, 0.1, 0.2, 0.3, 0.4, 0.1, 0.2]);
        assert_eq!(mixer.take_events(), vec![started("loop")]);

        // The position wraps with the sound, and nothing ends.
        let progress = mixer.progress().next().unwrap();
        assert_eq!((progress.position_ms, progress.duration_ms), (0, 0));
        assert!(!mixer.is_empty());

        // Across a callback boundary the loop goes on.
        assert_eq!(render(&mut mixer, MAIN, MONO_48, 2), vec![0.3, 0.4]);
        assert_eq!(render(&mut mixer, MAIN, MONO_48, 2), vec![0.1, 0.2]);

        // Until looping is switched off: then the copy plays out and ends.
        mixer.set_loop(false);
        assert_eq!(
            render(&mut mixer, MAIN, MONO_48, 4),
            vec![0.3, 0.4, 0.0, 0.0]
        );
        assert_eq!(mixer.take_events(), vec![ended("loop")]);
        assert!(mixer.is_empty());
    }

    #[test]
    fn loop_switches_on_for_what_plays_and_what_starts() {
        let mut mixer = Mixer::new();
        mixer.activate_bus(MAIN, MONO_48);
        mixer.add_track(id("short"), pcm(vec![0.1, 0.2], 48_000, 1), 1.0, false);
        assert_eq!(render(&mut mixer, MAIN, MONO_48, 1), vec![0.1]);

        mixer.set_loop(true);
        assert_eq!(render(&mut mixer, MAIN, MONO_48, 3), vec![0.2, 0.1, 0.2]);

        // A copy that starts with the next launch loops as well.
        mixer.add_track(id("later"), pcm(vec![0.3, 0.4], 48_000, 1), 1.0, true);
        assert_eq!(render(&mut mixer, MAIN, MONO_48, 1), vec![0.1 + 0.3]);
        assert!(mixer.take_events().contains(&started("later")));
    }

    #[test]
    fn a_looped_copy_goes_back_to_its_start_when_sought() {
        let mut mixer = Mixer::new();
        mixer.activate_bus(MAIN, MONO_48);
        mixer.add_track(id("ramp"), ramp(), 1.0, true);
        // The ramp, then its first two frames again.
        let out = render(&mut mixer, MAIN, MONO_48, 4802);
        assert_eq!(out[4798..], vec![0.4798, 0.4799, 0.0, 0.0001]);
        assert_eq!(mixer.take_events(), vec![started("ramp")]);

        // Seeking to the last frame goes on into the next round.
        assert!(mixer.seek("ramp", 4799));
        assert_eq!(
            render(&mut mixer, MAIN, MONO_48, 3),
            vec![0.4799, 0.0, 0.0001]
        );
        assert!(mixer.take_events().is_empty());
    }

    #[test]
    fn a_copy_ends_when_every_device_played_it() {
        let mut mixer = Mixer::new();
        mixer.activate_bus(MAIN, MONO_48);
        mixer.activate_bus(SECONDARY, MONO_48);
        constant(&mut mixer, "both", 0.5, 4);

        assert!(all_are(&render(&mut mixer, MAIN, MONO_48, 4), 0.5));
        assert_eq!(mixer.take_events(), vec![started("both")]);
        // The main device is through: the copy plays on, on the secondary one.
        assert_eq!(mixer.track_count(), 1);
        assert!(all_are(&render(&mut mixer, SECONDARY, MONO_48, 2), 0.5));
        assert!(mixer.take_events().is_empty());

        assert!(all_are(&render(&mut mixer, SECONDARY, MONO_48, 2), 0.5));
        assert_eq!(mixer.take_events(), vec![ended("both")]);
        assert!(mixer.is_empty());
        assert!(all_are(&render(&mut mixer, SECONDARY, MONO_48, 2), 0.0));
    }

    #[test]
    fn the_devices_do_not_hold_each_other_up() {
        let mut mixer = Mixer::new();
        mixer.activate_bus(MAIN, MONO_48);
        mixer.activate_bus(SECONDARY, MONO_48);
        constant(&mut mixer, "both", 0.5, 100);
        // A copy whose file is still being decoded has not played yet.
        let pending = Arc::new(PcmBuffer::empty(48_000, 1, None));
        mixer.add_track(id("pending"), pending, 1.0, false);
        render(&mut mixer, MAIN, MONO_48, 2);
        mixer.take_events();

        // The secondary device goes away: the copies go on on the main one.
        mixer.deactivate_bus(SECONDARY);
        assert!(!mixer.is_bus_active(SECONDARY));
        assert!(mixer.take_events().is_empty());
        assert!(all_are(&render(&mut mixer, MAIN, MONO_48, 2), 0.5));
        assert!(all_are(&render(&mut mixer, SECONDARY, MONO_48, 2), 0.0));

        // With the main one gone too, what played ended and the rest failed.
        mixer.deactivate_bus(MAIN);
        assert_eq!(
            mixer.take_events(),
            vec![ended("both"), failed("pending", DEVICE_LOST)]
        );
        assert!(mixer.is_empty());
    }

    #[test]
    fn a_device_that_arrives_later_does_not_take_the_copies_playing() {
        let mut mixer = Mixer::new();
        mixer.activate_bus(MAIN, MONO_48);
        constant(&mut mixer, "a", 0.5, 100);
        mixer.activate_bus(SECONDARY, MONO_48);
        assert!(all_are(&render(&mut mixer, SECONDARY, MONO_48, 2), 0.0));

        // The next launch does go to both.
        constant(&mut mixer, "b", 0.25, 100);
        assert!(all_are(&render(&mut mixer, SECONDARY, MONO_48, 2), 0.25));
        assert!(all_are(&render(&mut mixer, MAIN, MONO_48, 2), 0.75));
    }

    #[test]
    fn a_device_that_is_swapped_keeps_its_copies_where_they_are() {
        let samples = (0..4800).map(|frame| frame as f32 / 10000.0).collect();
        let mut mixer = Mixer::new();
        mixer.activate_bus(MAIN, MONO_48);
        mixer.add_track(id("ramp"), pcm(samples, 48_000, 1), 1.0, false);
        assert_eq!(
            render(&mut mixer, MAIN, MONO_48, 480)[478..],
            vec![0.0478, 0.0479]
        );
        mixer.take_events();

        // A 44.1 kHz stream takes over: the position is a time, not a number of frames. The
        // ramp goes on from 10 ms, a 44.1 kHz frame being 1 / 48000 of it.
        let out = render(&mut mixer, MAIN, MONO_44_1, 2);
        assert!((out[0] - 0.048).abs() < 1e-5, "{out:?}");
        assert!((out[1] - 0.048109).abs() < 1e-5, "{out:?}");
        assert!(mixer.take_events().is_empty());
    }

    #[test]
    fn the_volume_is_the_square_of_the_two_volumes() {
        let mut mixer = Mixer::new();
        mixer.activate_bus(MAIN, MONO_48);
        mixer.set_bus_volume(MAIN, 0.5);
        mixer.add_track(id("half"), pcm(vec![0.8; 100], 48_000, 1), 0.5, false);
        assert!(all_are(&render(&mut mixer, MAIN, MONO_48, 2), 0.8 * 0.0625));

        // A new device volume applies to the very next callback, without a restart.
        mixer.set_bus_volume(MAIN, 1.0);
        assert!(all_are(&render(&mut mixer, MAIN, MONO_48, 2), 0.8 * 0.25));

        // A device turned up past its maximum does not make a copy louder than it is.
        mixer.set_bus_volume(MAIN, 2.0);
        mixer.add_track(id("quiet"), pcm(vec![0.1; 100], 48_000, 1), 1.0, false);
        assert!(all_are(&render(&mut mixer, MAIN, MONO_48, 2), 0.8 + 0.1));

        // The other device has a volume of its own, and only the copies that start on it
        // play there.
        mixer.set_bus_volume(SECONDARY, 0.5);
        mixer.activate_bus(SECONDARY, MONO_48);
        assert!(all_are(&render(&mut mixer, SECONDARY, MONO_48, 2), 0.0));
        mixer.add_track(id("there"), pcm(vec![0.6; 100], 48_000, 1), 0.5, false);
        assert!(all_are(
            &render(&mut mixer, SECONDARY, MONO_48, 2),
            0.6 * 0.0625
        ));
    }

    #[test]
    fn the_channels_of_the_file_are_folded_into_those_of_the_device() {
        // Mono on a stereo device.
        let mut mixer = Mixer::new();
        mixer.activate_bus(MAIN, STEREO_48);
        mixer.add_track(id("mono"), pcm(vec![0.4, 0.6], 48_000, 1), 1.0, false);
        assert_eq!(
            render(&mut mixer, MAIN, STEREO_48, 2),
            vec![0.4, 0.4, 0.6, 0.6]
        );

        // Stereo on a mono device: the average.
        let mut mixer = Mixer::new();
        mixer.activate_bus(MAIN, MONO_48);
        mixer.add_track(
            id("stereo"),
            pcm(vec![0.2, 0.6, 1.0, 0.0], 48_000, 2),
            1.0,
            false,
        );
        let out = render(&mut mixer, MAIN, MONO_48, 2);
        assert!(
            (out[0] - 0.4).abs() < 1e-6 && (out[1] - 0.5).abs() < 1e-6,
            "{out:?}"
        );
    }

    #[test]
    fn a_file_at_another_rate_is_resampled() {
        // A 1 kHz tone of a 44.1 kHz file, for a 48 kHz device.
        let samples = (0..4410)
            .map(|frame| (TAU * 1000.0 * f64::from(frame) / 44100.0).sin() as f32)
            .collect();
        let mut mixer = Mixer::new();
        mixer.activate_bus(MAIN, MONO_48);
        mixer.add_track(id("cd"), pcm(samples, 44_100, 1), 1.0, false);

        let out = render(&mut mixer, MAIN, MONO_48, 4800);
        assert_eq!(out.len(), 4800);
        for frame in [1000, 2400, 4000] {
            let expected = (TAU * 1000.0 * frame as f64 / 48000.0).sin() as f32;
            assert!(
                (out[frame] - expected).abs() < 2e-3,
                "{} vs {expected}",
                out[frame]
            );
        }
        // 100 ms of sound are 4800 frames on the device, and then it is over.
        assert_eq!(mixer.take_events(), vec![started("cd"), ended("cd")]);
        assert!(mixer.is_empty());
    }

    #[test]
    fn a_track_waits_for_its_decoder() {
        // 100 frames of a 44.1 kHz file are decoded, and it is not known how long the file is.
        let first = PcmBuffer::empty(44_100, 1, None);
        first.push(&[0.5; 100]);
        let mut mixer = Mixer::new();
        mixer.activate_bus(MAIN, MONO_48);
        mixer.add_track(id("streaming"), Arc::new(first), 1.0, false);

        // The kernel reads 16 frames ahead: up to frame 84 of the file plays, the rest of the
        // callback is silent, and nothing ends.
        let out = render(&mut mixer, MAIN, MONO_48, 480);
        assert!(all_are(&out[..92], 0.5), "{:?}", &out[88..96]);
        assert!(all_are(&out[92..], 0.0));
        assert_eq!(mixer.take_events(), vec![started("streaming")]);
        assert!(!mixer.is_empty());

        // The same cursor, once the decoder caught up: it goes on exactly where it was, to the
        // end of the file.
        let mut cursor = Cursor {
            attached: true,
            done: false,
            position: 92.0 * 44_100.0 / 48_000.0,
            step: 44_100.0 / 48_000.0,
            table: Some(Arc::new(SincTable::new(44_100, 48_000))),
        };
        let buffer = PcmBuffer::empty(44_100, 1, None);
        buffer.push(&vec![0.5; 1000]);
        buffer.finish();
        let mut scratch = Scratch::default();
        let mut out = vec![0.0; 480];
        let (mut callbacks, mut played) = (0, 0);
        // As in `render`, every callback starts from an empty output.
        while {
            out.fill(0.0);
            render_cursor(&mut cursor, &buffer, false, 1, 1.0, &mut scratch, &mut out)
        } {
            callbacks += 1;
            // What a callback leaves silent is the end of its output.
            let written = out
                .iter()
                .rposition(|sample| *sample != 0.0)
                .map_or(0, |index| index + 1);
            assert!(
                all_are(&out[..written], 0.5) && all_are(&out[written..], 0.0),
                "callback {callbacks}: {:?}",
                &out[30..44]
            );
            played += written;
        }
        // The 915 frames left of the file are 996 frames on the device.
        assert_eq!((callbacks, played), (3, 997));
        assert!(cursor.done);

        // Past the end of the file the cursor plays nothing more.
        assert!(!render_cursor(
            &mut cursor,
            &buffer,
            false,
            1,
            1.0,
            &mut scratch,
            &mut out
        ));
        assert!(all_are(&out, 0.0));
    }

    #[test]
    fn a_file_that_never_arrives_fails_its_copies_before_they_play() {
        let buffer = Arc::new(PcmBuffer::empty(48_000, 1, None));
        buffer.fail("cannot open the file: it is gone");
        let mut mixer = Mixer::new();
        mixer.activate_bus(MAIN, MONO_48);
        mixer.add_track(id("a"), buffer.clone(), 1.0, false);
        mixer.add_track(id("b"), buffer, 1.0, false);

        // Every copy of the file fails, each by its own instance id.
        assert_eq!(
            mixer.take_events(),
            vec![
                failed("a", "cannot open the file: it is gone"),
                failed("b", "cannot open the file: it is gone"),
            ]
        );
        assert!(mixer.is_empty());
        assert!(all_are(&render(&mut mixer, MAIN, MONO_48, 4), 0.0));
        assert!(mixer.take_events().is_empty());
    }

    #[test]
    fn a_file_that_gives_up_later_plays_what_it_has() {
        let buffer = PcmBuffer::empty(48_000, 1, None);
        buffer.push(&[0.5; 4]);
        let mut mixer = Mixer::new();
        mixer.activate_bus(MAIN, MONO_48);
        mixer.add_track(id("cut"), Arc::new(buffer), 1.0, false);
        assert!(all_are(&render(&mut mixer, MAIN, MONO_48, 2), 0.5));
        assert_eq!(mixer.take_events(), vec![started("cut")]);

        // The decoder gives up: the copy plays out and ends, it does not fail.
        mixer.buffer_of("cut").unwrap().fail("the disk went away");
        assert!(mixer.take_events().is_empty());
        assert!(all_are(&render(&mut mixer, MAIN, MONO_48, 4)[..2], 0.5));
        assert_eq!(mixer.take_events(), vec![ended("cut")]);
    }

    #[test]
    fn a_file_without_audio_fails_its_copies() {
        let buffer = PcmBuffer::empty(48_000, 1, None);
        buffer.finish();
        let mut mixer = Mixer::new();
        mixer.activate_bus(MAIN, MONO_48);
        mixer.add_track(id("empty"), Arc::new(buffer), 1.0, true);

        // Even a looping one: there is nothing to loop.
        assert!(all_are(&render(&mut mixer, MAIN, MONO_48, 4), 0.0));
        assert_eq!(mixer.take_events(), vec![failed("empty", NO_AUDIO)]);
        assert!(mixer.is_empty());
    }

    #[test]
    fn the_progress_tells_the_position_and_the_duration() {
        let mut mixer = Mixer::new();
        mixer.activate_bus(MAIN, MONO_48);
        mixer.add_track(id("ramp"), ramp(), 1.0, false);
        // A copy whose file has not arrived yet has no position to show.
        let pending = Arc::new(PcmBuffer::empty(48_000, 1, Some(4800)));
        mixer.add_track(id("pending"), pending, 1.0, false);
        assert!(mixer.progress().next().is_none());

        render(&mut mixer, MAIN, MONO_48, 480);
        let progress: Vec<TrackProgress> = mixer.progress().collect();
        assert_eq!(progress.len(), 1);
        assert_eq!(progress[0].instance_id, id("ramp"));
        assert_eq!(
            (progress[0].position_ms, progress[0].duration_ms),
            (10, 100)
        );
    }
}
