//! Settings and first-run onboarding form for the desktop app.
//!
//! [`Forms`] is a self-contained GPUI entity that renders every connection,
//! startup, history/DND, appearance, notification and update setting shared by
//! the Windows and macOS clients. It owns only draft state; persistence and
//! platform actions are delegated to `main.rs` through [`FormAction`].

use gpui_kit::component::{
    Disableable, Icon, IconName, Sizable, Size, StyledExt,
    button::{Button, ButtonVariants},
    h_flex,
    input::{Input, InputContentType, InputEvent, InputState},
    scroll::ScrollableElement,
    switch::Switch,
    v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use nexthrum_core::AppSettings;
use nexthrum_platform::{Language, Preferences, Theme};

use crate::theme::{Palette, palette};

/// The Dock visibility preference only exists on macOS.
const SHOW_HIDE_DOCK: bool = cfg!(target_os = "macos");
/// Tray/window options that only Windows implements.
const SHOW_WINDOWS_WINDOW_OPTIONS: bool = !cfg!(target_os = "macos");

/// Actions emitted by [`Forms`] for `main.rs` to execute.
pub enum FormAction {
    Save(AppSettings, Preferences),
    Test(AppSettings),
    Skip,
    Advanced,
    Back,
    Permission,
    CheckUpdates,
    Error(String),
}

/// Settings and onboarding form entity.
pub struct Forms {
    settings: AppSettings,
    preferences: Preferences,
    onboarding: bool,
    server_url_input: Entity<InputState>,
    client_token_input: Entity<InputState>,
    retention_input: Entity<InputState>,
    dnd_start_input: Entity<InputState>,
    dnd_end_input: Entity<InputState>,
    errors: FormErrors,
    permission: String,
    last_check: Option<String>,
    checking: bool,
    testing: bool,
    _subscriptions: Vec<Subscription>,
}

impl Forms {
    /// Create the form with default settings and the current host preferences.
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let preferences = Preferences::load();
        let settings = AppSettings::default();
        let text = CopyText::new(preferences.is_chinese());

        let server_url_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(text.s("https://gotify.example.com", "https://gotify.example.com"))
        });
        let client_token_input = cx.new(|cx| {
            InputState::new(window, cx)
                .masked(true)
                .placeholder(token_placeholder(text))
        });
        let retention_input = cx.new(|cx| InputState::new(window, cx).placeholder("7"));
        let dnd_start_input = cx.new(|cx| InputState::new(window, cx).placeholder("22:00"));
        let dnd_end_input = cx.new(|cx| InputState::new(window, cx).placeholder("08:00"));

        let mut subscriptions = Vec::new();
        subscriptions.push(
            cx.subscribe(&server_url_input, |this, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) && this.errors.url.take().is_some() {
                    cx.notify();
                }
            }),
        );
        subscriptions.push(
            cx.subscribe(&client_token_input, |this, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) && this.errors.token.take().is_some() {
                    cx.notify();
                }
            }),
        );
        subscriptions.push(
            cx.subscribe(&retention_input, |this, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) && this.errors.retention.take().is_some() {
                    cx.notify();
                }
            }),
        );
        subscriptions.push(
            cx.subscribe(&dnd_start_input, |this, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) && this.errors.dnd_start.take().is_some() {
                    cx.notify();
                }
            }),
        );
        subscriptions.push(
            cx.subscribe(&dnd_end_input, |this, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) && this.errors.dnd_end.take().is_some() {
                    cx.notify();
                }
            }),
        );

        Self {
            settings,
            preferences,
            onboarding: false,
            server_url_input,
            client_token_input,
            retention_input,
            dnd_start_input,
            dnd_end_input,
            errors: FormErrors::default(),
            permission: String::new(),
            last_check: None,
            checking: false,
            testing: false,
            _subscriptions: subscriptions,
        }
    }

    /// Repopulate the form from persisted settings and host preferences.
    pub fn reset(
        &mut self,
        settings: &AppSettings,
        preferences: &Preferences,
        onboarding: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.settings = settings.clone();
        self.preferences = preferences.clone();
        self.onboarding = onboarding;
        self.errors = FormErrors::default();

        self.server_url_input.update(cx, |input, cx| {
            input.set_value(settings.server_url.clone(), window, cx)
        });
        let placeholder = token_placeholder(CopyText::new(preferences.is_chinese()));
        self.client_token_input.update(cx, |input, cx| {
            input.set_placeholder(placeholder, window, cx);
            input.set_value(settings.client_token.clone(), window, cx)
        });
        self.retention_input.update(cx, |input, cx| {
            input.set_value(settings.history_retention_days.to_string(), window, cx)
        });
        self.dnd_start_input.update(cx, |input, cx| {
            input.set_value(settings.do_not_disturb_start.clone(), window, cx)
        });
        self.dnd_end_input.update(cx, |input, cx| {
            input.set_value(settings.do_not_disturb_end.clone(), window, cx)
        });

        cx.notify();
    }

    /// Update externally owned notification permission and update-check status.
    pub fn status(
        &mut self,
        permission: String,
        last_check: Option<String>,
        checking: bool,
        testing: bool,
        cx: &mut Context<Self>,
    ) {
        self.permission = permission;
        self.last_check = last_check;
        self.checking = checking;
        self.testing = testing;
        cx.notify();
    }

    fn refresh_token_placeholder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let placeholder = token_placeholder(CopyText::new(self.preferences.is_chinese()));
        self.client_token_input.update(cx, |input, cx| {
            input.set_placeholder(placeholder, window, cx);
        });
    }

    fn raw_inputs(&self, cx: &App) -> RawInputs {
        RawInputs {
            server_url: self.server_url_input.read(cx).value().to_string(),
            client_token: self.client_token_input.read(cx).value().to_string(),
            retention: self.retention_input.read(cx).value().to_string(),
            dnd_start: self.dnd_start_input.read(cx).value().to_string(),
            dnd_end: self.dnd_end_input.read(cx).value().to_string(),
        }
    }

    fn submit_save(&mut self, cx: &mut Context<Self>) {
        let raw = self.raw_inputs(cx);
        let errors = if self.onboarding {
            FormErrors::validate_connection(&raw)
        } else {
            FormErrors::validate_all(&raw)
        };

        if let Some(issue) = errors.first() {
            self.errors = errors;
            let language = self.preferences.is_chinese();
            cx.emit(FormAction::Error(
                issue_message(issue, language).to_string(),
            ));
            cx.notify();
            return;
        }

        self.errors = FormErrors::default();
        let settings = compose_settings(&self.settings, &raw);
        let preferences = self.preferences.clone();
        cx.emit(FormAction::Save(settings, preferences));
        cx.notify();
    }

    fn submit_test(&mut self, cx: &mut Context<Self>) {
        if self.testing {
            return;
        }

        let raw = self.raw_inputs(cx);
        let errors = FormErrors::validate_connection(&raw);
        self.errors.url = errors.url;
        self.errors.token = errors.token;

        if let Some(issue) = errors.first() {
            let language = self.preferences.is_chinese();
            cx.emit(FormAction::Error(
                issue_message(issue, language).to_string(),
            ));
            cx.notify();
            return;
        }

        let settings = compose_settings(&self.settings, &raw);
        self.testing = true;
        cx.emit(FormAction::Test(settings));
        cx.notify();
    }

    fn clear_connection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.settings.server_url.clear();
        self.settings.client_token.clear();
        self.server_url_input
            .update(cx, |input, cx| input.set_value(String::new(), window, cx));
        self.client_token_input
            .update(cx, |input, cx| input.set_value(String::new(), window, cx));
        self.errors.url = None;
        self.errors.token = None;
        cx.notify();
    }

    fn render_header(&self, cx: &mut Context<Self>, compact: bool, p: Palette) -> Div {
        let text = CopyText::new(self.preferences.is_chinese());
        let back = text.s("Back", "返回");
        let inner = h_flex()
            .w_full()
            .max_w(px(560.))
            .h(px(52.))
            .gap(px(8.))
            .items_center()
            .child(
                Button::new("forms-back")
                    .ghost()
                    .with_size(Size::Medium)
                    .min_w(px(36.))
                    .min_h(px(36.))
                    .icon(IconName::ChevronLeft)
                    .tooltip(back.clone())
                    .accessibility_label(back)
                    .on_click(cx.listener(|_, _, _, cx| {
                        cx.emit(FormAction::Back);
                    })),
            )
            .child(
                div()
                    .text_size(px(20.))
                    .font_semibold()
                    .line_height(relative(1.25))
                    .text_color(p.text)
                    .child(text.s("Settings", "设置")),
            );

        h_flex()
            .w_full()
            .justify_center()
            .px(px(if compact { 12. } else { 16. }))
            .bg(p.bg)
            .border_b_1()
            .border_color(p.border)
            .child(inner)
    }

    fn render_onboarding(&self, compact: bool, p: Palette, min_body_h: f32) -> Div {
        let text = CopyText::new(self.preferences.is_chinese());
        let copy = onboarding_copy(text);
        let input_h = if compact { 34. } else { 36. };

        let url_label = copy.url_label.clone();
        let token_label = copy.token_label.clone();
        let url_field = form_field(
            url_label.clone(),
            Input::new(&self.server_url_input)
                .with_size(Size::Medium)
                .min_h(px(input_h))
                .text_size(px(13.))
                .bg(p.surface)
                .cleanable(true)
                .aria_label(url_label),
            None,
            self.errors.url.map(|issue| text.issue(issue)),
            &p,
        );
        let token_field = form_field(
            token_label.clone(),
            Input::new(&self.client_token_input)
                .with_size(Size::Medium)
                .min_h(px(input_h))
                .text_size(px(13.))
                .bg(p.surface)
                .mask_toggle()
                .content_type(InputContentType::Password)
                .aria_label(token_label),
            Some(copy.token_hint.clone()),
            self.errors.token.map(|issue| text.issue(issue)),
            &p,
        );

        let card = v_flex()
            .w_full()
            .gap(px(if compact { 8. } else { 12. }))
            .px(px(if compact { 12. } else { 16. }))
            .py(px(if compact { 10. } else { 16. }))
            .bg(p.surface)
            .border_1()
            .border_color(p.border)
            .rounded(px(12.))
            .child(url_field)
            .child(token_field)
            .child(hint_with_icon(IconName::Info, copy.step3_hint.clone(), &p));

        v_flex()
            .w_full()
            .max_w(px(420.))
            .min_h(px(min_body_h.max(0.)))
            .justify_center()
            .px(px(if compact { 12. } else { 16. }))
            .py(px(if compact { 6. } else { 12. }))
            .gap(px(if compact { 8. } else { 20. }))
            .child(onboarding_hero(&copy, &p, compact))
            .child(card)
    }

    fn render_onboarding_footer(&self, cx: &mut Context<Self>, compact: bool, p: Palette) -> Div {
        let text = CopyText::new(self.preferences.is_chinese());
        let copy = onboarding_copy(text);
        let test_label = if self.testing {
            copy.testing
        } else {
            copy.test
        };
        let primary_h = if compact { 36. } else { 40. };
        let test_h = if compact { 32. } else { 36. };
        let link_h = if compact { 28. } else { 32. };

        h_flex()
            .w_full()
            .flex_shrink_0()
            .justify_center()
            .px(px(if compact { 12. } else { 16. }))
            .pt(px(if compact { 8. } else { 12. }))
            .pb(px(if compact { 8. } else { 10. }))
            .bg(p.bg)
            .border_t_1()
            .border_color(p.border)
            .child(
                v_flex()
                    .w_full()
                    .max_w(px(420.))
                    .gap(px(if compact { 5. } else { 8. }))
                    .child(
                        Button::new("forms-onboarding-save")
                            .primary()
                            .with_size(Size::Medium)
                            .w_full()
                            .min_h(px(primary_h))
                            .label(copy.save)
                            .on_click(cx.listener(|this, _, _, cx| this.submit_save(cx))),
                    )
                    .child(
                        Button::new("forms-onboarding-test")
                            .outline()
                            .bg(p.surface)
                            .with_size(Size::Medium)
                            .w_full()
                            .min_h(px(test_h))
                            .label(test_label)
                            .loading(self.testing)
                            .disabled(self.testing)
                            .on_click(cx.listener(|this, _, _, cx| this.submit_test(cx))),
                    )
                    .child(
                        h_flex()
                            .w_full()
                            .items_center()
                            .justify_between()
                            .child(
                                Button::new("forms-onboarding-skip")
                                    .ghost()
                                    .small()
                                    .min_h(px(link_h))
                                    .label(copy.skip)
                                    .text_color(p.text_secondary)
                                    .on_click(cx.listener(|_, _, _, cx| {
                                        cx.emit(FormAction::Skip);
                                    })),
                            )
                            .child(
                                Button::new("forms-onboarding-advanced")
                                    .ghost()
                                    .small()
                                    .min_h(px(link_h))
                                    .label(copy.advanced)
                                    .text_color(p.text_secondary)
                                    .on_click(cx.listener(|_, _, _, cx| {
                                        cx.emit(FormAction::Advanced);
                                    })),
                            ),
                    ),
            )
    }

    fn render_settings(&self, cx: &mut Context<Self>, compact: bool, p: Palette) -> Div {
        let text = CopyText::new(self.preferences.is_chinese());
        let input_h = if compact { 34. } else { 36. };
        let button_h = if compact { 34. } else { 36. };

        // Server connection
        let url_label = text.s("Server URL", "服务器地址");
        let token_label = text.s("Client Token", "客户端令牌");
        let url_field = form_field(
            url_label.clone(),
            Input::new(&self.server_url_input)
                .with_size(Size::Medium)
                .min_h(px(input_h))
                .text_size(px(13.))
                .bg(p.surface)
                .cleanable(true)
                .aria_label(url_label),
            None,
            self.errors.url.map(|issue| text.issue(issue)),
            &p,
        );
        let token_field = form_field(
            token_label.clone(),
            Input::new(&self.client_token_input)
                .with_size(Size::Medium)
                .min_h(px(input_h))
                .text_size(px(13.))
                .bg(p.surface)
                .mask_toggle()
                .content_type(InputContentType::Password)
                .aria_label(token_label),
            Some(text.s(
                "Your token is saved in the system credential store.",
                "令牌由系统凭据库安全保存。",
            )),
            self.errors.token.map(|issue| text.issue(issue)),
            &p,
        );
        let test_label = if self.testing {
            text.s("Testing…", "测试中…")
        } else {
            text.s("Test", "测试")
        };
        let server = section_card(
            IconName::Globe,
            text.s("Server Connection", "服务器连接"),
            &p,
            compact,
        )
        .child(url_field)
        .child(token_field)
        .child(
            h_flex()
                .w_full()
                .gap(px(8.))
                .child(
                    Button::new("forms-test-connection")
                        .outline()
                        .bg(p.surface)
                        .with_size(Size::Medium)
                        .flex_1()
                        .min_h(px(button_h))
                        .label(test_label)
                        .loading(self.testing)
                        .disabled(self.testing)
                        .accessibility_label(text.s("Test Connection", "测试连接"))
                        .on_click(cx.listener(|this, _, _, cx| this.submit_test(cx))),
                )
                .child(
                    Button::new("forms-clear-connection")
                        .ghost()
                        .with_size(Size::Medium)
                        .flex_1()
                        .min_h(px(button_h))
                        .label(text.s("Clear", "清空"))
                        .accessibility_label(text.s("Clear Connection", "清空连接配置"))
                        .text_color(p.text_secondary)
                        .on_click(
                            cx.listener(|this, _, window, cx| this.clear_connection(window, cx)),
                        ),
                ),
        )
        .child(small_note(
            text.s(
                "Clearing both fields and saving disconnects from the server.",
                "清空地址与令牌并保存后断开连接。",
            ),
            &p,
        ));

        // Startup and window behaviour
        let startup_title = if SHOW_WINDOWS_WINDOW_OPTIONS {
            text.s("Startup & Window", "启动与窗口")
        } else {
            text.s("Startup", "启动")
        };
        let mut startup = section_card(IconName::Play, startup_title, &p, compact);
        startup = startup.child(switch_row(
            text.s("Launch at login", "登录时启动"),
            text.s(
                "Start Nexthrum automatically when you sign in.",
                "登录系统时自动启动 Nexthrum。",
            ),
            Switch::new("forms-auto-start")
                .checked(self.settings.auto_start)
                .on_click(cx.listener(|this, checked: &bool, _, cx| {
                    this.settings.auto_start = *checked;
                    cx.notify();
                })),
            &p,
            compact,
        ));
        if SHOW_WINDOWS_WINDOW_OPTIONS {
            startup = startup
                .child(switch_row(
                    text.s("Start hidden", "启动时隐藏"),
                    text.s(
                        "Open in the background or menu bar without showing the main window.",
                        "启动后驻留后台或菜单栏，不显示主窗口。",
                    ),
                    Switch::new("forms-start-hidden")
                        .checked(self.settings.start_hidden)
                        .on_click(cx.listener(|this, checked: &bool, _, cx| {
                            this.settings.start_hidden = *checked;
                            cx.notify();
                        })),
                    &p,
                    compact,
                ))
                .child(switch_row(
                    text.s("Minimize to tray", "最小化到托盘"),
                    text.s(
                        "Keep running in the tray when the main window is closed.",
                        "关闭主窗口后继续在托盘中运行。",
                    ),
                    Switch::new("forms-minimize-to-tray")
                        .checked(self.settings.minimize_to_tray)
                        .on_click(cx.listener(|this, checked: &bool, _, cx| {
                            this.settings.minimize_to_tray = *checked;
                            cx.notify();
                        })),
                    &p,
                    compact,
                ));
        }

        // History and Do Not Disturb
        let retention_label = text.s("Keep messages (days)", "消息保留天数");
        let retention_field = form_field(
            retention_label.clone(),
            Input::new(&self.retention_input)
                .with_size(Size::Medium)
                .min_h(px(input_h))
                .text_size(px(13.))
                .bg(p.surface)
                .cleanable(true)
                .aria_label(retention_label),
            Some(text.s(
                "Local messages older than this are removed (1–365).",
                "超过此天数的本地消息会被清理（1–365）。",
            )),
            self.errors.retention.map(|issue| text.issue(issue)),
            &p,
        );
        let start_label = text.s("Start time", "开始时间");
        let end_label = text.s("End time", "结束时间");
        let start_error = self.errors.dnd_start.map(|issue| text.issue(issue));
        let end_error = self.errors.dnd_end.map(|issue| text.issue(issue));
        let has_dnd_errors = start_error.is_some() || end_error.is_some();
        let dnd_group = v_flex()
            .w_full()
            .gap(px(5.))
            .child(
                h_flex()
                    .w_full()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .child(field_label(start_label.clone(), &p)),
                    )
                    .child(div().w(px(12.)))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .child(field_label(end_label.clone(), &p)),
                    ),
            )
            .child(
                h_flex()
                    .w_full()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        Input::new(&self.dnd_start_input)
                            .with_size(Size::Medium)
                            .min_h(px(input_h))
                            .text_size(px(13.))
                            .bg(p.surface)
                            .flex_1()
                            .min_w(px(0.))
                            .aria_label(start_label),
                    )
                    .child(
                        div()
                            .w(px(12.))
                            .text_center()
                            .text_size(px(12.))
                            .text_color(p.text_muted)
                            .child("–"),
                    )
                    .child(
                        Input::new(&self.dnd_end_input)
                            .with_size(Size::Medium)
                            .min_h(px(input_h))
                            .text_size(px(13.))
                            .bg(p.surface)
                            .flex_1()
                            .min_w(px(0.))
                            .aria_label(end_label),
                    ),
            )
            .when(has_dnd_errors, |this| {
                this.child(
                    h_flex()
                        .w_full()
                        .items_start()
                        .gap(px(8.))
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w(px(0.))
                                .when_some(start_error, |this, error| {
                                    this.child(error_line(error, &p))
                                }),
                        )
                        .child(div().w(px(12.)))
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w(px(0.))
                                .when_some(end_error, |this, error| {
                                    this.child(error_line(error, &p))
                                }),
                        ),
                )
            });
        let history = section_card(
            IconName::Calendar,
            text.s("History & Do Not Disturb", "历史与免打扰"),
            &p,
            compact,
        )
        .child(retention_field)
        .child(dnd_group)
        .child(small_note(
            text.s(
                "Messages are still received and saved during these hours, without notifications.",
                "此时段内仍会接收并保存消息，但不会发送通知。",
            ),
            &p,
        ));

        // Appearance
        let theme = self.preferences.theme;
        let theme_control = h_flex()
            .w_full()
            .gap(px(2.))
            .p(px(3.))
            .bg(p.bg)
            .rounded(px(10.))
            .child(segment_button(
                "forms-theme-system",
                text.s("System", "跟随系统"),
                theme == Theme::System,
                &p,
                compact,
                cx.listener(|this, _, _, cx| {
                    this.preferences.theme = Theme::System;
                    cx.notify();
                }),
            ))
            .child(segment_button(
                "forms-theme-light",
                text.s("Light", "白天"),
                theme == Theme::Light,
                &p,
                compact,
                cx.listener(|this, _, _, cx| {
                    this.preferences.theme = Theme::Light;
                    cx.notify();
                }),
            ))
            .child(segment_button(
                "forms-theme-dark",
                text.s("Dark", "深色"),
                theme == Theme::Dark,
                &p,
                compact,
                cx.listener(|this, _, _, cx| {
                    this.preferences.theme = Theme::Dark;
                    cx.notify();
                }),
            ));

        let language = self.preferences.language;
        let language_control = h_flex()
            .w_full()
            .gap(px(2.))
            .p(px(3.))
            .bg(p.bg)
            .rounded(px(10.))
            .child(segment_button(
                "forms-language-system",
                text.s("System", "跟随系统"),
                language == Language::System,
                &p,
                compact,
                cx.listener(|this, _, window, cx| {
                    this.preferences.language = Language::System;
                    this.refresh_token_placeholder(window, cx);
                    cx.notify();
                }),
            ))
            .child(segment_button(
                "forms-language-english",
                SharedString::from("English"),
                language == Language::English,
                &p,
                compact,
                cx.listener(|this, _, window, cx| {
                    this.preferences.language = Language::English;
                    this.refresh_token_placeholder(window, cx);
                    cx.notify();
                }),
            ))
            .child(segment_button(
                "forms-language-chinese",
                SharedString::from("简体中文"),
                language == Language::Chinese,
                &p,
                compact,
                cx.listener(|this, _, window, cx| {
                    this.preferences.language = Language::Chinese;
                    this.refresh_token_placeholder(window, cx);
                    cx.notify();
                }),
            ));

        let mut appearance =
            section_card(IconName::Palette, text.s("Appearance", "外观"), &p, compact)
                .child(
                    v_flex()
                        .w_full()
                        .gap(px(5.))
                        .child(field_label(text.s("Theme", "主题"), &p))
                        .child(theme_control),
                )
                .child(
                    v_flex()
                        .w_full()
                        .gap(px(5.))
                        .child(field_label(text.s("Language", "语言"), &p))
                        .child(language_control),
                );
        if SHOW_HIDE_DOCK {
            appearance = appearance.child(switch_row(
                text.s("Hide Dock icon", "隐藏程序坞图标"),
                text.s(
                    "Hide the Dock icon; Nexthrum keeps running in the menu bar.",
                    "隐藏程序坞图标；Nexthrum 将在菜单栏中继续运行。",
                ),
                Switch::new("forms-hide-dock")
                    .checked(self.preferences.hide_dock)
                    .on_click(cx.listener(|this, checked: &bool, _, cx| {
                        this.preferences.hide_dock = *checked;
                        cx.notify();
                    })),
                &p,
                compact,
            ));
        }

        // Notifications
        let permission_raw = self
            .permission
            .trim()
            .to_ascii_lowercase()
            .replace(['-', ' '], "_");
        let (permission_icon, permission_color) = match permission_raw.as_str() {
            "authorized" | "granted" | "enabled" | "provisional" | "ephemeral" => {
                (IconName::CircleCheck, p.success)
            }
            "denied" | "disabled" => (IconName::CircleAlert, p.danger),
            _ => (IconName::Info, p.text_muted),
        };
        let permission_text = permission_label(&self.permission, text);
        let notifications =
            section_card(IconName::Bell, text.s("Notifications", "通知"), &p, compact)
                .child(
                    h_flex()
                        .w_full()
                        .items_center()
                        .justify_between()
                        .gap(px(10.))
                        .child(
                            div()
                                .flex_shrink_0()
                                .text_size(px(13.))
                                .font_medium()
                                .text_color(p.text)
                                .child(text.s("Permission", "权限")),
                        )
                        .child(
                            h_flex()
                                .min_w(px(0.))
                                .max_w(px(if compact { 175. } else { 195. }))
                                .items_center()
                                .gap(px(5.))
                                .px(px(8.))
                                .py(px(3.))
                                .rounded(px(999.))
                                .bg(p.hover)
                                .child(
                                    Icon::new(permission_icon)
                                        .with_size(Size::Size(px(12.)))
                                        .text_color(permission_color),
                                )
                                .child(
                                    div()
                                        .min_w(px(0.))
                                        .truncate()
                                        .text_size(px(11.))
                                        .font_medium()
                                        .text_color(p.text_secondary)
                                        .child(permission_text),
                                ),
                        ),
                )
                .child(
                    Button::new("forms-permission")
                        .outline()
                        .bg(p.surface)
                        .with_size(Size::Medium)
                        .w_full()
                        .min_h(px(button_h))
                        .label(text.s("Manage permission", "管理通知权限"))
                        .on_click(cx.listener(|_, _, _, cx| {
                            cx.emit(FormAction::Permission);
                        })),
                )
                .child(small_note(
                    text.s(
                        "Notifications follow your system permission and Do Not Disturb schedule.",
                        "通知受系统权限与免打扰时段控制。",
                    ),
                    &p,
                ));

        // Updates
        let last_check_value = match self.last_check.as_deref() {
            Some(value) if !value.trim().is_empty() => SharedString::from(value.to_string()),
            _ => text.s("Never", "从未"),
        };
        let updates = section_card(IconName::RefreshCw, text.s("Updates", "更新"), &p, compact)
            .child(switch_row(
                text.s("Automatically check for updates", "自动检查更新"),
                text.s(
                    "Check signed releases in the background.",
                    "在后台检查经过签名的发行版本。",
                ),
                Switch::new("forms-auto-update")
                    .checked(self.preferences.auto_update)
                    .on_click(cx.listener(|this, checked: &bool, _, cx| {
                        this.preferences.auto_update = *checked;
                        cx.notify();
                    })),
                &p,
                compact,
            ))
            .child(
                h_flex()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .gap(px(10.))
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_size(px(13.))
                            .text_color(p.text)
                            .child(text.s("Last check", "上次检查")),
                    )
                    .child(
                        div()
                            .min_w(px(0.))
                            .truncate()
                            .text_size(px(11.5))
                            .text_color(p.text_muted)
                            .child(last_check_value),
                    ),
            )
            .child(
                Button::new("forms-check-updates")
                    .outline()
                    .bg(p.surface)
                    .with_size(Size::Medium)
                    .w_full()
                    .min_h(px(button_h))
                    .label(if self.checking {
                        text.s("Checking…", "检查中…")
                    } else {
                        text.s("Check for Updates…", "检查更新…")
                    })
                    .loading(self.checking)
                    .disabled(self.checking)
                    .on_click(cx.listener(|this, _, _, cx| {
                        if !this.checking {
                            this.checking = true;
                            cx.emit(FormAction::CheckUpdates);
                            cx.notify();
                        }
                    })),
            )
            .child(small_note(
                text.s(
                    "Updates are downloaded from GitHub Releases and verified by signature before installation.",
                    "更新来自 GitHub Releases，安装前会校验签名。",
                ),
                &p,
            ));

        v_flex()
            .w_full()
            .max_w(px(560.))
            .gap(px(if compact { 12. } else { 14. }))
            .px(px(if compact { 12. } else { 16. }))
            .pt(px(if compact { 10. } else { 14. }))
            .pb(px(if compact { 12. } else { 16. }))
            .child(server)
            .child(startup)
            .child(history)
            .child(appearance)
            .child(notifications)
            .child(updates)
    }

    fn render_settings_footer(&self, cx: &mut Context<Self>, compact: bool, p: Palette) -> Div {
        let text = CopyText::new(self.preferences.is_chinese());
        h_flex()
            .w_full()
            .flex_shrink_0()
            .justify_center()
            .px(px(if compact { 12. } else { 16. }))
            .py(px(if compact { 9. } else { 12. }))
            .bg(p.bg)
            .border_t_1()
            .border_color(p.border)
            .child(
                Button::new("forms-save-settings")
                    .primary()
                    .with_size(Size::Medium)
                    .w_full()
                    .max_w(px(560.))
                    .min_h(px(if compact { 38. } else { 40. }))
                    .label(text.s("Save Settings", "保存设置"))
                    .on_click(cx.listener(|this, _, _, cx| this.submit_save(cx))),
            )
    }
}

