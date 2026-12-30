//! Windows native integrations: registry preferences/autostart, WinRT toast
//! notifications with activation callbacks, AUMID identity and locale lookup.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use async_channel::Sender;
use nexthrum_core::GotifyMessage;
use windows::core::{Interface, HSTRING};
use windows::Data::Xml::Dom::XmlDocument;
use windows::Foundation::TypedEventHandler;
use windows::Win32::Globalization::GetUserDefaultLocaleName;
use windows::Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID;
use windows::UI::Notifications::{
    ToastActivatedEventArgs, ToastNotification, ToastNotificationManager,
};
use windows_registry::CURRENT_USER;

use crate::notifications::{
    build_toast_xml, notification_title, parse_launch_argument, PermissionStatus,
};
use crate::{Action, Language, Preferences};

const APP_USER_MODEL_ID: &str = "com.nexthrum.app";
const PREFS_KEY: &str = r"Software\Nexthrum\Preferences";
const RUN_KEY: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Run";
const APPROVED_KEY: &str =
    r"SOFTWARE\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";
const AUTOSTART_VALUE: &str = "Nexthrum";
const MAX_RETAINED_TOASTS: usize = 32;
// StartupApproved "enabled" state (as written by Windows when a user enables
// the entry in Task Manager / Settings).
const STARTUP_ENABLED: [u8; 12] = [0x02, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];

pub(crate) fn load_preferences() -> Preferences {
    let Ok(key) = CURRENT_USER.open(PREFS_KEY) else {
        return Preferences::default();
    };
    let read_string = |name: &str| key.get_string(name).ok();
    let read_bool = |name: &str| key.get_u32(name).ok().map(|value| value != 0);
    let theme = read_string("Theme");
    let language = read_string("Language");
    let hide_dock = read_bool("HideDock");
    let auto_update = read_bool("AutoUpdate");
    Preferences::from_stored(
        theme.as_deref(),
        language.as_deref(),
        hide_dock,
        auto_update,
        None,
    )
}

pub(crate) fn save_preferences(preferences: &Preferences) -> Result<(), String> {
    let key = CURRENT_USER
        .create(PREFS_KEY)
        .map_err(|error| format!("could not open preferences registry key: {error}"))?;
    key.set_string("Theme", preferences.theme.storage_value())
        .map_err(|error| format!("could not save theme preference: {error}"))?;
    key.set_string("Language", preferences.language.storage_value())
        .map_err(|error| format!("could not save language preference: {error}"))?;
    key.set_u32("HideDock", preferences.hide_dock as u32)
        .map_err(|error| format!("could not save Dock preference: {error}"))?;
    key.set_u32("AutoUpdate", preferences.auto_update as u32)
        .map_err(|error| format!("could not save update preference: {error}"))?;
    Ok(())
}

pub(crate) fn apply_language(_language: Language) -> Result<(), String> {
    // Windows keeps the app language as a host preference; the UI resolves it
    // through `Preferences::is_chinese` on launch. Nothing process-wide to set.
    Ok(())
}

pub(crate) fn apply_dock_visibility(_hidden: bool) -> Result<(), String> {
    // Windows has no Dock equivalent; the preference is retained for parity.
    Ok(())
}

pub(crate) fn system_is_chinese() -> bool {
    let mut buffer = [0u16; 85];
    let length = unsafe { GetUserDefaultLocaleName(&mut buffer) };
    if length > 0 {
        let end = (length as usize - 1).min(buffer.len());
        let locale = String::from_utf16_lossy(&buffer[..end]);
        return crate::preferences::is_chinese_locale(&locale);
    }
    let fallback = std::env::var("LANG").unwrap_or_default();
    crate::preferences::is_chinese_locale(&fallback)
}

fn autostart_command() -> Result<String, String> {
    let exe = std::env::current_exe()
        .map_err(|error| format!("could not resolve executable path: {error}"))?;
    Ok(format!("\"{}\"", exe.display()))
}

fn autostart_is_enabled() -> bool {
    CURRENT_USER
        .open(RUN_KEY)
        .and_then(|key| key.get_string(AUTOSTART_VALUE))
        .is_ok()
}

fn enable_autostart() -> Result<(), String> {
    let command = autostart_command()?;
    let key = CURRENT_USER
        .create(RUN_KEY)
        .map_err(|error| format!("could not open the startup registry key: {error}"))?;
    key.set_string(AUTOSTART_VALUE, command)
        .map_err(|error| format!("could not enable launch at login: {error}"))?;
    if let Ok(approved) = CURRENT_USER.options().write().open(APPROVED_KEY) {
        let _ = approved.set_bytes(
            AUTOSTART_VALUE,
            windows_registry::Type::Bytes,
            &STARTUP_ENABLED,
        );
    }
    Ok(())
}

fn disable_autostart() -> Result<(), String> {
    let key = match CURRENT_USER.open(RUN_KEY) {
        Ok(key) => key,
        Err(_) => return Ok(()),
    };
    let _ = key.remove_value(AUTOSTART_VALUE);
    if let Ok(approved) = CURRENT_USER.options().write().open(APPROVED_KEY) {
        let _ = approved.remove_value(AUTOSTART_VALUE);
    }
    Ok(())
}

