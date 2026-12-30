//! Cross-platform tray / menu bar integration built on `tray-icon` and `muda`.
//!
//! Windows gets a tray icon with an unread dot, tooltip and menu
//! (messages / settings / quit). macOS gets a status-bar item with a native
//! menu that additionally exposes the three most recent messages with
//! open / mark-read / delete actions.

use std::sync::{Mutex, OnceLock};

use async_channel::Sender;
use nexthrum_core::{MessageListItem, MessageSnapshot};
#[cfg(target_os = "macos")]
use tray_icon::menu::Submenu;
use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
#[cfg(target_os = "windows")]
use tray_icon::{MouseButton, MouseButtonState};
use tray_icon::{TrayIcon, TrayIconBuilder, TrayIconEvent};

use crate::{icon, Action, Preferences};

const MENU_HEADER: &str = "header";
const MENU_OPEN: &str = "open";
const MENU_SETTINGS: &str = "settings";
const MENU_QUIT: &str = "quit";
const RECENT_OPEN_PREFIX: &str = "recent-open:";
const RECENT_READ_PREFIX: &str = "recent-read:";
const RECENT_DELETE_PREFIX: &str = "recent-delete:";

/// Fixed identity so Windows can remember the icon's taskbar pin/overflow
/// preference across executable path changes.
const TRAY_GUID: u128 = 0x4e45_5854_4852_554d_5f50_4c41_5446_4f52;

const MAX_RECENT: usize = 3;
#[cfg(target_os = "macos")]
const MAX_TITLE_CHARS: usize = 40;

static EVENT_SENDER: OnceLock<Mutex<Option<Sender<Action>>>> = OnceLock::new();
static EVENT_HANDLERS: OnceLock<()> = OnceLock::new();

fn sender_slot() -> &'static Mutex<Option<Sender<Action>>> {
    EVENT_SENDER.get_or_init(|| Mutex::new(None))
}

fn dispatch(action: Action) {
    let sender = sender_slot().lock().ok().and_then(|slot| slot.clone());
    if let Some(sender) = sender {
        let _ = sender.try_send(action);
    }
}

/// Install global menu/tray event handlers and route their events to `tx`.
///
/// `tray-icon`/`muda` keep process-global event handlers; the handler is
/// installed once and forwards to the latest sender stored in the static slot,
/// which also keeps repeated `Platform::new` calls (e.g. in tests or restarts)
/// working.
pub(crate) fn install_event_handlers(tx: Sender<Action>) {
    if let Ok(mut slot) = sender_slot().lock() {
        *slot = Some(tx);
    }
    let _ = EVENT_HANDLERS.get_or_init(|| {
        MenuEvent::set_event_handler(Some(|event: MenuEvent| {
            if let Some(action) = action_for_menu_id(&event.id.0) {
                dispatch(action);
            }
        }));
        TrayIconEvent::set_event_handler(Some(|event: TrayIconEvent| {
            if let Some(action) = action_for_tray_event(&event) {
                dispatch(action);
            }
        }));
    });
}

/// Map a menu item id to an [`Action`]. Kept pure so it can be unit-tested.
pub(crate) fn action_for_menu_id(id: &str) -> Option<Action> {
    match id {
        MENU_OPEN => return Some(Action::Open),
        MENU_SETTINGS => return Some(Action::Settings),
        MENU_QUIT => return Some(Action::Quit),
        _ => {}
    }
    if let Some(raw) = id.strip_prefix(RECENT_OPEN_PREFIX) {
        return parse_message_id(raw).map(Action::Show);
    }
    if let Some(raw) = id.strip_prefix(RECENT_READ_PREFIX) {
        return parse_message_id(raw).map(Action::MarkRead);
    }
    if let Some(raw) = id.strip_prefix(RECENT_DELETE_PREFIX) {
        return parse_message_id(raw).map(Action::Delete);
    }
    None
}

fn parse_message_id(raw: &str) -> Option<i64> {
    if raw.is_empty() || !raw.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    raw.parse::<i64>().ok()
}

