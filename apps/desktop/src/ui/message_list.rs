use gpui_kit::component::StyledExt as _;
use gpui_kit::component::{
    Icon, IconName, Sizable as _, Size as ComponentSize,
    button::{Button, ButtonVariants as _},
    menu::{ContextMenuExt, PopupMenuItem},
};
use gpui_kit::prelude::*;
use gpui_kit::*;

use crate::app::{DesktopApp, ROW_HEIGHT};
use crate::model;
use crate::theme::{Palette, palette};

const ROW_PAD_X: f32 = 16.0;
const SOURCE_MARK_SIZE: f32 = 34.0;
const ROW_GAP: f32 = 12.0;
const TEXT_INSET: f32 = ROW_PAD_X + SOURCE_MARK_SIZE + ROW_GAP;

impl DesktopApp {
    pub(crate) fn render_message_list(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = palette(cx);
        let strings = self.strings();
        let searching = !self.search_query.trim().is_empty();
        let query = self.search_query.trim().to_string();

        if searching && self.search_in_flight && self.search_results.is_none() {
            return empty_state(
                IconName::Search,
                strings.searching().to_string(),
                None,
                None,
                p,
            );
        }

        if self.visible_len() == 0 {
            if searching {
                return empty_state(IconName::Search, strings.no_matches(&query), None, None, p);
            }
            let open_label = strings.open_settings();
            return empty_state(
                IconName::Inbox,
                strings.empty_title().to_string(),
                Some(strings.empty_hint().to_string()),
                Some(
                    Button::new("empty-open-settings")
                        .secondary()
                        .small()
                        .label(open_label)
                        .on_click(
                            cx.listener(|this, _, window, cx| this.show_settings(Some(window), cx)),
                        )
                        .into_any_element(),
                ),
                p,
            );
        }

        let list = gpui_kit::base::v_virtual_list(
            cx.entity(),
            "message-list",
            self.row_sizes.clone(),
            |this, range, _window, cx| {
                let mut rows = Vec::with_capacity(range.len());
                for index in range {
                    if let Some(row) = this.render_message_row_at(index, cx) {
                        rows.push(row);
                    }
                }
                rows
            },
        )
        .track_scroll(&self.list_scroll);

        div()
            .flex_1()
            .min_h(px(0.))
            .w_full()
            .flex()
            .flex_col()
            .bg(p.surface)
            .child(list)
    }

    fn render_message_row_at(&self, index: usize, cx: &mut Context<Self>) -> Option<AnyElement> {
        let message = self.visible_message(index)?;
        let p = palette(cx);
        let strings = self.strings();
        let unread = !message.read;
        let id = message.id;
        let highlighted = self.highlighted_message_id == Some(id);
        let title = if message.title.trim().is_empty() {
            strings.no_title().to_string()
        } else {
            message.title.clone()
        };
        let source = model::source_label(message.appid, &self.app_names);
        let time = model::list_time_label(
            if message.date.trim().is_empty() {
                &message.received_at
            } else {
                &message.date
            },
            chrono::Local::now(),
        );
        let body = model::body_preview(&message.message, 128);
        let priority = message.priority;
        let row_id: SharedString = format!("message-row-{}", id).into();
        let weak = cx.weak_entity();

        let mark_label = strings.mark_read().to_string();
        let copy_label = strings.copy().to_string();
        let delete_label = strings.delete().to_string();
        let menu_unread = unread;

        let meta = div()
            .w_full()
            .min_w(px(0.))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(6.))
            .child(
                div()
                    .min_w(px(0.))
                    .flex_shrink(1.)
                    .truncate()
                    .text_size(px(12.))
                    .font_medium()
                    .text_color(p.text_secondary)
                    .child(source.clone()),
            )
            .when_some(render_priority(priority, p), |this, priority| {
                this.child(priority)
            })
            .child(div().flex_1().min_w(px(0.)))
            .child(
                div()
                    .flex_shrink_0()
                    .text_size(px(11.))
                    .line_height(px(15.))
                    .when(unread, |this| this.font_medium().text_color(p.primary))
                    .when(!unread, |this| this.text_color(p.text_muted))
                    .child(time),
            )
            .child(
                div()
                    .size(px(7.))
                    .flex_shrink_0()
                    .rounded(px(3.5))
                    .when(unread, |this| this.bg(p.primary)),
            );

