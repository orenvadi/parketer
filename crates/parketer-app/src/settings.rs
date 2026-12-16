//! User settings: interface language and theme, kept in
//! `~/.config/parketer/settings.json` and applied to every window at once.

use std::fs;
use std::path::{Path, PathBuf};

use gpui_kit::{App, Global};
use parketer_core::Lang;
use serde::{Deserialize, Serialize};

use crate::i18n;
use crate::recent;

/// Light or dark look; `System` follows the desktop.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ThemeChoice {
    #[default]
    System,
    Light,
    Dark,
}

impl ThemeChoice {
    fn parse(s: &str) -> Option<Self> {
        match s {
            "system" => Some(Self::System),
            "light" => Some(Self::Light),
            "dark" => Some(Self::Dark),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Settings {
    pub lang: Lang,
    pub theme: ThemeChoice,
    /// Look for a new version at start and once a day.
    pub check_updates: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            lang: Lang::default(),
            theme: ThemeChoice::default(),
            check_updates: true,
        }
    }
}

/// The file format. Unknown or broken values fall back to the defaults one
/// by one, so that a hand-edited file never loses the other setting.
#[derive(Serialize, Deserialize, Default)]
struct SettingsFile {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    language: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    theme: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    check_updates: Option<bool>,
}

fn lang_code(lang: Lang) -> &'static str {
    match lang {
        Lang::Ru => "ru",
        Lang::En => "en",
    }
}

fn parse_lang(s: &str) -> Option<Lang> {
    match s {
        "ru" => Some(Lang::Ru),
        "en" => Some(Lang::En),
        _ => None,
    }
}

impl Settings {
    pub fn from_json(text: &str) -> Self {
        let file: SettingsFile = serde_json::from_str(text).unwrap_or_default();
        Self {
            lang: file
                .language
                .as_deref()
                .and_then(parse_lang)
                .unwrap_or_default(),
            theme: file
                .theme
                .as_deref()
                .and_then(ThemeChoice::parse)
                .unwrap_or_default(),
            check_updates: file.check_updates.unwrap_or(true),
        }
    }

    pub fn to_json(self) -> String {
        let file = SettingsFile {
            language: Some(lang_code(self.lang).into()),
            theme: Some(
                match self.theme {
                    ThemeChoice::System => "system",
                    ThemeChoice::Light => "light",
                    ThemeChoice::Dark => "dark",
                }
                .into(),
            ),
            check_updates: Some(self.check_updates),
        };
        serde_json::to_string_pretty(&file).unwrap_or_default()
    }

    /// Reads the settings; a missing or unreadable file gives the defaults.
    pub fn load(file: &Path) -> Self {
        fs::read_to_string(file)
            .map(|text| Self::from_json(&text))
            .unwrap_or_default()
    }

    pub fn save(self, file: &Path) -> std::io::Result<()> {
        if let Some(dir) = file.parent() {
            fs::create_dir_all(dir)?;
        }
        // Write then rename, so that a crash never leaves half a file.
        let tmp = file.with_extension("json.tmp");
        fs::write(&tmp, self.to_json())?;
        fs::rename(&tmp, file)
    }

    /// `PARKETER_LANG=ru|en` and `PARKETER_THEME=system|light|dark` override the
    /// saved values for this run (screenshots, testing); they are not saved.
    fn with_env(mut self) -> Self {
        if let Some(lang) = std::env::var("PARKETER_LANG")
            .ok()
            .as_deref()
            .and_then(parse_lang)
        {
            self.lang = lang;
        }
        if let Some(theme) = std::env::var("PARKETER_THEME")
            .ok()
            .as_deref()
            .and_then(ThemeChoice::parse)
        {
            self.theme = theme;
        }
        self
    }
}

/// `~/.config/parketer/settings.json`.
pub fn default_path() -> Option<PathBuf> {
    recent::config_file("settings.json")
}

