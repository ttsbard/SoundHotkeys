//! Recording hotkeys: the session of `KeybindManager` and `KeyRecordingSession`
//! (`src/main/data/models/keyRecordingSession.ts`).
//!
//! A session reports the keys that are down every time the combination changes, as a
//! `keyRecordingProgress` event that carries the id of the session: a recorder that is open
//! follows the events of its own session (`src/renderer/elements/keyRecorder.ts`). One session
//! is recorded at a time: a session that starts replaces the one that was, so that a recorder
//! left open behind does not keep the keys for itself.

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
    /// The keys that were down when the session last reported (`combination`).
    combination: Vec<u32>,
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
    /// recorded, if any, is replaced.
    pub(crate) fn start(&self) -> String {
        let uuid = Uuid::new_v4().to_string();
        *self.lock() = Some(RecordingSession {
            uuid: uuid.clone(),
            combination: Vec::new(),
        });
        uuid
    }

    /// Ends the recording session if it is the one that is running. The fork throws
    /// `Session with UUID ${uuid} was not found.`; the port that calls this has no way to
    /// report it, so any other id is ignored.
    pub(crate) fn stop(&self, uuid: &str) {
        let mut guard = self.lock();
        if guard.as_ref().is_some_and(|session| session.uuid == uuid) {
            *guard = None;
        }
    }

    /// Ends the recording session, whichever it is: for a window that goes away and can no
    /// longer ask for its own session by id.
    pub(crate) fn stop_all(&self) {
        *self.lock() = None;
    }

    /// `updateRecordingSessions`: the session takes a copy of the keys that are down and
    /// reports them. Whether a session is recording, in which case the keys are not a hotkey.
    pub(crate) fn update(&self, combination: &[u32]) -> bool {
        let mut guard = self.lock();
        let Some(session) = guard.as_mut() else {
            return false;
        };
        session.combination = combination.to_vec();
        let event = AppEvent::KeyRecordingProgress(KeyRecordingArgs {
            uuid: session.uuid.clone(),
            combination: session.combination.clone(),
        });
        // Sent once the session is let go: the sink is not the recorder's to keep waiting.
        drop(guard);
        self.sink.emit(event);
        true
    }

    /// Whether a recording session runs, in which case the keys are not a hotkey.
    pub(crate) fn is_active(&self) -> bool {
        self.lock().is_some()
    }

    fn lock(&self) -> MutexGuard<'_, Option<RecordingSession>> {
        self.sessions.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn progress(uuid: &str, combination: Vec<u32>) -> AppEvent {
        AppEvent::KeyRecordingProgress(KeyRecordingArgs {
            uuid: uuid.to_owned(),
            combination,
        })
    }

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
            recorder.update(&[29, 57]),
            "a session that runs takes the keys"
        );
        recorder.update(&[29]);
        assert_eq!(
            sink.take_events(),
            vec![
                progress(&session, vec![29, 57]),
                progress(&session, vec![29]),
            ]
        );

        // What the UI receives: the keys as the fork saves them, under the name of the event.
        recorder.update(&[29, 57]);
        assert_eq!(
            serde_json::to_value(&sink.take_events()[0]).unwrap(),
            json!({ "keyRecordingProgress": { "uuid": session, "combination": [29, 57] } })
        );

        recorder.stop(&session);
        recorder.update(&[30]);
        assert!(
            !recorder.update(&[30]),
            "no session runs: the keys are not taken"
        );
        assert!(
            sink.take_events().is_empty(),
            "a session that was stopped reports nothing"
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

        recorder.update(&[30]);
        assert_eq!(sink.take_events(), vec![progress(&second, vec![30])]);
    }

    #[test]
    fn stopping_the_session_that_was_replaced_ends_nothing() {
        let sink = Arc::new(ms_core::ports::RecordingSink::new());
        let recorder = KeyRecorder::new(sink.clone());

        let first = recorder.start();
        let second = recorder.start();

        // The recorder of the first session closes after the second opened: its late stop
        // takes none of the keys from the session that runs.
        recorder.stop(&first);
        recorder.update(&[31]);
        assert_eq!(sink.take_events(), vec![progress(&second, vec![31])]);

        recorder.stop(&second);
        recorder.update(&[31]);
        assert!(sink.take_events().is_empty());
    }

    #[test]
    fn stop_all_ends_whichever_session_runs() {
        let sink = Arc::new(ms_core::ports::RecordingSink::new());
        let recorder = KeyRecorder::new(sink.clone());

        recorder.stop_all();
        recorder.update(&[30]);
        assert!(
            sink.take_events().is_empty(),
            "nothing runs before a session starts"
        );

        let session = recorder.start();
        recorder.stop_all();
        recorder.update(&[30]);
        assert!(sink.take_events().is_empty(), "the session is gone");
        recorder.stop(&session);
        assert!(
            !recorder.update(&[30]),
            "and starting over takes the keys again"
        );
        recorder.start();
        assert!(recorder.update(&[30]));
    }

    #[test]
    fn stopping_a_session_that_is_not_known_changes_nothing() {
        let sink = Arc::new(ms_core::ports::RecordingSink::new());
        let recorder = KeyRecorder::new(sink.clone());

        let session = recorder.start();
        recorder.stop("no such session");
        recorder.update(&[30]);
        assert_eq!(sink.take_events(), vec![progress(&session, vec![30])]);

        // A session ends once.
        recorder.stop(&session);
        recorder.stop(&session);
        recorder.update(&[30]);
        assert!(sink.take_events().is_empty());
    }
}