        let title_el = div()
            .w_full()
            .min_w(px(0.))
            .truncate()
            .text_size(px(14.))
            .line_height(px(19.))
            .when(unread, |this| this.font_semibold().text_color(p.text))
            .when(!unread, |this| this.font_medium().text_color(p.text))
            .child(title);

        let summary = div()
            .w_full()
            .min_w(px(0.))
            .line_clamp(2)
            .text_ellipsis()
            .text_size(px(13.))
            .line_height(px(18.))
            .text_color(p.text_secondary)
            .child(body);

        let row = div()
            .id(row_id)
            .w_full()
            .h(px(ROW_HEIGHT))
            .flex()
            .flex_col()
            .cursor_pointer()
            .bg(if highlighted {
                p.primary_soft
            } else {
                p.surface
            })
            .hover(move |style| style.bg(if highlighted { p.primary_soft } else { p.hover }))
            .on_click(cx.listener(move |this, _, _, cx| this.open_message(id, cx)))
            .context_menu(move |menu, _window, _cx| {
                let mut menu = menu;
                if menu_unread {
                    let weak_read = weak.clone();
                    menu = menu.item(PopupMenuItem::new(mark_label.clone()).on_click(
                        move |_, _, cx| {
                            let _ = weak_read.update(cx, |this, cx| this.mark_read(id, cx));
                        },
                    ));
                }
                let weak_copy = weak.clone();
                let copy_label = copy_label.clone();
                menu = menu.item(PopupMenuItem::new(copy_label).on_click(move |_, _, cx| {
                    let _ = weak_copy.update(cx, |this, cx| this.copy_message(id, cx));
                }));
                let weak_delete = weak.clone();
                let delete_label = delete_label.clone();
                menu = menu.item(PopupMenuItem::new(delete_label).on_click(move |_, _, cx| {
                    let _ = weak_delete.update(cx, |this, cx| this.request_delete(id, cx));
                }));
                menu
            })
            .child(
                div()
                    .flex_1()
                    .min_h(px(0.))
                    .w_full()
                    .px(px(ROW_PAD_X))
                    .pt(px(12.))
                    .pb(px(8.))
                    .flex()
                    .flex_row()
                    .items_start()
                    .gap(px(ROW_GAP))
                    .child(render_source_mark(
                        &source,
                        message.appid,
                        SOURCE_MARK_SIZE,
                        p,
                    ))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .h_full()
                            .flex()
                            .flex_col()
                            .justify_center()
                            .gap(px(3.))
                            .child(meta)
                            .child(title_el)
                            .child(summary),
                    ),
            )
            .child(
                div()
                    .h(px(1.))
                    .ml(px(TEXT_INSET))
                    .mr(px(ROW_PAD_X))
                    .bg(p.border),
            );
        Some(row.into_any_element())
    }
}

fn empty_state(
    icon: IconName,
    title: String,
    hint: Option<String>,
    action: Option<AnyElement>,
    p: Palette,
) -> Div {
    let mut text = div().flex().flex_col().items_center().gap(px(5.)).child(
        div()
            .text_size(px(14.))
            .font_medium()
            .line_height(px(19.))
            .text_color(p.text)
            .text_center()
            .child(title),
    );
    if let Some(hint) = hint {
        text = text.child(
            div()
                .max_w(px(280.))
                .text_size(px(12.))
                .line_height(relative(1.55))
                .text_color(p.text_secondary)
                .text_center()
                .child(hint),
        );
    }

    let mut empty = div()
        .flex_1()
        .min_h(px(0.))
        .w_full()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(16.))
        .px(px(28.))
        .bg(p.surface)
        .child(
            div()
                .size(px(52.))
                .rounded(px(26.))
                .bg(p.primary_soft)
                .flex()
                .items_center()
                .justify_center()
                .text_color(p.primary)
                .child(Icon::new(icon).with_size(ComponentSize::Size(px(24.)))),
        )
        .child(text);
    if let Some(action) = action {
        empty = empty.child(action);
    }
    empty
}

