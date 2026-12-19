//! SoundHotkeys: the application around the engines of the `ms-*` crates.
//!
//! * `state`: what every thread shares (the settings), and what the thread of the core owns
//!   alone (the soundboards, the playback engine, the profile).
//! * `commands`: the Tauri commands, one for each command of `src/transport/commands.ts`.
//! * `events`, `event_loop`, `ipc`: the channel everything goes through, and the events and the
//!   errors of the window.
//! * `window`, `tray`, `shutdown`, `single_instance`, `autostart`: the shell. The window is
//!   destroyed when the application goes to the tray, the tray brings it back, and the exit
//!   stops the engines in the order the fork's `before-quit` had. The autostart is the entry
//!   of the registry that starts the application with Windows.
//!
//! [`run`] builds the application and returns once it exited.

mod autostart;
mod commands;
mod event_loop;
mod events;
mod hotkeys;
pub mod ipc;
mod localization;
mod logging;
mod migration;
mod native;
mod paths;
mod setup;
mod shutdown;
#[cfg(windows)]
mod single_instance;
mod state;
mod storage_transfer;
mod tray;
mod tree;
mod updates;
mod window;

#[cfg(test)]
mod tests;

use std::path::Path;
use std::sync::Arc;

use ms_audio::AudioEngine;
use ms_core::models::Locale;
use ms_core::ports::AudioBackend;
use ms_library::storage::Storage;

use crate::events::ChannelSink;
use crate::shutdown::ExitVerdict;
use crate::state::{App, Core, DeadControl, DeadInput, HotkeyControl, Problem, ProblemKind};
use crate::updates::state::UpdateStateStore;

/// Builds and runs the application. Returns once it exited.
pub fn run() {
    // The first thing of all: a second copy asks the first for its window and exits here,
    // before anything is logged or read.
    #[cfg(windows)]
    single_instance::acquire_lock_or_exit();

    let app_data = paths::app_data().unwrap_or_else(std::env::temp_dir);
    let storage = Storage::new(&app_data);
    if let Err(error) = migration::migrate(&app_data, storage.dir()) {
        native::message_box(&format!(
            "SoundHotkeys could not copy the profile to {}.\n{error}",
            storage.dir().display()
        ));
        return;
    }

    if let Err(error) = migration::normalize_names(storage.dir()) {
        eprintln!("Could not normalize profile names: {error}");
    }

    // The log goes to the profile. Without a place for one, it still reaches the standard
    // error.
    let log_file = paths::log_file();
    if let Some(file) = &log_file {
        if let Some(folder) = file.parent() {
            let _ = std::fs::create_dir_all(folder);
        }
    }
    logging::init(log_file.as_deref().unwrap_or(Path::new("")));
    log::info!("SoundHotkeys {} is starting", env!("CARGO_PKG_VERSION"));

    let profile = state::load_profile(&storage);

    // What could not be read is said before there is a window: in the language of the profile,
    // when its settings could be read, and in the language of the system otherwise.
    // A device that is not found is no problem of a file, even when it names the settings.
    let settings_read = profile.problems.iter().all(|problem| {
        problem.file != storage.settings_path()
            || matches!(problem.kind, ProblemKind::AudioDevicesUnmatched { .. })
    });
    let locale = settings_read.then_some(profile.settings.locale);

    // The audio engine reports what it plays on the channel everything else goes through.
    let (sender, receiver) = std::sync::mpsc::channel();
    let audio: Arc<dyn AudioBackend> =
        Arc::new(AudioEngine::new(Arc::new(ChannelSink(sender.clone()))));

    // The devices it found are the ones the settings are checked against. Without the list
    // nothing is said: the engine reports what is not found when it plays.
    let mut problems = profile.problems;
    match audio.list_output_devices() {
        Ok(devices) => problems.extend(state::check_audio_devices(
            &storage.settings_path(),
            &profile.settings,
            &devices,
        )),
        Err(error) => log::warn!("The output devices are not listed: {error}"),
    }
    tell_problems(&problems, locale);
    // Until the hook is started — for good, if Windows does not take it — the input engine is
    // one without a hook: its recording sessions are the window's to read the keys of.
    let dead_input = Arc::new(DeadInput::new(Arc::new(ChannelSink(sender.clone()))));
    // The update checks and the in-app installation (`updates/`). The state
    // of the completed checks lives in the profile the application already
    // owns; the schedule switches live in the settings.
    let update_store = Arc::new(UpdateStateStore::new(storage.dir()));
    let updates_state = Arc::new(updates::UpdatesState::new());
    let install_state = updates::install::setup_install_state();
    let updates_shutdown = updates::UpdatesShutdown(tokio_util::sync::CancellationToken::new());
    let app = App::new(
        storage,
        profile.settings,
        sender,
        audio,
        dead_input,
        profile.backup_blocked,
    );

    // The keyboard hook. Without it the application goes on all the same: the hotkeys are
    // silent, push to talk is refused, and key recording is left to the window.
    let control: HotkeyControl = match hotkeys::start(&app, &profile.soundboards) {
        Ok((input, control)) => {
            app.set_input(input);
            control
        }
        Err(error) => {
            log::error!(
                "The keyboard hook is not started: there are no hotkeys and no push to talk. {error}"
            );
            Arc::new(DeadControl)
        }
    };

    // What the core thread starts with: the engines are given the settings and the soundboards.
    let core = Core::new(&app, profile.soundboards, profile.playback_state, control);
    app.post(|core| core.start());

    let starting = Arc::clone(&app);
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .manage(crate::state::AppState(app))
        .manage(update_store)
        .manage(updates_state)
        .manage(install_state)
        .manage(updates_shutdown)
        .invoke_handler(commands::all_commands!())
        .setup(move |handle| setup::init(handle, core, receiver))
        .on_window_event(window::on_event)
        .build(tauri::generate_context!())
        .expect("Tauri could not be built")
        .run(move |handle, event| {
            if let tauri::RunEvent::ExitRequested { code, api, .. } = event {
                // Whoever asks for the exit, the engines are stopped first: the tray, the last
                // window, or the system. One that already began goes through. Kept from going
                // through, and nothing stopped for it, is the exit the runtime asks for when
                // the window only left for the tray (`shutdown::exit_requested`).
                match shutdown::exit_requested(&starting, code) {
                    ExitVerdict::Release => {}
                    ExitVerdict::Prevent => api.prevent_exit(),
                    ExitVerdict::Stop => {
                        api.prevent_exit();
                        shutdown::start(handle.clone());
                    }
                }
            }
        });
}

