//! The virtual push to talk: keys held down for another program through `SendInput`, for as
//! long as a sound plays.
//!
//! The port of `holdKeys` and `releaseKeys` of `keybindManager.ts`, on the Win32 API instead
//! of `uIOhook.keyToggle`. The keys are synthesized, so they come back through the keyboard
//! hook as injected, and the hook leaves them alone ([`crate::hook`]): counted in, the push to
//! talk would set the hotkeys off while it plays, and a hotkey would hold the push to talk down
//! for good.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use ms_core::{keys, keys::vk, ports::CoreError};
use uuid::Uuid;

// =====================================================================================
// The strokes
// =====================================================================================

/// One synthesized key stroke: a virtual-key code, and whether it is an extended key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct KeyStroke {
    vk: u32,
    /// The key has an E0-prefixed scan code: `SendInput` needs `KEYEVENTF_EXTENDEDKEY` for it.
    extended: bool,
}

impl KeyStroke {
    /// The stroke that presses a keycode; `Err` for a number that is not a keycode.
    fn of_keycode(code: u32) -> Result<Self, CoreError> {
        keys::by_code(code)
            .map(|key| Self {
                vk: key.vk,
                extended: key.extended,
            })
            .ok_or_else(|| CoreError::Input(format!("{code} is not a keycode")))
    }
}

/// Whether the key is a modifier: Shift, Control, Alt or a Windows key.
fn is_modifier(vk: u32) -> bool {
    matches!(
        vk,
        vk::VK_SHIFT | vk::VK_CONTROL | vk::VK_MENU | vk::VK_LWIN | vk::VK_RWIN
    )
}

/// The strokes of a hold, in the order they go down: the modifiers first, then the other keys
/// in the order given. A hotkey is recorded in the order the user pressed its keys, which is no
/// order to type in — a Space pressed before the Ctrl would type a space into the window that
/// has the focus — while the modifiers first is a chord, the way a hand plays it.
fn hold_plan(keys: &[u32]) -> Result<Vec<KeyStroke>, CoreError> {
    let mut strokes: Vec<KeyStroke> = keys
        .iter()
        .map(|&code| KeyStroke::of_keycode(code))
        .collect::<Result<_, _>>()?;
    // A stable sort keeps the order inside each group.
    strokes.sort_by_key(|stroke| !is_modifier(stroke.vk));
    Ok(strokes)
}

/// The strokes that let a hold go: its keys again, the last one pressed first.
fn release_plan(hold: &[KeyStroke]) -> Vec<KeyStroke> {
    hold.iter().rev().copied().collect()
}

// =====================================================================================
// The holds
// =====================================================================================

/// How the strokes reach the system: `SendInput`, or a recorder in tests. `Err` says how many
/// strokes of the front were taken; the rest were refused.
trait StrokeSink: Send + Sync {
    fn send(&self, strokes: &[KeyStroke], down: bool) -> Result<(), usize>;
}

/// The virtual push to talk: the holds that are open (`downKeys`).
pub(crate) struct VirtualPtt {
    sink: Arc<dyn StrokeSink>,
    /// Every hold that is open, with the keys it pressed: the oldest first.
    holds: Mutex<Vec<(String, Vec<KeyStroke>)>>,
}

impl VirtualPtt {
    /// With `SendInput` behind it.
    pub(crate) fn new() -> Self {
        Self::with_sink(Arc::new(SendInputSink))
    }

    fn with_sink(sink: Arc<dyn StrokeSink>) -> Self {
        Self {
            sink,
            holds: Mutex::new(Vec::new()),
        }
    }

    /// `holdKeys`: presses the keys down and returns the handle of the hold, which lasts until
    /// it is released.
    pub(crate) fn hold(&self, keys: &[u32]) -> Result<String, CoreError> {
        let strokes = hold_plan(keys)?;
        if let Err(sent) = self.sink.send(&strokes, true) {
            // The window that has the focus refused the synthesized input (a program that runs
            // elevated does): the strokes that did go in must not stay down.
            if sent > 0 {
                let _ = self.sink.send(&strokes[..sent], false);
            }
            return Err(CoreError::Input(format!(
                "SendInput pressed {sent} of {} keys",
                strokes.len()
            )));
        }
        let handle = Uuid::new_v4().to_string();
        self.lock().push((handle.clone(), strokes));
        Ok(handle)
    }

