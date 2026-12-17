//! The dictionaries of the interface: the two catalogs the window bundles as well, given back
//! to it as the `get_localization` command answers.
//!
//! Simplified from `localization.rs` of `app-tts-v2`: there are no language packs from outside,
//! only what is embedded here. The dictionaries are read once; a snapshot is computed from them
//! without touching anything else.

use std::collections::BTreeMap;
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};

const ENGLISH: &str = include_str!("../../locales/en.json");
const RUSSIAN: &str = include_str!("../../locales/ru.json");

/// A catalog as it is saved: `locales/<locale>.json`.
#[derive(Debug, Deserialize)]
struct Catalog {
    locale: String,
    name: String,
    messages: BTreeMap<String, String>,
}

/// A language of the settings, under its native name (`LanguageInfo`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Language {
    pub locale: String,
    pub name: String,
}

/// What the `get_localization` command returns (`LocalizationSnapshot`): the dictionary of the
/// language asked for, English filling in what it lacks, with the languages there are.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalizationSnapshot {
    /// Stays at zero: the catalogs of a running application never change.
    pub revision: u64,
    pub requested_locale: String,
    /// The language that is in effect: the one asked for, or English when it is not known.
    pub locale: String,
    pub languages: Vec<Language>,
    pub messages: BTreeMap<String, String>,
    /// Why another language than the one asked for is in effect; empty when all is well.
    pub diagnostics: Vec<String>,
}

/// The catalogs of the application, read once.
pub struct LocaleCatalog {
    english: Catalog,
    russian: Catalog,
}

/// The catalogs of the application.
pub fn catalog() -> &'static LocaleCatalog {
    static CATALOG: OnceLock<LocaleCatalog> = OnceLock::new();
    CATALOG.get_or_init(|| {
        // The embedded files are checked by the tests of this module.
        let english = serde_json::from_str(ENGLISH).expect("embedded en.json must be valid");
        let russian = serde_json::from_str(RUSSIAN).expect("embedded ru.json must be valid");
        LocaleCatalog { english, russian }
    })
}

impl LocaleCatalog {
    /// The dictionary for `requested`: the messages of the language over those of English, so
    /// that what the language lacks is said in English.
    pub fn snapshot(&self, requested: &str) -> LocalizationSnapshot {
        let known = self.language(requested);
        let mut diagnostics = Vec::new();
        let locale = match known {
            Some(language) => language.locale.clone(),
            None => {
                diagnostics.push(format!(
                    "requested locale {requested:?} is not available; using 'en'"
                ));
                "en".to_owned()
            }
        };

        // The messages of the language over those of English, which say what it lacks.
        let mut messages = self.english.messages.clone();
        if let Some(own) = self.messages(&locale) {
            messages.extend(own.iter().map(|(key, text)| (key.clone(), text.clone())));
        }

        LocalizationSnapshot {
            revision: 0,
            requested_locale: requested.to_owned(),
            locale,
            languages: self.languages(),
            messages,
            diagnostics,
        }
    }

    /// The languages the interface can be shown in, by the code of the locale, in the order of
    /// the catalogs.
    pub fn languages(&self) -> Vec<Language> {
        [&self.english, &self.russian]
            .into_iter()
            .map(|catalog| Language {
                locale: catalog.locale.clone(),
                name: catalog.name.clone(),
            })
            .collect()
    }

    fn language(&self, locale: &str) -> Option<&Catalog> {
        [&self.english, &self.russian]
            .into_iter()
            .find(|catalog| catalog.locale == locale)
    }

    /// The messages of a catalog, when there is one for the locale.
    fn messages(&self, locale: &str) -> Option<&BTreeMap<String, String>> {
        self.language(locale).map(|catalog| &catalog.messages)
    }
}

/// A message of the interface in the language, for what is shown outside the window: the tray.
/// The English text when the language lacks the key, and the key itself when neither has it.
pub fn message(locale: &str, key: &'static str) -> &'static str {
    catalog()
        .messages(locale)
        .and_then(|messages| messages.get(key))
        .map_or(key, String::as_str)
}

#[cfg(test)]
mod tests {
    use ms_core::models::Locale;

    use super::*;

    #[test]
    fn the_catalogs_are_the_two_of_the_window() {
        let catalog = catalog();
        assert_eq!(catalog.english.locale, "en");
        assert_eq!(catalog.russian.locale, "ru");
        assert_eq!(catalog.languages()[0].name, "English");
        assert_eq!(catalog.languages()[1].name, "Русский");
        assert_eq!(catalog.languages().len(), 2);
    }

    #[test]
    fn a_known_language_comes_whole_and_an_unknown_one_is_english() {
        let catalog = catalog();
        let russian = catalog.snapshot("ru");
        assert_eq!(russian.requested_locale, "ru");
        assert_eq!(russian.locale, "ru");
        assert!(russian.diagnostics.is_empty());
        assert!(russian.messages.len() >= catalog.english.messages.len());

        let unknown = catalog.snapshot("fr");
        assert_eq!(unknown.locale, "en");
        assert_eq!(unknown.messages, catalog.english.messages);
        assert_eq!(unknown.diagnostics.len(), 1);
    }

    #[test]
    fn a_message_is_said_in_the_language_or_in_english() {
        let catalog = catalog();
        assert_eq!(
            message("ru", "common.save"),
            catalog.russian.messages["common.save"]
        );
        assert_eq!(message("en", "common.save"), "Save");
        assert_eq!(message("ru", "not.a.key"), "not.a.key");
        // What the tray is labeled with.
        assert_eq!(
            message(Locale::En.as_str(), "quickActions.stopSounds"),
            "Stop all sounds"
        );
        assert_eq!(
            message(Locale::Ru.as_str(), "quickActions.stopSounds"),
            catalog.russian.messages["quickActions.stopSounds"]
        );
    }

    #[test]
    fn the_snapshot_is_what_the_window_reads() {
        let value = serde_json::to_value(catalog().snapshot("ru")).unwrap();
        let object = value.as_object().unwrap();
        for key in [
            "revision",
            "requestedLocale",
            "locale",
            "languages",
            "messages",
            "diagnostics",
        ] {
            assert!(object.contains_key(key), "{key}");
        }
        assert!(!object.contains_key("requested_locale"));
        assert_eq!(value["languages"][0]["locale"], "en");
    }

    #[test]
    fn the_tray_keys_are_in_both_catalogs() {
        let catalog = catalog();
        for key in [
            "quickActions.stopSounds",
            "quickActions.playRandomSound",
            "quickActions.keybinds",
            "quickActions.loopSounds",
            "quickActions.overlapSounds",
            "common.close",
        ] {
            assert!(
                catalog.english.messages.contains_key(key),
                "{key} in en.json"
            );
            assert!(
                catalog.russian.messages.contains_key(key),
                "{key} in ru.json"
            );
        }
    }
}
