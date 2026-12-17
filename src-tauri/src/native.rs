//! What Windows says for the application before there is a window to say it in, and how it
//! puts names in order.

/// Shows an error the user has to acknowledge, with the name of the application as its
/// caption. For what goes wrong before there is a window: a release build has no console.
#[cfg(windows)]
pub fn message_box(text: &str) {
    use windows::core::PCWSTR;
    use windows::Win32::UI::WindowsAndMessaging::{
        MessageBoxW, MB_ICONERROR, MB_OK, MB_SETFOREGROUND, MB_TOPMOST,
    };

    let text: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    let caption: Vec<u16> = "SoundHotkeys"
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    unsafe {
        MessageBoxW(
            None,
            PCWSTR(text.as_ptr()),
            PCWSTR(caption.as_ptr()),
            MB_OK | MB_ICONERROR | MB_SETFOREGROUND | MB_TOPMOST,
        );
    }
}

#[cfg(not(windows))]
pub fn message_box(text: &str) {
    eprintln!("SoundHotkeys: {text}");
}

/// Whether the interface language of the system is Russian: the language of what is said
/// before the profile, with its own language in it, could be read.
#[cfg(windows)]
pub fn system_speaks_russian() -> bool {
    use windows::Win32::Globalization::GetUserDefaultUILanguage;

    const LANG_RUSSIAN: u16 = 0x19;
    // The language is the low ten bits of the identifier; the rest says which dialect.
    unsafe { GetUserDefaultUILanguage() & 0x3FF == LANG_RUSSIAN }
}

#[cfg(not(windows))]
pub fn system_speaks_russian() -> bool {
    false
}

/// Whether `a` comes before `b` as the system puts names in order, whatever their case: what
/// `localeCompare` gave the fork, and what the user sees in the file manager.
#[cfg(windows)]
pub fn name_is_before(a: &str, b: &str) -> std::cmp::Ordering {
    use windows::Win32::Globalization::{
        CompareStringW, CSTR_EQUAL, CSTR_GREATER_THAN, LOCALE_USER_DEFAULT, NORM_IGNORECASE,
    };

    // A name with a NUL in it is compared up to it: the rest does not reach the system.
    let wide = |text: &str| {
        text.encode_utf16()
            .take_while(|unit| *unit != 0)
            .collect::<Vec<u16>>()
    };
    let (a, b) = (wide(a), wide(b));
    // The system compares nothing that is empty: an empty name comes before every other one.
    let order = match (a.is_empty(), b.is_empty()) {
        (true, true) => CSTR_EQUAL,
        (true, false) => return std::cmp::Ordering::Less,
        (false, true) => return std::cmp::Ordering::Greater,
        (false, false) => unsafe { CompareStringW(LOCALE_USER_DEFAULT, NORM_IGNORECASE.0, &a, &b) },
    };
    match order {
        CSTR_EQUAL => std::cmp::Ordering::Equal,
        CSTR_GREATER_THAN => std::cmp::Ordering::Greater,
        // Anything else, a failure to compare included, reads as "not after".
        _ => std::cmp::Ordering::Less,
    }
}

#[cfg(not(windows))]
pub fn name_is_before(a: &str, b: &str) -> std::cmp::Ordering {
    a.to_lowercase().cmp(&b.to_lowercase())
}

#[cfg(test)]
mod tests {
    use super::{name_is_before, system_speaks_russian};
    use std::cmp::Ordering;

    #[test]
    fn names_are_put_in_order_whatever_their_case() {
        assert_eq!(name_is_before("Airhorn", "bruh"), Ordering::Less);
        assert_eq!(name_is_before("bruh", "airhorn"), Ordering::Greater);
        assert_eq!(name_is_before("Airhorn", "airhorn"), Ordering::Equal);
        assert_eq!(name_is_before("a", "a\0b"), Ordering::Equal);
        assert_eq!(name_is_before("", ""), Ordering::Equal);
        assert_eq!(name_is_before("", "a"), Ordering::Less);
        assert_eq!(name_is_before("a", ""), Ordering::Greater);
    }

    #[test]
    fn the_language_of_the_system_is_a_fact_of_it() {
        let _ = system_speaks_russian();
    }
}