    /// `releaseKeys`: lets the keys of a hold go. A handle that is not held is ignored.
    pub(crate) fn release(&self, handle: &str) {
        let strokes = self.take(handle);
        if let Some(strokes) = strokes {
            self.let_go(&strokes);
        }
    }

    fn take(&self, handle: &str) -> Option<Vec<KeyStroke>> {
        let mut holds = self.lock();
        let index = holds.iter().position(|(open, _)| open == handle)?;
        Some(holds.remove(index).1)
    }

    fn let_go(&self, hold: &[KeyStroke]) {
        if let Err(sent) = self.sink.send(&release_plan(hold), false) {
            log::warn!(
                "SendInput released {sent} of {} push to talk keys: the rest may stay pressed",
                hold.len()
            );
        }
    }

    /// The holds that are open, the oldest first.
    #[cfg(test)]
    fn held(&self) -> Vec<(String, Vec<KeyStroke>)> {
        self.lock().clone()
    }

    fn lock(&self) -> MutexGuard<'_, Vec<(String, Vec<KeyStroke>)>> {
        self.holds.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Drop for VirtualPtt {
    /// Lets every hold that is still open go, the latest first: a key the app pressed stays
    /// pressed when the app is gone, so none may be left.
    fn drop(&mut self) {
        let holds: Vec<Vec<KeyStroke>> = self
            .holds
            .get_mut()
            .unwrap_or_else(PoisonError::into_inner)
            .drain(..)
            .rev()
            .map(|(_, strokes)| strokes)
            .collect();
        for strokes in holds {
            self.let_go(&strokes);
        }
    }
}

// =====================================================================================
// SendInput
// =====================================================================================

#[cfg(target_os = "windows")]
use windows::Win32::UI::Input::KeyboardAndMouse::{
    SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYBD_EVENT_FLAGS,
    KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, VIRTUAL_KEY,
};

/// Marker written into `KEYBDINPUT::dwExtraInfo` so the low-level keyboard hook can recognize
/// and ignore keystrokes synthesized by this crate's own virtual push-to-talk, without dropping
/// injected events from keyboard drivers, remappers, or remote desktop tools.
#[cfg(any(target_os = "windows", test))]
pub(crate) const PTT_EXTRA_INFO: usize = 0x4D53_5054;

/// One `INPUT` record of a stroke: the virtual-key code, `KEYEVENTF_EXTENDEDKEY` for the keys
/// whose scan code has the E0 prefix, and `KEYEVENTF_KEYUP` when the key comes up.
#[cfg(target_os = "windows")]
fn keyboard_input(stroke: &KeyStroke, down: bool) -> INPUT {
    let mut flags = KEYBD_EVENT_FLAGS(0);
    if stroke.extended {
        flags |= KEYEVENTF_EXTENDEDKEY;
    }
    if !down {
        flags |= KEYEVENTF_KEYUP;
    }
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(stroke.vk as u16),
                wScan: 0,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: PTT_EXTRA_INFO,
            },
        },
    }
}

/// `SendInput`, which inserts the strokes into the system input queue one after the other.
#[cfg(target_os = "windows")]
struct SendInputSink;

#[cfg(target_os = "windows")]
impl StrokeSink for SendInputSink {
    fn send(&self, strokes: &[KeyStroke], down: bool) -> Result<(), usize> {
        let inputs: Vec<INPUT> = strokes
            .iter()
            .map(|stroke| keyboard_input(stroke, down))
            .collect();
        // SAFETY: the arguments are what SendInput asks for: an array of INPUT and the size of
        // its element. It answers with how many it inserted.
        let sent = unsafe { SendInput(&inputs, size_of::<INPUT>() as i32) };
        if sent as usize == inputs.len() {
            Ok(())
        } else {
            Err(sent as usize)
        }
    }
}

/// No `SendInput` where there is no Win32: no key goes down, and the hold fails.
#[cfg(not(target_os = "windows"))]
struct SendInputSink;

