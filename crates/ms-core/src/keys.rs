//! Keycodes: the numbers saved in the hotkeys, and the Win32 keys they stand for.
//!
//! The fork records hotkeys with `uiohook` and keeps its keycodes in `Soundboards.json` and
//! `Settings.json` (`keys`, `pttKeys`, `quickActionKeys`). A Windows hook works with virtual-key
//! codes instead, so a stored keycode has to be translated before it can be compared with what
//! is pressed or sent as push to talk. [`by_code`] does that for every keycode the fork can
//! save, which come in three families that the fork lists side by side in
//! `src/shared/keys.ts`:
//!
//! * the common `uiohook` codes (`29` Ctrl, `57` Space, `59` F1), used on every platform;
//! * the PC/AT scan codes of the first `libuiohook` versions on Windows (`199` Home, `219`
//!   Win, `156` Numpad Enter);
//! * the codes of `libuiohook` 1.1 and later for the keys the first family lacks: `0x0E..`
//!   (`3655` Home, `3639` Print Screen), `0xE0..` for the media and browser keys (`57378`
//!   Play/Pause), and `0xEE00 | numpad key` for the numpad keys with Num Lock off (`60999` is
//!   numpad 7 acting as Home).
//!
//! The families are one key seen three ways: `199`, `3655` and `60999` are all `VK_HOME`. A
//! hotkey is best compared in virtual-key codes, which makes a binding saved by any version
//! match the key whatever the version wrote down.

/// The `uiohook` keycode of a key and the Win32 key it stands for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyDef {
    /// The keycode as `uiohook` reports it and as the fork saves it.
    pub code: u32,
    /// What the fork shows for the keycode (`src/shared/keys.ts`).
    pub name: &'static str,
    /// The virtual-key code of the key: what `KBDLLHOOKSTRUCT::vkCode` reports when it is
    /// pressed and what `INPUT.ki.wVk` takes to synthesize it.
    pub vk: u32,
    /// The key has an E0-prefixed scan code: the hook reports it with `LLKHF_EXTENDED` and
    /// `SendInput` needs `KEYEVENTF_EXTENDEDKEY` for it.
    pub extended: bool,
}

/// Every row of the table.
pub fn all() -> &'static [KeyDef] {
    TABLE
}

/// The key a saved keycode stands for; `None` for a keycode that is not one (`0`, which
/// `uiohook` reports when it cannot translate a key, and anything unknown).
pub fn by_code(code: u32) -> Option<&'static KeyDef> {
    TABLE.iter().find(|key| key.code == code)
}

/// The keycode `uiohook` reports for a key, from what the hook sees of it. A key that comes in
/// more than one family resolves to the code the current `libuiohook` reports, and the
/// extended flag only decides between two codes of the same virtual-key code (Return against
/// Numpad Enter, Home against numpad Home): some keyboards report it for keys that do not
/// have it, and it must not turn a hotkey off.
pub fn by_vk(vk: u32, extended: bool) -> Option<&'static KeyDef> {
    // WH_KEYBOARD_LL reports left/right modifier VKs (0xA0..0xA5), whereas the
    // libuiohook table uses the generic VK_SHIFT / VK_CONTROL / VK_MENU.
    if vk == 0xA1 {
        return by_code(54); // VK_RSHIFT -> Right Shift
    }
    let (vk, extended) = match vk {
        0xA0 => (vk::VK_SHIFT, false),   // VK_LSHIFT
        0xA2 => (vk::VK_CONTROL, false), // VK_LCONTROL
        0xA3 => (vk::VK_CONTROL, true),  // VK_RCONTROL
        0xA4 => (vk::VK_MENU, false),    // VK_LMENU
        0xA5 => (vk::VK_MENU, true),     // VK_RMENU
        _ => (vk, extended),
    };
    TABLE
        .iter()
        .find(|key| key.vk == vk && key.extended == extended)
        .or_else(|| TABLE.iter().find(|key| key.vk == vk))
}

/// The other self of a key of the numeric keypad: the key with Num Lock on, and the same key
/// acting as a navigation key with it off. A key that is held while Num Lock is toggled comes
/// up under the other code, whichever way the lock went. `None` for every other key: the
/// dedicated navigation keys are keys of their own.
pub fn numpad_twin(code: u32) -> Option<u32> {
    NUMPAD_TWINS.iter().find_map(|&(locked, unlocked)| {
        if locked == code {
            Some(unlocked)
        } else if unlocked == code {
            Some(locked)
        } else {
            None
        }
    })
}

/// What the fork shows for a keycode: `"?"` when it is not known (`Keys.getKeyName`).
pub fn key_name(code: u32) -> &'static str {
    by_code(code).map_or("?", |key| key.name)
}

/// Whether the virtual-key code is one of the function keys F1–F24 (`0x70..=0x87`, one run in
/// `WinUser.h`). A function key types nothing, so a text field of the window takes no more
/// claim on it than the hotkeys do: while a field has the focus, it and its combinations
/// still set the hotkeys off.
pub fn is_f_key_vk(vk: u32) -> bool {
    (VK_F1..=VK_F24).contains(&vk)
}

/// [`is_f_key_vk`] for a saved keycode; a keycode that is not a key is no function key.
pub fn is_f_key(code: u32) -> bool {
    by_code(code).is_some_and(|key| is_f_key_vk(key.vk))
}