impl EventEmitter<FormAction> for Forms {}

impl Render for Forms {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let viewport = window.viewport_size();
        let compact = viewport.width <= px(360.) || viewport.height <= px(520.);
        let p = palette(cx);
        let min_body_h = if self.onboarding {
            let footer_h = if compact { 123.0 } else { 147.0 };
            (viewport.height.as_f32() - 34.0 - footer_h).max(0.0)
        } else {
            0.0
        };

        let mut root = v_flex()
            .size_full()
            .min_w(px(340.))
            .bg(p.bg)
            .text_color(p.text)
            .text_size(px(13.));
        if !self.onboarding {
            root = root.child(self.render_header(cx, compact, p));
        }
        let body = if self.onboarding {
            self.render_onboarding(compact, p, min_body_h)
        } else {
            self.render_settings(cx, compact, p)
        };
        let footer = if self.onboarding {
            self.render_onboarding_footer(cx, compact, p)
        } else {
            self.render_settings_footer(cx, compact, p)
        };

        root.child(
            v_flex()
                .w_full()
                .flex_1()
                .min_h(px(0.))
                .items_center()
                .overflow_y_scrollbar()
                .child(body),
        )
        .child(footer)
    }
}

struct OnboardingCopy {
    header_title: SharedString,
    card_title: SharedString,
    url_label: SharedString,
    token_label: SharedString,
    token_hint: SharedString,
    step3_hint: SharedString,
    save: SharedString,
    test: SharedString,
    testing: SharedString,
    skip: SharedString,
    advanced: SharedString,
}

