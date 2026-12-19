//! The `WH_KEYBOARD_LL` hook: the keyboard hook of `app-tts-v2`
//! (`src-tauri/src/soundpanel/hook.rs`) with the Intercept mode taken out.

use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicPtr, AtomicU64, Ordering};
use std::sync::mpsc::{self, SyncSender, TrySendError};
use std::thread::JoinHandle;

use windows::{
    core::PCWSTR,
    Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM},
    Win32::System::LibraryLoader::GetModuleHandleW,
    Win32::System::Threading::GetCurrentThreadId,
    Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState,
    Win32::UI::WindowsAndMessaging::*,
};

use ms_core::ports::CoreError;

use super::{KeyListener, RawKey};

/// The bounded channel the hook procedure hands the keys to, as `ACTION_DISPATCHER` is in
/// `app-tts-v2`: the procedure only snapshots the key and does a non-blocking `try_send`, and
/// the keys are dealt with on the dispatcher thread.
///
/// A lock-free pointer to a boxed sender, and not a `Mutex`: the procedure runs at every key of
/// the system, and a lock contended by [`KeyboardHook::stop`] could hold it up past
/// `LowLevelHooksTimeout`, after which Windows silently takes the hook away. [`KeyboardHook::stop`]
/// takes the sender out so the next start installs a fresh one, and frees the box only after the
/// hook thread is joined — the procedure runs on that thread alone, so the pointer is never read
/// once it is freed.
static KEY_DISPATCHER: AtomicPtr<SyncSender<RawKey>> = AtomicPtr::new(std::ptr::null_mut());

/// How many keys can wait for the dispatcher thread.
const KEY_QUEUE_CAPACITY: usize = 256;

/// Key events the dispatcher thread did not take in time.
static DROPPED_KEYS: AtomicU64 = AtomicU64::new(0);

/// Key events the hook left alone because they were injected.
static IGNORED_INJECTED: AtomicU64 = AtomicU64::new(0);

/// Key events seen by `keyboard_proc`.
static SEEN_KEYS: AtomicU64 = AtomicU64::new(0);

/// Key events received by the dispatcher thread.
static DISPATCHED_KEYS: AtomicU64 = AtomicU64::new(0);

pub(crate) fn debug_counters() -> (u64, u64, u64) {
    (
        SEEN_KEYS.load(Ordering::Relaxed),
        DROPPED_KEYS.load(Ordering::Relaxed),
        DISPATCHED_KEYS.load(Ordering::Relaxed),
    )
}

/// Whether Windows currently considers the virtual key for `keycode` pressed. Used to prune
/// keys whose `KEYUP` was missed (for example due to UIPI or focus changes).
pub(crate) fn is_key_down(keycode: u32) -> bool {
    let Some(key) = ms_core::keys::by_code(keycode) else {
        return false;
    };
    // SAFETY: `GetAsyncKeyState` takes a virtual-key code and has no preconditions.
    let state = unsafe { GetAsyncKeyState(key.vk as i32) };
    (state as u16 & 0x8000) != 0
}

/// Key events the hook left alone because they were injected: what the push to talk sends.
#[cfg(test)]
pub(crate) fn ignored_injected() -> u64 {
    IGNORED_INJECTED.load(Ordering::Relaxed)
}

/// Hands a key to the dispatcher thread. The procedure must not wait for it: a queue that is
/// full costs the key, and a keyup that is lost leaves its key in the combination until it is
/// pressed and released again.
fn enqueue_key(key: RawKey) {
    let pointer = KEY_DISPATCHER.load(Ordering::Acquire);
    if pointer.is_null() {
        return;
    }
    // SAFETY: the pointer is not null, and it stays valid for as long as it is published:
    // `stop` frees the box only after the hook thread, the only thread this procedure runs on,
    // has been joined.
    let sender = unsafe { &*pointer };
    if let Err(TrySendError::Full(_)) = sender.try_send(key) {
        // No logging here — the procedure runs at every key of the system. The dispatcher
        // thread reports the drops, and `stop` the final tally.
        DROPPED_KEYS.fetch_add(1, Ordering::Relaxed);
    }
}

