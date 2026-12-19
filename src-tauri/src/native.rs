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
    fn until_nul(text: &str) -> &str {
        &text[..text.find('\0').unwrap_or(text.len())]
    }
    let (a, b) = (until_nul(a), until_nul(b));
    let wide = |text: &str| text.encode_utf16().collect::<Vec<u16>>();
    // The system compares nothing that is empty: an empty name comes before every other one.
    let order = match (a.is_empty(), b.is_empty()) {
        (true, true) => CSTR_EQUAL,
        (true, false) => return std::cmp::Ordering::Less,
        (false, true) => return std::cmp::Ordering::Greater,
        (false, false) => unsafe {
            CompareStringW(LOCALE_USER_DEFAULT, NORM_IGNORECASE.0, &wide(a), &wide(b))
        },
    };
    match order {
        CSTR_EQUAL => std::cmp::Ordering::Equal,
        CSTR_GREATER_THAN => std::cmp::Ordering::Greater,
        // Anything else, a failure to compare included: the names put themselves in order,
        // so that no name comes before another in both directions.
        _ => fallback_order(a, b),
    }
}

/// The order the names make by themselves, when there is no system to ask or the system could
/// not compare: by the lower case first, and by their own units when that much is the same.
/// Whatever put the names in order, one may never come before another in both directions: no
/// sort survives that.
fn fallback_order(a: &str, b: &str) -> std::cmp::Ordering {
    a.to_lowercase()
        .cmp(&b.to_lowercase())
        .then_with(|| a.cmp(b))
}

#[cfg(not(windows))]
pub fn name_is_before(a: &str, b: &str) -> std::cmp::Ordering {
    fallback_order(a, b)
}

#[cfg(test)]
mod tests {
    use super::{fallback_order, name_is_before, system_speaks_russian};
    use std::cmp::Ordering;

    /// The names an order of names has to hold for: the cases of one name, two scripts,
    /// marks, an empty name and one with a NUL in it.
    const NAMES: [&str; 13] = [
        "Airhorn", "airhorn", "AIRHORN", "bruh", "Bruh", "42", "!bang", "a", "a\0b", "зук", "Зук",
        "эхо", "",
    ];

    /// Whether one name goes before another in one direction only, and the same way back:
    /// a sort of names stops with an error when a pair goes both ways.
    fn order_goes_one_way(compare: impl Fn(&str, &str) -> Ordering, whose: &str) {
        for a in NAMES {
            for b in NAMES {
                assert_eq!(
                    compare(a, b),
                    compare(b, a).reverse(),
                    "{whose}: {a:?} and {b:?} went the same way in both directions"
                );
            }
        }
    }

    /// Whether what comes before what adds up: nothing of `a` comes after `c` when `a` is
    /// before `b` and `b` is before `c`, and names the same as one another stay the same
    /// over three of them.
    fn order_adds_up(compare: impl Fn(&str, &str) -> Ordering, whose: &str) {
        for a in NAMES {
            for b in NAMES {
                for c in NAMES {
                    let (of_a_b, of_b_c, of_a_c) = (compare(a, b), compare(b, c), compare(a, c));
                    if of_a_b != Ordering::Greater && of_b_c != Ordering::Greater {
                        assert_ne!(
                            of_a_c,
                            Ordering::Greater,
                            "{whose}: {a:?} ≤ {b:?} ≤ {c:?}, yet {a:?} > {c:?}"
                        );
                    }
                    if of_a_b == Ordering::Equal && of_b_c == Ordering::Equal {
                        assert_eq!(
                            of_a_c,
                            Ordering::Equal,
                            "{whose}: {a:?} ≡ {b:?} ≡ {c:?}, yet {a:?} ≠ {c:?}"
                        );
                    }
                }
            }
        }
    }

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
    fn the_fallback_puts_names_in_order_by_themselves() {
        assert_eq!(fallback_order("Airhorn", "bruh"), Ordering::Less);
        assert_eq!(fallback_order("bruh", "Airhorn"), Ordering::Greater);
        // Where the system reads the cases of one name the same, the fallback goes on to
        // their own units, so that every name holds one place of its own.
        assert_eq!(fallback_order("Airhorn", "airhorn"), Ordering::Less);
        assert_eq!(fallback_order("airhorn", "Airhorn"), Ordering::Greater);
        // The lower case of the Kelvin sign is the letter itself, yet the names are not the
        // same: their own units put them in order, in one direction and no other.
        assert_eq!(fallback_order("\u{212A}", "k"), Ordering::Greater);
        assert_eq!(fallback_order("k", "\u{212A}"), Ordering::Less);
        assert_eq!(fallback_order("", ""), Ordering::Equal);
        assert_eq!(fallback_order("", "a"), Ordering::Less);
        assert_eq!(fallback_order("a", ""), Ordering::Greater);
    }

    #[test]
    fn no_name_comes_before_another_in_both_directions() {
        order_goes_one_way(name_is_before, "the system");
        order_goes_one_way(fallback_order, "the fallback");
    }

    #[test]
    fn the_order_of_names_adds_up_over_three_of_them() {
        order_adds_up(name_is_before, "the system");
        order_adds_up(fallback_order, "the fallback");
    }

    #[test]
    fn a_sort_of_the_names_stays_in_one_order() {
        // The names turned around, so that the sort has work to do in every place.
        let mut names = NAMES;
        names.reverse();
        names.sort_by(|a, b| name_is_before(a, b));
        for pair in names.windows(2) {
            assert_ne!(
                name_is_before(pair[0], pair[1]),
                Ordering::Greater,
                "{:?} came after {:?} out of the sort of the system",
                pair[0],
                pair[1]
            );
        }
        let mut by_the_names_themselves = NAMES;
        by_the_names_themselves.reverse();
        by_the_names_themselves.sort_by(|a, b| fallback_order(a, b));
        for pair in by_the_names_themselves.windows(2) {
            assert_ne!(
                fallback_order(pair[0], pair[1]),
                Ordering::Greater,
                "{:?} came after {:?} out of the sort of the fallback",
                pair[0],
                pair[1]
            );
        }
    }

    #[test]
    fn the_language_of_the_system_is_a_fact_of_it() {
        let _ = system_speaks_russian();
    }
}