fn onboarding_copy(text: CopyText) -> OnboardingCopy {
    OnboardingCopy {
        header_title: text.s("Welcome to Nexthrum", "欢迎使用 Nexthrum"),
        card_title: text.s(
            "Connect to Gotify to receive messages on your desktop.",
            "连接 Gotify 服务器，在桌面接收实时消息。",
        ),
        url_label: text.s("Server URL", "服务器地址"),
        token_label: text.s("Client Token", "客户端令牌"),
        token_hint: text.s(
            "Create a token under Clients in the Gotify web UI.",
            "在 Gotify 网页端「Clients」中创建客户端令牌。",
        ),
        step3_hint: text.s(
            "Your token is saved in the system credential store.",
            "令牌由系统凭据库安全保存。",
        ),
        save: text.s("Save & connect", "保存并连接"),
        test: text.s("Test connection", "测试连接"),
        testing: text.s("Testing…", "测试中…"),
        skip: text.s("Skip for now", "暂时跳过"),
        advanced: text.s("Advanced settings…", "高级设置…"),
    }
}

fn token_placeholder(text: CopyText) -> SharedString {
    text.s("Enter client token", "输入客户端令牌")
}

fn permission_label(raw: &str, text: CopyText) -> SharedString {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return text.s("Not checked", "尚未检测");
    }
    let normalized = trimmed.to_ascii_lowercase().replace(['-', ' '], "_");
    match normalized.as_str() {
        "unknown" => text.s("Unknown", "未知"),
        "not_determined" | "not_requested" => text.s("Not requested", "尚未请求"),
        "denied" | "disabled" => text.s("Disabled in System Settings", "已在系统设置中禁用"),
        "authorized" | "granted" | "enabled" => text.s("Enabled", "已启用"),
        "provisional" => text.s("Enabled (provisional)", "已启用（临时）"),
        "ephemeral" => text.s("Enabled", "已启用"),
        "unavailable" => text.s("Unavailable", "不可用"),
        _ => SharedString::from(trimmed.to_string()),
    }
}

