//! The tray: the icon that says whether the hotkeys are on, the quick actions, and the way
//! back to the window.
//!
//! As in the tray of the fork (`trayManager.ts`): an item for every quick action, the ones that
//! toggle with a mark, then "Show" and "Close"; a click on the icon shows the window; and while
//! the hotkeys are off the icon is the dot. The names of the actions are the messages of the
//! window, in the language of the settings.

use std::sync::{Arc, Mutex, PoisonError};

use image::imageops::FilterType;
use ms_core::models::{ActionName, Locale, SettingsData};
use tauri::image::Image;
use tauri::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager, Wry};

use crate::localization::message;
use crate::shutdown;
use crate::state::AppState;
use crate::window;

/// The id of the tray.
const TRAY_ID: &str = "main";

const APP_NAME: &str = "SoundHotkeys";
const KEYBINDS_OFF: &str = "SoundHotkeys (Keybinds disabled)";

/// The last two items of the menu. The fork said them in English to everyone, and the
/// catalogs have no message for the first.
const SHOW: &str = "show";
const QUIT: &str = "quit";

/// The size Windows shows a tray icon at.
const TRAY_SIZE: u32 = 32;

const WHITE_ICON: &[u8] = include_bytes!("../icons/tray_white.png");
const DOT_ICON: &[u8] = include_bytes!("../icons/tray_dot.png");

/// The message that names the action in the window.
fn message_key(action: ActionName) -> &'static str {
    match action {
        ActionName::StopSounds => "quickActions.stopSounds",
        ActionName::PlayRandomSound => "quickActions.playRandomSound",
        ActionName::ToggleKeybinds => "quickActions.keybinds",
        ActionName::ToggleSoundOverlap => "quickActions.overlapSounds",
        ActionName::ToggleSoundLooping => "quickActions.loopSounds",
    }
}

/// The menu items and the icons, to bring the tray in line with the settings.
struct Items {
    /// The actions that start and stop sounds.
    plain: [(ActionName, MenuItem<Wry>); 2],
    /// The actions that toggle, each with its mark.
    toggles: [(ActionName, CheckMenuItem<Wry>); 3],
    white: Image<'static>,
    dot: Image<'static>,
    /// The language the items are said in.
    language: Mutex<Locale>,
}

/// What Tauri manages of the tray, besides the icon it keeps itself.
pub struct TrayState(Arc<Items>);

/// The icon at the size of the tray: the file is 256 pixels, which is too much for what is
/// shown of it. Decoded once, as `app-tts-v2` does it.
fn tray_icon(bytes: &[u8]) -> Result<Image<'static>, Box<dyn std::error::Error>> {
    let decoded = image::load_from_memory(bytes)?.to_rgba8();
    let resized = image::imageops::resize(&decoded, TRAY_SIZE, TRAY_SIZE, FilterType::Lanczos3);
    Ok(Image::new_owned(resized.into_raw(), TRAY_SIZE, TRAY_SIZE))
}