/// What the user reads of output devices of the settings that the machine does not have.
/// Nothing is said of a file: the settings are as they were, until the user picks devices again.
fn unmatched_devices_text(
    missing: &str,
    missing_main: bool,
    missing_secondary: bool,
    language: Locale,
) -> String {
    let russian = matches!(language, Locale::Ru);
    let (which, main, secondary) = match (russian, missing_main, missing_secondary) {
        (true, true, true) => ("основное и второе", true, true),
        (true, true, false) => ("основное", true, false),
        (true, false, true) => ("второе", false, true),
        (false, true, true) => ("the main and the secondary", true, true),
        (false, true, false) => ("the main one", true, false),
        (false, false, true) => ("the secondary one", false, true),
        // The problem is only made when a device is missing.
        _ => return String::new(),
    };
    let mut text = if russian {
        format!(
            "SoundHotkeys: сохранённые устройства вывода ({which}) не найдены, например после переноса профиля из Electron или смены оборудования."
        )
    } else {
        format!(
            "SoundHotkeys: the saved audio output devices ({which}) were not found, for example after migrating from Electron or changing hardware."
        )
    };
    if main {
        text.push_str(if russian {
            "\n\nОсновной вывод переключён на системный по умолчанию."
        } else {
            "\n\nThe main output falls back to the system default."
        });
    }
    if secondary {
        text.push_str(if russian {
            "\n\nВторой вывод пропущен: звуки идут только на основной."
        } else {
            "\n\nThe secondary output is skipped: sounds play on the main one only."
        });
    }
    text.push_str(if russian {
        "\n\nЗаново выберите устройства вывода в настройках.\n\n"
    } else {
        "\n\nPlease select the output devices again in Settings.\n\n"
    });
    text.push_str(missing);
    text
}

/// Says what could not be dealt with of the profile, in a message box: there is no window yet.
/// The language is the one of the profile, or the system's when the settings are among the
/// files.
fn tell_problems(problems: &[Problem], locale: Option<Locale>) {
    let language = locale.unwrap_or_else(|| {
        if native::system_speaks_russian() {
            Locale::Ru
        } else {
            Locale::En
        }
    });
    for problem in problems {
        native::message_box(&problem_text(problem, language));
    }
}

/// What the user reads of one problem.
fn problem_text(problem: &Problem, language: Locale) -> String {
    if let ProblemKind::AudioDevicesUnmatched {
        missing_main,
        missing_secondary,
    } = &problem.kind
    {
        return unmatched_devices_text(
            problem.error.as_str(),
            *missing_main,
            *missing_secondary,
            language,
        );
    }
    let file = problem.file.display();
    let russian = matches!(language, Locale::Ru);
    let lead = match (&problem.kind, russian) {
        (ProblemKind::Unreadable { .. }, false) => {
            "SoundHotkeys could not read a file of its profile, and starts without what it held."
        }
        (ProblemKind::Unreadable { .. }, true) => {
            "SoundHotkeys не удалось прочитать файл профиля, и приложение запускается без того, что в нём было."
        }
        (ProblemKind::Unwritten, false) => {
            "SoundHotkeys could not save a file of its profile after bringing it up to date. It is tried again on the next start."
        }
        (ProblemKind::Unwritten, true) => {
            "SoundHotkeys не удалось сохранить файл профиля после обновления до текущей версии. Это будет повторено при следующем запуске."
        }
        (ProblemKind::BackupFailed { backup }, false) => {
            return format!(
                "SoundHotkeys could not back up a file of its profile before migrating it, so the original files were left untouched and saving is disabled.\n\n{}\n{}\n\n{}\n\nNothing is saved until that path is cleared: remove or rename it, then start the application again.",
                problem.file.display(),
                problem.error,
                backup.display()
            );
        }
        (ProblemKind::BackupFailed { backup }, true) => {
            return format!(
                "SoundHotkeys не удалось создать резервную копию файла профиля перед миграцией, поэтому исходные файлы остались без изменений, а сохранение отключено.\n\n{}\n{}\n\n{}\n\nНичего не сохраняется, пока этот путь не будет освобождён: удалите или переименуйте его и запустите приложение снова.",
                problem.file.display(),
                problem.error,
                backup.display()
            );
        }
        // Told before, by `unmatched_devices_text`.
        (ProblemKind::AudioDevicesUnmatched { .. }, _) => unreachable!(),
    };
    let kept = if russian {
        "Файл остался без изменений."
    } else {
        "The file is as it was."
    };
    let mut text = format!("{lead}\n\n{file}\n{}\n\n{kept}", problem.error);
    if let ProblemKind::Unreadable {
        backup: Some(backup),
    } = &problem.kind
    {
        if russian {
            text.push_str(&format!("\nЕго копия сохранена как {}.", backup.display()));
        } else {
            text.push_str(&format!("\nA copy of it is saved as {}.", backup.display()));
        }
    }
    text
}
