//! Desktop application state, event wiring and window lifecycle.

use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

use gpui_kit::base::VirtualListScrollHandle;
use gpui_kit::component::Theme as ComponentTheme;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexthrum_client::{Client, Command, Connection, Event};
use nexthrum_core::{
    AppSettings, GotifyApplication, GotifyMessage, MessageListItem, MessageSnapshot,
};
use nexthrum_platform::{Action, Platform, Preferences, Theme as PrefTheme, UpdateState};

use crate::forms::{FormAction, Forms};
use crate::i18n::Strings;
use crate::model;
use crate::theme;

pub(crate) const ROW_HEIGHT: f32 = 108.0;
const SEARCH_DEBOUNCE: Duration = Duration::from_millis(250);
const TOAST_DURATION: Duration = Duration::from_millis(2600);
const HIGHLIGHT_DURATION: Duration = Duration::from_millis(2400);
const TEST_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum VisibleSource {
    Main,
    Search,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Screen {
    Messages,
    Settings,
}

#[derive(Clone)]
pub enum ConfirmDialog {
    ClearAll { sync_server: bool },
    DeleteMessage { id: i64 },
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ToastKind {
    Success,
    Error,
}

#[derive(Clone)]
pub struct Toast {
    pub message: SharedString,
    pub kind: ToastKind,
}

pub struct FormReset {
    pub settings: AppSettings,
    pub preferences: Preferences,
    pub onboarding: bool,
}

pub struct AppInit {
    pub client: Option<Client>,
    pub platform: Option<Platform>,
    pub preferences: Preferences,
    pub settings: AppSettings,
    pub settings_loaded: bool,
    pub isolated_smoke: bool,
    pub demo_messages: bool,
    pub initial_error: Option<String>,
    pub start_settings: bool,
    pub smoke_root: Option<tempfile::TempDir>,
}

pub struct DesktopApp {
    pub(crate) client: Option<Client>,
    pub(crate) platform: Option<Platform>,
    pub(crate) preferences: Preferences,
    pub(crate) settings: AppSettings,
    pub(crate) settings_loaded: bool,
    pub(crate) onboarding_dismissed: bool,
    pub(crate) screen: Screen,
    pub(crate) isolated_smoke: bool,
    demo_mode: bool,
    _window_subscriptions: Vec<Subscription>,
    _smoke_root: Option<tempfile::TempDir>,
    startup_hidden_applied: bool,
    startup_autostart_applied: bool,

    pub(crate) messages: Vec<MessageListItem>,
    visible_source: VisibleSource,
    pub(crate) visible_indices: Vec<usize>,
    pub(crate) sources: Vec<model::SourceSummary>,
    pub(crate) search_results: Option<Vec<MessageListItem>>,
    pub(crate) search_query: String,
    pub(crate) search_in_flight: bool,
    search_tracker: model::SearchTracker,
    search_generation: u64,
    search_task: Option<Task<()>>,
    pub(crate) pending_clear_search: bool,
    pub(crate) app_names: HashMap<i64, String>,
    pub(crate) unread_count: i64,
    pub(crate) connection: Connection,
    pub(crate) connection_error: Option<String>,
    pub(crate) error_banner: Option<String>,

    pub(crate) selected_source: Option<i64>,
    pub(crate) selected_message_id: Option<i64>,
    pub(crate) highlighted_message_id: Option<i64>,
    highlight_generation: u64,

    pub(crate) search_input: Entity<InputState>,
    pub(crate) forms: Option<Entity<Forms>>,
    _forms_subscription: Option<Subscription>,
    _subscriptions: Vec<Subscription>,
    pending_forms_reset: Option<FormReset>,
    pub(crate) confirm: Option<ConfirmDialog>,
    pub(crate) toast: Option<Toast>,
    toast_generation: u64,
    pub(crate) update_state: UpdateState,
    pub(crate) update_dismissed: bool,
    pub(crate) permission: String,
    pub(crate) testing: bool,
    testing_generation: u64,
    pending_save_preferences: Option<Preferences>,
    save_gate: model::SaveGate,
    forms_status_sent: Option<(String, Option<String>, bool, bool)>,

    pub(crate) list_scroll: VirtualListScrollHandle,
    pub(crate) row_sizes: Rc<Vec<Size<Pixels>>>,
    pub(crate) rendered_frames: u64,
    pub(crate) first_frame_presented: bool,
    pub(crate) last_viewport: Option<Size<Pixels>>,
    pub(crate) quitting: bool,
}

impl DesktopApp {
    pub fn new(window: &mut Window, cx: &mut Context<Self>, init: AppInit) -> Self {
        let strings = Strings::new(init.preferences.is_chinese());
        let placeholder = strings.search_placeholder();
        let search_input = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
        let search_sub = cx.subscribe(&search_input, |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                this.on_search_changed(cx);
            }
        });

        let mut app = Self {
            client: init.client,
            platform: init.platform,
            preferences: init.preferences,
            settings: init.settings,
            settings_loaded: init.settings_loaded || init.isolated_smoke,
            onboarding_dismissed: init.isolated_smoke,
            screen: if init.start_settings {
                Screen::Settings
            } else {
                Screen::Messages
            },
            isolated_smoke: init.isolated_smoke,
            demo_mode: init.demo_messages,
            _window_subscriptions: Vec::new(),
            _smoke_root: init.smoke_root,
            startup_hidden_applied: false,
            startup_autostart_applied: false,
            messages: Vec::new(),
            visible_source: VisibleSource::Main,
            visible_indices: Vec::new(),
            sources: Vec::new(),
            search_results: None,
            search_query: String::new(),
            search_in_flight: false,
            search_tracker: model::SearchTracker::default(),
            search_generation: 0,
            search_task: None,
            pending_clear_search: false,
            app_names: HashMap::new(),
            unread_count: 0,
            connection: Connection::Disconnected,
            connection_error: None,
            error_banner: init.initial_error,
            selected_source: None,
            selected_message_id: None,
            highlighted_message_id: None,
            highlight_generation: 0,
            search_input,
            forms: None,
            _forms_subscription: None,
            _subscriptions: vec![search_sub],
            pending_forms_reset: None,
            confirm: None,
            toast: None,
            toast_generation: 0,
            update_state: UpdateState::Idle,
            update_dismissed: false,
            permission: "unknown".to_string(),
            testing: false,
            testing_generation: 0,
            pending_save_preferences: None,
            save_gate: model::SaveGate::default(),
            forms_status_sent: None,
            list_scroll: VirtualListScrollHandle::new(),
            row_sizes: Rc::new(Vec::new()),
            rendered_frames: 0,
            first_frame_presented: false,
            last_viewport: None,
            quitting: false,
        };
        if init.demo_messages {
            app.seed_demo_messages();
        }
        if init.settings_loaded || init.isolated_smoke {
            app.recompute_visible();
        }
        if app.screen == Screen::Settings {
            app.prepare_forms_reset(false);
        }
        app
    }

    pub fn on_window_ready(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.first_frame_presented = false;
        window.set_window_title("Nexthrum");
        if !self.isolated_smoke {
            let dark = theme::resolve_dark(self.preferences.theme, window.appearance());
            if ComponentTheme::global(cx).is_dark() != dark {
                theme::apply_component_theme(cx, dark);
            }
        }
        let weak = cx.weak_entity();
        window.on_window_should_close(cx, move |_window, cx| {
            let Some(handle) = weak.upgrade() else {
                return true;
            };
            let (quitting, minimize, smoke, has_platform) = {
                let app = handle.read(cx);
                (
                    app.quitting,
                    app.settings.minimize_to_tray,
                    app.isolated_smoke,
                    app.platform.is_some(),
                )
            };
            if !quitting && !smoke && (!minimize || !has_platform) {
                handle.update(cx, |app, cx| app.quit(cx));
            }
            true
        });
        self._window_subscriptions.clear();
        let appearance_sub = cx.observe_window_appearance(window, |this, window, cx| {
            if this.preferences.theme == PrefTheme::System && !this.isolated_smoke {
                let dark = theme::resolve_dark(this.preferences.theme, window.appearance());
                theme::apply_component_theme(cx, dark);
                cx.notify();
            }
        });
        self._window_subscriptions.push(appearance_sub);
        let weak_next = cx.weak_entity();
        window.on_next_frame(move |window, cx| {
            let viewport = window.viewport_size();
            if let Some(handle) = weak_next.upgrade() {
                handle.update(cx, |app, cx| {
                    app.first_frame_presented = true;
                    app.last_viewport = Some(viewport);
                    cx.notify();
                });
            }
        });
        if self.screen == Screen::Settings || self.is_onboarding() {
            self.prepare_forms_reset(self.is_onboarding());
        }
        cx.notify();
    }

    fn seed_demo_messages(&mut self) {
        self.settings_loaded = true;
        self.onboarding_dismissed = true;
        self.connection = Connection::Connected;
        self.app_names = HashMap::from([
            (1, "Deploy Bot".to_string()),
            (2, "Nexthrum CI".to_string()),
            (4, "监控告警".to_string()),
        ]);
        let items = vec![
            (
                101,
                1,
                "Production deploy finished",
                "Release v2.0.1 is live on eu-west-1. All health checks passed and the rolling update completed without errors.",
                5,
                false,
                "2026-10-24T02:31:00Z",
            ),
            (
                102,
                2,
                "Build #4821 failed",
                "cargo test --workspace failed in crates/nexthrum-client: assertion `left == right` failed in runtime::tests::settings_transaction_rolls_back_on_failure.",
                8,
                false,
                "2026-10-24T02:18:00Z",
            ),
            (
                103,
                4,
                "磁盘空间不足",
                "节点 db-primary-01 的 /var/lib/sqlite 使用率已达到 87%，请尽快清理旧备份或扩容。",
                8,
                false,
                "2026-10-24T01:56:00Z",
            ),
            (
                104,
                1,
                "Nightly backup completed",
                "Snapshot backup-20261024 finished in 3m12s, 4.2 GiB uploaded to cold storage.",
                2,
                true,
                "2026-10-23T23:40:00Z",
            ),
            (
                105,
                2,
                "Pull request approved",
                "PR #128 “Refine message list typography and spacing” was approved by two reviewers.",
                3,
                false,
                "2026-10-23T16:05:00Z",
            ),
            (
                106,
                4,
                "服务恢复通知",
                "api-gateway 的 5xx 比例已恢复正常，事件持续 6 分钟。",
                7,
                true,
                "2026-10-23T11:22:00Z",
            ),
            (
                107,
                1,
                "Certificate rotation scheduled",
                "TLS certificate for notifications.example.com will rotate next Tuesday at 03:00 UTC.",
                1,
                true,
                "2026-10-22T09:15:00Z",
            ),
            (
                108,
                2,
                "Dependency audit clean",
                "cargo audit reports 0 vulnerabilities for the desktop workspace.",
                2,
                true,
                "2026-10-21T14:44:00Z",
            ),
        ];
        self.messages = items
            .into_iter()
            .map(
                |(id, appid, title, body, priority, read, date)| MessageListItem {
                    id,
                    appid,
                    message: body.to_string(),
                    title: title.to_string(),
                    priority,
                    date: date.to_string(),
                    read,
                    received_at: date.to_string(),
                },
            )
            .collect();
        self.unread_count = self.messages.iter().filter(|m| !m.read).count() as i64;
        self.rebuild_sources();
        self.recompute_visible();
    }

    pub(crate) fn find_message(&self, id: i64) -> Option<MessageListItem> {
        self.messages
            .iter()
            .find(|message| message.id == id)
            .or_else(|| {
                self.search_results
                    .as_ref()
                    .and_then(|results| results.iter().find(|message| message.id == id))
            })
            .cloned()
    }

    pub(crate) fn selected_message(&self) -> Option<MessageListItem> {
        let id = self.selected_message_id?;
        self.find_message(id)
    }

    pub(crate) fn recompute_visible(&mut self) {
        let searching = !self.search_query.trim().is_empty();
        let search_len = self
            .search_results
            .as_ref()
            .map(|results| results.len())
            .unwrap_or(0);
        self.visible_source = if searching {
            VisibleSource::Search
        } else {
            VisibleSource::Main
        };
        self.visible_indices = model::visible_indices(
            &self.messages,
            search_len,
            &self.search_query,
            self.selected_source,
        );
        self.row_sizes = Rc::new(vec![
            size(px(0.), px(ROW_HEIGHT));
            self.visible_indices.len()
        ]);
    }

    pub(crate) fn visible_len(&self) -> usize {
        self.visible_indices.len()
    }

    pub(crate) fn visible_message(&self, index: usize) -> Option<&MessageListItem> {
        let source_index = *self.visible_indices.get(index)?;
        match self.visible_source {
            VisibleSource::Main => self.messages.get(source_index),
            VisibleSource::Search => self
                .search_results
                .as_ref()
                .and_then(|results| results.get(source_index)),
        }
    }

    pub(crate) fn rebuild_sources(&mut self) {
        self.sources = model::source_summaries(&self.messages, &self.app_names);
    }

    pub(crate) fn is_onboarding(&self) -> bool {
        !self.isolated_smoke
            && model::should_show_onboarding(
                self.settings_loaded,
                &self.settings.server_url,
                self.onboarding_dismissed,
            )
    }

    pub(crate) fn needs_forms(&self) -> bool {
        self.screen == Screen::Settings || self.is_onboarding()
    }

    pub(crate) fn prepare_forms_reset(&mut self, onboarding: bool) {
        self.pending_forms_reset = Some(FormReset {
            settings: self.settings.clone(),
            preferences: self.preferences.clone(),
            onboarding,
        });
    }

    pub(crate) fn sync_forms(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.needs_forms() {
            return;
        }
        if self.forms.is_none() {
            let forms = cx.new(|cx| Forms::new(window, cx));
            let subscription = cx.subscribe(&forms, |this, _forms, action: &FormAction, cx| {
                this.on_form_action(action, cx)
            });
            self.forms = Some(forms);
            self._forms_subscription = Some(subscription);
            self.pending_forms_reset = Some(FormReset {
                settings: self.settings.clone(),
                preferences: self.preferences.clone(),
                onboarding: self.is_onboarding(),
            });
        }
        if let Some(reset) = self.pending_forms_reset.take()
            && let Some(forms) = self.forms.clone()
        {
            forms.update(cx, |forms, cx| {
                forms.reset(
                    &reset.settings,
                    &reset.preferences,
                    reset.onboarding,
                    window,
                    cx,
                );
            });
        }
        self.sync_forms_status(cx);
    }

    pub(crate) fn sync_forms_status(&mut self, cx: &mut Context<Self>) {
        let status = (
            self.permission.clone(),
            self.last_check(),
            matches!(self.update_state, UpdateState::Checking),
            self.testing,
        );
        if self.forms_status_sent.as_ref() == Some(&status) {
            return;
        }
        if let Some(forms) = self.forms.clone() {
            let (permission, last_check, checking, testing) = status.clone();
            forms.update(cx, |forms, cx| {
                forms.status(permission, last_check, checking, testing, cx);
            });
            self.forms_status_sent = Some(status);
        }
    }

    pub(crate) fn last_check(&self) -> Option<String> {
        self.platform.as_ref().and_then(|p| p.updater.last_check())
    }

    pub(crate) fn send(&mut self, command: Command, cx: &mut Context<Self>) -> bool {
        enum Outcome {
            Sent,
            NoClient,
            Failed(String),
        }
        let outcome = match &self.client {
            Some(client) => match client.send(command) {
                Ok(()) => Outcome::Sent,
                Err(error) => Outcome::Failed(error),
            },
            None => Outcome::NoClient,
        };
        match outcome {
            Outcome::Sent => true,
            Outcome::NoClient => {
                let message = self.strings().client_unavailable();
                self.show_error(message, cx);
                false
            }
            Outcome::Failed(error) => {
                self.show_error(format!("Client error: {error}"), cx);
                false
            }
        }
    }

    pub fn handle_client_event(&mut self, event: Event, cx: &mut Context<Self>) {
        match event {
            Event::Loaded(settings) => self.on_loaded(settings, cx),
            Event::Saved(settings) => self.on_saved(settings, cx),
            Event::SaveFailed(message) => {
                self.pending_save_preferences = None;
                self.save_gate.finish();
                self.show_error(message, cx);
                self.sync_forms_status(cx);
                cx.notify();
            }
            Event::Snapshot(snapshot) => self.apply_snapshot(snapshot, cx),
            Event::Search { query, snapshot } => {
                if model::accept_search_result(&self.search_query, &query) {
                    self.search_results = Some(snapshot.messages);
                    self.search_in_flight = false;
                    if let Some(selected) = self.selected_message_id {
                        let exists = self.messages.iter().any(|m| m.id == selected)
                            || self
                                .search_results
                                .as_ref()
                                .map(|results| results.iter().any(|m| m.id == selected))
                                .unwrap_or(false);
                        if !exists {
                            self.selected_message_id = None;
                        }
                    }
                    self.recompute_visible();
                    cx.notify();
                }
            }
            Event::SearchFailed(message) => {
                self.search_in_flight = false;
                self.search_tracker.cancel_pending();
                self.show_error(message, cx);
                cx.notify();
            }
            Event::Applications(applications) => {
                self.app_names = applications
                    .into_iter()
                    .map(|application: GotifyApplication| (application.id, application.name))
                    .collect();
                self.rebuild_sources();
                cx.notify();
            }
            Event::Connection(connection, reason) => {
                if self.demo_mode {
                    return;
                }
                self.connection = connection;
                if connection == Connection::Connected {
                    self.connection_error = None;
                } else if connection == Connection::Disconnected {
                    self.connection_error = reason;
                } else {
                    self.connection_error = None;
                }
                cx.notify();
            }
            Event::Notify(message) => self.on_notify(&message, cx),
            Event::Tested(result) => {
                self.testing = false;
                self.testing_generation = self.testing_generation.wrapping_add(1);
                let strings = self.strings();
                match result {
                    Ok(version) => {
                        self.show_toast(strings.test_success(&version), ToastKind::Success, cx);
                    }
                    Err(error) => {
                        let message = strings.test_failed(&error);
                        self.error_banner = Some(message.clone());
                        self.show_toast(message, ToastKind::Error, cx);
                    }
                }
                self.sync_forms_status(cx);
                cx.notify();
            }
            Event::Error(message) => {
                self.testing = false;
                self.testing_generation = self.testing_generation.wrapping_add(1);
                self.search_in_flight = false;
                self.show_error(message, cx);
                self.sync_forms_status(cx);
            }
        }
    }

    fn on_loaded(&mut self, settings: AppSettings, cx: &mut Context<Self>) {
        let first_load = !self.settings_loaded;
        self.settings = settings.clone();
        self.settings_loaded = true;
        if !self.isolated_smoke && first_load {
            if !self.startup_autostart_applied {
                self.startup_autostart_applied = true;
                if let Some(platform) = &self.platform
                    && let Err(error) = platform.set_autostart(settings.auto_start)
                {
                    let message = self.strings().autostart_failed(&error);
                    self.error_banner = Some(message);
                }
            }
            let hide_on_start =
                settings.start_hidden || (cfg!(target_os = "macos") && self.preferences.hide_dock);
            if hide_on_start && self.platform.is_some() && !self.startup_hidden_applied {
                self.startup_hidden_applied = true;
                if let Some(handle) = cx.windows().first().copied() {
                    let _ = handle.update(cx, |_, window, _| window.remove_window());
                }
            } else {
                self.startup_hidden_applied = true;
            }
            if self.needs_forms() {
                self.prepare_forms_reset(self.is_onboarding());
            }
        }
        cx.notify();
    }

    fn on_saved(&mut self, settings: AppSettings, cx: &mut Context<Self>) {
        self.save_gate.finish();
        self.settings = settings.clone();
        self.settings_loaded = true;
        if !settings.server_url.trim().is_empty() {
            self.onboarding_dismissed = true;
        }
        let strings = self.strings();
        let mut host_errors: Vec<String> = Vec::new();
        if let Some(preferences) = self.pending_save_preferences.take() {
            self.preferences = preferences.clone();
            if let Some(platform) = self.platform.as_mut() {
                if let Err(error) = platform.set_preferences(&preferences) {
                    host_errors.push(strings.prefs_failed(&error));
                }
                if let Err(error) = platform.set_autostart(settings.auto_start) {
                    host_errors.push(strings.autostart_failed(&error));
                }
            }
            self.apply_theme(cx);
            if self.needs_forms() {
                // Keep settings in sync when the user stays on the form.
                self.prepare_forms_reset(false);
            }
        }
        if host_errors.is_empty() {
            self.show_toast(strings.settings_saved(), ToastKind::Success, cx);
        } else {
            let detail = host_errors.join("; ");
            self.error_banner = Some(strings.settings_saved_but(&detail));
            self.show_toast(strings.settings_saved(), ToastKind::Success, cx);
        }
        self.sync_forms_status(cx);
        cx.notify();
    }

    fn on_notify(&mut self, message: &GotifyMessage, cx: &mut Context<Self>) {
        if let Some(platform) = &self.platform {
            if let Err(error) = platform.notify(message) {
                self.show_error(format!("Notification failed: {error}"), cx);
            }
        } else if !self.isolated_smoke {
            log::debug!("platform unavailable; skipping notification");
        }
    }

    pub(crate) fn apply_snapshot(&mut self, snapshot: MessageSnapshot, cx: &mut Context<Self>) {
        if self.demo_mode {
            return;
        }
        if let Some(platform) = self.platform.as_mut() {
            platform.refresh(&snapshot);
        }
        self.messages = snapshot.messages;
        self.unread_count = snapshot.unread_count;
        self.rebuild_sources();
        if let Some(selected) = self.selected_message_id {
            let exists = self.messages.iter().any(|message| message.id == selected)
                || self
                    .search_results
                    .as_ref()
                    .map(|results| results.iter().any(|message| message.id == selected))
                    .unwrap_or(false);
            if !exists {
                self.selected_message_id = None;
            }
        }
        if let Some(source) = self.selected_source
            && !self.messages.iter().any(|message| message.appid == source)
        {
            self.selected_source = None;
        }
        self.recompute_visible();
        cx.notify();
    }

    pub fn handle_platform_action(
        &mut self,
        action: Action,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) {
        match action {
            Action::Open => {
                self.show_messages(cx);
                if let Some(window) = window {
                    window.activate_window();
                }
            }
            Action::Settings => {
                self.show_settings(window, cx);
            }
            Action::Quit => self.quit(cx),
            Action::Show(id) => {
                self.navigate_to_message(id, cx);
                if let Some(window) = window {
                    window.activate_window();
                }
            }
            Action::MarkRead(id) => {
                self.send(Command::MarkRead(id), cx);
            }
            Action::Delete(id) => {
                if self.selected_message_id == Some(id) {
                    self.selected_message_id = None;
                }
                self.send(Command::Delete(id), cx);
            }
            Action::Error(message) => self.show_error(message, cx),
            Action::Permission(status) => {
                self.permission = status;
                self.sync_forms_status(cx);
                cx.notify();
            }
            Action::Update(state) => {
                let was_available = matches!(self.update_state, UpdateState::Available(_));
                self.update_state = state.clone();
                if matches!(state, UpdateState::Available(_)) && !was_available {
                    self.update_dismissed = false;
                }
                if matches!(state, UpdateState::Failed(_)) {
                    log::warn!("update failed: {state:?}");
                }
                self.sync_forms_status(cx);
                cx.notify();
            }
        }
    }

    pub(crate) fn strings(&self) -> Strings {
        Strings::new(self.preferences.is_chinese())
    }

    pub(crate) fn show_toast(
        &mut self,
        message: impl Into<SharedString>,
        kind: ToastKind,
        cx: &mut Context<Self>,
    ) {
        self.toast_generation = self.toast_generation.wrapping_add(1);
        let generation = self.toast_generation;
        self.toast = Some(Toast {
            message: message.into(),
            kind,
        });
        let weak = cx.weak_entity();
        cx.spawn(async move |_, cx| {
            cx.background_executor().timer(TOAST_DURATION).await;
            weak.update(cx, |this, cx| {
                if this.toast_generation == generation {
                    this.toast = None;
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    pub(crate) fn show_error(&mut self, message: impl Into<String>, cx: &mut Context<Self>) {
        let message = message.into();
        log::warn!("{message}");
        self.error_banner = Some(message.clone());
        self.show_toast(message, ToastKind::Error, cx);
    }

    pub(crate) fn apply_theme(&mut self, cx: &mut Context<Self>) {
        let dark = theme::resolve_dark(self.preferences.theme, cx.window_appearance());
        theme::apply_component_theme(cx, dark);
        cx.refresh_windows();
    }

    pub(crate) fn toggle_theme(&mut self, cx: &mut Context<Self>) {
        let dark = theme::palette(cx).dark;
        self.preferences.theme = if dark {
            PrefTheme::Light
        } else {
            PrefTheme::Dark
        };
        if let Some(platform) = self.platform.as_mut()
            && let Err(error) = platform.set_preferences(&self.preferences)
        {
            let message = self.strings().prefs_failed(&error);
            self.error_banner = Some(message);
        }
        self.apply_theme(cx);
        self.sync_forms_status(cx);
        cx.notify();
    }

    pub(crate) fn reconnect(&mut self, cx: &mut Context<Self>) {
        if !self.settings_loaded {
            let message = self.strings().settings_not_ready();
            self.show_error(message, cx);
            return;
        }
        let _ = self.send(Command::Reconnect, cx);
        cx.notify();
    }

    pub(crate) fn request_clear_all(&mut self, cx: &mut Context<Self>) {
        self.confirm = Some(ConfirmDialog::ClearAll { sync_server: false });
        cx.notify();
    }

    pub(crate) fn request_delete(&mut self, id: i64, cx: &mut Context<Self>) {
        self.confirm = Some(ConfirmDialog::DeleteMessage { id });
        cx.notify();
    }

    pub(crate) fn confirm_dialog(&mut self, cx: &mut Context<Self>) {
        let Some(dialog) = self.confirm.clone() else {
            return;
        };
        self.confirm = None;
        match dialog {
            ConfirmDialog::ClearAll { sync_server } => {
                self.send(
                    Command::Clear {
                        remote: sync_server,
                    },
                    cx,
                );
            }
            ConfirmDialog::DeleteMessage { id } => {
                if self.selected_message_id == Some(id) {
                    self.selected_message_id = None;
                }
                self.send(Command::Delete(id), cx);
            }
        }
        cx.notify();
    }

    pub(crate) fn open_message(&mut self, id: i64, cx: &mut Context<Self>) {
        let Some(message) = self.find_message(id) else {
            return;
        };
        self.selected_message_id = Some(id);
        if !message.read {
            self.send(Command::MarkRead(id), cx);
        }
        cx.notify();
    }

    pub(crate) fn close_detail(&mut self, cx: &mut Context<Self>) {
        self.selected_message_id = None;
        cx.notify();
    }

    pub(crate) fn copy_message(&mut self, id: i64, cx: &mut Context<Self>) {
        let Some(message) = self.find_message(id) else {
            return;
        };
        cx.write_to_clipboard(ClipboardItem::new_string(message.message));
        let strings = self.strings();
        self.show_toast(strings.copied(), ToastKind::Success, cx);
    }

    pub(crate) fn mark_read(&mut self, id: i64, cx: &mut Context<Self>) {
        self.send(Command::MarkRead(id), cx);
        cx.notify();
    }

    pub(crate) fn navigate_to_message(&mut self, id: i64, cx: &mut Context<Self>) {
        self.screen = Screen::Messages;
        self.selected_message_id = None;
        self.selected_source = None;
        self.search_query.clear();
        self.search_results = None;
        self.search_in_flight = false;
        self.search_generation = self.search_generation.wrapping_add(1);
        self.search_task = None;
        self.search_tracker.note_input("");
        if self.search_tracker.take_clear_command() {
            let _ = self.send(Command::Search(String::new()), cx);
        }
        self.pending_clear_search = true;
        self.onboarding_dismissed = true;
        self.recompute_visible();
        let target_index = self
            .visible_indices
            .iter()
            .position(|source_index| self.messages.get(*source_index).is_some_and(|m| m.id == id));
        if let Some(index) = target_index {
            self.list_scroll
                .scroll_to_item(index, gpui_kit::ScrollStrategy::Center);
            self.highlighted_message_id = Some(id);
            self.highlight_generation = self.highlight_generation.wrapping_add(1);
            let generation = self.highlight_generation;
            let weak = cx.weak_entity();
            cx.spawn(async move |_, cx| {
                cx.background_executor().timer(HIGHLIGHT_DURATION).await;
                weak.update(cx, |this, cx| {
                    if this.highlight_generation == generation {
                        this.highlighted_message_id = None;
                        cx.notify();
                    }
                })
                .ok();
            })
            .detach();
            if let Some(message) = self.messages.iter().find(|m| m.id == id)
                && !message.read
            {
                self.send(Command::MarkRead(id), cx);
            }
            cx.notify();
        } else {
            cx.notify();
        }
    }

    pub(crate) fn select_source(&mut self, source: Option<i64>, cx: &mut Context<Self>) {
        self.selected_source = source;
        self.recompute_visible();
        self.list_scroll
            .scroll_to_item(0, gpui_kit::ScrollStrategy::Top);
        cx.notify();
    }

    pub(crate) fn show_settings(&mut self, window: Option<&mut Window>, cx: &mut Context<Self>) {
        self.screen = Screen::Settings;
        self.onboarding_dismissed = true;
        self.prepare_forms_reset(false);
        if let Some(window) = window {
            self.sync_forms(window, cx);
        }
        cx.notify();
    }

    pub(crate) fn show_messages(&mut self, cx: &mut Context<Self>) {
        self.screen = Screen::Messages;
        self.selected_message_id = None;
        cx.notify();
    }

    pub(crate) fn reopen_from_dock(&mut self, cx: &mut Context<Self>) {
        self.screen = Screen::Messages;
        cx.notify();
    }

    pub(crate) fn on_search_changed(&mut self, cx: &mut Context<Self>) {
        let value = self.search_input.read(cx).value().to_string();
        self.search_query = value;
        self.search_generation = self.search_generation.wrapping_add(1);
        let generation = self.search_generation;
        self.search_task = None;
        let trimmed = self.search_query.trim().to_string();
        if trimmed.is_empty() {
            self.search_results = None;
            self.search_in_flight = false;
            self.search_tracker.note_input("");
            if self.search_tracker.take_clear_command() {
                let _ = self.send(Command::Search(String::new()), cx);
            }
            self.recompute_visible();
            cx.notify();
            return;
        }
        self.search_results = None;
        self.search_in_flight = true;
        self.search_tracker.note_input(&trimmed);
        self.recompute_visible();
        let weak = cx.weak_entity();
        let task = cx.spawn(async move |_, cx| {
            cx.background_executor().timer(SEARCH_DEBOUNCE).await;
            weak.update(cx, |this, cx| {
                if this.search_generation == generation && this.search_query.trim() == trimmed {
                    if this.send(Command::Search(trimmed.clone()), cx) {
                        this.search_tracker.mark_sent(&trimmed);
                    } else {
                        this.search_tracker.cancel_pending();
                        this.search_in_flight = false;
                    }
                    cx.notify();
                }
            })
            .ok();
        });
        self.search_task = Some(task);
        cx.notify();
    }

    pub(crate) fn on_form_action(&mut self, action: &FormAction, cx: &mut Context<Self>) {
        match action {
            FormAction::Save(settings, preferences) => {
                if !self.settings_loaded || self.client.is_none() {
                    let message = self.strings().settings_not_ready();
                    self.show_error(message, cx);
                    return;
                }
                if !self.save_gate.try_start() {
                    let message = self.strings().save_in_progress();
                    self.show_toast(message, ToastKind::Error, cx);
                    return;
                }
                if self.send(Command::Save(settings.clone()), cx) {
                    self.pending_save_preferences = Some(preferences.clone());
                } else {
                    self.save_gate.finish();
                }
                cx.notify();
            }
            FormAction::Test(settings) => {
                if self.testing {
                    return;
                }
                if !self.settings_loaded || self.client.is_none() {
                    let message = self.strings().settings_not_ready();
                    self.show_error(message, cx);
                    return;
                }
                if !self.send(Command::Test(settings.clone()), cx) {
                    return;
                }
                self.testing = true;
                self.testing_generation = self.testing_generation.wrapping_add(1);
                let generation = self.testing_generation;
                let weak = cx.weak_entity();
                cx.spawn(async move |_, cx| {
                    cx.background_executor().timer(TEST_TIMEOUT).await;
                    weak.update(cx, |this, cx| {
                        if this.testing && this.testing_generation == generation {
                            this.testing = false;
                            let message = this.strings().test_timed_out();
                            this.show_toast(message, ToastKind::Error, cx);
                            this.sync_forms_status(cx);
                            cx.notify();
                        }
                    })
                    .ok();
                })
                .detach();
                self.sync_forms_status(cx);
                cx.notify();
            }
            FormAction::Skip => {
                self.onboarding_dismissed = true;
                self.screen = Screen::Messages;
                self.settings_loaded = true;
                cx.notify();
            }
            FormAction::Advanced => {
                self.onboarding_dismissed = true;
                self.screen = Screen::Settings;
                self.prepare_forms_reset(false);
                cx.notify();
            }
            FormAction::Back => {
                self.show_messages(cx);
            }
            FormAction::Permission => {
                if let Some(platform) = &self.platform {
                    platform.request_permission();
                } else {
                    let message = self.strings().platform_unavailable();
                    self.show_error(message, cx);
                }
            }
            FormAction::CheckUpdates => {
                if let Some(platform) = self.platform.as_mut() {
                    platform.updater.check(true);
                } else {
                    let message = self.strings().platform_unavailable();
                    self.show_error(message, cx);
                }
            }
            FormAction::Error(message) => {
                self.show_toast(message.clone(), ToastKind::Error, cx);
                cx.notify();
            }
        }
    }

    pub(crate) fn quit(&mut self, cx: &mut Context<Self>) {
        if self.quitting {
            return;
        }
        self.quitting = true;
        if let Some(client) = &self.client {
            let _ = client.send(Command::Shutdown);
        }
        cx.quit();
    }

    pub(crate) fn request_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.isolated_smoke || (self.settings.minimize_to_tray && self.platform.is_some()) {
            window.remove_window();
        } else {
            self.quit(cx);
        }
    }
}

impl Render for DesktopApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.rendered_frames = self.rendered_frames.saturating_add(1);
        self.last_viewport = Some(window.viewport_size());
        if self.pending_clear_search {
            self.pending_clear_search = false;
            self.search_input.update(cx, |input, cx| {
                input.set_value("", window, cx);
            });
        }
        if self.needs_forms() {
            self.sync_forms(window, cx);
        }

        let p = theme::palette(cx);
        let mut root = div()
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .overflow_hidden()
            .bg(p.bg)
            .text_color(p.text)
            .child(self.render_title_bar(window, cx));

        if self.screen == Screen::Messages
            && self.selected_message_id.is_none()
            && matches!(
                self.update_state,
                UpdateState::Available(_)
                    | UpdateState::Downloading
                    | UpdateState::Ready
                    | UpdateState::Failed(_)
            )
            && !self.update_dismissed
        {
            root = root.child(self.render_update_banner(cx));
        }

        if self.screen == Screen::Settings || self.is_onboarding() {
            if let Some(forms) = self.forms.clone() {
                root = root.child(div().flex_1().min_h(px(0.)).w_full().child(forms));
            } else {
                root = root.child(div().flex_1().bg(p.bg));
            }
        } else if !self.settings_loaded {
            root = root.child(div().flex_1().bg(p.bg));
        } else if let Some(detail) = self.selected_message() {
            root = root.child(self.render_detail(detail, cx));
        } else {
            let searching = !self.search_query.trim().is_empty();
            let mut view = div()
                .flex_1()
                .min_h(px(0.))
                .flex()
                .flex_col()
                .bg(p.surface)
                .child(self.render_header(cx));
            if !searching && self.sources.len() >= 2 {
                view = view.child(self.render_source_filter(cx));
            }
            view = view
                .child(self.render_message_list(window, cx))
                .child(self.render_status_bar(cx));
            root = root.child(view);
        }

        if self.confirm.is_some() {
            root = root.child(self.render_confirm_dialog(cx));
        }
        if self.toast.is_some() {
            root = root.child(self.render_toast(cx));
        }
        root
    }
}

pub(crate) fn open_main_window(cx: &mut App, init: AppInit) -> Result<Entity<DesktopApp>, String> {
    let options = theme::window_options(cx);
    let (_, app) = gpui_kit::open_window(options, cx, |window, cx| {
        let app = cx.new(|cx| DesktopApp::new(window, cx, init));
        app.update(cx, |app, cx| app.on_window_ready(window, cx));
        app
    })
    .map_err(|error| error.to_string())?;
    cx.activate(true);
    Ok(app)
}

pub fn ensure_window_open(cx: &mut App, app: Entity<DesktopApp>) -> Result<(), String> {
    for handle in cx.windows() {
        if handle
            .update(cx, |_, window, _| {
                window.activate_window();
            })
            .is_ok()
        {
            cx.activate(true);
            return Ok(());
        }
    }
    let options = theme::window_options(cx);
    gpui_kit::open_window(options, cx, |window, cx| {
        app.update(cx, |app, cx| app.on_window_ready(window, cx));
        app.clone()
    })
    .map_err(|error| error.to_string())?;
    cx.activate(true);
    Ok(())
}

pub fn spawn_runtime_tasks(
    cx: &mut App,
    app: Entity<DesktopApp>,
    client_rx: Option<async_channel::Receiver<Event>>,
    action_rx: Option<async_channel::Receiver<Action>>,
) {
    if let Some(client_rx) = client_rx {
        let app_events = app.clone();
        cx.spawn(async move |cx| {
            while let Ok(event) = client_rx.recv().await {
                let entity = app_events.clone();
                cx.update(|cx| {
                    entity.update(cx, |app, cx| app.handle_client_event(event, cx));
                });
            }
        })
        .detach();
    }
    if let Some(action_rx) = action_rx {
        let app_actions = app.clone();
        cx.spawn(async move |cx| {
            while let Ok(action) = action_rx.recv().await {
                let entity = app_actions.clone();
                cx.update(|cx| match action {
                    Action::Open => {
                        entity.update(cx, |app, cx| {
                            app.handle_platform_action(Action::Open, None, cx);
                        });
                        let _ = ensure_window_open(cx, entity.clone());
                    }
                    Action::Settings => {
                        entity.update(cx, |app, cx| app.show_settings(None, cx));
                        let _ = ensure_window_open(cx, entity.clone());
                    }
                    Action::Show(id) => {
                        entity.update(cx, |app, cx| {
                            app.handle_platform_action(Action::Show(id), None, cx);
                        });
                        let _ = ensure_window_open(cx, entity.clone());
                    }
                    other => {
                        entity.update(cx, |app, cx| {
                            app.handle_platform_action(other, None, cx);
                        });
                    }
                });
            }
        })
        .detach();
    }
}
