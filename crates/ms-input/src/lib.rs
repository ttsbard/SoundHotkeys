//! Windows delivers only explicitly registered shortcuts. Recording stays in the webview.
use ms_core::{
    keys,
    models::{KeyRecordingSession, SettingsData, SoundboardData},
    ports::{CoreError, InputBackend},
};
use std::sync::{mpsc, Arc, Mutex};
use std::thread::{self, JoinHandle};
mod handler;
mod ptt;
pub use handler::{HotkeyHandler, HotkeyTarget};

#[derive(Default)]
struct Focus {
    recording: Option<String>,
    editing: bool,
}
pub struct Win32Input {
    handler: Arc<HotkeyHandler>,
    focus: Mutex<Focus>,
    ptt: ptt::VirtualPtt,
    tx: mpsc::Sender<Command>,
    worker: Option<JoinHandle<()>>,
}
type Chord = (u32, u32);
type Bindings = std::collections::BTreeMap<Chord, Vec<u32>>;
enum Command {
    Bind(Bindings, bool, mpsc::Sender<()>),
    Stop,
}
fn chord(codes: &[u32]) -> Option<Chord> {
    let mut mods = 0;
    let mut vk = None;
    for &code in codes {
        let key = keys::by_code(code)?.vk;
        let bit = match key {
            0x12 => 1,
            0x11 => 2,
            0x10 => 4,
            0x5b | 0x5c => 8,
            0 => return None,
            _ => {
                if vk.replace(key).is_some() {
                    return None;
                }
                continue;
            }
        };
        if mods & bit != 0 {
            return None;
        }
        mods |= bit;
    }
    let vk = vk?;
    if vk == 0x7b && mods == 0 {
        return None; // Bare F12 is reserved for the debugger.
    }
    Some((mods, vk))
}
impl Win32Input {
    pub fn new(handler: Arc<HotkeyHandler>) -> Result<Self, CoreError> {
        let (tx, rx) = mpsc::channel();
        let target = handler.clone();
        let worker = thread::Builder::new()
            .name("registered-hotkeys".into())
            .spawn(move || run(rx, target))
            .map_err(|e| CoreError::Input(e.to_string()))?;
        let input = Self {
            handler,
            focus: Mutex::default(),
            ptt: ptt::VirtualPtt::new(),
            tx,
            worker: Some(worker),
        };
        input.refresh()?;
        Ok(input)
    }
    fn refresh(&self) -> Result<(), CoreError> {
        let focus = self.focus.lock().unwrap_or_else(|e| e.into_inner());
        let (keys, release) = self.handler.bindings();
        let mut wanted = Bindings::new();
        if focus.recording.is_none() {
            for codes in keys {
                if focus.editing && !codes.iter().any(|&code| keys::is_f_key(code)) {
                    continue;
                }
                if let Some(key) = chord(&codes) {
                    wanted.entry(key).or_insert(codes);
                } else {
                    log::warn!("Unsupported Windows hotkey skipped: {codes:?}");
                }
            }
        }
        let (done, ack) = mpsc::channel();
        let stopped = || CoreError::Input("Hotkey service stopped".into());
        self.tx
            .send(Command::Bind(wanted, release, done))
            .map_err(|_| stopped())?;
        ack.recv().map_err(|_| stopped())
    }
    pub fn update(&self, settings: &SettingsData, boards: &[SoundboardData]) {
        self.handler.set_settings(settings);
        self.handler.set_soundboards(boards);
        let _ = self.refresh();
    }
    pub fn stop(&mut self) {
        if let Some(worker) = self.worker.take() {
            let _ = self.tx.send(Command::Stop);
            let _ = worker.join();
        }
    }
}
impl Drop for Win32Input {
    fn drop(&mut self) {
        self.stop();
    }
}
impl InputBackend for Win32Input {
    fn hold_ptt(&self, keys: &[u32]) -> Result<String, CoreError> {
        self.ptt.hold(keys)
    }
    fn release_ptt(&self, handle: &str) {
        self.ptt.release(handle);
    }
    fn start_recording(&self) -> Result<KeyRecordingSession, CoreError> {
        let session = KeyRecordingSession::untracked();
        self.focus.lock().unwrap().recording = Some(session.session_id.clone());
        self.refresh()?;
        Ok(session)
    }
    fn stop_recording(&self, id: &str) {
        let mut focus = self.focus.lock().unwrap();
        if focus.recording.as_deref() != Some(id) {
            return;
        }
        focus.recording = None;
        drop(focus);
        let _ = self.refresh();
    }
    fn stop_all_recording(&self) {
        if self.focus.lock().unwrap().recording.take().is_some() {
            let _ = self.refresh();
        }
    }
    fn set_text_input_active(&self, active: bool) {
        self.focus.lock().unwrap().editing = active;
        let _ = self.refresh();
    }
}

