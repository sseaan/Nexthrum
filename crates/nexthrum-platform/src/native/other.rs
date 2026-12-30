//! Fallback backend for platforms Nexthrum does not ship on.

use async_channel::Sender;
use nexthrum_core::GotifyMessage;

use crate::{Action, Language, Preferences};

pub(crate) fn load_preferences() -> Preferences {
    Preferences::default()
}

pub(crate) fn save_preferences(_preferences: &Preferences) -> Result<(), String> {
    Ok(())
}

pub(crate) fn apply_language(_language: Language) -> Result<(), String> {
    Ok(())
}

pub(crate) fn apply_dock_visibility(_hidden: bool) -> Result<(), String> {
    Ok(())
}

pub(crate) fn system_is_chinese() -> bool {
    let locale = std::env::var("LANG").unwrap_or_default();
    crate::preferences::is_chinese_locale(&locale)
}

pub(crate) fn set_autostart(_enabled: bool) -> Result<(), String> {
    Err("launch at login is not supported on this platform".to_string())
}

pub(crate) struct Notifications {
    tx: Sender<Action>,
    chinese: std::sync::atomic::AtomicBool,
}

impl Notifications {
    pub(crate) fn new(tx: Sender<Action>, chinese: bool) -> Result<Self, String> {
        let _ = tx.try_send(Action::Permission(
            crate::notifications::PermissionStatus::Unavailable
                .display(chinese)
                .to_string(),
        ));
        Ok(Self {
            tx,
            chinese: std::sync::atomic::AtomicBool::new(chinese),
        })
    }

    pub(crate) fn set_chinese(&self, chinese: bool) {
        self.chinese
            .store(chinese, std::sync::atomic::Ordering::Relaxed);
        self.request_permission();
    }

    pub(crate) fn request_permission(&self) {
        let chinese = self.chinese.load(std::sync::atomic::Ordering::Relaxed);
        let _ = self.tx.try_send(Action::Permission(
            crate::notifications::PermissionStatus::Unavailable
                .display(chinese)
                .to_string(),
        ));
    }

    pub(crate) fn notify(
        &self,
        _message: &GotifyMessage,
        _preferences: &Preferences,
    ) -> Result<(), String> {
        Err("notifications are not supported on this platform".to_string())
    }
}