fn brand_mark(p: &Palette, compact: bool) -> Div {
    let outer = if compact { 40. } else { 56. };
    let badge = if compact { 26. } else { 36. };
    let radius = if compact { 9. } else { 12. };
    let bell = if compact { 13. } else { 18. };
    let dot = if compact { 4. } else { 5. };
    let inset = if compact { 5. } else { 8. };

    div()
        .relative()
        .size(px(outer))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .bg(p.primary_soft)
        .border_1()
        .border_color(p.primary.opacity(0.18))
        .child(
            div()
                .absolute()
                .size(px(outer - 8.))
                .rounded_full()
                .border_1()
                .border_color(p.primary.opacity(0.10)),
        )
        .child(
            div()
                .relative()
                .size(px(badge))
                .rounded(px(radius))
                .bg(p.primary)
                .flex()
                .items_center()
                .justify_center()
                .text_color(p.white())
                .child(Icon::new(IconName::Bell).with_size(Size::Size(px(bell)))),
        )
        .child(
            div()
                .absolute()
                .top(px(inset))
                .right(px(inset))
                .size(px(dot))
                .rounded_full()
                .bg(p.primary.opacity(0.35)),
        )
}

fn onboarding_hero(copy: &OnboardingCopy, p: &Palette, compact: bool) -> Div {
    let title = copy.header_title.clone();
    let subtitle = copy.card_title.clone();
    if compact {
        h_flex()
            .w_full()
            .gap(px(10.))
            .items_center()
            .child(brand_mark(p, true))
            .child(
                v_flex()
                    .flex_1()
                    .min_w(px(0.))
                    .items_start()
                    .gap(px(2.))
                    .child(
                        div()
                            .text_size(px(20.))
                            .font_semibold()
                            .line_height(relative(1.25))
                            .text_color(p.text)
                            .child(title),
                    )
                    .child(
                        div()
                            .w_full()
                            .text_size(px(12.))
                            .line_height(relative(1.35))
                            .text_color(p.text_secondary)
                            .child(subtitle),
                    ),
            )
    } else {
        v_flex()
            .w_full()
            .items_center()
            .child(brand_mark(p, false))
            .child(
                v_flex()
                    .w_full()
                    .items_center()
                    .gap(px(4.))
                    .mt(px(14.))
                    .child(
                        div()
                            .text_size(px(22.))
                            .font_semibold()
                            .line_height(relative(1.25))
                            .text_color(p.text)
                            .child(title),
                    )
                    .child(
                        div()
                            .w_full()
                            .max_w(px(330.))
                            .text_center()
                            .text_size(px(13.))
                            .line_height(relative(1.45))
                            .text_color(p.text_secondary)
                            .child(subtitle),
                    ),
            )
    }
}