pub(crate) fn set_autostart(enabled: bool) -> Result<(), String> {
    if crate::notifications::autostart_needs_change(autostart_is_enabled(), enabled) {
        if enabled {
            enable_autostart()
        } else {
            disable_autostart()
        }
    } else {
        Ok(())
    }
}

fn query_permission_status() -> PermissionStatus {
    let app_id = HSTRING::from(APP_USER_MODEL_ID);
    match ToastNotificationManager::CreateToastNotifierWithId(&app_id)
        .and_then(|notifier| notifier.Setting())
    {
        Ok(setting) => PermissionStatus::from_windows_setting(setting.0),
        Err(_) => PermissionStatus::Unavailable,
    }
}

fn register_app_identity() {
    let app_id = HSTRING::from(APP_USER_MODEL_ID);
    let _ = unsafe { SetCurrentProcessExplicitAppUserModelID(&app_id) };
    if let Ok(key) = CURRENT_USER.create(format!(
        r"Software\Classes\AppUserModelId\{APP_USER_MODEL_ID}"
    )) {
        let _ = key.set_string("DisplayName", "Nexthrum");
    }
}

pub(crate) struct Notifications {
    tx: Sender<Action>,
    chinese: Arc<AtomicBool>,
    retained_toasts: RefCell<VecDeque<ToastNotification>>,
}

impl Notifications {
    pub(crate) fn new(tx: Sender<Action>, chinese: bool) -> Result<Self, String> {
        register_app_identity();
        let notifications = Self {
            tx,
            chinese: Arc::new(AtomicBool::new(chinese)),
            retained_toasts: RefCell::new(VecDeque::new()),
        };
        notifications.emit_permission();
        Ok(notifications)
    }

    fn emit_permission(&self) {
        let status = query_permission_status();
        let chinese = self.chinese.load(Ordering::Relaxed);
        let _ = self
            .tx
            .try_send(Action::Permission(status.display(chinese).to_string()));
    }

    pub(crate) fn set_chinese(&self, value: bool) {
        self.chinese.store(value, Ordering::Relaxed);
        self.emit_permission();
    }

    pub(crate) fn request_permission(&self) {
        // Windows toasts do not have a runtime permission prompt; report the
        // current system setting so the UI can point users at Settings if off.
        self.emit_permission();
    }

    pub(crate) fn notify(
        &self,
        message: &GotifyMessage,
        preferences: &Preferences,
    ) -> Result<(), String> {
        let app_id = HSTRING::from(APP_USER_MODEL_ID);
        let notifier = ToastNotificationManager::CreateToastNotifierWithId(&app_id)
            .map_err(|error| format!("could not access Windows notifications: {error}"))?;
        let setting = notifier
            .Setting()
            .map_err(|error| format!("could not read Windows notification settings: {error}"))?;
        let status = PermissionStatus::from_windows_setting(setting.0);
        if !status.is_authorized() {
            let chinese = self.chinese.load(Ordering::Relaxed);
            let _ = self
                .tx
                .try_send(Action::Permission(status.display(chinese).to_string()));
            log::debug!("skipping notification: permission {}", status.as_str());
            return Ok(());
        }

        let title = notification_title(message, preferences);
        let xml = build_toast_xml(message.id, &title, &message.message);
        let document = XmlDocument::new()
            .map_err(|error| format!("could not create notification XML: {error}"))?;
        document
            .LoadXml(&HSTRING::from(xml))
            .map_err(|error| format!("could not load notification XML: {error}"))?;
        let toast = ToastNotification::CreateToastNotification(&document)
            .map_err(|error| format!("could not create Windows notification: {error}"))?;

        let tx = self.tx.clone();
        let fallback_message_id = message.id;
        let handler = TypedEventHandler::new(
            move |_sender: windows::core::Ref<'_, ToastNotification>,
                  args: windows::core::Ref<'_, windows::core::IInspectable>| {
                let mut message_id = None;
                if let Some(args) = args.as_ref() {
                    if let Ok(activated) = args.cast::<ToastActivatedEventArgs>() {
                        if let Ok(arguments) = activated.Arguments() {
                            message_id = parse_launch_argument(&arguments.to_string());
                        }
                    }
                }
                let _ = tx.try_send(Action::Show(message_id.unwrap_or(fallback_message_id)));
                Ok(())
            },
        );
        toast
            .Activated(&handler)
            .map_err(|error| format!("could not attach notification click handler: {error}"))?;
        notifier
            .Show(&toast)
            .map_err(|error| format!("could not show Windows notification: {error}"))?;

        if let Ok(mut retained) = self.retained_toasts.try_borrow_mut() {
            retained.push_back(toast);
            while retained.len() > MAX_RETAINED_TOASTS {
                retained.pop_front();
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use crate::notifications::PermissionStatus;

    #[test]
    fn toast_setting_maps_to_permission_status() {
        assert_eq!(
            PermissionStatus::from_windows_setting(0),
            PermissionStatus::Authorized
        );
        assert_eq!(
            PermissionStatus::from_windows_setting(2),
            PermissionStatus::Denied
        );
    }
}