/// Win32 virtual-key codes (`WinUser.h`) of the keys in the table. `VK_A` to `VK_Z` and `VK_0`
/// to `VK_9` are the character codes themselves.
pub mod vk {
    pub const VK_BACK: u32 = 0x08;
    pub const VK_TAB: u32 = 0x09;
    pub const VK_CLEAR: u32 = 0x0C;
    pub const VK_RETURN: u32 = 0x0D;
    pub const VK_SHIFT: u32 = 0x10;
    pub const VK_CONTROL: u32 = 0x11;
    pub const VK_MENU: u32 = 0x12;
    pub const VK_PAUSE: u32 = 0x13;
    pub const VK_CAPITAL: u32 = 0x14;
    pub const VK_KANA: u32 = 0x15;
    pub const VK_KANJI: u32 = 0x19;
    pub const VK_ESCAPE: u32 = 0x1B;
    pub const VK_SPACE: u32 = 0x20;
    pub const VK_PRIOR: u32 = 0x21;
    pub const VK_NEXT: u32 = 0x22;
    pub const VK_END: u32 = 0x23;
    pub const VK_HOME: u32 = 0x24;
    pub const VK_LEFT: u32 = 0x25;
    pub const VK_UP: u32 = 0x26;
    pub const VK_RIGHT: u32 = 0x27;
    pub const VK_DOWN: u32 = 0x28;
    pub const VK_SNAPSHOT: u32 = 0x2C;
    pub const VK_INSERT: u32 = 0x2D;
    pub const VK_DELETE: u32 = 0x2E;
    pub const VK_LWIN: u32 = 0x5B;
    pub const VK_RWIN: u32 = 0x5C;
    pub const VK_APPS: u32 = 0x5D;
    pub const VK_NUMPAD0: u32 = 0x60;
    pub const VK_NUMPAD1: u32 = 0x61;
    pub const VK_NUMPAD2: u32 = 0x62;
    pub const VK_NUMPAD3: u32 = 0x63;
    pub const VK_NUMPAD4: u32 = 0x64;
    pub const VK_NUMPAD5: u32 = 0x65;
    pub const VK_NUMPAD6: u32 = 0x66;
    pub const VK_NUMPAD7: u32 = 0x67;
    pub const VK_NUMPAD8: u32 = 0x68;
    pub const VK_NUMPAD9: u32 = 0x69;
    pub const VK_MULTIPLY: u32 = 0x6A;
    pub const VK_ADD: u32 = 0x6B;
    pub const VK_SUBTRACT: u32 = 0x6D;
    pub const VK_DECIMAL: u32 = 0x6E;
    pub const VK_DIVIDE: u32 = 0x6F;
    pub const VK_F1: u32 = 0x70;
    pub const VK_F2: u32 = 0x71;
    pub const VK_F3: u32 = 0x72;
    pub const VK_F4: u32 = 0x73;
    pub const VK_F5: u32 = 0x74;
    pub const VK_F6: u32 = 0x75;
    pub const VK_F7: u32 = 0x76;
    pub const VK_F8: u32 = 0x77;
    pub const VK_F9: u32 = 0x78;
    pub const VK_F10: u32 = 0x79;
    pub const VK_F11: u32 = 0x7A;
    pub const VK_F12: u32 = 0x7B;
    pub const VK_F13: u32 = 0x7C;
    pub const VK_F14: u32 = 0x7D;
    pub const VK_F15: u32 = 0x7E;
    pub const VK_F16: u32 = 0x7F;
    pub const VK_F17: u32 = 0x80;
    pub const VK_F18: u32 = 0x81;
    pub const VK_F19: u32 = 0x82;
    pub const VK_F20: u32 = 0x83;
    pub const VK_F21: u32 = 0x84;
    pub const VK_F22: u32 = 0x85;
    pub const VK_F23: u32 = 0x86;
    pub const VK_F24: u32 = 0x87;
    pub const VK_NUMLOCK: u32 = 0x90;
    pub const VK_SCROLL: u32 = 0x91;
    pub const VK_BROWSER_BACK: u32 = 0xA6;
    pub const VK_BROWSER_FORWARD: u32 = 0xA7;
    pub const VK_BROWSER_REFRESH: u32 = 0xA8;
    pub const VK_BROWSER_STOP: u32 = 0xA9;
    pub const VK_BROWSER_SEARCH: u32 = 0xAA;
    pub const VK_BROWSER_FAVORITES: u32 = 0xAB;
    pub const VK_BROWSER_HOME: u32 = 0xAC;
    pub const VK_VOLUME_MUTE: u32 = 0xAD;
    pub const VK_VOLUME_DOWN: u32 = 0xAE;
    pub const VK_VOLUME_UP: u32 = 0xAF;
    pub const VK_MEDIA_NEXT_TRACK: u32 = 0xB0;
    pub const VK_MEDIA_PREV_TRACK: u32 = 0xB1;
    pub const VK_MEDIA_STOP: u32 = 0xB2;
    pub const VK_MEDIA_PLAY_PAUSE: u32 = 0xB3;
    pub const VK_LAUNCH_MEDIA_SELECT: u32 = 0xB5;
    pub const VK_LAUNCH_APP1: u32 = 0xB6;
    pub const VK_LAUNCH_APP2: u32 = 0xB7;
    pub const VK_OEM_1: u32 = 0xBA;
    pub const VK_OEM_PLUS: u32 = 0xBB;
    pub const VK_OEM_COMMA: u32 = 0xBC;
    pub const VK_OEM_MINUS: u32 = 0xBD;
    pub const VK_OEM_PERIOD: u32 = 0xBE;
    pub const VK_OEM_2: u32 = 0xBF;
    pub const VK_OEM_3: u32 = 0xC0;
    pub const VK_OEM_4: u32 = 0xDB;
    pub const VK_OEM_5: u32 = 0xDC;
    pub const VK_OEM_6: u32 = 0xDD;
    pub const VK_OEM_7: u32 = 0xDE;
    pub const VK_OEM_8: u32 = 0xDF;
    pub const VK_OEM_102: u32 = 0xE2;
}