fn field_label(label: SharedString, p: &Palette) -> Div {
    div()
        .w_full()
        .text_size(px(12.5))
        .font_medium()
        .line_height(relative(1.3))
        .text_color(p.text_secondary)
        .child(label)
}

fn section_card(icon: IconName, title: SharedString, p: &Palette, compact: bool) -> Div {
    let badge = if compact { 24. } else { 26. };
    let icon_size = if compact { 13. } else { 14. };
    let padding = if compact { 14. } else { 16. };
    v_flex()
        .w_full()
        .gap(px(if compact { 10. } else { 12. }))
        .p(px(padding))
        .bg(p.surface)
        .border_1()
        .border_color(p.border)
        .rounded(px(12.))
        .child(
            h_flex()
                .w_full()
                .items_center()
                .gap(px(8.))
                .child(
                    div()
                        .size(px(badge))
                        .flex_shrink_0()
                        .rounded(px(7.))
                        .bg(p.primary_soft)
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_color(p.primary)
                        .child(Icon::new(icon).with_size(Size::Size(px(icon_size)))),
                )
                .child(
                    div()
                        .min_w(px(0.))
                        .text_size(px(if compact { 13. } else { 14. }))
                        .font_semibold()
                        .line_height(relative(1.3))
                        .text_color(p.text)
                        .child(title),
                ),
        )
}

fn form_field(
    label: SharedString,
    control: impl IntoElement,
    hint: Option<SharedString>,
    error: Option<SharedString>,
    p: &Palette,
) -> Div {
    let mut field = v_flex()
        .w_full()
        .gap(px(5.))
        .child(field_label(label, p))
        .child(control);
    if let Some(error) = error {
        field = field.child(error_line(error, p));
    }
    if let Some(hint) = hint {
        field = field.child(hint_text(hint, p));
    }
    field
}

fn hint_text(message: SharedString, p: &Palette) -> Div {
    div()
        .w_full()
        .text_size(px(11.5))
        .text_color(p.text_muted)
        .line_height(relative(1.4))
        .child(message)
}

fn small_note(message: SharedString, p: &Palette) -> Div {
    div()
        .w_full()
        .text_size(px(11.5))
        .text_color(p.text_muted)
        .line_height(relative(1.4))
        .child(message)
}

fn hint_with_icon(icon: IconName, message: SharedString, p: &Palette) -> Div {
    h_flex()
        .w_full()
        .items_start()
        .gap(px(6.))
        .child(
            h_flex().h(px(15.5)).flex_shrink_0().items_center().child(
                Icon::new(icon)
                    .with_size(Size::Size(px(12.)))
                    .text_color(p.text_muted),
            ),
        )
        .child(
            div()
                .flex_1()
                .min_w(px(0.))
                .text_size(px(11.5))
                .text_color(p.text_muted)
                .line_height(relative(1.4))
                .child(message),
        )
}

fn error_line(message: SharedString, p: &Palette) -> Div {
    h_flex()
        .w_full()
        .items_start()
        .gap(px(5.))
        .child(
            h_flex().h(px(15.5)).flex_shrink_0().items_center().child(
                Icon::new(IconName::CircleAlert)
                    .with_size(Size::Size(px(12.)))
                    .text_color(p.danger),
            ),
        )
        .child(
            div()
                .flex_1()
                .min_w(px(0.))
                .text_size(px(11.5))
                .text_color(p.danger)
                .line_height(relative(1.35))
                .child(message),
        )
}

fn switch_row(
    title: SharedString,
    detail: SharedString,
    switch: Switch,
    p: &Palette,
    compact: bool,
) -> Div {
    h_flex()
        .w_full()
        .min_h(px(if compact { 40. } else { 44. }))
        .items_center()
        .justify_between()
        .gap(px(12.))
        .child(
            v_flex()
                .flex_1()
                .min_w(px(0.))
                .gap(px(2.))
                .child(
                    div()
                        .text_size(px(13.))
                        .font_medium()
                        .line_height(relative(1.3))
                        .text_color(p.text)
                        .child(title),
                )
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(p.text_muted)
                        .line_height(relative(1.4))
                        .child(detail),
                ),
        )
        .child(switch.flex_shrink_0())
}

