//! The commands of the window: one function per command of `src/transport/commands.ts`, by
//! the same name and with the same arguments.
//!
//! A command that has to wait for the core of the application is `async` and goes through
//! [`on_core`]: it runs on the thread pool of the runtime, and the core thread does the work.
//! A command the window does not await (`fire`) only puts the work on the channel.

/// Every command the backend registers, for `tauri::Builder::invoke_handler`. A test holds the
/// list against `commands.ts`: a command on one side and not on the other does not build.
/// The `updates` commands are registered before the window names them (the stage 3 of the
/// updates road map), and are held apart in `ipc.rs` until then.
macro_rules! all_commands {
    () => {
        tauri::generate_handler![
            $crate::commands::audio::list_output_devices,
            $crate::commands::audio::play,
            $crate::commands::audio::seek,
            $crate::commands::audio::stop,
            $crate::commands::audio::stop_all,
            $crate::commands::audio::update_device_volume,
            $crate::commands::bootstrap::check_update,
            $crate::commands::bootstrap::close_main_window,
            $crate::commands::bootstrap::flag_changelog_viewed,
            $crate::commands::bootstrap::flush_completed,
            $crate::commands::bootstrap::get_initial_content,
            $crate::commands::bootstrap::get_localization,
            $crate::commands::bootstrap::get_news_html,
            $crate::commands::bootstrap::get_version,
            $crate::commands::bootstrap::install_update,
            $crate::commands::bootstrap::quit_app,
            $crate::commands::bootstrap::should_show_changelog,
            $crate::commands::dialogs::browse_folder,
            $crate::commands::dialogs::browse_sounds,
            $crate::commands::dialogs::get_default_move_path,
            $crate::commands::dialogs::get_name_from_path,
            $crate::commands::dialogs::open_feedback,
            $crate::commands::dialogs::open_repo,
            $crate::commands::dialogs::parse_path,
            $crate::commands::dialogs::reveal_in_explorer,
            $crate::commands::input::set_text_input_active,
            $crate::commands::input::start_key_recording_session,
            $crate::commands::input::stop_key_recording_session,
            $crate::commands::library::add_soundboard,
            $crate::commands::library::add_sounds,
            $crate::commands::library::cancel_unfinished_import,
            $crate::commands::library::copy_or_move_playable,
            $crate::commands::library::create_empty_group,
            $crate::commands::library::create_group,
            $crate::commands::library::delete_playable,
            $crate::commands::library::delete_soundboard,
            $crate::commands::library::edit_playable,
            $crate::commands::library::edit_soundboard,
            $crate::commands::library::get_container_items,
            $crate::commands::library::get_container_names,
            $crate::commands::library::get_current_soundboard,
            $crate::commands::library::get_initial_soundboard_index,
            $crate::commands::library::get_new_soundboard,
            $crate::commands::library::get_playable,
            $crate::commands::library::get_playable_root,
            $crate::commands::library::get_sound_data_from_paths,
            $crate::commands::library::get_soundboard,
            $crate::commands::library::get_soundboards,
            $crate::commands::library::get_unfinished_imports,
            $crate::commands::library::get_valid_sound_paths,
            $crate::commands::library::move_soundboard,
            $crate::commands::library::reset_group_progress,
            $crate::commands::library::save_soundboards,
            $crate::commands::library::set_current_soundboard,
            $crate::commands::library::sort_soundboard,
            $crate::commands::library::ungroup_group,
            $crate::commands::settings::execute_quick_action,
            $crate::commands::settings::get_settings,
            $crate::commands::settings::save_settings,
            $crate::commands::settings::set_main_device,
            $crate::commands::settings::set_secondary_device,
            $crate::commands::storage::get_storage_info,
            $crate::commands::storage::open_config_folder,
            $crate::commands::storage::open_sounds_folder,
            $crate::commands::storage::prepare_sounds_transfer,
            $crate::commands::storage::transfer_sounds,
            $crate::commands::updates::updates_get_status,
            $crate::commands::updates::updates_check_now,
            $crate::commands::updates::updates_set_schedule,
            $crate::commands::updates::updates_dismiss,
            $crate::commands::updates::updates_install_start,
            $crate::commands::updates::updates_install_cancel,
            $crate::commands::dialogs::open_release,
        ]
    };
}
pub(crate) use all_commands;

pub mod audio;
pub mod bootstrap;
pub mod dialogs;
pub mod input;
pub mod library;
pub mod settings;
pub mod storage;
pub mod updates;

use std::sync::Arc;

use tauri::async_runtime::spawn_blocking;

use crate::ipc::CommandError;
use crate::state::{App, Core};

/// Has the core thread run `work` for a command that awaits it, and brings back its answer
/// without keeping a thread of the runtime busy while it waits.
pub(crate) async fn on_core<T: Send + 'static>(
    app: &Arc<App>,
    work: impl FnOnce(&mut Core) -> T + Send + 'static,
) -> Result<T, CommandError> {
    let app = Arc::clone(app);
    match spawn_blocking(move || app.request(work)).await {
        Ok(answer) => answer,
        Err(error) => Err(CommandError::unknown(format!(
            "the answer of the core was lost: {error}"
        ))),
    }
}

/// The same for work that can fail on the core thread: its failure is the error of the command.
pub(crate) async fn on_core_result<T, E>(
    app: &Arc<App>,
    work: impl FnOnce(&mut Core) -> Result<T, E> + Send + 'static,
) -> Result<T, CommandError>
where
    T: Send + 'static,
    E: Into<CommandError> + Send + 'static,
{
    on_core(app, move |core| work(core).map_err(Into::into)).await?
}

/// Has the thread pool of the runtime run the work of a command that asks the system — the
/// file manager, the browser — which takes as long as the system pleases: a sleeping drive or
/// a waiting program holds up a thread of the pool, and not the thread of the event loop.
/// `Err` when the thread that ran the work was lost: the application is exiting.
pub(crate) async fn on_blocking<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
) -> Result<T, CommandError> {
    match spawn_blocking(work).await {
        Ok(answer) => Ok(answer),
        Err(error) => Err(CommandError::unknown(format!(
            "the thread that ran the work was lost: {error}"
        ))),
    }
}