/// The low-level keyboard hook procedure. It only listens: the key is handed to the dispatcher
/// and always goes on to the next hook, whatever is made of it.
unsafe extern "system" fn keyboard_proc(n_code: i32, w_param: WPARAM, l_param: LPARAM) -> LRESULT {
    // `n_code` says whether there is an event to look at (HC_ACTION).
    if n_code >= 0 {
        // SAFETY: with HC_ACTION the parameter points at a KBDLLHOOKSTRUCT.
        let kb_struct = *(l_param.0 as *const KBDLLHOOKSTRUCT);
        let down = match w_param.0 as u32 {
            WM_KEYDOWN | WM_SYSKEYDOWN => Some(true),
            WM_KEYUP | WM_SYSKEYUP => Some(false),
            _ => None,
        };
        if let Some(down) = down {
            SEEN_KEYS.fetch_add(1, Ordering::Relaxed);
            if let Some(key) = RawKey::from_hook(
                kb_struct.vkCode,
                kb_struct.flags.0,
                kb_struct.dwExtraInfo,
                down,
            ) {
                enqueue_key(key);
            } else {
                // Our own virtual PTT event, the only other case.
                IGNORED_INJECTED.fetch_add(1, Ordering::Relaxed);
            }
        }
    }
    CallNextHookEx(HHOOK::default(), n_code, w_param, l_param)
}

/// The message loop of the hook thread. A low-level hook is called from the message loop of the
/// thread that installed it, so the loop runs until `WM_QUIT` arrives ([`KeyboardHook::stop`]);
/// the hook is uninstalled on the way out.
unsafe fn pump_messages(hook: HHOOK) {
    let mut msg: MSG = std::mem::zeroed();
    loop {
        // GetMessageW answers 0 for WM_QUIT and -1 for an error, both by BOOL.
        let ret = GetMessageW(&mut msg, HWND::default(), 0, 0);
        if ret.0 == 0 {
            break;
        }
        if ret.0 == -1 {
            log::error!("GetMessageW failed: the keyboard hook loop ends");
            break;
        }
        DispatchMessageW(&msg);
    }
    if let Err(error) = UnhookWindowsHookEx(hook) {
        log::error!("The keyboard hook was not uninstalled: {error}");
    }
}

/// The hook thread: creates its message queue, installs the hook, tells [`KeyboardHook::start`]
/// how it went, and pumps messages until `WM_QUIT` arrives.
unsafe fn run_hook_thread(report: mpsc::Sender<Result<u32, String>>) {
    let thread_id = GetCurrentThreadId();

    // Create the message queue BEFORE the hook is installed and the thread id is reported: it
    // is what stop() posts WM_QUIT to, and without a queue the post would fail and stop() would
    // wait for this thread for good.
    let mut dummy: MSG = std::mem::zeroed();
    let _ = PeekMessageW(&mut dummy, HWND::default(), 0, 0, PM_NOREMOVE);

    let installed = GetModuleHandleW(PCWSTR::null())
        .map_err(|error| format!("GetModuleHandleW failed: {error}"))
        .and_then(|module| {
            SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard_proc), module, 0)
                .map_err(|error| format!("SetWindowsHookExW failed: {error}"))
        });
    if let Err(error) = &installed {
        log::error!("{error}; the keyboard hook does not start");
    }

    // The report may arrive after start() stopped listening: the thread exits all the same.
    let _ = report.send(match &installed {
        Ok(_) => Ok(thread_id),
        Err(error) => Err(error.clone()),
    });
    if let Ok(hook) = installed {
        log::info!("Win32 WH_KEYBOARD_LL hook installed (thread_id={thread_id})");
        pump_messages(hook);
    }
}