fn segment_button(
    id: &'static str,
    label: SharedString,
    selected: bool,
    p: &Palette,
    compact: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Button {
    let height = if compact { 28. } else { 32. };
    Button::new(id)
        .with_size(Size::Medium)
        .min_h(px(height))
        .flex_1()
        .label(label)
        .toggled(selected)
        .when(selected, |button| {
            button
                .outline()
                .bg(p.primary_soft)
                .text_color(p.primary)
                .border_color(p.primary.opacity(0.28))
        })
        .when(!selected, |button| {
            button.ghost().text_color(p.text_secondary)
        })
        .on_click(on_click)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ValidationIssue {
    UrlRequired,
    UrlInvalid,
    UrlContainsCredentials,
    UrlHasQuery,
    UrlContainsToken,
    TokenRequired,
    TokenInvalid,
    RetentionRange,
    DndStartInvalid,
    DndEndInvalid,
}

fn issue_message(issue: ValidationIssue, chinese: bool) -> &'static str {
    match (issue, chinese) {
        (ValidationIssue::UrlRequired, false) => "Enter the server URL.",
        (ValidationIssue::UrlRequired, true) => "请输入服务器地址。",
        (ValidationIssue::UrlInvalid, false) => {
            "Use an http:// or https:// address with a host, for example https://gotify.example.com."
        }
        (ValidationIssue::UrlInvalid, true) => {
            "请输入包含主机的 http:// 或 https:// 地址，例如 https://gotify.example.com。"
        }
        (ValidationIssue::UrlContainsCredentials, false) => {
            "Do not include a user name or password in the server URL."
        }
        (ValidationIssue::UrlContainsCredentials, true) => {
            "服务器地址中不要包含用户名或密码等凭据。"
        }
        (ValidationIssue::UrlHasQuery, false) => {
            "The server URL must not contain a query string or fragment."
        }
        (ValidationIssue::UrlHasQuery, true) => "服务器地址不能包含查询参数或片段。",
        (ValidationIssue::UrlContainsToken, false) => {
            "Do not put the client token in the server URL."
        }
        (ValidationIssue::UrlContainsToken, true) => "请勿将客户端令牌写入服务器地址。",
        (ValidationIssue::TokenRequired, false) => "Enter the client token.",
        (ValidationIssue::TokenRequired, true) => "请输入客户端令牌。",
        (ValidationIssue::TokenInvalid, false) => "The client token cannot contain spaces.",
        (ValidationIssue::TokenInvalid, true) => "客户端令牌不能包含空格。",
        (ValidationIssue::RetentionRange, false) => "Keep messages for 1–365 days.",
        (ValidationIssue::RetentionRange, true) => "消息保留天数需为 1–365 天。",
        (ValidationIssue::DndStartInvalid, false) => {
            "Start time must use 24-hour HH:MM, for example 22:00."
        }
        (ValidationIssue::DndStartInvalid, true) => "开始时间需使用 24 小时制 HH:MM，例如 22:00。",
        (ValidationIssue::DndEndInvalid, false) => {
            "End time must use 24-hour HH:MM, for example 08:00."
        }
        (ValidationIssue::DndEndInvalid, true) => "结束时间需使用 24 小时制 HH:MM，例如 08:00。",
    }
}

#[derive(Clone, Copy)]
struct CopyText {
    chinese: bool,
}

impl CopyText {
    fn new(chinese: bool) -> Self {
        Self { chinese }
    }

    fn s(self, english: &'static str, chinese: &'static str) -> SharedString {
        SharedString::from(if self.chinese { chinese } else { english })
    }

    fn issue(self, issue: ValidationIssue) -> SharedString {
        SharedString::from(issue_message(issue, self.chinese))
    }
}

struct RawInputs {
    server_url: String,
    client_token: String,
    retention: String,
    dnd_start: String,
    dnd_end: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct FormErrors {
    url: Option<ValidationIssue>,
    token: Option<ValidationIssue>,
    retention: Option<ValidationIssue>,
    dnd_start: Option<ValidationIssue>,
    dnd_end: Option<ValidationIssue>,
}

impl FormErrors {
    /// Connection fields are required for onboarding and connection tests.
    fn validate_connection(raw: &RawInputs) -> Self {
        Self::validate_connection_with(raw, true)
    }

    /// Settings allow saving both fields empty, which explicitly clears and
    /// disconnects the configured server.
    fn validate_settings_connection(raw: &RawInputs) -> Self {
        Self::validate_connection_with(raw, false)
    }

    fn validate_connection_with(raw: &RawInputs, require_configuration: bool) -> Self {
        let url = raw.server_url.trim();
        let token = raw.client_token.trim();
        if !require_configuration && url.is_empty() && token.is_empty() {
            return Self::default();
        }
        let url_issue = validate_server_url(url).or_else(|| {
            (!token.is_empty() && url_embeds_token(url, token))
                .then_some(ValidationIssue::UrlContainsToken)
        });
        Self {
            url: url_issue,
            token: validate_client_token(token),
            ..Self::default()
        }
    }

    fn validate_all(raw: &RawInputs) -> Self {
        Self {
            retention: parse_retention(&raw.retention)
                .is_none()
                .then_some(ValidationIssue::RetentionRange),
            dnd_start: (!is_valid_time(&raw.dnd_start)).then_some(ValidationIssue::DndStartInvalid),
            dnd_end: (!is_valid_time(&raw.dnd_end)).then_some(ValidationIssue::DndEndInvalid),
            ..Self::validate_settings_connection(raw)
        }
    }

    fn first(&self) -> Option<ValidationIssue> {
        self.url
            .or(self.token)
            .or(self.retention)
            .or(self.dnd_start)
            .or(self.dnd_end)
    }
}

fn validate_server_url(raw: &str) -> Option<ValidationIssue> {
    let value = raw.trim();
    if value.is_empty() {
        return Some(ValidationIssue::UrlRequired);
    }
    if value.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Some(ValidationIssue::UrlInvalid);
    }
    let Some((scheme, rest)) = value.split_once("://") else {
        return Some(ValidationIssue::UrlInvalid);
    };
    if !scheme.eq_ignore_ascii_case("http") && !scheme.eq_ignore_ascii_case("https") {
        return Some(ValidationIssue::UrlInvalid);
    }
    if rest.is_empty() || rest.starts_with('/') {
        return Some(ValidationIssue::UrlInvalid);
    }
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    if authority.is_empty() {
        return Some(ValidationIssue::UrlInvalid);
    }
    if rest.contains('?') || rest.contains('#') {
        return Some(ValidationIssue::UrlHasQuery);
    }
    if authority.contains('@') {
        return Some(ValidationIssue::UrlContainsCredentials);
    }
    let host_port = authority;
    if host_port.is_empty() {
        return Some(ValidationIssue::UrlInvalid);
    }
    if let Some(bracketed) = host_port.strip_prefix('[') {
        let Some(close) = bracketed.find(']') else {
            return Some(ValidationIssue::UrlInvalid);
        };
        if close == 0 {
            return Some(ValidationIssue::UrlInvalid);
        }
        let after = &bracketed[close + 1..];
        if !after.is_empty() {
            let Some(port) = after.strip_prefix(':') else {
                return Some(ValidationIssue::UrlInvalid);
            };
            if !is_valid_port(port) {
                return Some(ValidationIssue::UrlInvalid);
            }
        }
        return None;
    }
    let (host, port) = match host_port.rsplit_once(':') {
        Some((host, port)) => (host, Some(port)),
        None => (host_port, None),
    };
    if host.is_empty() || host.contains(':') {
        return Some(ValidationIssue::UrlInvalid);
    }
    if port.is_some_and(|port| !is_valid_port(port)) {
        return Some(ValidationIssue::UrlInvalid);
    }
    None
}

fn url_embeds_token(url: &str, token: &str) -> bool {
    let token = token.trim();
    if token.len() < 4 {
        return false;
    }
    let Some((_, rest)) = url.split_once("://") else {
        return false;
    };
    let tail = match rest.find(['/', '?', '#']) {
        Some(index) => &rest[index..],
        None => return false,
    };
    tail.contains(token)
}

fn is_valid_port(port: &str) -> bool {
    !port.is_empty()
        && port.len() <= 5
        && port.bytes().all(|byte| byte.is_ascii_digit())
        && port.parse::<u16>().is_ok_and(|number| number > 0)
}

fn validate_client_token(raw: &str) -> Option<ValidationIssue> {
    let value = raw.trim();
    if value.is_empty() {
        return Some(ValidationIssue::TokenRequired);
    }
    if value.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Some(ValidationIssue::TokenInvalid);
    }
    None
}

fn parse_retention(raw: &str) -> Option<u32> {
    let value = raw.trim();
    if value.is_empty() || !value.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let days: u32 = value.parse().ok()?;
    (1..=365).contains(&days).then_some(days)
}

fn is_valid_time(raw: &str) -> bool {
    let value = raw.trim();
    let bytes = value.as_bytes();
    if bytes.len() != 5 || bytes[2] != b':' {
        return false;
    }
    let (Some(hour_tens), Some(hour_ones), Some(minute_tens), Some(minute_ones)) = (
        digit(bytes[0]),
        digit(bytes[1]),
        digit(bytes[3]),
        digit(bytes[4]),
    ) else {
        return false;
    };
    let hour = hour_tens * 10 + hour_ones;
    let minute = minute_tens * 10 + minute_ones;
    hour < 24 && minute < 60
}

fn digit(byte: u8) -> Option<u8> {
    byte.is_ascii_digit().then_some(byte - b'0')
}

