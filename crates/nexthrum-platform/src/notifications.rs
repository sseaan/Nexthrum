//! Shared notification helpers (pure logic, no OS calls).
//!
//! Keeps notification payload encoding, click routing and permission status
//! strings consistent across the macOS and Windows native backends.

#[cfg(target_os = "macos")]
use std::sync::atomic::{AtomicU64, Ordering};

use nexthrum_core::GotifyMessage;

use crate::Preferences;

/// Normalized notification permission state.
///
/// Sent to the UI through [`crate::Action::Permission`] as its lowercase
/// [`PermissionStatus::as_str`] value.
#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PermissionStatus {
    NotDetermined,
    Denied,
    Authorized,
    Provisional,
    Ephemeral,
    Unavailable,
}

impl PermissionStatus {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            PermissionStatus::NotDetermined => "not_determined",
            PermissionStatus::Denied => "denied",
            PermissionStatus::Authorized => "authorized",
            PermissionStatus::Provisional => "provisional",
            PermissionStatus::Ephemeral => "ephemeral",
            PermissionStatus::Unavailable => "unavailable",
        }
    }

    /// User-facing label shown in the settings permission row.
    pub(crate) const fn display(self, chinese: bool) -> &'static str {
        match (self, chinese) {
            (PermissionStatus::NotDetermined, false) => "Not requested",
            (PermissionStatus::NotDetermined, true) => "尚未请求",
            (PermissionStatus::Denied, false) => "Disabled in System Settings",
            (PermissionStatus::Denied, true) => "已在系统设置中禁用",
            (PermissionStatus::Authorized, false) => "Enabled",
            (PermissionStatus::Authorized, true) => "已启用",
            (PermissionStatus::Provisional, false) => "Enabled (provisional)",
            (PermissionStatus::Provisional, true) => "已启用（临时）",
            (PermissionStatus::Ephemeral, false) => "Enabled",
            (PermissionStatus::Ephemeral, true) => "已启用",
            (PermissionStatus::Unavailable, false) => "Unavailable",
            (PermissionStatus::Unavailable, true) => "不可用",
        }
    }

    pub(crate) const fn is_authorized(self) -> bool {
        matches!(
            self,
            PermissionStatus::Authorized
                | PermissionStatus::Provisional
                | PermissionStatus::Ephemeral
        )
    }

    /// Map the WinRT `NotificationSetting` integer values to the shared state.
    #[cfg(any(target_os = "windows", test))]
    pub(crate) const fn from_windows_setting(value: i32) -> Self {
        match value {
            0 => PermissionStatus::Authorized,
            1..=4 => PermissionStatus::Denied,
            _ => PermissionStatus::Unavailable,
        }
    }
}

/// True when the OS launch-at-login entry must be touched.
#[cfg(any(target_os = "windows", test))]
pub(crate) fn autostart_needs_change(current_enabled: bool, desired: bool) -> bool {
    current_enabled != desired
}

#[cfg(target_os = "macos")]
static NOTIFICATION_NONCE: AtomicU64 = AtomicU64::new(1);

#[cfg(target_os = "macos")]
pub(crate) fn next_nonce() -> u64 {
    NOTIFICATION_NONCE.fetch_add(1, Ordering::Relaxed)
}

/// Identifier used for a macOS `UNNotificationRequest`.
#[cfg(target_os = "macos")]
pub(crate) fn notification_identifier(message_id: i64, nonce: u64) -> String {
    format!("nexthrum-message-{message_id}-{nonce}")
}

/// Extract the Gotify message id from a notification request identifier.
#[cfg(target_os = "macos")]
pub(crate) fn parse_notification_identifier(identifier: &str) -> Option<i64> {
    let rest = identifier.strip_prefix("nexthrum-message-")?;
    let digits = rest.split('-').next().unwrap_or("");
    if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    digits.parse::<i64>().ok()
}

/// Launch argument carried by a Windows toast and returned on activation.
#[cfg(any(target_os = "windows", test))]
pub(crate) fn launch_argument(message_id: i64) -> String {
    format!("nexthrum-message:{message_id}")
}

#[cfg(any(target_os = "windows", test))]
pub(crate) fn parse_launch_argument(argument: &str) -> Option<i64> {
    let digits = argument.strip_prefix("nexthrum-message:")?;
    if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    digits.parse::<i64>().ok()
}

/// Notification title: Gotify title, or a localized fallback when empty.
pub(crate) fn notification_title(message: &GotifyMessage, preferences: &Preferences) -> String {
    let title = message.title.trim();
    if !title.is_empty() {
        return title.to_string();
    }
    fallback_title(preferences)
}

fn fallback_title(preferences: &Preferences) -> String {
    if preferences.is_chinese() {
        "Gotify 消息".to_string()
    } else {
        "Gotify message".to_string()
    }
}

#[cfg(any(target_os = "windows", test))]
pub(crate) fn escape_xml(value: &str) -> String {
    let mut escaped = String::with_capacity(value.len());
    for ch in value.chars() {
        match ch {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '"' => escaped.push_str("&quot;"),
            '\'' => escaped.push_str("&apos;"),
            _ => escaped.push(ch),
        }
    }
    escaped
}