#[cfg(not(target_os = "windows"))]
impl StrokeSink for SendInputSink {
    fn send(&self, _strokes: &[KeyStroke], _down: bool) -> Result<(), usize> {
        Err(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stroke(vk: u32) -> KeyStroke {
        KeyStroke {
            vk,
            extended: false,
        }
    }

    /// A stroke of an extended key.
    fn extended(vk: u32) -> KeyStroke {
        KeyStroke { vk, extended: true }
    }

    /// What the tests saw go to the system: the strokes, and whether they went down.
    type Sent = Vec<(Vec<KeyStroke>, bool)>;

    /// Takes everything it is sent and forgets nothing.
    #[derive(Debug, Default)]
    struct RecordingSink(Mutex<Sent>);

    impl StrokeSink for RecordingSink {
        fn send(&self, strokes: &[KeyStroke], down: bool) -> Result<(), usize> {
            self.0
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push((strokes.to_vec(), down));
            Ok(())
        }
    }

    impl RecordingSink {
        fn take(&self) -> Sent {
            std::mem::take(&mut self.0.lock().unwrap_or_else(PoisonError::into_inner))
        }
    }

    /// Takes `up_to` strokes of every send and refuses the rest, the way the system does for a
    /// window that will not have synthesized input.
    struct PickySink {
        up_to: usize,
        sent: Mutex<Sent>,
    }

    impl StrokeSink for PickySink {
        fn send(&self, strokes: &[KeyStroke], down: bool) -> Result<(), usize> {
            let taken = strokes.len().min(self.up_to);
            self.sent
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push((strokes[..taken].to_vec(), down));
            if taken == strokes.len() {
                Ok(())
            } else {
                Err(taken)
            }
        }
    }

    #[test]
    fn a_hold_presses_the_modifiers_first() {
        let sink = Arc::new(RecordingSink::default());
        let ptt = VirtualPtt::with_sink(sink.clone());

        // Ctrl and Space, in the order the hook reports them.
        let handle = ptt.hold(&[29, 57]).expect("the keys are keycodes");
        assert!(
            Uuid::parse_str(&handle).is_ok_and(|uuid| uuid.get_version_num() == 4),
            "the handle is a random UUID, like `randomUUID()`"
        );
        assert_eq!(
            sink.take(),
            vec![(vec![stroke(vk::VK_CONTROL), stroke(vk::VK_SPACE)], true)]
        );

        // Space recorded before Ctrl is the same chord: the modifier still goes down first.
        ptt.hold(&[57, 29]).expect("the keys are keycodes");
        assert_eq!(
            sink.take(),
            vec![(vec![stroke(vk::VK_CONTROL), stroke(vk::VK_SPACE)], true)]
        );

        // Alt, then Ctrl, then A: the modifiers keep their order among themselves.
        ptt.hold(&[56, 30, 29]).expect("the keys are keycodes");
        assert_eq!(
            sink.take(),
            vec![(
                vec![
                    stroke(vk::VK_MENU),
                    stroke(vk::VK_CONTROL),
                    stroke(b'A' as u32),
                ],
                true
            )]
        );
    }

    #[test]
    fn extended_keys_carry_the_extended_flag() {
        // (keycode, stroke): Numpad Enter, Home, the media keys and Right Control have an
        // E0-prefixed scan code; Return, the numpad keys with Num Lock on and Ctrl do not.
        let cases = [
            (3612, extended(vk::VK_RETURN)),
            (156, extended(vk::VK_RETURN)),
            (28, stroke(vk::VK_RETURN)),
            (3655, extended(vk::VK_HOME)),
            (199, extended(vk::VK_HOME)),
            (3613, extended(vk::VK_CONTROL)),
            (29, stroke(vk::VK_CONTROL)),
            (3675, extended(vk::VK_LWIN)),
            (57378, extended(vk::VK_MEDIA_PLAY_PAUSE)),
            (57390, extended(vk::VK_VOLUME_DOWN)),
            (71, stroke(vk::VK_NUMPAD7)),
            (3637, extended(vk::VK_DIVIDE)),
        ];
        for (code, expected) in cases {
            assert_eq!(
                KeyStroke::of_keycode(code).expect("the code is in the table"),
                expected,
                "keycode {code} ({})",
                keys::key_name(code)
            );
        }
    }

    #[test]
    fn a_number_that_is_not_a_keycode_fails_the_hold_before_anything_is_pressed() {
        let sink = Arc::new(RecordingSink::default());
        let ptt = VirtualPtt::with_sink(sink.clone());

        let error = ptt.hold(&[29, 60000]).expect_err("60000 is no keycode");
        assert!(matches!(error, CoreError::Input(_)));
        assert_eq!(error.to_string(), "input error: 60000 is not a keycode");
        assert!(sink.take().is_empty(), "Ctrl did not go down on its own");
        assert!(ptt.held().is_empty());
    }

    #[test]
    fn release_lets_the_keys_go_the_last_pressed_first() {
        let sink = Arc::new(RecordingSink::default());
        let ptt = VirtualPtt::with_sink(sink.clone());

        let handle = ptt.hold(&[56, 30, 29]).expect("the keys are keycodes");
        sink.take();
        ptt.release(&handle);
        assert_eq!(
            sink.take(),
            vec![(
                vec![
                    stroke(b'A' as u32),
                    stroke(vk::VK_CONTROL),
                    stroke(vk::VK_MENU),
                ],
                false
            )]
        );
        assert!(ptt.held().is_empty());

        // The hold is over: its handle is not held anymore.
        ptt.release(&handle);
        ptt.release("no such hold");
        assert!(sink.take().is_empty());
    }

    #[test]
    fn drop_lets_every_hold_go() {
        let sink = Arc::new(RecordingSink::default());
        let ptt = VirtualPtt::with_sink(sink.clone());
        ptt.hold(&[29, 57]).expect("the keys are keycodes");
        let over = ptt.hold(&[56]).expect("the keys are keycodes");
        ptt.release(&over);
        ptt.hold(&[30]).expect("the keys are keycodes");
        assert_eq!(ptt.held().len(), 2);
        sink.take();

        // What was still held comes up, the latest hold first; what was released already
        // stays released.
        drop(ptt);
        assert_eq!(
            sink.take(),
            vec![
                (vec![stroke(b'A' as u32)], false),
                (vec![stroke(vk::VK_SPACE), stroke(vk::VK_CONTROL)], false),
            ]
        );
    }

    #[test]
    fn a_hold_the_system_refuses_presses_nothing() {
        let sink = Arc::new(PickySink {
            up_to: 0,
            sent: Mutex::new(Vec::new()),
        });
        let ptt = VirtualPtt::with_sink(sink.clone());

        let error = ptt.hold(&[29, 57]).expect_err("nothing was taken");
        assert_eq!(
            error.to_string(),
            "input error: SendInput pressed 0 of 2 keys"
        );
        // Only the refused press reached the sink: as nothing went down, nothing came back.
        assert_eq!(
            std::mem::take(&mut *sink.sent.lock().unwrap()),
            vec![(Vec::new(), true)]
        );
        assert!(ptt.held().is_empty());
    }

    #[test]
    fn a_hold_the_system_takes_in_part_is_taken_back() {
        let sink = Arc::new(PickySink {
            up_to: 1,
            sent: Mutex::new(Vec::new()),
        });
        let ptt = VirtualPtt::with_sink(sink.clone());

        // Ctrl went in and Space did not: Ctrl comes up again, and the hold is not open.
        let error = ptt
            .hold(&[29, 57])
            .expect_err("only the first stroke was taken");
        assert_eq!(
            error.to_string(),
            "input error: SendInput pressed 1 of 2 keys"
        );
        assert_eq!(
            std::mem::take(&mut *sink.sent.lock().unwrap()),
            vec![
                (vec![stroke(vk::VK_CONTROL)], true),
                (vec![stroke(vk::VK_CONTROL)], false),
            ]
        );
        assert!(ptt.held().is_empty());
    }

    #[test]
    fn holds_are_told_apart_by_their_handles() {
        let sink = Arc::new(RecordingSink::default());
        let ptt = VirtualPtt::with_sink(sink.clone());

        let first = ptt.hold(&[29]).expect("the keys are keycodes");
        let second = ptt.hold(&[30]).expect("the keys are keycodes");
        assert_ne!(first, second);
        sink.take();

        // Releasing one hold leaves the other one pressed.
        ptt.release(&first);
        assert_eq!(sink.take(), vec![(vec![stroke(vk::VK_CONTROL)], false)]);
        assert_eq!(
            ptt.held(),
            vec![(second.clone(), vec![stroke(b'A' as u32)])]
        );
    }
}
