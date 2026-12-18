//! Recording hotkeys: the session of `KeybindManager` and `KeyRecordingSession`
//! (`src/main/data/models/keyRecordingSession.ts`).
//!
//! A session reports the keys that are down every time the combination changes, as a
//! `keyRecordingProgress` event that carries the id of the session: a recorder that is open
//! follows the events of its own session (`src/renderer/elements/keyRecorder.ts`). The first
//! key that comes up latches the combination the recording keeps, and when the last key of
//! it comes back up the session is over: a final event marked `completed` goes out and the
//! session ends by itself. One session is recorded at a time: a session that starts replaces
//! the one that was, so that a recorder left open behind does not keep the keys for itself.
//!
//! Every session ends the same way, through [`KeyRecorder::end`], with exactly one final
//! event. The keys coming back up ends it as `completed`; anything else ends it as
//! `cancelled`, keeping nothing — an Escape that goes down under it, a stop by the recorder
//! that opened it, a window that loses the focus or goes away, or a session that starts over
//! it. So the keys are never left taken by a session that is over, and what ends a session a
//! second time ends nothing.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use ms_core::{
    models::KeyRecordingArgs,
    ports::{AppEvent, EventSink},
};
use uuid::Uuid;

/// A running key recording session.
#[derive(Debug, Clone)]
struct RecordingSession {
    uuid: String,
    /// The keys that were down at the last press the session heard (`combination`): the peak
    /// of the recording, for the first key that comes up latches it.
    combination: Vec<u32>,
    /// Whether a key has come up since, latching [`Self::combination`] as it stands: keys
    /// that go down afterwards are no part of what the recording keeps.
    latched: bool,
}

/// The recording session: `startRecordingSession`, `stopRecordingSession` and
/// `updateRecordingSessions` of `keybindManager.ts`.
pub(crate) struct KeyRecorder {
    sessions: Mutex<Option<RecordingSession>>,
    sink: Arc<dyn EventSink>,
}

impl KeyRecorder {
    pub(crate) fn new(sink: Arc<dyn EventSink>) -> Self {
        Self {
            sessions: Mutex::new(None),
            sink,
        }
    }

    /// Starts a recording session and returns its generated UUID. The session that was being
    /// recorded, if any, is replaced, and reports itself as given up.
    pub(crate) fn start(&self) -> String {
        let mut guard = self.lock();
        let replaced = Self::end(&mut guard, |_| true, |session| cancelled(&session.uuid));
        let uuid = Uuid::new_v4().to_string();
        *guard = Some(RecordingSession {
            uuid: uuid.clone(),
            combination: Vec::new(),
            latched: false,
        });
        drop(guard);
        self.report(replaced);
        uuid
    }

    /// Ends the recording session if it is the one that is running, which reports itself as
    /// given up. The fork throws `Session with UUID ${uuid} was not found.`; the port that
    /// calls this has no way to report it, so any other id is ignored.
    pub(crate) fn stop(&self, uuid: &str) {
        let mut guard = self.lock();
        let ended = Self::end(
            &mut guard,
            |session| session.uuid == uuid,
            |session| cancelled(&session.uuid),
        );
        drop(guard);
        self.report(ended);
    }

    /// Ends the recording session, whichever it is, which reports itself as given up: for a
    /// window that goes away and can no longer ask for its own session by id.
    pub(crate) fn stop_all(&self) {
        let mut guard = self.lock();
        let ended = Self::end(&mut guard, |_| true, |session| cancelled(&session.uuid));
        drop(guard);
        self.report(ended);
    }

    /// Escape under a session gives it up: the session reports itself as cancelled and keeps
    /// nothing, whatever is held with the key. Whether a session was given up.
    pub(crate) fn cancel(&self) -> bool {
        let mut guard = self.lock();
        let ended = Self::end(&mut guard, |_| true, |session| cancelled(&session.uuid));
        drop(guard);
        self.report(ended)
    }

