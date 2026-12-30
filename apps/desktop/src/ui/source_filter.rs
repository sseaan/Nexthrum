use gpui_kit::component::{
    StyledExt as _,
    button::{Button, ButtonRounded, ButtonVariants as _},
    scroll::ScrollableElement as _,
};
use gpui_kit::prelude::*;
use gpui_kit::*;

use crate::app::DesktopApp;
use crate::i18n::Strings;
use crate::theme::{Palette, palette};

impl DesktopApp {
    pub(crate) fn render_source_filter(&self, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let strings = self.strings();
        let total_unread: usize = self.sources.iter().map(|source| source.unread).sum();

        let mut tabs = div()
            .h_full()
            .px(px(6.))
            .flex()
            .flex_row()
            .items_center()
            .flex_shrink_0()
            .child(source_tab(
                "source-tab-all",
                strings.all_sources().to_string(),
                self.messages.len(),
                total_unread,
                self.selected_source.is_none(),
                None,
                strings,
                p,
                cx,
            ));
        for source in &self.sources {
            tabs = tabs.child(source_tab(
                &format!("source-tab-{}", source.appid),
                source.name.clone(),
                source.total,
                source.unread,
                self.selected_source == Some(source.appid),
                Some(source.appid),
                strings,
                p,
                cx,
            ));
        }
        div()
            .flex_shrink_0()
            .w_full()
            .h(px(34.))
            .overflow_hidden()
            .bg(p.bg)
            .border_b_1()
            .border_color(p.border)
            .child(
                div()
                    .id("source-filter-scroll")
                    .w_full()
                    .h_full()
                    .overflow_x_scrollbar()
                    .child(tabs),
            )
    }
}

#[allow(clippy::too_many_arguments)]
fn source_tab(
    id: &str,
    label: String,
    total: usize,
    unread: usize,
    selected: bool,
    source: Option<i64>,
    strings: Strings,
    p: Palette,
    cx: &mut Context<DesktopApp>,
) -> impl IntoElement + use<> {
    let button_id: SharedString = id.to_string().into();
    let description = if unread > 0 {
        format!(
            "{label} · {} · {}",
            strings.cached(total),
            strings.unread(unread as i64)
        )
    } else {
        format!("{label} · {}", strings.cached(total))
    };
    let description: SharedString = description.into();

    let mut content = div().flex().flex_row().items_center().gap(px(5.)).child(
        div()
            .max_w(px(150.))
            .truncate()
            .text_size(px(12.5))
            .line_height(px(16.))
            .font_medium()
            .child(label),
    );
    if source.is_some() && unread > 0 {
        content = content.child(
            div()
                .flex_shrink_0()
                .text_size(px(11.))
                .line_height(px(15.))
                .font_medium()
                .text_color(p.primary)
                .child(unread.to_string()),
        );
    }

    div()
        .relative()
        .h(px(34.))
        .flex()
        .items_center()
        .flex_shrink_0()
        .child(
            Button::new(button_id)
                .ghost()
                .rounded(ButtonRounded::None)
                .h(px(34.))
                .px(px(10.))
                .flex_shrink_0()
                .text_color(if selected {
                    p.primary
                } else {
                    p.text_secondary
                })
                .tooltip(description.clone())
                .accessibility_label(description)
                .on_click(cx.listener(move |this, _, _, cx| this.select_source(source, cx)))
                .child(content),
        )
        .when(selected, |this| {
            this.child(
                div()
                    .absolute()
                    .bottom(px(0.))
                    .left(px(10.))
                    .right(px(10.))
                    .h(px(2.))
                    .rounded(px(1.))
                    .bg(p.primary),
            )
        })
}
