use gpui_kit::component::StyledExt as _;
use gpui_kit::component::{
    Icon, IconName, Sizable as _,
    button::{Button, ButtonVariants as _},
    scroll::ScrollableElement as _,
};
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexthrum_core::MessageListItem;

use super::message_list::{render_priority, render_source_mark};
use crate::app::DesktopApp;
use crate::model;
use crate::theme::palette;

const DETAIL_ICON_BUTTON: f32 = 30.0;
const DETAIL_BAR_HEIGHT: f32 = 44.0;

// Bundled Lucide trash glyph, used directly because the default component
// asset bundle does not embed icons/trash.svg.
const TRASH_ICON_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M10 11v6"/><path d="M14 11v6"/><path d="M19 6v14a2 2 0 0 1-2 2H7a2 2 0 0 1-2-2V6"/><path d="M3 6h18"/><path d="M8 6V4a2 2 0 0 1 2-2h4a2 2 0 0 1 2 2v2"/></svg>"#;

impl DesktopApp {
    pub(crate) fn render_detail(
        &mut self,
        message: MessageListItem,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = palette(cx);
        let strings = self.strings();
        let id = message.id;
        let unread = !message.read;
        let title = if message.title.trim().is_empty() {
            strings.no_title().to_string()
        } else {
            message.title.clone()
        };
        let source = model::source_label(message.appid, &self.app_names);
        let full_time = model::full_time_label(if message.date.trim().is_empty() {
            &message.received_at
        } else {
            &message.date
        });
        let back_label = strings.back();

        let bar = div()
            .flex_shrink_0()
            .w_full()
            .h(px(DETAIL_BAR_HEIGHT))
            .bg(p.bg)
            .border_b_1()
            .border_color(p.border)
            .px(px(12.))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(4.))
            .overflow_hidden()
            .child(
                Button::new("detail-back")
                    .ghost()
                    .small()
                    .compact()
                    .icon(IconName::ChevronLeft)
                    .w(px(DETAIL_ICON_BUTTON))
                    .h(px(DETAIL_ICON_BUTTON))
                    .tooltip(back_label)
                    .accessibility_label(back_label)
                    .on_click(cx.listener(|this, _, _, cx| this.close_detail(cx))),
            )
            .child(
                div()
                    .min_w(px(0.))
                    .flex_shrink(1.)
                    .truncate()
                    .text_size(px(13.))
                    .font_semibold()
                    .text_color(p.text)
                    .child(strings.detail()),
            )
            .child(div().flex_1().min_w(px(4.)))
            .when(unread, |this| {
                this.child(
                    Button::new("detail-mark-read")
                        .ghost()
                        .xsmall()
                        .compact()
                        .label(strings.mark_read())
                        .on_click(cx.listener(move |this, _, _, cx| this.mark_read(id, cx))),
                )
            })
            .child(
                Button::new("detail-copy")
                    .ghost()
                    .small()
                    .compact()
                    .icon(IconName::Copy)
                    .w(px(DETAIL_ICON_BUTTON))
                    .h(px(DETAIL_ICON_BUTTON))
                    .tooltip(strings.copy())
                    .accessibility_label(strings.copy_content())
                    .on_click(cx.listener(move |this, _, _, cx| this.copy_message(id, cx))),
            )
            .child(
                Button::new("detail-delete")
                    .ghost()
                    .small()
                    .compact()
                    .icon(Icon::default().data(TRASH_ICON_SVG))
                    .w(px(DETAIL_ICON_BUTTON))
                    .h(px(DETAIL_ICON_BUTTON))
                    .tooltip(strings.delete())
                    .accessibility_label(strings.delete())
                    .on_click(cx.listener(move |this, _, _, cx| this.request_delete(id, cx))),
            );

        let from_label = strings.from(&source);
        let meta_aria = if message.priority > 0 {
            let priority_label = strings.priority(message.priority);
            SharedString::from(format!("{from_label} · {priority_label}"))
        } else {
            SharedString::from(from_label)
        };

        let meta = div()
            .id("detail-meta")
            .aria_label(meta_aria)
            .w_full()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(12.))
            .child(render_source_mark(&source, message.appid, 34., p))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .flex()
                    .flex_col()
                    .gap(px(3.))
                    .child(
                        div()
                            .w_full()
                            .min_w(px(0.))
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(8.))
                            .child(
                                div()
                                    .min_w(px(0.))
                                    .flex_shrink(1.)
                                    .truncate()
                                    .text_size(px(13.))
                                    .font_medium()
                                    .text_color(p.text)
                                    .child(source),
                            )
                            .child(div().flex_1().min_w(px(0.)))
                            .when_some(render_priority(message.priority, p), |this, priority| {
                                this.child(priority)
                            }),
                    )
                    .child(
                        div()
                            .w_full()
                            .min_w(px(0.))
                            .truncate()
                            .text_size(px(12.))
                            .line_height(px(16.))
                            .text_color(p.text_muted)
                            .child(strings.received(&full_time)),
                    ),
            );

        let body = if message.message.trim().is_empty() {
            div().text_size(px(14.)).text_color(p.text_muted).child("—")
        } else {
            div()
                .w_full()
                .min_w(px(0.))
                .text_size(px(14.))
                .line_height(relative(1.75))
                .text_color(p.text)
                .child(SharedString::from(message.message))
        };

        let content = div()
            .id("detail-scroll")
            .flex_1()
            .min_h(px(0.))
            .w_full()
            .overflow_y_scrollbar()
            .bg(p.surface)
            .child(
                div().w_full().flex().flex_col().items_center().child(
                    div()
                        .w_full()
                        .max_w(px(680.))
                        .px(px(20.))
                        .py(px(20.))
                        .flex()
                        .flex_col()
                        .gap(px(16.))
                        .child(meta)
                        .child(
                            div()
                                .w_full()
                                .min_w(px(0.))
                                .text_size(px(20.))
                                .font_semibold()
                                .line_height(relative(1.35))
                                .text_color(p.text)
                                .child(title),
                        )
                        .child(div().w_full().h(px(1.)).bg(p.border))
                        .child(body),
                ),
            );

        div()
            .flex_1()
            .min_h(px(0.))
            .w_full()
            .flex()
            .flex_col()
            .bg(p.surface)
            .child(bar)
            .child(content)
    }
}