/// Runs the listener on a key. A panic in it must not take the dispatcher thread down: the hook
/// would go on queueing keys that nobody deals with.
fn dispatch(listener: &mut KeyListener, key: RawKey) {
    if let Err(payload) = catch_unwind(AssertUnwindSafe(|| listener(key))) {
        log::error!("The key listener panicked: {payload:?}");
    }
}

/// Stops the threads of a hook: `WM_QUIT` to the hook thread, which is waited for, then the
/// channel closed behind it, which ends the dispatcher once its queue is empty.
fn shut_down(
    thread_id: Option<u32>,
    join_handle: JoinHandle<()>,
    dispatcher_join_handle: JoinHandle<()>,
) {
    // The thread id is missing when the hook never got installed: there is nothing to tell.
    if let Some(thread_id) = thread_id {
        // SAFETY: the arguments are plain values. The thread may be gone already, which is
        // reported, not undefined.
        if let Err(error) = unsafe { PostThreadMessageW(thread_id, WM_QUIT, WPARAM(0), LPARAM(0)) }
        {
            log::error!("WM_QUIT did not reach the keyboard hook thread: {error}");
        }
    }
    if let Err(payload) = join_handle.join() {
        log::error!("The keyboard hook thread panicked: {payload:?}");
    }

    // Take the sender out of the shared state so that a later start can install a fresh
    // channel. Only now, with the hook thread joined: its procedure is the only reader of the
    // pointer, and a box freed under a callback that may still run would be a use after free.
    let sender = KEY_DISPATCHER.swap(std::ptr::null_mut(), Ordering::AcqRel);
    if !sender.is_null() {
        drop(unsafe { Box::from_raw(sender) });
    }

    // The dispatcher thread may be the one stopping the hook (a hotkey that quits the app): it
    // cannot wait for itself.
    if dispatcher_join_handle.thread().id() != std::thread::current().id() {
        if let Err(payload) = dispatcher_join_handle.join() {
            log::error!("The key dispatcher thread panicked: {payload:?}");
        }
    }

    // The hook's last word on what it saw; the drops of this run do not carry into the next.
    let (seen, dropped, dispatched) = debug_counters();
    log::info!(
        "The keyboard hook stopped (thread_id={thread_id:?}, seen={seen}, dispatched={dispatched}, dropped={dropped})"
    );
    DROPPED_KEYS.store(0, Ordering::Relaxed);
    if dropped > 0 {
        log::warn!(
            "{dropped} key events were dropped: the dispatcher thread did not take them in time"
        );
    }
}

struct HookManagerInner {
    thread_id: u32,
    join_handle: JoinHandle<()>,
    dispatcher_join_handle: JoinHandle<()>,
}

/// Manager for the keyboard hook lifecycle.
///
/// Stores the hook thread's join handle and thread ID so that `stop()` can post `WM_QUIT`, wait
/// for the thread to exit (which calls `UnhookWindowsHookEx`), and guarantee cleanup.
pub(crate) struct KeyboardHook {
    inner: Option<HookManagerInner>,
}

impl Drop for KeyboardHook {
    fn drop(&mut self) {
        self.stop();
    }
}

