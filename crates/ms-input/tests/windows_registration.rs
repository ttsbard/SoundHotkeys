//! Exercise real RegisterHotKey ownership without injecting any keyboard input.
#![cfg(windows)]

use ms_core::{
    models::{ActionName, SettingsData},
    ports::InputBackend,
};
use ms_input::{HotkeyHandler, HotkeyTarget, Win32Input};
use std::sync::Arc;

struct Silent;

impl HotkeyTarget for Silent {
    fn run_quick_action(&self, _: ActionName) {}
    fn set_current_soundboard(&self, _: &str) {}
    fn play(&self, _: &str) {}
}

fn service(settings: &SettingsData) -> Win32Input {
    let handler = Arc::new(HotkeyHandler::new(Arc::new(Silent), settings, &[]));
    Win32Input::new(handler).unwrap()
}

#[test]
fn separate_registration_threads_suspend_restore_and_retry() {
    // Use an uncommon chord. No desktop automation or physical input is necessary.
    let keys = vec![29, 56, 42, 105]; // Ctrl+Alt+Shift+F22
    let settings = SettingsData {
        quick_action_keys: [(ActionName::StopSounds, keys.clone())]
            .into_iter()
            .collect(),
        ..SettingsData::default()
    };
    let first = service(&settings);
    assert!(first.update(&settings, &[]).is_empty());
    let second = service(&settings);
    assert_eq!(second.update(&settings, &[]), std::slice::from_ref(&keys));

    let old = first.start_recording().unwrap();
    let current = first.start_recording().unwrap();
    first.stop_recording(&old.session_id);
    assert!(second.update(&settings, &[]).is_empty());
    drop(second);

    first.stop_recording(&current.session_id);
    let contender = service(&settings);
    assert_eq!(
        contender.update(&settings, &[]),
        std::slice::from_ref(&keys)
    );
    first.start_recording().unwrap();
    first.stop_all_recording();
    assert_eq!(contender.update(&settings, &[]), [keys]);
    drop(first);
    assert!(contender.update(&settings, &[]).is_empty());
}

#[test]
fn legacy_aliases_and_synthetic_ptt_do_not_dispatch() {
    let mut settings = SettingsData {
        quick_action_keys: [
            (ActionName::StopSounds, vec![29, 61007]),
            (ActionName::PlayRandomSound, vec![3613, 207]),
        ]
        .into_iter()
        .collect(),
        ..SettingsData::default()
    };
    let input = service(&settings);
    assert!(!input.update(&settings, &[]).is_empty());
    settings
        .quick_action_keys
        .remove(&ActionName::PlayRandomSound);
    settings.ptt_keys = vec![3613, 207];
    assert_eq!(input.update(&settings, &[]), [vec![29, 61007]]);
}