fn compose_settings(draft: &AppSettings, raw: &RawInputs) -> AppSettings {
    let retention = parse_retention(&raw.retention).unwrap_or(draft.history_retention_days);
    let dnd_start =
        trimmed_time(&raw.dnd_start).unwrap_or_else(|| draft.do_not_disturb_start.clone());
    let dnd_end = trimmed_time(&raw.dnd_end).unwrap_or_else(|| draft.do_not_disturb_end.clone());

    AppSettings {
        server_url: raw.server_url.trim().to_string(),
        client_token: raw.client_token.trim().to_string(),
        auto_start: draft.auto_start,
        start_hidden: draft.start_hidden,
        minimize_to_tray: draft.minimize_to_tray,
        history_retention_days: retention,
        do_not_disturb_start: dnd_start,
        do_not_disturb_end: dnd_end,
    }
}

fn trimmed_time(raw: &str) -> Option<String> {
    let value = raw.trim();
    is_valid_time(value).then(|| value.to_string())
}

#[cfg(test)]
mod tests {
    use gpui_kit::SharedString;
    use nexthrum_platform::{Language, Preferences, Theme};

    use super::{
        AppSettings, CopyText, FormErrors, RawInputs, SHOW_HIDE_DOCK, SHOW_WINDOWS_WINDOW_OPTIONS,
        ValidationIssue, compose_settings, is_valid_time, issue_message, onboarding_copy,
        parse_retention, permission_label, token_placeholder, validate_client_token,
        validate_server_url,
    };

    fn raw(
        server_url: &str,
        client_token: &str,
        retention: &str,
        dnd_start: &str,
        dnd_end: &str,
    ) -> RawInputs {
        RawInputs {
            server_url: server_url.to_string(),
            client_token: client_token.to_string(),
            retention: retention.to_string(),
            dnd_start: dnd_start.to_string(),
            dnd_end: dnd_end.to_string(),
        }
    }

    fn valid_raw() -> RawInputs {
        raw(
            " https://gotify.example.com/gotify ",
            " AabcToken123 ",
            " 14 ",
            " 22:30 ",
            " 07:15 ",
        )
    }

    #[test]
    fn server_url_validation_accepts_http_and_https_with_hosts_and_paths() {
        assert_eq!(validate_server_url("https://gotify.example.com"), None);
        assert_eq!(validate_server_url("http://192.168.1.10:8080/gotify"), None);
        assert_eq!(validate_server_url("  https://example.com/gotify/  "), None);
        assert_eq!(validate_server_url("https://[::1]:8080"), None);
        assert_eq!(validate_server_url("HTTPS://EXAMPLE.COM"), None);
    }

    #[test]
    fn server_url_validation_rejects_missing_scheme_host_and_bad_ports() {
        assert_eq!(
            validate_server_url("   "),
            Some(ValidationIssue::UrlRequired)
        );
        assert_eq!(
            validate_server_url("gotify.example.com"),
            Some(ValidationIssue::UrlInvalid)
        );
        assert_eq!(
            validate_server_url("ftp://example.com"),
            Some(ValidationIssue::UrlInvalid)
        );
        assert_eq!(
            validate_server_url("https://"),
            Some(ValidationIssue::UrlInvalid)
        );
        assert_eq!(
            validate_server_url("https:///path"),
            Some(ValidationIssue::UrlInvalid)
        );
        assert_eq!(
            validate_server_url("https://example.com:99999"),
            Some(ValidationIssue::UrlInvalid)
        );
        assert_eq!(
            validate_server_url("https://example.com:abc"),
            Some(ValidationIssue::UrlInvalid)
        );
        assert_eq!(
            validate_server_url("https://example.com:0"),
            Some(ValidationIssue::UrlInvalid)
        );
        assert_eq!(
            validate_server_url("https://exa mple.com"),
            Some(ValidationIssue::UrlInvalid)
        );
        assert_eq!(
            validate_server_url("https://exa\nmple.com"),
            Some(ValidationIssue::UrlInvalid)
        );
        assert_eq!(
            validate_server_url("https://[::1"),
            Some(ValidationIssue::UrlInvalid)
        );
    }

    #[test]
    fn server_url_validation_rejects_credentials_queries_and_fragments() {
        assert_eq!(
            validate_server_url("https://user@example.com"),
            Some(ValidationIssue::UrlContainsCredentials)
        );
        assert_eq!(
            validate_server_url("https://user:pass@example.com/gotify"),
            Some(ValidationIssue::UrlContainsCredentials)
        );
        assert_eq!(
            validate_server_url("https://example.com?token=abc"),
            Some(ValidationIssue::UrlHasQuery)
        );
        assert_eq!(
            validate_server_url("https://example.com/gotify?x=1"),
            Some(ValidationIssue::UrlHasQuery)
        );
        assert_eq!(
            validate_server_url("https://example.com/#fragment"),
            Some(ValidationIssue::UrlHasQuery)
        );
    }

    #[test]
    fn client_token_validation_requires_non_empty_token_without_spaces() {
        assert_eq!(
            validate_client_token("  "),
            Some(ValidationIssue::TokenRequired)
        );
        assert_eq!(validate_client_token(" AabcToken123 "), None);
        assert_eq!(
            validate_client_token("Aabc Token"),
            Some(ValidationIssue::TokenInvalid)
        );
        assert_eq!(
            validate_client_token("Aabc\tToken"),
            Some(ValidationIssue::TokenInvalid)
        );
    }

    #[test]
    fn retention_validation_accepts_one_through_three_sixty_five() {
        assert_eq!(parse_retention("1"), Some(1));
        assert_eq!(parse_retention("7"), Some(7));
        assert_eq!(parse_retention(" 365 "), Some(365));
        assert_eq!(parse_retention("0"), None);
        assert_eq!(parse_retention("366"), None);
        assert_eq!(parse_retention("-7"), None);
        assert_eq!(parse_retention("+7"), None);
        assert_eq!(parse_retention("abc"), None);
        assert_eq!(parse_retention(""), None);
    }

    #[test]
    fn time_validation_accepts_24_hour_hh_mm_and_cross_midnight_ranges() {
        assert!(is_valid_time("00:00"));
        assert!(is_valid_time("08:00"));
        assert!(is_valid_time("22:00"));
        assert!(is_valid_time("23:59"));
        assert!(is_valid_time(" 22:30 "));
        assert!(!is_valid_time("24:00"));
        assert!(!is_valid_time("23:60"));
        assert!(!is_valid_time("9:00"));
        assert!(!is_valid_time("08:0"));
        assert!(!is_valid_time("0800"));
        assert!(!is_valid_time("ab:cd"));
        assert!(!is_valid_time(""));
    }

    #[test]
    fn validate_all_reports_each_invalid_field() {
        let errors = FormErrors::validate_all(&raw("not-a-url", "", "0", "25:00", "08:60"));
        assert_eq!(errors.url, Some(ValidationIssue::UrlInvalid));
        assert_eq!(errors.token, Some(ValidationIssue::TokenRequired));
        assert_eq!(errors.retention, Some(ValidationIssue::RetentionRange));
        assert_eq!(errors.dnd_start, Some(ValidationIssue::DndStartInvalid));
        assert_eq!(errors.dnd_end, Some(ValidationIssue::DndEndInvalid));
        assert_eq!(errors.first(), Some(ValidationIssue::UrlInvalid));

        let valid = FormErrors::validate_all(&valid_raw());
        assert_eq!(valid, FormErrors::default());
        assert_eq!(valid.first(), None);
    }

    #[test]
    fn validate_settings_allows_clearing_both_connection_fields() {
        let cleared = FormErrors::validate_all(&raw("", "", "7", "22:00", "08:00"));
        assert_eq!(cleared, FormErrors::default());
        assert_eq!(cleared.first(), None);

        let partial_url_missing =
            FormErrors::validate_all(&raw("", "token", "7", "22:00", "08:00"));
        assert_eq!(partial_url_missing.url, Some(ValidationIssue::UrlRequired));
        assert_eq!(partial_url_missing.token, None);

        let partial_token_missing = FormErrors::validate_all(&raw(
            "https://gotify.example.com",
            "   ",
            "7",
            "22:00",
            "08:00",
        ));
        assert_eq!(partial_token_missing.url, None);
        assert_eq!(
            partial_token_missing.token,
            Some(ValidationIssue::TokenRequired)
        );
    }