    /// `updateRecordingSessions`: the keys that are down have changed — a key went down
    /// (`is_down`) or one that was down came up — and the session takes a copy of what is
    /// down. Every press before the first release is reported, so the recorder follows the
    /// combination as it builds up. The first release latches it as it stands — releasing F5
    /// of a Ctrl+F5 recording while Ctrl is still held keeps the whole `[Ctrl, F5]` — and
    /// when the last key comes back up a final event marked `completed` goes out and the
    /// session ends by itself. A session that has heard no press yet waits for one: the
    /// release of a key that was already down when it started ends nothing. Whether a
    /// session heard of the keys, in which case they are not a hotkey.
    pub(crate) fn update_state(&self, held: &[u32], is_down: bool) -> bool {
        let mut guard = self.lock();
        let Some(session) = guard.as_mut() else {
            return false;
        };
        if is_down {
            if session.latched || held.is_empty() {
                // The combination is latched already, or nothing was pressed: the session
                // keeps the keys but has nothing new to report.
                return true;
            }
            session.combination = held.to_vec();
            let event = progress(&session.uuid, session.combination.clone(), false);
            // Sent once the session is let go: the sink is not the recorder's to keep waiting.
            drop(guard);
            self.sink.emit(event);
            return true;
        }
        if session.combination.is_empty() {
            // No key went down under the session yet: the release of a key that was held
            // before it started is not the end of a press it never saw.
            return true;
        }
        // The first release locks what the recording keeps; the last one ends the session.
        session.latched = true;
        if !held.is_empty() {
            return true;
        }
        let ended = Self::end(
            &mut guard,
            |_| true,
            |recording| progress(&recording.uuid, recording.combination.clone(), true),
        );
        drop(guard);
        self.report(ended);
        true
    }

    /// Whether a recording session runs, in which case the keys are not a hotkey.
    pub(crate) fn is_active(&self) -> bool {
        self.lock().is_some()
    }

    /// Ends the session `guard` holds, if it holds one and `which` says it is the one asked
    /// for, and writes the final report of it that `outcome` makes: the caller sends it once
    /// the session is let go ([`Self::report`]). `None` when there was no such session, so
    /// that what ends a session again reports nothing.
    fn end(
        guard: &mut MutexGuard<'_, Option<RecordingSession>>,
        which: impl FnOnce(&RecordingSession) -> bool,
        outcome: impl FnOnce(&RecordingSession) -> AppEvent,
    ) -> Option<AppEvent> {
        let session = guard.as_ref().filter(|session| which(session))?;
        let event = outcome(session);
        guard.take();
        Some(event)
    }

    /// Sends the final report of a session, once the session is let go: the sink is not the
    /// recorder's to keep waiting. Whether there was a report.
    fn report(&self, ended: Option<AppEvent>) -> bool {
        let Some(event) = ended else {
            return false;
        };
        self.sink.emit(event);
        true
    }