/// Map a tray icon click to an action. On macOS the status item menu is shown
/// on click, so no action is generated; on Windows a left click opens the
/// main window while the context menu stays on right click.
pub(crate) fn action_for_tray_event(event: &TrayIconEvent) -> Option<Action> {
    #[cfg(target_os = "windows")]
    {
        if let TrayIconEvent::Click {
            button: MouseButton::Left,
            button_state: MouseButtonState::Up,
            ..
        } = event
        {
            return Some(Action::Open);
        }
    }
    let _ = event;
    None
}

/// Localized tray/menu labels.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Labels {
    chinese: bool,
}

impl Labels {
    pub(crate) fn new(chinese: bool) -> Self {
        Self { chinese }
    }

    #[cfg(target_os = "macos")]
    pub(crate) fn chinese(self) -> bool {
        self.chinese
    }

    pub(crate) fn summary(self, unread: i64) -> String {
        unread_summary(self.chinese, unread)
    }

    pub(crate) fn open_messages(self) -> &'static str {
        if self.chinese {
            "打开消息"
        } else {
            "Open Messages"
        }
    }

    pub(crate) fn settings(self) -> &'static str {
        if self.chinese {
            "设置…"
        } else {
            "Settings…"
        }
    }

    pub(crate) fn quit(self) -> &'static str {
        if self.chinese {
            "退出 Nexthrum"
        } else {
            "Quit Nexthrum"
        }
    }

    #[cfg(target_os = "macos")]
    pub(crate) fn open(self) -> &'static str {
        if self.chinese {
            "打开"
        } else {
            "Open"
        }
    }

    #[cfg(target_os = "macos")]
    pub(crate) fn mark_read(self) -> &'static str {
        if self.chinese {
            "标记为已读"
        } else {
            "Mark as Read"
        }
    }

    #[cfg(target_os = "macos")]
    pub(crate) fn delete(self) -> &'static str {
        if self.chinese {
            "删除"
        } else {
            "Delete"
        }
    }
}

pub(crate) fn unread_summary(chinese: bool, unread: i64) -> String {
    let unread = unread.max(0);
    if unread == 0 {
        return "Nexthrum".to_string();
    }
    if chinese {
        format!("Nexthrum — {unread} 条未读")
    } else if unread == 1 {
        "Nexthrum — 1 unread".to_string()
    } else {
        format!("Nexthrum — {unread} unread")
    }
}

/// Number shown next to the macOS status item; `None` hides the count.
#[cfg(target_os = "macos")]
pub(crate) fn mac_title(unread: i64) -> Option<String> {
    (unread > 0).then(|| unread.to_string())
}

/// Keep only the newest three messages for the macOS recent-message menu.
pub(crate) fn recent_messages(snapshot: &MessageSnapshot) -> Vec<MessageListItem> {
    snapshot.messages.iter().take(MAX_RECENT).cloned().collect()
}

#[cfg(target_os = "macos")]
pub(crate) fn display_title(title: &str, body: &str, chinese: bool) -> String {
    let normalize = |raw: &str| raw.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut text = normalize(title);
    if text.is_empty() {
        text = normalize(body);
    }
    if text.is_empty() {
        return if chinese {
            "Gotify 消息".to_string()
        } else {
            "Gotify message".to_string()
        };
    }
    if text.chars().count() > MAX_TITLE_CHARS {
        let mut shortened: String = text.chars().take(MAX_TITLE_CHARS - 1).collect();
        shortened.push('…');
        text = shortened;
    }
    text
}

fn menu_err(error: impl std::fmt::Display) -> String {
    format!("could not build tray menu: {error}")
}