/// Makes the tray. Runs on the thread of the event loop, where the menu items are made too.
pub fn create(handle: &AppHandle) -> Result<(), Box<dyn std::error::Error>> {
    let settings = handle.state::<AppState>().0.settings();
    let language = settings.locale;
    let item = |action: ActionName| message(language.as_str(), message_key(action)).to_owned();

    let stop_sounds = MenuItem::with_id(
        handle,
        ActionName::StopSounds.as_str(),
        item(ActionName::StopSounds),
        true,
        None::<&str>,
    )?;
    let random_sound = MenuItem::with_id(
        handle,
        ActionName::PlayRandomSound.as_str(),
        item(ActionName::PlayRandomSound),
        true,
        None::<&str>,
    )?;
    let keybinds = CheckMenuItem::with_id(
        handle,
        ActionName::ToggleKeybinds.as_str(),
        item(ActionName::ToggleKeybinds),
        true,
        false,
        None::<&str>,
    )?;
    let overlap = CheckMenuItem::with_id(
        handle,
        ActionName::ToggleSoundOverlap.as_str(),
        item(ActionName::ToggleSoundOverlap),
        true,
        false,
        None::<&str>,
    )?;
    let looping = CheckMenuItem::with_id(
        handle,
        ActionName::ToggleSoundLooping.as_str(),
        item(ActionName::ToggleSoundLooping),
        true,
        false,
        None::<&str>,
    )?;
    let separator = PredefinedMenuItem::separator(handle)?;
    let show = MenuItem::with_id(handle, SHOW, "Show", true, None::<&str>)?;
    let quit = MenuItem::with_id(handle, QUIT, "Close", true, None::<&str>)?;
    let menu = Menu::with_items(
        handle,
        &[
            &stop_sounds,
            &random_sound,
            &keybinds,
            &overlap,
            &looping,
            &separator,
            &show,
            &quit,
        ],
    )?;

    TrayIconBuilder::with_id(TRAY_ID)
        .icon(tray_icon(WHITE_ICON)?)
        .tooltip(APP_NAME)
        .show_menu_on_left_click(false)
        .menu(&menu)
        .on_menu_event(|tray, event| on_menu(tray.app_handle(), event.id.as_ref()))
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                window::show(tray.app_handle());
            }
        })
        .build(handle)?;

    handle.manage(TrayState(Arc::new(Items {
        plain: [
            (ActionName::StopSounds, stop_sounds),
            (ActionName::PlayRandomSound, random_sound),
        ],
        toggles: [
            (ActionName::ToggleKeybinds, keybinds),
            (ActionName::ToggleSoundOverlap, overlap),
            (ActionName::ToggleSoundLooping, looping),
        ],
        white: tray_icon(WHITE_ICON)?,
        dot: tray_icon(DOT_ICON)?,
        language: Mutex::new(language),
    })));
    update(handle, &settings);
    log::info!("The tray is made");
    Ok(())
}

/// Brings the tray in line with the settings: the icon, the tooltip, the marks, and the
/// language. Called wherever the settings changed, on the thread of the core.
pub fn update(handle: &AppHandle, settings: &SettingsData) {
    let (Some(state), Some(tray)) = (handle.try_state::<TrayState>(), handle.tray_by_id(TRAY_ID))
    else {
        return;
    };
    let items = &state.0;
    let keybinds = settings.action_is_on(ActionName::ToggleKeybinds);

    // The icon says whether the hotkeys are on: with the dot, they are not.
    let icon = if keybinds {
        items.white.clone()
    } else {
        items.dot.clone()
    };
    if let Err(error) = tray.set_icon(Some(icon)) {
        log::warn!("The icon of the tray could not be set: {error}");
    }
    if let Err(error) = tray.set_tooltip(Some(if keybinds { APP_NAME } else { KEYBINDS_OFF })) {
        log::warn!("The tooltip of the tray could not be set: {error}");
    }
    for (action, item) in &items.toggles {
        if let Err(error) = item.set_checked(settings.action_is_on(*action)) {
            log::warn!("The mark of the tray could not be set: {error}");
        }
    }
    retranslate(items, settings.locale);
}

/// Says the items in the language of the settings, when it is not the one they are in.
fn retranslate(items: &Items, locale: Locale) {
    let mut current = items
        .language
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    if *current == locale {
        return;
    }
    *current = locale;
    let say = |action: ActionName| message(locale.as_str(), message_key(action));
    for (action, item) in &items.plain {
        let _ = item.set_text(say(*action));
    }
    for (action, item) in &items.toggles {
        let _ = item.set_text(say(*action));
    }
}

fn on_menu(handle: &AppHandle, id: &str) {
    match id {
        SHOW => window::show(handle),
        QUIT => shutdown::start(handle.clone()),
        // A quick action, under the name it has in the settings. It asks softly, as a hotkey
        // does: what cannot play is not thrown at the user.
        other => {
            let Some(action) = ActionName::ALL
                .into_iter()
                .find(|action| action.as_str() == other)
            else {
                return;
            };
            handle.state::<AppState>().0.post(move |core| {
                let _ = core.run_quick_action(action, true);
            });
        }
    }
}