use vk::*;

const fn key(code: u32, name: &'static str, vk: u32, extended: bool) -> KeyDef {
    KeyDef {
        code,
        name,
        vk,
        extended,
    }
}

/// The table. Where a key has several codes, the one the current `libuiohook` reports on
/// Windows comes first: [`by_vk`] returns it.
///
/// `keys.ts` names the numpad navigation keys of the third family and their dedicated keys the
/// other way round (`3666` is shown as "Numpad Ins" and `61010` as "Ins", while `libuiohook`
/// reports `3666` for the Ins key and `61010` for numpad 0 with Num Lock off). The names are
/// kept as the fork shows them; the virtual-key codes follow `libuiohook`.
static TABLE: &[KeyDef] = &[
    // Escape and function keys.
    key(1, "ESC", VK_ESCAPE, false),
    key(59, "F1", VK_F1, false),
    key(60, "F2", VK_F2, false),
    key(61, "F3", VK_F3, false),
    key(62, "F4", VK_F4, false),
    key(63, "F5", VK_F5, false),
    key(64, "F6", VK_F6, false),
    key(65, "F7", VK_F7, false),
    key(66, "F8", VK_F8, false),
    key(67, "F9", VK_F9, false),
    key(68, "F10", VK_F10, false),
    key(87, "F11", VK_F11, false),
    key(88, "F12", VK_F12, false),
    // Not in keys.ts: the hook reports them, the fork shows "?".
    key(91, "F13", VK_F13, false),
    key(92, "F14", VK_F14, false),
    key(93, "F15", VK_F15, false),
    key(99, "F16", VK_F16, false),
    key(100, "F17", VK_F17, false),
    key(101, "F18", VK_F18, false),
    key(102, "F19", VK_F19, false),
    key(103, "F20", VK_F20, false),
    key(104, "F21", VK_F21, false),
    key(105, "F22", VK_F22, false),
    key(106, "F23", VK_F23, false),
    key(107, "F24", VK_F24, false),
    // Print Screen, Scroll Lock, Pause.
    key(3639, "PrintScrn", VK_SNAPSHOT, true),
    key(183, "Prt Sc", VK_SNAPSHOT, true),
    key(70, "Scr Lock", VK_SCROLL, false),
    key(3653, "Break", VK_PAUSE, false),
    key(197, "Pause", VK_PAUSE, false),
    // The row above Tab.
    key(41, "`", VK_OEM_3, false),
    key(2, "1", b'1' as u32, false),
    key(3, "2", b'2' as u32, false),
    key(4, "3", b'3' as u32, false),
    key(5, "4", b'4' as u32, false),
    key(6, "5", b'5' as u32, false),
    key(7, "6", b'6' as u32, false),
    key(8, "7", b'7' as u32, false),
    key(9, "8", b'8' as u32, false),
    key(10, "9", b'9' as u32, false),
    key(11, "0", b'0' as u32, false),
    key(12, "-", VK_OEM_MINUS, false),
    key(13, "=", VK_OEM_PLUS, false),
    key(14, "Backspace", VK_BACK, false),
    key(15, "Tab", VK_TAB, false),
    key(58, "Caps Lock", VK_CAPITAL, false),
    // Letters.
    key(16, "Q", b'Q' as u32, false),
    key(17, "W", b'W' as u32, false),
    key(18, "E", b'E' as u32, false),
    key(19, "R", b'R' as u32, false),
    key(20, "T", b'T' as u32, false),
    key(21, "Y", b'Y' as u32, false),
    key(22, "U", b'U' as u32, false),
    key(23, "I", b'I' as u32, false),
    key(24, "O", b'O' as u32, false),
    key(25, "P", b'P' as u32, false),
    key(30, "A", b'A' as u32, false),
    key(31, "S", b'S' as u32, false),
    key(32, "D", b'D' as u32, false),
    key(33, "F", b'F' as u32, false),
    key(34, "G", b'G' as u32, false),
    key(35, "H", b'H' as u32, false),
    key(36, "J", b'J' as u32, false),
    key(37, "K", b'K' as u32, false),
    key(38, "L", b'L' as u32, false),
    key(44, "Z", b'Z' as u32, false),
    key(45, "X", b'X' as u32, false),
    key(46, "C", b'C' as u32, false),
    key(47, "V", b'V' as u32, false),
    key(48, "B", b'B' as u32, false),
    key(49, "N", b'N' as u32, false),
    key(50, "M", b'M' as u32, false),
    // The rest of the main block.
    key(26, "[", VK_OEM_4, false),
    key(27, "]", VK_OEM_6, false),
    key(28, "Return", VK_RETURN, false),
    key(39, ";", VK_OEM_1, false),
    key(40, "'", VK_OEM_7, false),
    key(51, ",", VK_OEM_COMMA, false),
    key(52, ".", VK_OEM_PERIOD, false),
    key(53, "/", VK_OEM_2, false),
    key(43, "\\", VK_OEM_5, false),
    key(57, "Space", VK_SPACE, false),
    // The `<>` or backslash key next to Left Shift on 102-key layouts.
    key(3654, "International", VK_OEM_102, false),
    key(86, "International", VK_OEM_102, false),
    // Not in keys.ts: layout-specific keys.
    key(125, "Yen", VK_OEM_8, false),
    key(112, "Kana", VK_KANA, false),
    key(121, "Kanji", VK_KANJI, false),
    // Modifiers. The hook reports both Shift keys, and both Control or Alt keys, as one
    // virtual-key code: the left and the right key share a row for Shift, and the extended
    // flag is what tells the right one for Control and Alt.
    key(42, "Shift", VK_SHIFT, false),
    key(54, "Right Shift", VK_SHIFT, false),
    key(29, "Ctrl", VK_CONTROL, false),
    key(3613, "Right Control", VK_CONTROL, true),
    key(157, "Right Ctrl", VK_CONTROL, true),
    key(56, "Alt", VK_MENU, false),
    key(3640, "Right Alt", VK_MENU, true),
    key(184, "Right Alt", VK_MENU, true),
    key(3675, "OS", VK_LWIN, true),
    key(219, "OS", VK_LWIN, true),
    // Not in keys.ts: the right Windows key, which keys.ts shows as "?".
    key(3676, "Right OS", VK_RWIN, true),
    key(220, "Right OS", VK_RWIN, true),
    // 3677 is VC_CONTEXT_MENU in libuiohook: keys.ts labels it "Right Meta", but the hook
    // reports it for the Menu key.
    key(3677, "Right Meta", VK_APPS, true),
    key(221, "Menu", VK_APPS, true),
    // Navigation keys, then the numpad keys with Num Lock off (the same virtual-key codes
    // without the extended flag).
    key(3655, "Numpad Home", VK_HOME, true),
    key(199, "Home", VK_HOME, true),
    key(60999, "Home", VK_HOME, false),
    key(3663, "Numpad End", VK_END, true),
    key(207, "End", VK_END, true),
    key(61007, "End", VK_END, false),
    key(3657, "Numpad PgUp", VK_PRIOR, true),
    key(201, "PgUp", VK_PRIOR, true),
    key(61001, "PgUp", VK_PRIOR, false),
    key(3665, "Numpad PgDn", VK_NEXT, true),
    key(209, "PgDn", VK_NEXT, true),
    key(61009, "PgDn", VK_NEXT, false),
    key(3666, "Numpad Ins", VK_INSERT, true),
    key(210, "Insert", VK_INSERT, true),
    key(61010, "Ins", VK_INSERT, false),
    key(3667, "Numpad Del", VK_DELETE, true),
    key(211, "Delete", VK_DELETE, true),
    key(61011, "Del", VK_DELETE, false),
    key(57416, "Numpad Up", VK_UP, true),
    key(200, "Cursor Up", VK_UP, true),
    key(61000, "Up", VK_UP, false),
    key(57419, "Numpad Left", VK_LEFT, true),
    key(203, "Cursor Left", VK_LEFT, true),
    key(61003, "Left", VK_LEFT, false),
    key(57421, "Numpad Right", VK_RIGHT, true),
    key(205, "Cursor Right", VK_RIGHT, true),
    key(61005, "Right", VK_RIGHT, false),
    key(57424, "Numpad Down", VK_DOWN, true),
    key(208, "Cursor Down", VK_DOWN, true),
    key(61008, "Down", VK_DOWN, false),
    // Numpad with Num Lock on, and numpad 5 with it off.
    key(69, "Num Lock", VK_NUMLOCK, false),
    key(3637, "Numpad /", VK_DIVIDE, true),
    key(181, "Numpad /", VK_DIVIDE, true),
    key(55, "Numpad *", VK_MULTIPLY, false),
    key(74, "Numpad -", VK_SUBTRACT, false),
    key(78, "Numpad +", VK_ADD, false),
    key(3612, "Numpad Enter", VK_RETURN, true),
    key(156, "Numpad Enter", VK_RETURN, true),
    key(57420, "Numpad Mid", VK_CLEAR, false),
    key(71, "Numpad 7", VK_NUMPAD7, false),
    key(72, "Numpad 8", VK_NUMPAD8, false),
    key(73, "Numpad 9", VK_NUMPAD9, false),
    key(75, "Numpad 4", VK_NUMPAD4, false),
    key(76, "Numpad 5", VK_NUMPAD5, false),
    key(77, "Numpad 6", VK_NUMPAD6, false),
    key(79, "Numpad 1", VK_NUMPAD1, false),
    key(80, "Numpad 2", VK_NUMPAD2, false),
    key(81, "Numpad 3", VK_NUMPAD3, false),
    key(82, "Numpad 0", VK_NUMPAD0, false),
    key(83, "Numpad .", VK_DECIMAL, false),
    // Media, browser and launcher keys.
    key(57394, "Homepage", VK_BROWSER_HOME, true),
    key(57445, "Search", VK_BROWSER_SEARCH, true),
    // Not in keys.ts: the rest of the browser key set.
    key(57450, "Browser Back", VK_BROWSER_BACK, true),
    key(57449, "Browser Forward", VK_BROWSER_FORWARD, true),
    key(57448, "Browser Stop", VK_BROWSER_STOP, true),
    key(57447, "Browser Refresh", VK_BROWSER_REFRESH, true),
    key(57446, "Browser Favorites", VK_BROWSER_FAVORITES, true),
    key(57378, "Play/Pause", VK_MEDIA_PLAY_PAUSE, true),
    key(57380, "Stop", VK_MEDIA_STOP, true),
    key(57360, "Rewind", VK_MEDIA_PREV_TRACK, true),
    key(57369, "Forward", VK_MEDIA_NEXT_TRACK, true),
    key(57390, "Volume Down", VK_VOLUME_DOWN, true),
    key(57392, "Volume Up", VK_VOLUME_UP, true),
    key(57453, "Media Player", VK_LAUNCH_MEDIA_SELECT, true),
    key(57376, "Volume Toggle", VK_VOLUME_MUTE, true),
    // Not in keys.ts: the launcher keys.
    key(57377, "Calculator", VK_LAUNCH_APP2, true),
    key(57452, "Mail", VK_LAUNCH_APP1, true),
];