/// The settings of the running application. Windows observe this global and
/// re-apply language and theme whenever it changes.
pub struct SettingsState {
    pub settings: Settings,
    path: Option<PathBuf>,
}

impl Global for SettingsState {}

impl SettingsState {
    pub fn init(cx: &mut App) {
        let path = default_path();
        let settings = path
            .as_deref()
            .map(Settings::load)
            .unwrap_or_default()
            .with_env();
        Self::install(settings, path, cx);
    }

    /// Settings that are never written to disk (tests).
    #[cfg(test)]
    pub fn init_in_memory(settings: Settings, cx: &mut App) {
        Self::install(settings, None, cx);
    }

    #[cfg(test)]
    pub fn init_at(path: PathBuf, cx: &mut App) {
        let settings = Settings::load(&path);
        Self::install(settings, Some(path), cx);
    }

    fn install(settings: Settings, path: Option<PathBuf>, cx: &mut App) {
        i18n::set_lang(settings.lang);
        cx.set_global(SettingsState { settings, path });
    }

    pub fn get(cx: &App) -> Settings {
        cx.try_global::<SettingsState>()
            .map(|s| s.settings)
            .unwrap_or_default()
    }

    pub fn set_lang(lang: Lang, cx: &mut App) {
        Self::change(cx, |s| s.lang = lang);
    }

    pub fn set_theme(theme: ThemeChoice, cx: &mut App) {
        Self::change(cx, |s| s.theme = theme);
    }

    pub fn set_check_updates(on: bool, cx: &mut App) {
        Self::change(cx, |s| s.check_updates = on);
    }

    fn change(cx: &mut App, f: impl FnOnce(&mut Settings)) {
        let mut settings = Self::get(cx);
        f(&mut settings);
        if settings == Self::get(cx) {
            return;
        }
        i18n::set_lang(settings.lang);
        let path = cx
            .try_global::<SettingsState>()
            .and_then(|s| s.path.clone());
        if let Some(path) = &path
            && let Err(e) = settings.save(path)
        {
            eprintln!("parketer: cannot save settings to {}: {e}", path.display());
        }
        // Setting the global wakes every window's observer.
        cx.set_global(SettingsState { settings, path });
        cx.refresh_windows();
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use core::prelude::v1::test;

    use super::*;

    #[test]
    fn defaults_are_russian_and_system() {
        let s = Settings::default();
        assert_eq!(s.lang, Lang::Ru);
        assert_eq!(s.theme, ThemeChoice::System);
        assert!(s.check_updates);
    }

    #[test]
    fn saves_and_loads() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("parketer").join("settings.json");
        assert_eq!(Settings::load(&file), Settings::default());

        let s = Settings {
            lang: Lang::En,
            theme: ThemeChoice::Dark,
            check_updates: false,
        };
        s.save(&file).unwrap();
        assert_eq!(Settings::load(&file), s);
        let text = fs::read_to_string(&file).unwrap();
        assert!(text.contains("\"language\": \"en\""), "{text}");
        assert!(text.contains("\"theme\": \"dark\""), "{text}");
        assert!(text.contains("\"check_updates\": false"), "{text}");
    }

    #[test]
    fn broken_values_fall_back_one_by_one() {
        assert_eq!(Settings::from_json("{ not json"), Settings::default());
        let s = Settings::from_json(r#"{"language": "de", "theme": "light"}"#);
        assert_eq!(s.lang, Lang::Ru);
        assert_eq!(s.theme, ThemeChoice::Light);
        let s = Settings::from_json(r#"{"language": "en", "theme": 5}"#);
        // A wrong type breaks the whole object: defaults.
        assert_eq!(s, Settings::default());
        let s = Settings::from_json(r#"{"language": "en", "extra": true}"#);
        assert_eq!(s.lang, Lang::En);
        assert_eq!(s.theme, ThemeChoice::System);
    }
}