#[cfg(not(windows))]
fn run(_: mpsc::Receiver<Command>, _: Arc<HotkeyHandler>) {}

#[cfg(windows)]
fn run(rx: mpsc::Receiver<Command>, handler: Arc<HotkeyHandler>) {
    use std::time::Duration;
    use windows::Win32::UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*};
    // Keep callbacks off the registration thread: actions can synchronously update bindings.
    let (send, events) = mpsc::channel::<Vec<u32>>();
    thread::spawn(move || {
        for codes in events {
            handler.handle_keybind_pressed(&codes);
        }
    });
    let mut active = std::collections::BTreeMap::<Chord, (i32, Vec<u32>)>::new();
    let mut pending = Vec::<Chord>::new();
    let mut release = false;
    let mut id = 0;
    loop {
        match rx.recv_timeout(Duration::from_millis(10)) {
            Ok(Command::Stop) | Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Ok(Command::Bind(wanted, on_release, done)) => {
                release = on_release;
                active.retain(|key, (token, codes)| {
                    if wanted.get(key) == Some(codes) {
                        return true;
                    }
                    // SAFETY: all registrations are owned by this thread.
                    unsafe {
                        let _ = UnregisterHotKey(None, *token);
                    }
                    pending.retain(|k| k != key);
                    false
                });
                for (key, codes) in wanted {
                    if active.contains_key(&key) {
                        continue;
                    }
                    if active.len() >= 0xbfff {
                        break;
                    }
                    loop {
                        id = id % 0xbfff + 1;
                        if !active.values().any(|v| v.0 == id) {
                            break;
                        }
                    }
                    let mods = HOT_KEY_MODIFIERS(key.0 | MOD_NOREPEAT.0);
                    match unsafe { RegisterHotKey(None, id, mods, key.1) } {
                        Ok(()) => {
                            active.insert(key, (id, codes));
                        }
                        Err(e) => log::warn!("Windows refused a configured hotkey: {e}"),
                    }
                }
                let _ = done.send(());
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
        let mut msg = MSG::default();
        while unsafe { PeekMessageW(&mut msg, None, WM_HOTKEY, WM_HOTKEY, PM_REMOVE) }.as_bool() {
            if let Some((&key, (_, codes))) =
                active.iter().find(|(_, v)| v.0 == msg.wParam.0 as i32)
            {
                if release {
                    pending.push(key);
                } else {
                    let _ = send.send(codes.clone());
                }
            }
        }
        // Only check release of the specific chord Windows just reported.
        pending.retain(|key| {
            let Some((_, codes)) = active.get(key) else {
                return false;
            };
            if codes.iter().all(|&code| {
                keys::by_code(code).is_some_and(|k| unsafe { GetAsyncKeyState(k.vk as i32) } < 0)
            }) {
                return true;
            }
            let _ = send.send(codes.clone());
            false
        });
    }
    for (token, _) in active.into_values() {
        unsafe {
            let _ = UnregisterHotKey(None, token);
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn assigned_chords() {
        assert_eq!(chord(&[42, 67]), Some((4, 0x78)));
        assert_eq!(chord(&[42, 64]), Some((4, 0x75)));
        assert_eq!(chord(&[42, 88]), Some((4, 0x7b)));
        assert_eq!(chord(&[29, 42, 22]), Some((6, 0x55)));
        assert_eq!(chord(&[88]), None);
        assert_eq!(chord(&[42]), None);
        assert_eq!(chord(&[30, 31]), None);
        assert_eq!(chord(&[]), None);
    }
}