/// The pairs of the numeric keypad: the key with Num Lock on, and its code of the
/// `0xEE00 | scan code` family, the key acting as a navigation key with Num Lock off
/// ([`numpad_twin`]). The dedicated navigation keys (the extended codes) are in no pair.
static NUMPAD_TWINS: &[(u32, u32)] = &[
    (71, 60999), // Numpad 7, Home
    (72, 61000), // Numpad 8, Up
    (73, 61001), // Numpad 9, PgUp
    (75, 61003), // Numpad 4, Left
    (76, 57420), // Numpad 5, Numpad Mid
    (77, 61005), // Numpad 6, Right
    (79, 61007), // Numpad 1, End
    (80, 61008), // Numpad 2, Down
    (81, 61009), // Numpad 3, PgDn
    (82, 61010), // Numpad 0, Ins
    (83, 61011), // Numpad ., Del
];

#[cfg(test)]
mod tests {
    use super::*;

    /// `src/shared/keys.ts` as it is: every keycode with the name the fork shows for it.
    const KEYS_TS: &[(u32, &str)] = &[
        (1, "ESC"),
        (59, "F1"),
        (60, "F2"),
        (61, "F3"),
        (62, "F4"),
        (63, "F5"),
        (64, "F6"),
        (65, "F7"),
        (66, "F8"),
        (67, "F9"),
        (68, "F10"),
        (87, "F11"),
        (88, "F12"),
        (183, "Prt Sc"),
        (70, "Scr Lock"),
        (197, "Pause"),
        (41, "`"),
        (2, "1"),
        (3, "2"),
        (4, "3"),
        (5, "4"),
        (6, "5"),
        (7, "6"),
        (8, "7"),
        (9, "8"),
        (10, "9"),
        (11, "0"),
        (12, "-"),
        (13, "="),
        (14, "Backspace"),
        (210, "Insert"),
        (199, "Home"),
        (201, "PgUp"),
        (69, "Num Lock"),
        (181, "Numpad /"),
        (55, "Numpad *"),
        (74, "Numpad -"),
        (15, "Tab"),
        (16, "Q"),
        (17, "W"),
        (18, "E"),
        (19, "R"),
        (20, "T"),
        (21, "Y"),
        (22, "U"),
        (23, "I"),
        (24, "O"),
        (25, "P"),
        (26, "["),
        (27, "]"),
        (28, "Return"),
        (211, "Delete"),
        (207, "End"),
        (209, "PgDn"),
        (71, "Numpad 7"),
        (72, "Numpad 8"),
        (73, "Numpad 9"),
        (78, "Numpad +"),
        (58, "Caps Lock"),
        (30, "A"),
        (31, "S"),
        (32, "D"),
        (33, "F"),
        (34, "G"),
        (35, "H"),
        (36, "J"),
        (37, "K"),
        (38, "L"),
        (39, ";"),
        (40, "'"),
        (75, "Numpad 4"),
        (76, "Numpad 5"),
        (77, "Numpad 6"),
        (42, "Shift"),
        (86, "International"),
        (44, "Z"),
        (45, "X"),
        (46, "C"),
        (47, "V"),
        (48, "B"),
        (49, "N"),
        (50, "M"),
        (51, ","),
        (52, "."),
        (53, "/"),
        (54, "Right Shift"),
        (43, "\\"),
        (200, "Cursor Up"),
        (79, "Numpad 1"),
        (80, "Numpad 2"),
        (81, "Numpad 3"),
        (156, "Numpad Enter"),
        (29, "Ctrl"),
        (219, "OS"),
        (56, "Alt"),
        (57, "Space"),
        (184, "Right Alt"),
        (220, "Right OS"),
        (221, "Menu"),
        (157, "Right Ctrl"),
        (203, "Cursor Left"),
        (208, "Cursor Down"),
        (205, "Cursor Right"),
        (82, "Numpad 0"),
        (83, "Numpad ."),
        (3637, "Numpad /"),
        (0, "\\"),
        (61011, "Del"),
        (60999, "Home"),
        (61001, "PgUp"),
        (61009, "PgDn"),
        (61010, "Ins"),
        (61007, "End"),
        (61000, "Up"),
        (61003, "Left"),
        (61008, "Down"),
        (61005, "Right"),
        (3666, "Numpad Ins"),
        (3667, "Numpad Del"),
        (3612, "Numpad Enter"),
        (3675, "OS"),
        (3613, "Right Control"),
        (3640, "Right Alt"),
        (3677, "Right Meta"),
        (3653, "Break"),
        (57394, "Homepage"),
        (57445, "Search"),
        (57378, "Play/Pause"),
        (57380, "Stop"),
        (57360, "Rewind"),
        (57369, "Forward"),
        (57390, "Volume Down"),
        (57392, "Volume Up"),
        (57453, "Media Player"),
        (57376, "Volume Toggle"),
        (3639, "PrintScrn"),
        (3663, "Numpad End"),
        (3665, "Numpad PgDn"),
        (3655, "Numpad Home"),
        (3657, "Numpad PgUp"),
        (57420, "Numpad Mid"),
        (57416, "Numpad Up"),
        (57419, "Numpad Left"),
        (57424, "Numpad Down"),
        (57421, "Numpad Right"),
    ];