/// Build the Windows toast XML payload.
#[cfg(any(target_os = "windows", test))]
pub(crate) fn build_toast_xml(message_id: i64, title: &str, body: &str) -> String {
    let title = escape_xml(title);
    let body = escape_xml(body);
    format!(
        "<toast launch=\"{}\"><visual><binding template=\"ToastGeneric\"><text>{}</text><text>{}</text></binding></visual><audio src=\"ms-winsoundevent:Notification.Default\"/></toast>",
        escape_xml(&launch_argument(message_id)),
        title,
        body
    )
}

#[cfg(test)]
mod tests {
    use super::{
        autostart_needs_change, build_toast_xml, escape_xml, launch_argument, notification_title,
        parse_launch_argument, PermissionStatus,
    };
    use crate::Preferences;
    use nexthrum_core::GotifyMessage;

    fn message(title: &str) -> GotifyMessage {
        GotifyMessage {
            id: 7,
            appid: 1,
            message: "body".into(),
            title: title.into(),
            priority: 5,
            date: "2026-01-01T00:00:00Z".into(),
            extras: None,
            read: false,
            received_at: "2026-01-01T00:00:01Z".into(),
        }
    }

    #[test]
    fn autostart_is_only_touched_when_state_differs() {
        assert!(!autostart_needs_change(true, true));
        assert!(!autostart_needs_change(false, false));
        assert!(autostart_needs_change(false, true));
        assert!(autostart_needs_change(true, false));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn notification_identifier_round_trips_and_rejects_garbage() {
        use super::{notification_identifier, parse_notification_identifier};
        let identifier = notification_identifier(42, 99);
        assert_eq!(identifier, "nexthrum-message-42-99");
        assert_eq!(parse_notification_identifier(&identifier), Some(42));
        assert_eq!(parse_notification_identifier("nexthrum-message-7"), Some(7));
        assert_eq!(parse_notification_identifier("other-42-1"), None);
        assert_eq!(parse_notification_identifier("nexthrum-message--1"), None);
        assert_eq!(
            parse_notification_identifier("nexthrum-message-abc-1"),
            None
        );
        assert_eq!(parse_notification_identifier("nexthrum-message-"), None);
    }

    #[test]
    fn windows_launch_argument_round_trips() {
        assert_eq!(launch_argument(123), "nexthrum-message:123");
        assert_eq!(parse_launch_argument("nexthrum-message:123"), Some(123));
        assert_eq!(parse_launch_argument("nexthrum-message:"), None);
        assert_eq!(parse_launch_argument("other:123"), None);
        assert_eq!(parse_launch_argument("nexthrum-message:-1"), None);
    }

    #[test]
    fn permission_status_strings_and_authorization() {
        assert_eq!(PermissionStatus::NotDetermined.as_str(), "not_determined");
        assert_eq!(PermissionStatus::Denied.as_str(), "denied");
        assert_eq!(PermissionStatus::Authorized.as_str(), "authorized");
        assert_eq!(PermissionStatus::Provisional.as_str(), "provisional");
        assert_eq!(PermissionStatus::Ephemeral.as_str(), "ephemeral");
        assert_eq!(PermissionStatus::Unavailable.as_str(), "unavailable");
        assert_eq!(PermissionStatus::Authorized.display(false), "Enabled");
        assert_eq!(PermissionStatus::Authorized.display(true), "已启用");
        assert_eq!(PermissionStatus::Denied.display(true), "已在系统设置中禁用");
        assert_eq!(PermissionStatus::Unavailable.display(false), "Unavailable");
        assert!(PermissionStatus::Authorized.is_authorized());
        assert!(PermissionStatus::Provisional.is_authorized());
        assert!(PermissionStatus::Ephemeral.is_authorized());
        assert!(!PermissionStatus::Denied.is_authorized());
        assert!(!PermissionStatus::NotDetermined.is_authorized());
    }

    #[test]
    fn windows_toast_setting_maps_to_permission_status() {
        assert_eq!(
            PermissionStatus::from_windows_setting(0),
            PermissionStatus::Authorized
        );
        for disabled in 1..=4 {
            assert_eq!(
                PermissionStatus::from_windows_setting(disabled),
                PermissionStatus::Denied
            );
        }
        assert_eq!(
            PermissionStatus::from_windows_setting(99),
            PermissionStatus::Unavailable
        );
    }

    #[test]
    fn notification_title_falls_back_by_language() {
        let english = Preferences {
            language: crate::Language::English,
            ..Default::default()
        };
        assert_eq!(notification_title(&message("Alert"), &english), "Alert");
        assert_eq!(
            notification_title(&message("  "), &english),
            "Gotify message"
        );
        let chinese = Preferences {
            language: crate::Language::Chinese,
            ..Default::default()
        };
        assert_eq!(notification_title(&message(""), &chinese), "Gotify 消息");
    }

    #[test]
    fn xml_escaping_escapes_all_markup_characters() {
        assert_eq!(
            escape_xml(r#"<a href="x">Tom & 'Jerry'</a>"#),
            "&lt;a href=&quot;x&quot;&gt;Tom &amp; &apos;Jerry&apos;&lt;/a&gt;"
        );
    }

    #[test]
    fn toast_xml_contains_launch_argument_and_escaped_text() {
        let xml = build_toast_xml(9, "Hello <world>", "a & b");
        assert!(xml.starts_with("<toast launch=\"nexthrum-message:9\">"));
        assert!(xml.contains("<text>Hello &lt;world&gt;</text>"));
        assert!(xml.contains("<text>a &amp; b</text>"));
        assert!(xml.contains("ToastGeneric"));
        assert!(!xml.contains("Hello <world>"));
    }
}