impl KeyboardHook {
    /// Starts the hook on a thread of its own, and hands every key it sees to `listener`, on a
    /// thread of its own as well. Waits until the hook is installed, and fails if Windows does
    /// not take it.
    pub(crate) fn start(mut listener: KeyListener) -> Result<Self, CoreError> {
        let (key_tx, key_rx) = mpsc::sync_channel(KEY_QUEUE_CAPACITY);
        // The app runs one hook at a time (`one_hook_at_a_time`), so the slot is free here.
        // Should a start ever race a live hook, the sender it published is left to that hook
        // rather than freed under its procedure: a leak, not a use after free.
        let _previous = KEY_DISPATCHER.swap(Box::into_raw(Box::new(key_tx)), Ordering::AcqRel);

        let dispatcher_join_handle = std::thread::spawn(move || {
            // The loop ends when stop() takes the sender out of the channel, after the keys
            // queued before that are dealt with. The drops are counted by the hook procedure
            // and reported here, on the dispatcher's own time: the warning goes out at the
            // first drop and then once per power of two, and never says what the key was.
            let mut reported_drops = 0;
            loop {
                let dropped = DROPPED_KEYS.load(Ordering::Relaxed);
                if dropped != reported_drops && dropped.is_power_of_two() {
                    log::warn!("The key queue is full: {dropped} key events dropped so far");
                    reported_drops = dropped;
                }
                let Ok(key) = key_rx.recv() else {
                    break;
                };
                DISPATCHED_KEYS.fetch_add(1, Ordering::Relaxed);
                dispatch(&mut listener, key);
            }
        });

        let (report_tx, report_rx) = mpsc::channel::<Result<u32, String>>();
        let join_handle = std::thread::spawn(|| unsafe { run_hook_thread(report_tx) });

        // The hook thread answers once the hook is in place, or when it gives up; if it dies
        // first, recv() fails and nothing is installed.
        match report_rx.recv() {
            Ok(Ok(thread_id)) => Ok(Self {
                inner: Some(HookManagerInner {
                    thread_id,
                    join_handle,
                    dispatcher_join_handle,
                }),
            }),
            failure => {
                let error = match failure {
                    Ok(Err(error)) => error,
                    // The hook thread died before it answered.
                    _ => "The keyboard hook thread ended before the hook was installed".to_owned(),
                };
                // A hook that did not get installed leaves no thread behind.
                shut_down(None, join_handle, dispatcher_join_handle);
                Err(CoreError::Input(error))
            }
        }
    }