    #[test]
    fn the_function_keys_are_f1_through_f24_and_nothing_else() {
        // The virtual-key codes of F1–F24 are one run, and the table has a keycode for
        // every one of them.
        for vk in VK_F1..=VK_F24 {
            assert!(is_f_key_vk(vk), "VK {vk:#04X}");
            assert!(
                is_f_key(by_vk(vk, false).unwrap().code),
                "VK {vk:#04X} has no keycode"
            );
        }
        // Nothing beside them is: the keys of the rows above and below, a letter, a numpad
        // key, and a keycode that is not a key.
        for vk in [VK_SNAPSHOT, VK_NUMLOCK, VK_SCROLL, b'A' as u32, VK_F24 + 1] {
            assert!(!is_f_key_vk(vk), "VK {vk:#04X}");
        }
        for code in [1, 30, 55, 69, 70, 0] {
            assert!(!is_f_key(code), "code {code}");
        }
    }

    #[test]
    fn every_key_of_keys_ts_is_in_the_table_under_its_name() {
        assert_eq!(KEYS_TS.len(), 145);
        for &(code, name) in KEYS_TS {
            // 0 is what uiohook reports for a key it could not translate: nothing to map.
            if code == 0 {
                assert_eq!(by_code(0), None);
                continue;
            }
            let key =
                by_code(code).unwrap_or_else(|| panic!("code {code} ({name}) is not in the table"));
            assert_eq!(key.name, name);
            assert_eq!(key_name(code), name);
        }
    }

