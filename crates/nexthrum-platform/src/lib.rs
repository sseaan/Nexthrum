//! Nexthrum native platform layer.
//!
//! Owns the OS-facing pieces shared by the desktop clients:
//! * tray / menu bar item (`tray-icon`), unread badge and recent-message actions
//! * native notifications, permission status and click-to-message routing
//! * launch at login (`SMAppService` / Windows Run registry key)
//! * macOS Dock visibility and local host preferences (`NSUserDefaults` /
//!   Windows registry)
//! * update controller integration ([`update`])
//!
//! Credentials, database paths and settings persistence belong to the client /
//! core crates; this crate only exposes host UX behavior and never touches
//! Tauri, Swift or UniFFI.

mod icon;
mod native;
mod notifications;
mod preferences;
mod tray;
#[cfg(any(windows, test))]
mod version;

pub mod update;

pub use preferences::{Language, Preferences, Theme};
pub use update::{UpdateState, Updater};

use async_channel::{Receiver, Sender};
use nexthrum_core::{GotifyMessage, MessageSnapshot};

/// Platform events delivered to the UI layer through an `async_channel`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    /// Show the main message window.
    Open,
    /// Open the settings view.
    Settings,
    /// Terminate the application after a clean shutdown.
    Quit,
    /// Open the main window and locate the message with this Gotify id.
    Show(i64),
    /// Mark the message with this Gotify id as read (tray menu action).
    MarkRead(i64),
    /// Delete the message with this Gotify id (tray menu action).
    Delete(i64),
    /// Report an asynchronous platform error to the UI.
    Error(String),
    /// Notification permission status update, localized for display in the
    /// current UI language (e.g. "Enabled" / "Disabled in System Settings" /
    /// "已启用").
    Permission(String),
    /// Update flow state change.
    Update(UpdateState),
}

/// Native platform integration owned on the UI main thread.
pub struct Platform {
    pub updater: Updater,
    tx: Sender<Action>,
    preferences: Preferences,
    tray: tray::Tray,
    notifications: native::Notifications,
}

impl Platform {
    /// Create the tray/status item, notification delegate and updater.
    ///
    /// Must be called on the GPUI/application main thread because the tray
    /// icon and macOS activation policy are main-thread APIs. Events are
    /// delivered through the returned receiver.
    pub fn new() -> Result<(Platform, Receiver<Action>), String> {
        let (tx, rx) = async_channel::unbounded();
        let preferences = Preferences::load();

        // Apply the hidden-Dock startup policy before the UI creates windows.
        if preferences.hide_dock {
            native::apply_dock_visibility(true)?;
        }

        let tray = tray::Tray::new(&preferences)?;
        let notifications = native::Notifications::new(tx.clone(), preferences.is_chinese())?;
        tray::install_event_handlers(tx.clone());

        let mut updater = Updater::new(tx.clone());
        updater.set_automatic(preferences.auto_update);

        Ok((
            Platform {
                updater,
                tx,
                preferences,
                tray,
                notifications,
            },
            rx,
        ))
    }

    /// Refresh the tray badge/tooltip, macOS status-item title and recent
    /// message menu from the authoritative snapshot.
    pub fn refresh(&mut self, snapshot: &MessageSnapshot) {
        if let Err(error) = self.tray.update(&self.preferences, snapshot) {
            log::warn!("{error}");
            let _ = self.tx.try_send(Action::Error(error));
        }
    }

    /// Deliver a native system notification for a new Gotify message.
    pub fn notify(&self, message: &GotifyMessage) -> Result<(), String> {
        self.notifications.notify(message, &self.preferences)
    }

    /// Enable or disable launch at login through the native OS API.
    pub fn set_autostart(&self, enabled: bool) -> Result<(), String> {
        native::set_autostart(enabled)
    }

    /// Request notification permission (macOS prompts; Windows reports the
    /// current system setting). Results arrive as [`Action::Permission`].
    pub fn request_permission(&self) {
        self.notifications.request_permission();
    }

    /// Persist and apply host preferences. Menu labels, Dock visibility,
    /// AppleLanguages and the updater's automatic-check flag update with it.
    pub fn set_preferences(&mut self, preferences: &Preferences) -> Result<(), String> {
        native::save_preferences(preferences)?;
        let language_changed = self.preferences.language != preferences.language;
        self.preferences = preferences.clone();
        self.updater.set_automatic(preferences.auto_update);
        if language_changed {
            self.notifications.set_chinese(preferences.is_chinese());
        }

        let mut errors = Vec::new();
        if let Err(error) = native::apply_language(preferences.language) {
            errors.push(error);
        }
        if let Err(error) = native::apply_dock_visibility(preferences.hide_dock) {
            errors.push(error);
        }
        if let Err(error) = self.tray.apply_preferences(&self.preferences) {
            errors.push(error);
        }
        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors.join("; "))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Action, UpdateState};

    #[test]
    fn action_variants_keep_expected_payloads() {
        assert_eq!(Action::Open, Action::Open);
        assert_ne!(Action::Show(1), Action::Show(2));
        assert_eq!(Action::MarkRead(5), Action::MarkRead(5));
        assert_eq!(Action::Delete(6), Action::Delete(6));
        assert_eq!(Action::Error("x".into()), Action::Error("x".into()));
        assert_eq!(
            Action::Permission("authorized".into()),
            Action::Permission("authorized".into())
        );
        assert_eq!(
            Action::Update(UpdateState::Checking),
            Action::Update(UpdateState::Checking)
        );
    }
}