fn build_menu(labels: Labels, unread: i64, recent: &[MessageListItem]) -> Result<Menu, String> {
    let menu = Menu::new();

    menu.append(&MenuItem::with_id(
        MENU_HEADER,
        labels.summary(unread),
        false,
        None,
    ))
    .map_err(menu_err)?;

    #[cfg(target_os = "macos")]
    if !recent.is_empty() {
        let separator = PredefinedMenuItem::separator();
        menu.append(&separator).map_err(menu_err)?;
        for message in recent {
            let open = MenuItem::with_id(
                format!("{RECENT_OPEN_PREFIX}{}", message.id),
                labels.open(),
                true,
                None,
            );
            let mark_read = MenuItem::with_id(
                format!("{RECENT_READ_PREFIX}{}", message.id),
                labels.mark_read(),
                !message.read,
                None,
            );
            let delete = MenuItem::with_id(
                format!("{RECENT_DELETE_PREFIX}{}", message.id),
                labels.delete(),
                true,
                None,
            );
            let submenu = Submenu::with_id_and_items(
                format!("recent:{}", message.id),
                display_title(&message.title, &message.message, labels.chinese()),
                true,
                &[&open, &mark_read, &delete],
            )
            .map_err(menu_err)?;
            menu.append(&submenu).map_err(menu_err)?;
        }
    }
    #[cfg(not(target_os = "macos"))]
    let _ = recent;

    let separator = PredefinedMenuItem::separator();
    menu.append(&separator).map_err(menu_err)?;
    menu.append(&MenuItem::with_id(
        MENU_OPEN,
        labels.open_messages(),
        true,
        None,
    ))
    .map_err(menu_err)?;
    menu.append(&MenuItem::with_id(
        MENU_SETTINGS,
        labels.settings(),
        true,
        None,
    ))
    .map_err(menu_err)?;
    let separator = PredefinedMenuItem::separator();
    menu.append(&separator).map_err(menu_err)?;
    menu.append(&MenuItem::with_id(MENU_QUIT, labels.quit(), true, None))
        .map_err(menu_err)?;

    Ok(menu)
}

/// Owns the live tray/status item and its last rendered state.
pub(crate) struct Tray {
    icon: TrayIcon,
    labels: Labels,
    unread: i64,
    recent: Vec<MessageListItem>,
}

impl Tray {
    pub(crate) fn new(preferences: &Preferences) -> Result<Self, String> {
        let labels = Labels::new(preferences.is_chinese());
        let menu = build_menu(labels, 0, &[])?;
        let is_macos = cfg!(target_os = "macos");
        let tray_icon = icon::tray_icon(is_macos, false)?;

        let mut builder = TrayIconBuilder::new()
            .with_icon(tray_icon)
            .with_menu(Box::new(menu))
            .with_tooltip(labels.summary(0))
            .with_guid(TRAY_GUID)
            .with_menu_on_left_click(true)
            .with_menu_on_right_click(true);
        #[cfg(target_os = "macos")]
        {
            builder = builder.with_icon_as_template(true);
        }
        #[cfg(target_os = "windows")]
        {
            // Left click opens the app; the menu stays on right click.
            builder = builder.with_menu_on_left_click(false);
        }

        let icon = builder
            .build()
            .map_err(|error| format!("could not create tray icon: {error}"))?;

        Ok(Self {
            icon,
            labels,
            unread: 0,
            recent: Vec::new(),
        })
    }

    pub(crate) fn update(
        &mut self,
        preferences: &Preferences,
        snapshot: &MessageSnapshot,
    ) -> Result<(), String> {
        self.labels = Labels::new(preferences.is_chinese());
        self.unread = snapshot.unread_count.max(0);
        self.recent = recent_messages(snapshot);
        self.sync()
    }

    pub(crate) fn apply_preferences(&mut self, preferences: &Preferences) -> Result<(), String> {
        self.labels = Labels::new(preferences.is_chinese());
        self.sync()
    }