    #[test]
    fn unknown_codes_have_no_key() {
        assert_eq!(by_code(0), None);
        assert_eq!(key_name(0), "?");
        assert_eq!(key_name(u32::MAX), "?");
        assert_eq!(by_code(60000), None);
        assert_eq!(by_vk(0xFF, false), None);
        assert_eq!(by_vk(0, true), None);
    }

    #[test]
    fn the_table_has_one_row_per_code() {
        let mut codes: Vec<u32> = all().iter().map(|key| key.code).collect();
        let count = codes.len();
        codes.sort_unstable();
        codes.dedup();
        assert_eq!(codes.len(), count, "a keycode appears twice");
        // keys.ts without code 0, plus the 24 keys the hook reports and keys.ts lacks.
        assert_eq!(count, 168);
        assert!(all().iter().all(|key| by_code(key.code) == Some(key)));
    }

    #[test]
    fn codes_map_to_the_win32_keys() {
        // (keycode, virtual-key code, extended)
        let cases = [
            (1, VK_ESCAPE, false),
            (59, VK_F1, false),
            (68, VK_F10, false),
            (87, VK_F11, false),
            (88, VK_F12, false),
            (41, VK_OEM_3, false),
            (2, b'1' as u32, false),
            (11, b'0' as u32, false),
            (12, VK_OEM_MINUS, false),
            (13, VK_OEM_PLUS, false),
            (14, VK_BACK, false),
            (15, VK_TAB, false),
            (58, VK_CAPITAL, false),
            (16, b'Q' as u32, false),
            (25, b'P' as u32, false),
            (30, b'A' as u32, false),
            (38, b'L' as u32, false),
            (44, b'Z' as u32, false),
            (50, b'M' as u32, false),
            (26, VK_OEM_4, false),
            (27, VK_OEM_6, false),
            (39, VK_OEM_1, false),
            (40, VK_OEM_7, false),
            (51, VK_OEM_COMMA, false),
            (52, VK_OEM_PERIOD, false),
            (53, VK_OEM_2, false),
            (43, VK_OEM_5, false),
            (57, VK_SPACE, false),
            (70, VK_SCROLL, false),
            (69, VK_NUMLOCK, false),
            (55, VK_MULTIPLY, false),
            (74, VK_SUBTRACT, false),
            (78, VK_ADD, false),
            (83, VK_DECIMAL, false),
            (71, VK_NUMPAD7, false),
            (82, VK_NUMPAD0, false),
            (57420, VK_CLEAR, false),
            (42, VK_SHIFT, false),
            (54, VK_SHIFT, false),
            (29, VK_CONTROL, false),
            (56, VK_MENU, false),
            (57394, VK_BROWSER_HOME, true),
            (57445, VK_BROWSER_SEARCH, true),
            (57378, VK_MEDIA_PLAY_PAUSE, true),
            (57380, VK_MEDIA_STOP, true),
            (57360, VK_MEDIA_PREV_TRACK, true),
            (57369, VK_MEDIA_NEXT_TRACK, true),
            (57390, VK_VOLUME_DOWN, true),
            (57392, VK_VOLUME_UP, true),
            (57453, VK_LAUNCH_MEDIA_SELECT, true),
            (57376, VK_VOLUME_MUTE, true),
            (57377, VK_LAUNCH_APP2, true),
            (57452, VK_LAUNCH_APP1, true),
            (57450, VK_BROWSER_BACK, true),
            (125, VK_OEM_8, false),
            (112, VK_KANA, false),
            (121, VK_KANJI, false),
            (91, VK_F13, false),
            (107, VK_F24, false),
        ];
        for (code, vk, extended) in cases {
            let key = by_code(code).unwrap();
            assert_eq!(
                (key.vk, key.extended),
                (vk, extended),
                "code {code} ({})",
                key.name
            );
        }
    }