    fn lock(&self) -> MutexGuard<'_, Option<RecordingSession>> {
        self.sessions.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// The `keyRecordingProgress` event of a session: the keys the recording keeps, and whether
/// this is the last report of a session that is over.
fn progress(uuid: &str, combination: Vec<u32>, completed: bool) -> AppEvent {
    AppEvent::KeyRecordingProgress(KeyRecordingArgs {
        uuid: uuid.to_owned(),
        combination,
        completed,
        cancelled: false,
    })
}

/// The last report of a session that was given up: it keeps nothing.
fn cancelled(uuid: &str) -> AppEvent {
    AppEvent::KeyRecordingProgress(KeyRecordingArgs::given_up(uuid))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_session_reports_the_keys_that_are_down_under_its_uuid() {
        let sink = Arc::new(ms_core::ports::RecordingSink::new());
        let recorder = KeyRecorder::new(sink.clone());
        assert!(sink.take_events().is_empty());

        let session = recorder.start();
        assert!(
            Uuid::parse_str(&session).is_ok_and(|uuid| uuid.get_version_num() == 4),
            "the id is a random UUID, like `randomUUID()`"
        );
        assert!(sink.take_events().is_empty(), "nothing is down yet");

        assert!(
            recorder.update_state(&[29, 57], true),
            "a session that runs takes the keys"
        );
        assert_eq!(
            sink.take_events(),
            vec![progress(&session, vec![29, 57], false)]
        );

        // What the UI receives: the keys as the fork saves them, under the name of the
        // event, with `completed` and `cancelled` false while the recording is still going.
        recorder.update_state(&[30], true);
        assert_eq!(
            serde_json::to_value(&sink.take_events()[0]).unwrap(),
            json!({
                "keyRecordingProgress": {
                    "uuid": session,
                    "combination": [30],
                    "completed": false,
                    "cancelled": false,
                }
            })
        );

        // Stopped by its own id, the session reports itself as given up — once — and then
        // reports nothing more.
        recorder.stop(&session);
        assert_eq!(sink.take_events(), vec![cancelled(&session)]);
        assert!(
            !recorder.update_state(&[31], true),
            "no session runs: the keys are not taken"
        );
        assert!(sink.take_events().is_empty());
    }

    #[test]
    fn the_last_key_that_comes_up_ends_the_session_by_itself() {
        // A recorder left open behind a window that is gone: no stop is coming, and the
        // session ends with the keys.
        let sink = Arc::new(ms_core::ports::RecordingSink::new());
        let recorder = KeyRecorder::new(sink.clone());

        let session = recorder.start();
        assert!(recorder.update_state(&[57], true));
        assert!(recorder.update_state(&[], false));
        assert_eq!(
            sink.take_events(),
            vec![
                progress(&session, vec![57], false),
                progress(&session, vec![57], true),
            ]
        );

        assert!(
            !recorder.update_state(&[57], true),
            "the session is over: the keys are not taken"
        );
        assert!(sink.take_events().is_empty());
    }

    #[test]
    fn the_first_release_latches_the_combination_until_every_key_is_up() {
        // Ctrl+Shift+F5 goes down, and F5 comes up while Ctrl and Shift are still held:
        // what the recording keeps is the whole combination as it stood, and the session
        // ends only with the last key.
        let sink = Arc::new(ms_core::ports::RecordingSink::new());
        let recorder = KeyRecorder::new(sink.clone());

        let session = recorder.start();
        recorder.update_state(&[29], true);
        recorder.update_state(&[29, 42], true);
        recorder.update_state(&[29, 42, 63], true);
        assert_eq!(
            sink.take_events(),
            vec![
                progress(&session, vec![29], false),
                progress(&session, vec![29, 42], false),
                progress(&session, vec![29, 42, 63], false),
            ]
        );

        // F5 comes up first: the combination is latched, and a key that goes down again
        // before the rest are up is no part of the recording.
        recorder.update_state(&[29, 42], false);
        recorder.update_state(&[29, 42, 63], true);
        assert!(
            sink.take_events().is_empty(),
            "latched: nothing new is reported"
        );

        // The session ends with the last key, keeping the whole combination to the end.
        recorder.update_state(&[29], false);
        recorder.update_state(&[], false);
        assert_eq!(
            sink.take_events(),
            vec![progress(&session, vec![29, 42, 63], true)]
        );
    }

    #[test]
    fn the_latched_combination_does_not_care_which_key_comes_up_first() {
        // Ctrl+Shift+F5 again, with Ctrl let go before F5 this time: what the recording
        // keeps is the combination as it stood at the first release, whatever the order.
        let sink = Arc::new(ms_core::ports::RecordingSink::new());
        let recorder = KeyRecorder::new(sink.clone());

        let session = recorder.start();
        recorder.update_state(&[29], true);
        recorder.update_state(&[29, 42], true);
        recorder.update_state(&[29, 42, 63], true);
        assert_eq!(
            sink.take_events().len(),
            3,
            "every press of the build-up reports"
        );

        // Ctrl and Shift come up before F5: latched at the first of them, and the session
        // is not over until the last key of the recording comes up.
        recorder.update_state(&[42, 63], false);
        recorder.update_state(&[63], false);
        assert!(sink.take_events().is_empty());
        recorder.update_state(&[], false);
        assert_eq!(
            sink.take_events(),
            vec![progress(&session, vec![29, 42, 63], true)]
        );
    }

    #[test]
    fn the_release_of_a_key_held_before_the_session_started_ends_nothing() {
        let sink = Arc::new(ms_core::ports::RecordingSink::new());
        let recorder = KeyRecorder::new(sink.clone());

        let session = recorder.start();
        // The key was down before the session began, so it never saw a press: the release
        // ends nothing, and no empty combination is reported.
        assert!(recorder.update_state(&[], false));
        assert!(sink.take_events().is_empty());

        // The session is still there, and takes the keys of the press that follows.
        assert!(recorder.update_state(&[30], true));
        assert_eq!(
            sink.take_events(),
            vec![progress(&session, vec![30], false)]
        );
    }

    #[test]
    fn a_session_that_starts_replaces_the_one_that_was() {
        // One session is recorded at a time: the recorder that opened last owns the keys.
        let sink = Arc::new(ms_core::ports::RecordingSink::new());
        let recorder = KeyRecorder::new(sink.clone());

        let first = recorder.start();
        let second = recorder.start();
        assert_ne!(first, second);

        // The session that was replaced reports itself as given up, and nothing after.
        assert_eq!(sink.take_events(), vec![cancelled(&first)]);

        recorder.update_state(&[30], true);
        assert_eq!(sink.take_events(), vec![progress(&second, vec![30], false)]);
    }

    #[test]
    fn stopping_the_session_that_was_replaced_ends_nothing() {
        let sink = Arc::new(ms_core::ports::RecordingSink::new());
        let recorder = KeyRecorder::new(sink.clone());

        let first = recorder.start();
        let second = recorder.start();
        assert_eq!(sink.take_events(), vec![cancelled(&first)]);

        // The recorder of the first session closes after the second opened: its late stop
        // takes none of the keys from the session that runs, and reports nothing again.
        recorder.stop(&first);
        recorder.update_state(&[31], true);
        assert_eq!(sink.take_events(), vec![progress(&second, vec![31], false)]);

        recorder.stop(&second);
        recorder.update_state(&[31], true);
        assert_eq!(sink.take_events(), vec![cancelled(&second)]);
    }

    #[test]
    fn stop_all_ends_whichever_session_runs() {
        let sink = Arc::new(ms_core::ports::RecordingSink::new());
        let recorder = KeyRecorder::new(sink.clone());

        recorder.stop_all();
        assert!(
            !recorder.update_state(&[30], true),
            "nothing runs before a session starts"
        );
        assert!(sink.take_events().is_empty());

        let session = recorder.start();
        recorder.stop_all();
        assert_eq!(sink.take_events(), vec![cancelled(&session)]);
        assert!(!recorder.update_state(&[30], true), "the session is gone");
        // Ended without its id, it is over for its own id too.
        recorder.stop(&session);
        assert!(sink.take_events().is_empty());
        assert!(
            !recorder.update_state(&[30], true),
            "and starting over takes the keys again"
        );
        recorder.start();
        assert!(recorder.update_state(&[30], true));
    }

    #[test]
    fn stopping_a_session_that_is_not_known_changes_nothing() {
        let sink = Arc::new(ms_core::ports::RecordingSink::new());
        let recorder = KeyRecorder::new(sink.clone());

        let session = recorder.start();
        recorder.stop("no such session");
        recorder.update_state(&[30], true);
        assert_eq!(
            sink.take_events(),
            vec![progress(&session, vec![30], false)]
        );

        // A session ends once: the first stop is its one final report, and everything that
        // asks for its end after reports nothing.
        recorder.stop(&session);
        recorder.stop(&session);
        recorder.stop_all();
        recorder.update_state(&[30], true);
        assert_eq!(sink.take_events(), vec![cancelled(&session)]);
    }

    #[test]
    fn escape_gives_the_session_up_and_it_keeps_nothing() {
        let sink = Arc::new(ms_core::ports::RecordingSink::new());
        let recorder = KeyRecorder::new(sink.clone());
        assert!(!recorder.cancel(), "no session runs");

        // Ctrl+Space went down under the session, and Escape goes down: the session is given
        // up at once, with nothing of the keys.
        let session = recorder.start();
        recorder.update_state(&[29], true);
        recorder.update_state(&[29, 57], true);
        assert!(recorder.cancel());
        assert!(!recorder.is_active());
        assert_eq!(
            sink.take_events(),
            vec![
                progress(&session, vec![29], false),
                progress(&session, vec![29, 57], false),
                cancelled(&session),
            ]
        );

        // Nothing brings it back: the keys that are still down are no session's.
        assert!(!recorder.cancel(), "the session is over already");
        assert!(
            !recorder.update_state(&[29], false),
            "its keys are no one's now"
        );
        assert!(sink.take_events().is_empty());
    }

    #[test]
    fn every_way_a_session_is_given_up_reports_it_once() {
        // Escape, a stop by its id, a stop of every session: each is the one final report of
        // the session it ends. Nothing that asks for the end of the same session after — the
        // keys coming back up, another stop, another Escape — reports anything.
        for given_up_by in ["escape", "stop", "stop all"] {
            let sink = Arc::new(ms_core::ports::RecordingSink::new());
            let recorder = KeyRecorder::new(sink.clone());
            let session = recorder.start();
            recorder.update_state(&[30], true);
            assert_eq!(
                sink.take_events(),
                vec![progress(&session, vec![30], false)]
            );

            match given_up_by {
                "escape" => assert!(recorder.cancel()),
                "stop" => recorder.stop(&session),
                _ => recorder.stop_all(),
            }
            assert!(!recorder.is_active(), "given up by {given_up_by}");
            assert_eq!(
                sink.take_events(),
                vec![cancelled(&session)],
                "given up by {given_up_by}"
            );

            assert!(
                !recorder.update_state(&[30], false),
                "given up by {given_up_by}"
            );
            recorder.stop(&session);
            recorder.stop_all();
            assert!(!recorder.cancel(), "given up by {given_up_by}");
            assert!(sink.take_events().is_empty(), "given up by {given_up_by}");
        }
    }

    #[test]
    fn the_keys_coming_back_up_end_a_session_once() {
        let sink = Arc::new(ms_core::ports::RecordingSink::new());
        let recorder = KeyRecorder::new(sink.clone());
        let session = recorder.start();
        recorder.update_state(&[29], true);
        recorder.update_state(&[29, 57], true);
        assert_eq!(
            sink.take_events(),
            vec![
                progress(&session, vec![29], false),
                progress(&session, vec![29, 57], false),
            ]
        );

        // Space comes up while Ctrl is held, then Ctrl: the session ends with the first
        // release latched, and reports it once.
        recorder.update_state(&[29], false);
        assert!(recorder.is_active());
        assert!(sink.take_events().is_empty());
        recorder.update_state(&[], false);
        assert_eq!(
            sink.take_events(),
            vec![progress(&session, vec![29, 57], true)]
        );

        // Over as recorded: nothing ends it again, and it reports nothing more.
        recorder.stop(&session);
        recorder.stop_all();
        assert!(!recorder.cancel());
        assert!(!recorder.update_state(&[29], true));
        assert!(sink.take_events().is_empty());
    }

    #[test]
    fn a_session_that_starts_over_one_ends_that_one_once() {
        let sink = Arc::new(ms_core::ports::RecordingSink::new());
        let recorder = KeyRecorder::new(sink.clone());
        let first = recorder.start();
        recorder.update_state(&[30], true);
        assert_eq!(sink.take_events(), vec![progress(&first, vec![30], false)]);

        // The next session replaces the first, which reports itself as given up exactly once:
        // its id ending nothing anymore, its keys coming up changing nothing.
        let second = recorder.start();
        assert_eq!(sink.take_events(), vec![cancelled(&first)]);
        recorder.stop(&first);
        // The key of the first session comes up under the second, which heard no press: the
        // keys are a session's, and nothing is reported.
        assert!(recorder.update_state(&[30], false));
        assert!(sink.take_events().is_empty());
        assert!(
            recorder.is_active(),
            "the session that runs is the second's"
        );
        recorder.stop(&second);
        assert_eq!(sink.take_events(), vec![cancelled(&second)]);
    }

    #[test]
    fn every_session_of_a_story_has_exactly_one_final_report() {
        // One session after the other, each ended its own way: by its keys, by a stop, by the
        // window losing the focus, by Escape, and one that the next session replaces.
        let sink = Arc::new(ms_core::ports::RecordingSink::new());
        let recorder = KeyRecorder::new(sink.clone());
        let mut sessions = Vec::new();

        let by_keys = recorder.start();
        sessions.push(by_keys);
        recorder.update_state(&[57], true);
        recorder.update_state(&[], false);

        let stopped = recorder.start();
        sessions.push(stopped.clone());
        recorder.update_state(&[30], true);
        recorder.stop(&stopped);

        let unfocused = recorder.start();
        sessions.push(unfocused.clone());
        recorder.update_state(&[31], true);
        recorder.stop_all();
        recorder.stop(&unfocused);

        let escaped = recorder.start();
        sessions.push(escaped.clone());
        recorder.update_state(&[29], true);
        recorder.update_state(&[29, 57], true);
        recorder.cancel();
        recorder.update_state(&[29], false);
        recorder.update_state(&[], false);

        let replaced = recorder.start();
        sessions.push(replaced.clone());
        recorder.update_state(&[32], true);
        let over_it = recorder.start();
        sessions.push(over_it);
        recorder.stop(&replaced);
        recorder.cancel();
        recorder.stop_all();

        let events = sink.take_events();
        for session in &sessions {
            let of_session: Vec<&KeyRecordingArgs> = events
                .iter()
                .filter_map(|event| match event {
                    AppEvent::KeyRecordingProgress(args) if args.uuid == *session => Some(args),
                    _ => None,
                })
                .collect();
            assert!(!of_session.is_empty(), "the session {session} reported");
            assert_eq!(
                of_session.iter().filter(|args| args.is_end()).count(),
                1,
                "exactly one final report for the session {session}"
            );
            assert!(
                of_session.last().unwrap().is_end(),
                "and it is the last report of the session {session}"
            );
        }

        // Every report is a progress or one of the two outcomes, never both; a session that
        // was given up keeps nothing.
        for args in events.iter().filter_map(|event| match event {
            AppEvent::KeyRecordingProgress(args) => Some(args),
            _ => None,
        }) {
            assert!(!(args.completed && args.cancelled), "{args:?}");
            if args.cancelled {
                assert!(
                    args.combination.is_empty(),
                    "a session that was given up keeps nothing: {args:?}"
                );
            }
        }
    }
}
