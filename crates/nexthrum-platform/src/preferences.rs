//! Host-level UX preferences.
//!
//! These preferences are local to this machine and deliberately live outside
//! the shared core settings: they control tray menu language, menu bar/dock
//! presentation and local update checks. On macOS they reuse the historical
//! `UserDefaults` keys (`preferences.language`, `preferences.hideDockIcon`) so
//! existing SwiftUI releases and the new desktop client read the same values.

/// Color theme preference for the UI layer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Theme {
    #[default]
    System,
    Light,
    Dark,
}

impl Theme {
    pub(crate) const fn storage_value(self) -> &'static str {
        match self {
            Theme::System => "system",
            Theme::Light => "light",
            Theme::Dark => "dark",
        }
    }

    pub(crate) fn from_storage(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "system" | "" => Some(Theme::System),
            "light" => Some(Theme::Light),
            "dark" => Some(Theme::Dark),
            _ => None,
        }
    }
}

/// UI language preference.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Language {
    #[default]
    System,
    English,
    Chinese,
}

impl Language {
    /// Persisted value. Matches the keys used by the macOS SwiftUI client
    /// (`system`, `en`, `zh-Hans`) so the setting survives the migration.
    pub(crate) const fn storage_value(self) -> &'static str {
        match self {
            Language::System => "system",
            Language::English => "en",
            Language::Chinese => "zh-Hans",
        }
    }

    pub(crate) fn from_storage(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "system" | "" => Some(Language::System),
            "en" | "en-us" | "en-gb" | "english" => Some(Language::English),
            "zh-hans" | "zh-hans-cn" | "zh-cn" | "zh" | "chinese" => Some(Language::Chinese),
            _ => None,
        }
    }

    /// Identifier written to the macOS `AppleLanguages` default.
    #[cfg(target_os = "macos")]
    pub(crate) const fn apple_languages_value(self) -> Option<&'static str> {
        match self {
            Language::System => None,
            Language::English => Some("en"),
            Language::Chinese => Some("zh-Hans"),
        }
    }
}

/// Local, per-machine presentation and startup preferences.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Preferences {
    pub theme: Theme,
    pub language: Language,
    pub hide_dock: bool,
    pub auto_update: bool,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            theme: Theme::System,
            language: Language::System,
            hide_dock: false,
            auto_update: true,
        }
    }
}

impl Preferences {
    /// Load preferences from the native host store.
    ///
    /// Missing or unreadable values fall back to [`Preferences::default`]; a
    /// read failure must never prevent startup.
    pub fn load() -> Self {
        crate::native::load_preferences()
    }

    /// Whether UI strings and tray/menu labels should be shown in Chinese.
    ///
    /// [`Language::System`] resolves against the operating system's preferred
    /// UI language.
    pub fn is_chinese(&self) -> bool {
        match self.language {
            Language::Chinese => true,
            Language::English => false,
            Language::System => crate::native::system_is_chinese(),
        }
    }

    #[cfg(test)]
    pub(crate) fn resolved_chinese(&self, system_is_chinese: bool) -> bool {
        match self.language {
            Language::Chinese => true,
            Language::English => false,
            Language::System => system_is_chinese,
        }
    }

    /// Build preferences from raw stored values. Missing/unknown values use
    /// defaults; `sparkle_auto_update` preserves the old macOS Sparkle setting
    /// when no newer key exists yet.
    pub(crate) fn from_stored(
        theme: Option<&str>,
        language: Option<&str>,
        hide_dock: Option<bool>,
        auto_update: Option<bool>,
        sparkle_auto_update: Option<bool>,
    ) -> Self {
        let defaults = Self::default();
        Self {
            theme: theme
                .and_then(Theme::from_storage)
                .unwrap_or(defaults.theme),
            language: language
                .and_then(Language::from_storage)
                .unwrap_or(defaults.language),
            hide_dock: hide_dock.unwrap_or(defaults.hide_dock),
            auto_update: auto_update
                .or(sparkle_auto_update)
                .unwrap_or(defaults.auto_update),
        }
    }
}

/// True when a locale identifier resolves to a Chinese variant (`zh`,
/// `zh-Hans`, `zh-CN`, `zh-Hant-TW`, …).
pub(crate) fn is_chinese_locale(locale: &str) -> bool {
    let normalized = locale.trim().to_ascii_lowercase().replace('_', "-");
    normalized == "zh" || normalized.starts_with("zh-")
}

#[cfg(test)]
mod tests {
    use super::{is_chinese_locale, Language, Preferences, Theme};

    #[test]
    fn defaults_are_system_theme_language_and_auto_update() {
        let prefs = Preferences::default();
        assert_eq!(prefs.theme, Theme::System);
        assert_eq!(prefs.language, Language::System);
        assert!(!prefs.hide_dock);
        assert!(prefs.auto_update);
    }

    #[test]
    fn language_persists_with_the_legacy_macos_values() {
        assert_eq!(Language::System.storage_value(), "system");
        assert_eq!(Language::English.storage_value(), "en");
        assert_eq!(Language::Chinese.storage_value(), "zh-Hans");

        assert_eq!(Language::from_storage("system"), Some(Language::System));
        assert_eq!(Language::from_storage("en"), Some(Language::English));
        assert_eq!(Language::from_storage("zh-Hans"), Some(Language::Chinese));
        assert_eq!(Language::from_storage("zh-CN"), Some(Language::Chinese));
        assert_eq!(Language::from_storage("english"), Some(Language::English));
        assert_eq!(Language::from_storage("fr-FR"), None);
    }

    #[test]
    fn theme_storage_round_trips() {
        for theme in [Theme::System, Theme::Light, Theme::Dark] {
            assert_eq!(Theme::from_storage(theme.storage_value()), Some(theme));
        }
        assert_eq!(Theme::from_storage("unknown"), None);
    }

    #[test]
    fn from_stored_uses_defaults_and_sparkle_fallback() {
        let prefs = Preferences::from_stored(None, None, None, None, Some(false));
        assert_eq!(prefs.theme, Theme::System);
        assert_eq!(prefs.language, Language::System);
        assert!(!prefs.hide_dock);
        assert!(!prefs.auto_update);

        let prefs = Preferences::from_stored(
            Some("dark"),
            Some("zh-Hans"),
            Some(true),
            Some(true),
            Some(false),
        );
        assert_eq!(prefs.theme, Theme::Dark);
        assert_eq!(prefs.language, Language::Chinese);
        assert!(prefs.hide_dock);
        assert!(prefs.auto_update);
    }

    #[test]
    fn chinese_resolution_handles_explicit_and_system_languages() {
        let chinese = Preferences {
            language: Language::Chinese,
            ..Default::default()
        };
        assert!(chinese.resolved_chinese(false));
        assert!(chinese.is_chinese());

        let english = Preferences {
            language: Language::English,
            ..Default::default()
        };
        assert!(!english.resolved_chinese(true));
        assert!(!english.is_chinese());

        let system = Preferences::default();
        assert!(system.resolved_chinese(true));
        assert!(!system.resolved_chinese(false));
    }

    #[test]
    fn locale_detection_is_case_insensitive_and_handles_variants() {
        for locale in ["zh", "zh-Hans", "zh-CN", "ZH-cn", "zh_Hant_TW"] {
            assert!(is_chinese_locale(locale), "{locale} should be Chinese");
        }
        for locale in ["en", "en-US", "ja-JP", "de", "zhx", ""] {
            assert!(!is_chinese_locale(locale), "{locale} should not be Chinese");
        }
    }
}