    #[test]
    fn the_codes_a_key_has_across_versions_share_one_virtual_key() {
        let families: &[(&[u32], u32)] = &[
            (&[199, 3655, 60999], VK_HOME),
            (&[207, 3663, 61007], VK_END),
            (&[201, 3657, 61001], VK_PRIOR),
            (&[209, 3665, 61009], VK_NEXT),
            (&[210, 3666, 61010], VK_INSERT),
            (&[211, 3667, 61011], VK_DELETE),
            (&[200, 57416, 61000], VK_UP),
            (&[203, 57419, 61003], VK_LEFT),
            (&[205, 57421, 61005], VK_RIGHT),
            (&[208, 57424, 61008], VK_DOWN),
            (&[28, 156, 3612], VK_RETURN),
            (&[181, 3637], VK_DIVIDE),
            (&[183, 3639], VK_SNAPSHOT),
            (&[197, 3653], VK_PAUSE),
            (&[219, 3675], VK_LWIN),
            (&[220, 3676], VK_RWIN),
            (&[221, 3677], VK_APPS),
            (&[157, 3613], VK_CONTROL),
            (&[184, 3640], VK_MENU),
            (&[86, 3654], VK_OEM_102),
        ];
        for &(codes, vk) in families {
            for &code in codes {
                assert_eq!(by_code(code).unwrap().vk, vk, "code {code}");
            }
        }

        // What still differs inside a family is the extended flag: Return against Numpad
        // Enter, and the dedicated navigation key against the numpad key acting as it.
        assert!(!by_code(28).unwrap().extended);
        assert!(by_code(156).unwrap().extended);
        assert!(by_code(3612).unwrap().extended);
        for dedicated in [199, 3655, 207, 3663, 210, 3666, 200, 57416] {
            assert!(by_code(dedicated).unwrap().extended, "code {dedicated}");
        }
        for numpad in [60999, 61007, 61010, 61000] {
            assert!(!by_code(numpad).unwrap().extended, "code {numpad}");
        }
    }

    #[test]
    fn by_vk_returns_the_code_the_hook_reports() {
        // (virtual-key code, extended flag, keycode)
        let cases = [
            (VK_RETURN, false, 28),
            (VK_RETURN, true, 3612),
            (VK_HOME, true, 3655),
            (VK_HOME, false, 60999),
            (VK_DELETE, true, 3667),
            (VK_DELETE, false, 61011),
            (VK_UP, true, 57416),
            (VK_UP, false, 61000),
            (VK_CONTROL, false, 29),
            (VK_CONTROL, true, 3613),
            (VK_MENU, false, 56),
            (VK_MENU, true, 3640),
            (VK_SHIFT, false, 42),
            (VK_SHIFT, true, 42),
            (VK_LWIN, true, 3675),
            (VK_RWIN, true, 3676),
            (VK_APPS, true, 3677),
            (VK_SNAPSHOT, true, 3639),
            (VK_PAUSE, false, 3653),
            (VK_OEM_102, false, 3654),
            (VK_DIVIDE, true, 3637),
            (VK_F11, false, 87),
            (b'Q' as u32, false, 16),
            (VK_NUMPAD7, false, 71),
            (VK_MEDIA_PLAY_PAUSE, true, 57378),
            // WH_KEYBOARD_LL left/right modifier virtual-key codes.
            (0xA0, false, 42),
            (0xA1, true, 54),
            (0xA2, false, 29),
            (0xA3, true, 3613),
            (0xA4, false, 56),
            (0xA5, true, 3640),
        ];
        for (vk, extended, code) in cases {
            assert_eq!(
                by_vk(vk, extended).unwrap().code,
                code,
                "VK {vk:#04X}, extended = {extended}"
            );
        }

        // The flag must not turn a hotkey off when a keyboard reports it for a key that has
        // one code only: the lookup falls back to the virtual-key code.
        assert_eq!(by_vk(VK_NUMLOCK, true).unwrap().code, 69);
        assert_eq!(by_vk(b'A' as u32, true).unwrap().code, 30);
        assert_eq!(by_vk(VK_BROWSER_HOME, false).unwrap().code, 57394);
    }