    fn sync(&mut self) -> Result<(), String> {
        let menu = build_menu(self.labels, self.unread, &self.recent)?;
        self.icon.set_menu(Some(Box::new(menu)));

        #[cfg(target_os = "macos")]
        {
            self.icon.set_title(mac_title(self.unread).as_deref());
        }
        #[cfg(not(target_os = "macos"))]
        {
            let unread = self.unread > 0;
            let tray_icon = icon::tray_icon(false, unread)?;
            self.icon
                .set_icon(Some(tray_icon))
                .map_err(|error| format!("could not update tray icon: {error}"))?;
        }

        self.icon
            .set_tooltip(Some(self.labels.summary(self.unread)))
            .map_err(|error| format!("could not update tray tooltip: {error}"))?;

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::{action_for_menu_id, recent_messages, unread_summary, TRAY_GUID};
    use crate::Action;
    use nexthrum_core::{MessageListItem, MessageSnapshot};

    fn item(id: i64, title: &str, read: bool) -> MessageListItem {
        MessageListItem {
            id,
            appid: 1,
            message: "body".into(),
            title: title.into(),
            priority: 5,
            date: "2026-01-01T00:00:00Z".into(),
            read,
            received_at: "2026-01-01T00:00:01Z".into(),
        }
    }

    #[test]
    fn fixed_tray_guid_fits_in_u128() {
        assert_ne!(TRAY_GUID, 0);
    }

    #[test]
    fn menu_ids_map_to_actions() {
        assert_eq!(action_for_menu_id("open"), Some(Action::Open));
        assert_eq!(action_for_menu_id("settings"), Some(Action::Settings));
        assert_eq!(action_for_menu_id("quit"), Some(Action::Quit));
        assert_eq!(action_for_menu_id("recent-open:12"), Some(Action::Show(12)));
        assert_eq!(
            action_for_menu_id("recent-read:7"),
            Some(Action::MarkRead(7))
        );
        assert_eq!(
            action_for_menu_id("recent-delete:99"),
            Some(Action::Delete(99))
        );
        assert_eq!(action_for_menu_id("header"), None);
        assert_eq!(action_for_menu_id("recent-open:"), None);
        assert_eq!(action_for_menu_id("recent-open:abc"), None);
        assert_eq!(action_for_menu_id("recent-read:-1"), None);
        assert_eq!(action_for_menu_id("unknown"), None);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn labels_localize_between_english_and_chinese() {
        use super::Labels;
        let en = Labels::new(false);
        assert_eq!(en.open_messages(), "Open Messages");
        assert_eq!(en.settings(), "Settings…");
        assert_eq!(en.quit(), "Quit Nexthrum");
        assert_eq!(en.mark_read(), "Mark as Read");
        assert_eq!(en.delete(), "Delete");

        let zh = Labels::new(true);
        assert_eq!(zh.open_messages(), "打开消息");
        assert_eq!(zh.settings(), "设置…");
        assert_eq!(zh.quit(), "退出 Nexthrum");
        assert_eq!(zh.mark_read(), "标记为已读");
        assert_eq!(zh.delete(), "删除");
    }

    #[test]
    fn unread_summary_and_tooltip_match_design() {
        assert_eq!(unread_summary(false, 0), "Nexthrum");
        assert_eq!(unread_summary(false, 1), "Nexthrum — 1 unread");
        assert_eq!(unread_summary(false, 7), "Nexthrum — 7 unread");
        assert_eq!(unread_summary(true, 0), "Nexthrum");
        assert_eq!(unread_summary(true, 12), "Nexthrum — 12 条未读");
        assert_eq!(unread_summary(false, -3), "Nexthrum");
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn mac_title_shows_count_only_when_unread() {
        use super::mac_title;
        assert_eq!(mac_title(0), None);
        assert_eq!(mac_title(3), Some("3".into()));
        assert_eq!(mac_title(-1), None);
    }

    #[test]
    fn recent_messages_are_limited_to_three_and_keep_order() {
        let snapshot = MessageSnapshot {
            messages: vec![
                item(5, "five", false),
                item(4, "four", false),
                item(3, "three", false),
                item(2, "two", false),
            ],
            unread_count: 4,
        };
        let recent = recent_messages(&snapshot);
        assert_eq!(
            recent.iter().map(|message| message.id).collect::<Vec<_>>(),
            vec![5, 4, 3]
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn display_title_falls_back_and_truncates_on_char_boundaries() {
        use super::display_title;
        assert_eq!(display_title("", "", false), "Gotify message");
        assert_eq!(display_title("", "", true), "Gotify 消息");
        assert_eq!(display_title("  ", "body line", false), "body line");
        assert_eq!(
            display_title("Hello\n  world", "ignored", false),
            "Hello world"
        );

        let long = "字".repeat(60);
        let truncated = display_title(&long, "", true);
        assert_eq!(truncated.chars().count(), 40);
        assert!(truncated.ends_with('…'));
    }
}