pub(super) fn render_source_mark(label: &str, appid: i64, size: f32, p: Palette) -> Div {
    let (bg, fg) = p.source_colors(appid);
    let mark = source_mark_label(label);
    let emoji = mark.chars().next().is_some_and(|c| !c.is_alphanumeric());
    div()
        .flex_shrink_0()
        .size(px(size))
        .rounded(px((size * 0.28).max(6.)))
        .bg(bg)
        .text_color(fg)
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(if emoji { size * 0.48 } else { size * 0.34 }))
        .font_semibold()
        .child(mark)
}

pub(super) fn render_priority(priority: i64, p: Palette) -> Option<Div> {
    if priority <= 0 {
        return None;
    }
    let label = format!("P{priority}");
    Some(if priority >= 7 {
        div()
            .flex_shrink_0()
            .px(px(5.))
            .py(px(1.))
            .rounded(px(5.))
            .bg(p.danger_soft)
            .text_color(p.danger)
            .text_size(px(11.))
            .font_medium()
            .line_height(px(14.))
            .child(label)
    } else {
        div()
            .flex_shrink_0()
            .text_size(px(11.))
            .font_medium()
            .line_height(px(14.))
            .text_color(p.text_muted)
            .child(label)
    })
}

pub(super) fn source_mark_label(name: &str) -> String {
    let trimmed = name.trim();
    let Some(first) = trimmed.chars().next() else {
        return "#".to_string();
    };

    if first.is_alphanumeric() {
        if !first.is_ascii() {
            return first.to_string();
        }
        return latin_initials(trimmed).unwrap_or_else(|| first.to_uppercase().to_string());
    }
    if first.is_ascii()
        && let Some(initials) = latin_initials(trimmed)
    {
        return initials;
    }

    // Leading symbol/emoji: keep it as a single mark, preserving common
    // presentation selectors without maintaining Unicode range tables.
    let mut mark = first.to_string();
    let rest = &trimmed[first.len_utf8()..];
    if let Some(next) = rest.chars().next()
        && matches!(next, '\u{fe0f}' | '\u{20e3}')
    {
        mark.push(next);
    }
    mark
}

fn latin_initials(name: &str) -> Option<String> {
    let mut initials = String::new();
    for token in name
        .split(|c: char| c.is_whitespace() || matches!(c, '-' | '_' | '/' | '|' | '·' | '–' | '—'))
    {
        let Some(ch) = token.chars().find(|c| c.is_alphanumeric()) else {
            continue;
        };
        if !ch.is_ascii() {
            if initials.is_empty() {
                return Some(ch.to_string());
            }
            continue;
        }
        initials.extend(ch.to_uppercase());
        if initials.chars().count() >= 2 {
            break;
        }
    }
    (!initials.is_empty()).then_some(initials)
}

#[cfg(test)]
mod tests {
    use super::source_mark_label;

    #[test]
    fn source_mark_uses_two_latin_word_initials() {
        assert_eq!(source_mark_label("Nexthrum CI"), "NC");
        assert_eq!(source_mark_label("Deploy Bot"), "DB");
        assert_eq!(source_mark_label("  nexdrum-client  "), "NC");
        assert_eq!(source_mark_label("Build"), "B");
    }

    #[test]
    fn source_mark_uses_first_cjk_character() {
        assert_eq!(source_mark_label("监控告警"), "监");
        assert_eq!(source_mark_label("磁盘空间 不足"), "磁");
        assert_eq!(source_mark_label("(构建) 机器人"), "构");
    }

    #[test]
    fn source_mark_handles_emoji_and_app_id_fallbacks() {
        assert_eq!(source_mark_label("🚀 Deploy"), "🚀");
        assert_eq!(source_mark_label("⚠️ Alerts"), "⚠️");
        assert_eq!(source_mark_label("App 42"), "A4");
        assert_eq!(source_mark_label(""), "#");
        assert_eq!(source_mark_label("   "), "#");
    }
}