    /// Stop the keyboard hook thread.
    ///
    /// On Windows: posts `WM_QUIT` to the hook thread's message queue, joins the thread, and
    /// ends the dispatcher behind it. The thread itself calls `UnhookWindowsHookEx` after the
    /// pump exits.
    pub(crate) fn stop(&mut self) {
        if let Some(inner) = self.inner.take() {
            shut_down(
                Some(inner.thread_id),
                inner.join_handle,
                inner.dispatcher_join_handle,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
    use std::time::Duration;

    use super::*;
    use crate::ptt::VirtualPtt;
    use ms_core::keys::vk;

    fn lock<T>(value: &Mutex<T>) -> MutexGuard<'_, T> {
        value.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// What the listener of a test receives.
    type Keys = Arc<Mutex<Vec<RawKey>>>;

    fn listener(keys: &Keys) -> KeyListener {
        let keys = keys.clone();
        Box::new(move |key| lock(&keys).push(key))
    }

    /// A key as the hook procedure would report it.
    fn raw_key(vk_code: u32) -> RawKey {
        RawKey {
            vk: vk_code,
            extended: false,
            down: true,
        }
    }

    #[test]
    fn the_hook_installs_stops_and_installs_again() {
        let _one_at_a_time = crate::hook::one_hook_at_a_time();
        let keys: Keys = Arc::default();

        let mut hook = KeyboardHook::start(listener(&keys)).expect("Windows takes the hook");
        // The channel is published for the procedure through the lock-free slot.
        assert!(!KEY_DISPATCHER.load(Ordering::Acquire).is_null());
        // Posts WM_QUIT, joins the hook thread, and ends the dispatcher: getting past this is
        // the test, and the channel is taken back out with the hook gone.
        hook.stop();
        assert!(
            KEY_DISPATCHER.load(Ordering::Acquire).is_null(),
            "stop() takes the channel out"
        );
        hook.stop();
        drop(hook);

        // The channel is shared through a static, and stop() takes it out: the next hook
        // installs one of its own.
        let mut hook = KeyboardHook::start(listener(&keys)).expect("the hook installs again");
        assert!(!KEY_DISPATCHER.load(Ordering::Acquire).is_null());
        hook.stop();
        assert!(KEY_DISPATCHER.load(Ordering::Acquire).is_null());
    }

    /// A full queue costs the key and nothing else: the procedure has no lock to wait on and
    /// no logging to do, and the counter of dropped keys says by how much the queue fell
    /// behind. This is the hot path `LowLevelHooksTimeout` is about.
    #[test]
    fn keys_over_the_capacity_are_counted_as_dropped() {
        let _one_at_a_time = crate::hook::one_hook_at_a_time();

        let (key_tx, key_rx) = mpsc::sync_channel(KEY_QUEUE_CAPACITY);
        // Fill the queue to the last slot, without reading from it.
        for _ in 0..KEY_QUEUE_CAPACITY {
            key_tx
                .send(raw_key(vk::VK_SPACE))
                .expect("the queue takes its own capacity");
        }
        KEY_DISPATCHER.store(Box::into_raw(Box::new(key_tx)), Ordering::Release);
        let dropped_before = DROPPED_KEYS.load(Ordering::Relaxed);

        for _ in 0..3 {
            enqueue_key(raw_key(vk::VK_SPACE));
        }
        assert_eq!(
            DROPPED_KEYS.load(Ordering::Relaxed) - dropped_before,
            3,
            "the keys the queue cannot take are counted as dropped"
        );

        // The pointer comes out again, as stop() would take it, and the box goes back.
        let pointer = KEY_DISPATCHER.swap(std::ptr::null_mut(), Ordering::AcqRel);
        drop(unsafe { Box::from_raw(pointer) });
        drop(key_rx);
    }

    /// The lock-free handover: while the channel is in the slot the key goes through it, and
    /// with the slot empty — as it is between stop() and the next start — the key is left
    /// alone, and nothing is hung on the null pointer.
    #[test]
    fn enqueue_hands_keys_over_until_the_slot_is_taken_out() {
        let _one_at_a_time = crate::hook::one_hook_at_a_time();

        let (key_tx, key_rx) = mpsc::sync_channel(KEY_QUEUE_CAPACITY);
        KEY_DISPATCHER.store(Box::into_raw(Box::new(key_tx)), Ordering::Release);

        enqueue_key(raw_key(vk::VK_SPACE));
        let key = key_rx
            .recv_timeout(Duration::from_secs(1))
            .expect("the key arrives on the dispatcher channel");
        assert_eq!(key, raw_key(vk::VK_SPACE));

        // The channel taken out, as stop() takes it out, the key costs nothing and nothing is
        // counted.
        let pointer = KEY_DISPATCHER.swap(std::ptr::null_mut(), Ordering::AcqRel);
        drop(unsafe { Box::from_raw(pointer) });
        let dropped_before = DROPPED_KEYS.load(Ordering::Relaxed);
        enqueue_key(raw_key(vk::VK_SPACE));
        assert_eq!(DROPPED_KEYS.load(Ordering::Relaxed), dropped_before);
        drop(key_rx);
    }

    /// The smoke test of `.work/migrate-rust/04-win32-input-ptt.md`: `SendInput` against the
    /// hook. It injects a real key into the window that has the focus — F24, which no program
    /// binds — so it is left out of `cargo test`; run it with
    /// `cargo test -p ms-input -- --ignored`.
    #[test]
    #[ignore = "injects F24 into the foreground window"]
    fn the_hook_leaves_the_push_to_talk_alone() {
        let _one_at_a_time = crate::hook::one_hook_at_a_time();
        let keys: Keys = Arc::default();
        let mut hook = KeyboardHook::start(listener(&keys)).expect("Windows takes the hook");
        let ignored_before = ignored_injected();

        let ptt = VirtualPtt::new();
        let handle = ptt.hold(&[107]).expect("SendInput takes F24 down");
        std::thread::sleep(Duration::from_millis(100));
        ptt.release(&handle);
        std::thread::sleep(Duration::from_millis(100));

        // Joins the dispatcher, so every key the hook handed over is dealt with.
        hook.stop();
        assert!(
            keys.lock()
                .unwrap_or_else(PoisonError::into_inner)
                .is_empty(),
            "the hook must not report the keys the push to talk synthesized"
        );
        assert!(
            ignored_injected() - ignored_before >= 2,
            "the hook did not see the two strokes it had to leave alone"
        );
    }
}
