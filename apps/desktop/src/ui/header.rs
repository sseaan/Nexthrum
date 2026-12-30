use gpui_kit::component::StyledExt as _;
use gpui_kit::component::{
    Disableable as _, Icon, IconName, Sizable as _, Size as ComponentSize,
    button::{Button, ButtonCustomVariant, ButtonVariants as _},
    input::Input,
    tooltip::Tooltip,
};
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexthrum_client::Connection;

use crate::app::DesktopApp;
use crate::theme::palette;

impl DesktopApp {
    pub(crate) fn render_header(&mut self, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let strings = self.strings();
        let connecting = self.connection == Connection::Connecting;
        let is_dark = p.dark;
        let unread_count = self.unread_count;
        let narrow = self
            .last_viewport
            .is_some_and(|viewport| viewport.width < px(380.));
        let compact_unread = narrow || unread_count > 99;
        let unread_text = (unread_count > 0).then(|| strings.unread(unread_count));

        let title_row = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(6.))
            .w_full()
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.))
                    .flex_1()
                    .min_w(px(0.))
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_size(px(21.))
                            .line_height(px(28.))
                            .font_semibold()
                            .text_color(p.text)
                            .child(strings.messages()),
                    )
                    .when_some(unread_text, |this, label| {
                        if compact_unread {
                            this.child(
                                div()
                                    .id("header-unread-badge")
                                    .flex_shrink_0()
                                    .h(px(20.))
                                    .px(px(7.))
                                    .rounded(px(6.))
                                    .bg(p.primary_soft)
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_size(px(11.))
                                    .line_height(px(15.))
                                    .font_semibold()
                                    .text_color(p.primary)
                                    .aria_label(label.clone())
                                    .tooltip(move |window, cx| {
                                        Tooltip::new(SharedString::from(label.clone()))
                                            .build(window, cx)
                                    })
                                    .child(unread_count.to_string()),
                            )
                        } else {
                            this.child(
                                div()
                                    .flex_shrink_0()
                                    .text_size(px(12.))
                                    .line_height(px(16.))
                                    .text_color(p.primary)
                                    .font_medium()
                                    .child(label),
                            )
                        }
                    }),
            )
            .child(
                Button::new("header-reconnect")
                    .ghost()
                    .with_size(ComponentSize::Medium)
                    .icon(IconName::RefreshCw)
                    .tooltip(strings.reconnect())
                    .accessibility_label(strings.reconnect())
                    .disabled(connecting)
                    .on_click(cx.listener(|this, _, _, cx| this.reconnect(cx))),
            )
            .child(
                Button::new("header-theme")
                    .ghost()
                    .with_size(ComponentSize::Medium)
                    .icon(if is_dark {
                        IconName::Sun
                    } else {
                        IconName::Moon
                    })
                    .tooltip(if is_dark {
                        strings.light()
                    } else {
                        strings.dark()
                    })
                    .accessibility_label(if is_dark {
                        strings.light()
                    } else {
                        strings.dark()
                    })
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_theme(cx))),
            )
            .child(
                Button::new("header-settings")
                    .ghost()
                    .with_size(ComponentSize::Medium)
                    .compact()
                    .accessibility_label(strings.settings())
                    .on_click(
                        cx.listener(|this, _, window, cx| this.show_settings(Some(window), cx)),
                    )
                    .child(
                        div()
                            .text_size(px(13.))
                            .line_height(px(18.))
                            .font_medium()
                            .child(strings.settings()),
                    ),
            );

        let input_bg = if p.dark { p.bg } else { p.surface };
        let search = div().w_full().mt(px(8.)).child(
            Input::new(&self.search_input)
                .id("search-input")
                .cleanable(true)
                .with_size(ComponentSize::Medium)
                .w_full()
                .bg(input_bg)
                .rounded(px(8.))
                .border_color(p.border)
                .aria_label(strings.search_placeholder())
                .prefix(
                    Icon::new(IconName::Search)
                        .with_size(ComponentSize::Size(px(14.)))
                        .text_color(p.text_muted),
                ),
        );

        let mut header = div().flex_shrink_0().w_full().bg(p.bg);

        let banner = self
            .error_banner
            .clone()
            .or_else(|| self.connection_error.clone());
        if let Some(message) = banner {
            let dismissible = self.error_banner.is_some();
            let reconnect_label = strings.reconnect();
            let dismiss_label = strings.close();
            let mut danger_border = p.danger;
            danger_border.a = 0.28;
            header = header.child(
                div()
                    .mx(px(16.))
                    .mt(px(8.))
                    .px(px(12.))
                    .py(px(9.))
                    .rounded(px(12.))
                    .bg(p.danger_soft)
                    .border_1()
                    .border_color(danger_border)
                    .flex()
                    .flex_row()
                    .items_start()
                    .gap(px(8.))
                    .child(
                        Icon::new(IconName::CircleAlert)
                            .with_size(ComponentSize::Size(px(14.)))
                            .text_color(p.danger)
                            .mt(px(1.)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .text_size(px(12.))
                            .text_color(p.danger)
                            .line_height(relative(1.4))
                            .child(SharedString::from(message)),
                    )
                    .when(!connecting, |this| {
                        this.child(
                            Button::new("banner-reconnect")
                                .ghost()
                                .xsmall()
                                .compact()
                                .label(reconnect_label)
                                .on_click(cx.listener(|this, _, _, cx| this.reconnect(cx))),
                        )
                    })
                    .when(dismissible, |this| {
                        this.child(
                            Button::new("banner-dismiss")
                                .ghost()
                                .xsmall()
                                .compact()
                                .icon(IconName::Close)
                                .tooltip(dismiss_label)
                                .accessibility_label(dismiss_label)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.error_banner = None;
                                    cx.notify();
                                })),
                        )
                    }),
            );
        }

        header.child(
            div()
                .w_full()
                .px(px(16.))
                .pt(px(12.))
                .pb(px(8.))
                .child(title_row)
                .child(search),
        )
    }

    pub(crate) fn render_status_bar(&mut self, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let strings = self.strings();
        let has_messages = !self.messages.is_empty();
        let clear_label = strings.clear_all();
        let (status_icon, status_color, state_label) = match self.connection {
            Connection::Connected => (IconName::CircleCheck, p.success, strings.connected()),
            Connection::Connecting => (IconName::Loader, p.primary, strings.connecting()),
            Connection::Disconnected => (IconName::CircleAlert, p.danger, strings.disconnected()),
        };

        div()
            .flex_shrink_0()
            .w_full()
            .h(px(28.))
            .bg(p.bg)
            .border_t_1()
            .border_color(p.border)
            .px(px(16.))
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap(px(8.))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(6.))
                    .child(
                        Icon::new(status_icon)
                            .with_size(ComponentSize::Size(px(12.)))
                            .text_color(status_color),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_size(px(11.))
                            .line_height(px(15.))
                            .text_color(p.text_secondary)
                            .child(state_label),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_size(px(11.))
                            .line_height(px(15.))
                            .text_color(p.text_muted)
                            .opacity(0.6)
                            .child("·"),
                    )
                    .child(
                        div()
                            .min_w(px(0.))
                            .truncate()
                            .text_size(px(11.))
                            .line_height(px(15.))
                            .text_color(p.text_muted)
                            .child(strings.cached(self.messages.len())),
                    ),
            )
            .when(has_messages, |this| {
                this.child(
                    div().group("status-clear-all").flex_shrink_0().child(
                        Button::new("clear-all")
                            .custom(
                                ButtonCustomVariant::new(cx)
                                    .foreground(p.text_muted)
                                    .hover(p.danger_soft)
                                    .active(p.danger_soft),
                            )
                            .small()
                            .compact()
                            .h(px(22.))
                            .px(px(8.))
                            .accessibility_label(clear_label)
                            .on_click(cx.listener(|this, _, _, cx| this.request_clear_all(cx)))
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .line_height(px(15.))
                                    .font_medium()
                                    .text_color(p.text_muted)
                                    .group_hover("status-clear-all", move |style| {
                                        style.text_color(p.danger)
                                    })
                                    .child(clear_label),
                            ),
                    ),
                )
            })
    }
}