    #[test]
    fn a_hotkey_matches_whatever_version_recorded_it() {
        // The recipe for the hook: compare virtual-key codes, never the saved numbers.
        let virtual_keys = |keys: &[u32]| -> Vec<u32> {
            keys.iter()
                .filter_map(|&code| by_code(code).map(|key| key.vk))
                .collect()
        };

        let first_versions = [199, 57];
        let libuiohook_1_1 = [3655, 57];
        let numpad_home = [60999, 57];
        assert_eq!(virtual_keys(&first_versions), [VK_HOME, VK_SPACE]);
        assert_eq!(virtual_keys(&libuiohook_1_1), virtual_keys(&first_versions));
        assert_eq!(virtual_keys(&numpad_home), virtual_keys(&first_versions));

        // A number that is not a key is dropped rather than matched.
        assert_eq!(virtual_keys(&[0, 57, 60000]), [VK_SPACE]);
    }

    #[test]
    fn keys_beyond_keys_ts_cover_what_the_hook_reports() {
        // The hook reports these; the fork only shows "?" for them.
        assert_eq!(key_name(3676), "Right OS");
        assert_eq!(key_name(3654), "International");
        assert_eq!(by_vk(VK_RWIN, true).unwrap().code, 3676);
        assert_eq!(by_vk(VK_OEM_102, false).unwrap().code, 3654);
        assert_eq!(by_vk(VK_F13, false).unwrap().name, "F13");
        assert_eq!(by_vk(VK_BROWSER_BACK, true).unwrap().name, "Browser Back");
    }

    #[test]
    fn a_numpad_key_has_its_other_self_under_num_lock() {
        // (the key with Num Lock on, the same key with it off): what the hook reports for the
        // one physical key before and after the lock was toggled under it.
        let twins = [
            (82, 61010), // Numpad 0, Ins
            (79, 61007), // Numpad 1, End
            (80, 61008), // Numpad 2, Down
            (81, 61009), // Numpad 3, PgDn
            (75, 61003), // Numpad 4, Left
            (76, 57420), // Numpad 5, Numpad Mid
            (77, 61005), // Numpad 6, Right
            (71, 60999), // Numpad 7, Home
            (72, 61000), // Numpad 8, Up
            (73, 61001), // Numpad 9, PgUp
            (83, 61011), // Numpad ., Del
        ];
        for (locked, unlocked) in twins {
            assert_eq!(numpad_twin(locked), Some(unlocked), "code {locked}");
            assert_eq!(numpad_twin(unlocked), Some(locked), "code {unlocked}");

            // One physical key seen two ways: a different virtual-key code each, and neither
            // extended, which is what keeps them apart from the dedicated navigation keys.
            let (locked, unlocked) = (by_code(locked).unwrap(), by_code(unlocked).unwrap());
            assert_ne!(locked.vk, unlocked.vk);
            assert!(!locked.extended && !unlocked.extended);
        }

        // What the hook names each of them, as `RawKey::keycode` asks.
        assert_eq!(by_vk(VK_NUMPAD1, false).unwrap().code, 79);
        assert_eq!(by_vk(VK_END, false).unwrap().code, 61007);

        // Every other key is only itself: Escape, Return and Numpad Enter, the numpad
        // operators, a letter, and the dedicated navigation keys of every family.
        for code in [
            1, 28, 3612, 3637, 55, 74, 78, 30, 3663, 207, 3655, 199, 57416, 200, 211,
        ] {
            assert_eq!(numpad_twin(code), None, "code {code}");
        }
        assert_eq!(numpad_twin(0), None);
    }

    #[test]
    fn the_numpad_end_of_an_old_profile_stays_end_and_the_digit_stays_a_digit() {
        // What an old profile holds keeps what it means: 61007 continues to stand for End,
        // and is never read or written as the 79 of the numpad digit the same key becomes
        // when it is recorded anew. Each is its own virtual-key code, and the hook is told
        // apart by it — the two never meet in one key.
        let end = by_code(61007).unwrap();
        assert_eq!((end.name, end.vk, end.extended), ("End", VK_END, false));
        let digit = by_code(79).unwrap();
        assert_eq!(
            (digit.name, digit.vk, digit.extended),
            ("Numpad 1", VK_NUMPAD1, false)
        );
        assert_ne!(end.vk, digit.vk);
        assert_eq!(by_vk(VK_END, false).unwrap().code, 61007);
        assert_eq!(by_vk(VK_NUMPAD1, false).unwrap().code, 79);
        assert_eq!(key_name(61007), "End");

        // The old single F-keys are what they were, every one of them a key of its own.
        for (code, vk) in [(59, VK_F1), (68, VK_F10), (88, VK_F12), (107, VK_F24)] {
            let key = by_code(code).unwrap();
            assert_eq!((key.vk, key.extended), (vk, false), "code {code}");
            assert_eq!(by_vk(vk, false).unwrap().code, code);
        }
    }
}