    #[test]
    fn connection_validation_requires_both_fields_for_onboarding_and_tests() {
        let errors = FormErrors::validate_connection(&raw("", "", "7", "22:00", "08:00"));
        assert_eq!(errors.url, Some(ValidationIssue::UrlRequired));
        assert_eq!(errors.token, Some(ValidationIssue::TokenRequired));
        assert_eq!(errors.first(), Some(ValidationIssue::UrlRequired));
    }

    #[test]
    fn connection_validation_rejects_token_embedded_in_url() {
        let errors = FormErrors::validate_connection(&raw(
            "https://gotify.example.com/gotify/secret-token",
            "secret-token",
            "7",
            "22:00",
            "08:00",
        ));
        assert_eq!(errors.url, Some(ValidationIssue::UrlContainsToken));
        assert_eq!(errors.token, None);
    }

    #[test]
    fn validate_connection_ignores_unrelated_fields() {
        let errors = FormErrors::validate_connection(&raw(
            "https://gotify.example.com",
            "token",
            "not-a-number",
            "bad",
            "bad",
        ));
        assert!(errors.url.is_none());
        assert!(errors.token.is_none());
        assert!(errors.retention.is_none());
        assert!(errors.dnd_start.is_none());
        assert!(errors.dnd_end.is_none());
    }

    #[test]
    fn compose_settings_trims_connection_fields_and_preserves_draft_flags() {
        let draft = AppSettings {
            server_url: "https://old.example.com".into(),
            client_token: "old".into(),
            auto_start: true,
            start_hidden: true,
            minimize_to_tray: false,
            history_retention_days: 30,
            do_not_disturb_start: "21:00".into(),
            do_not_disturb_end: "06:00".into(),
        };
        let settings = compose_settings(&draft, &valid_raw());
        assert_eq!(settings.server_url, "https://gotify.example.com/gotify");
        assert_eq!(settings.client_token, "AabcToken123");
        assert_eq!(settings.history_retention_days, 14);
        assert_eq!(settings.do_not_disturb_start, "22:30");
        assert_eq!(settings.do_not_disturb_end, "07:15");
        assert!(settings.auto_start);
        assert!(settings.start_hidden);
        assert!(!settings.minimize_to_tray);
    }

    #[test]
    fn compose_settings_clears_connection_while_preserving_flags() {
        let draft = AppSettings {
            server_url: "https://old.example.com".into(),
            client_token: "old-token".into(),
            auto_start: true,
            start_hidden: false,
            minimize_to_tray: true,
            ..AppSettings::default()
        };
        let settings = compose_settings(&draft, &raw("", "", "7", "22:00", "08:00"));
        assert_eq!(settings.server_url, "");
        assert_eq!(settings.client_token, "");
        assert!(settings.auto_start);
        assert!(settings.minimize_to_tray);
        assert_eq!(settings.history_retention_days, 7);
    }

    #[test]
    fn compose_settings_falls_back_to_draft_for_invalid_retention_and_times() {
        let draft = AppSettings {
            history_retention_days: 9,
            do_not_disturb_start: "23:00".into(),
            do_not_disturb_end: "07:00".into(),
            ..AppSettings::default()
        };
        let settings = compose_settings(
            &draft,
            &raw(
                "https://gotify.example.com",
                "token",
                "999",
                "not-a-time",
                "",
            ),
        );
        assert_eq!(settings.history_retention_days, 9);
        assert_eq!(settings.do_not_disturb_start, "23:00");
        assert_eq!(settings.do_not_disturb_end, "07:00");
    }

    #[test]
    fn issue_messages_are_localized_in_english_and_chinese() {
        for issue in [
            ValidationIssue::UrlRequired,
            ValidationIssue::UrlInvalid,
            ValidationIssue::UrlContainsCredentials,
            ValidationIssue::UrlHasQuery,
            ValidationIssue::UrlContainsToken,
            ValidationIssue::TokenRequired,
            ValidationIssue::TokenInvalid,
            ValidationIssue::RetentionRange,
            ValidationIssue::DndStartInvalid,
            ValidationIssue::DndEndInvalid,
        ] {
            let english = issue_message(issue, false);
            let chinese = issue_message(issue, true);
            assert!(!english.is_empty());
            assert!(!chinese.is_empty());
            assert_ne!(english, chinese);
        }
    }

    #[test]
    fn copy_text_switches_between_english_and_chinese() {
        let english = CopyText::new(false);
        let chinese = CopyText::new(true);
        assert_eq!(
            english.s("Settings", "设置"),
            SharedString::from("Settings")
        );
        assert_eq!(chinese.s("Settings", "设置"), SharedString::from("设置"));
    }

    #[test]
    fn preferences_language_flag_and_value_enums_match_the_contract() {
        let preferences = Preferences {
            language: Language::English,
            ..Preferences::default()
        };
        assert!(!preferences.is_chinese());
        let preferences = Preferences {
            language: Language::Chinese,
            ..Preferences::default()
        };
        assert!(preferences.is_chinese());

        let theme = Theme::System;
        let cloned_theme = theme;
        assert_eq!(theme, cloned_theme);
        let theme = Theme::Dark;
        assert_ne!(theme, cloned_theme);

        let language = Language::System;
        let cloned_language = language;
        assert_eq!(language, cloned_language);
        let language = Language::Chinese;
        assert_ne!(language, cloned_language);

        let _cloned_preferences = preferences.clone();
    }

    #[test]
    fn permission_status_codes_are_rendered_as_human_labels() {
        let english = CopyText::new(false);
        let chinese = CopyText::new(true);
        let cases = [
            ("unknown", "Unknown", "未知"),
            ("not_determined", "Not requested", "尚未请求"),
            (
                "denied",
                "Disabled in System Settings",
                "已在系统设置中禁用",
            ),
            ("authorized", "Enabled", "已启用"),
            ("provisional", "Enabled (provisional)", "已启用（临时）"),
            ("ephemeral", "Enabled", "已启用"),
            ("unavailable", "Unavailable", "不可用"),
        ];
        for (raw, expected_en, expected_zh) in cases {
            let en = permission_label(raw, english);
            let zh = permission_label(raw, chinese);
            assert_eq!(en, SharedString::from(expected_en));
            assert_eq!(zh, SharedString::from(expected_zh));
            assert_ne!(en, SharedString::from(raw));
            assert_ne!(zh, SharedString::from(raw));
        }
        assert_eq!(
            permission_label("Not_Determined", english),
            SharedString::from("Not requested")
        );
        assert_eq!(
            permission_label("", english),
            SharedString::from("Not checked")
        );
    }

    #[test]
    fn onboarding_copy_is_never_empty_in_either_language() {
        for chinese in [false, true] {
            let copy = onboarding_copy(CopyText::new(chinese));
            for value in [
                copy.header_title.clone(),
                copy.card_title.clone(),
                copy.url_label.clone(),
                copy.token_label.clone(),
                copy.token_hint.clone(),
                copy.step3_hint.clone(),
                copy.save.clone(),
                copy.test.clone(),
                copy.testing.clone(),
                copy.skip.clone(),
                copy.advanced.clone(),
            ] {
                assert!(!value.trim().is_empty());
            }
            assert!(!copy.card_title.contains("Clients"));
            assert!(copy.token_hint.contains("Clients"));
            assert!(!copy.step3_hint.contains("settings.json"));
        }
    }

    #[test]
    fn token_placeholder_matches_the_active_language() {
        assert_eq!(
            token_placeholder(CopyText::new(false)),
            SharedString::from("Enter client token")
        );
        assert_eq!(
            token_placeholder(CopyText::new(true)),
            SharedString::from("输入客户端令牌")
        );
        assert_ne!(
            token_placeholder(CopyText::new(false)),
            token_placeholder(CopyText::new(true))
        );
        assert!(!token_placeholder(CopyText::new(false)).contains("Cxxxx"));
    }

    #[test]
    fn platform_switches_hide_dock_on_macos_and_windows_options_elsewhere() {
        assert_eq!(SHOW_HIDE_DOCK, cfg!(target_os = "macos"));
        assert_eq!(SHOW_WINDOWS_WINDOW_OPTIONS, !cfg!(target_os = "macos"));
        assert_ne!(SHOW_HIDE_DOCK, SHOW_WINDOWS_WINDOW_OPTIONS);
    }
}
