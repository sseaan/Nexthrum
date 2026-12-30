use gpui_kit::base::InteractiveElementExt as _;
use gpui_kit::component::IconName;
use gpui_kit::component::StyledExt as _;
use gpui_kit::prelude::*;
use gpui_kit::*;

use crate::app::DesktopApp;
use crate::theme::palette;

type ClickHandler = Box<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

struct DragState {
    should_move: bool,
}

impl Render for DragState {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

impl DesktopApp {
    pub(crate) fn render_title_bar(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = palette(cx);
        let strings = self.strings();
        let is_macos = cfg!(target_os = "macos");
        let state = window.use_state(cx, |_, _| DragState { should_move: false });
        let on_primary = p.on_primary();

        let mut bar = div()
            .id("title-bar")
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .h(px(34.))
            .flex_shrink_0()
            .bg(p.bg)
            .when(is_macos, |this| this.pl(px(80.)))
            .when(!is_macos, |this| this.pl(px(12.)))
            .on_double_click(move |_, window, _| {
                if is_macos {
                    window.titlebar_double_click();
                } else {
                    window.zoom_window();
                }
            })
            .on_mouse_down_out(window.listener_for(&state, |state, _, _, _| {
                state.should_move = false;
            }))
            .on_mouse_down(
                MouseButton::Left,
                window.listener_for(&state, |state, _, _, _| {
                    state.should_move = true;
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                window.listener_for(&state, |state, _, _, _| {
                    state.should_move = false;
                }),
            )
            .on_mouse_move(window.listener_for(&state, |state, _, window, _| {
                if state.should_move {
                    state.should_move = false;
                    window.start_window_move();
                }
            }));

        let title = div()
            .id("title-bar-drag")
            .h_full()
            .flex_1()
            .min_w(px(0.))
            .flex()
            .items_center()
            .gap(px(8.))
            .when(!is_macos, |this| {
                this.window_control_area(WindowControlArea::Drag)
            })
            .child(
                div()
                    .size(px(18.))
                    .rounded(px(6.))
                    .bg(p.primary)
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_color(on_primary)
                    .text_size(px(10.))
                    .child(IconName::Bell),
            )
            .child(
                div()
                    .min_w(px(0.))
                    .truncate()
                    .text_size(px(12.))
                    .line_height(px(16.))
                    .font_medium()
                    .text_color(p.text_secondary)
                    .child(strings.title()),
            );
        bar = bar.child(title);

        if !is_macos {
            let maximized = window.is_maximized();
            let control = |id: &'static str,
                           icon: IconName,
                           label: &'static str,
                           danger: bool,
                           on_click: ClickHandler| {
                let group: SharedString = format!("{id}-hover").into();
                let hover_bg = if danger { p.danger } else { p.hover };
                let icon_color = p.text_secondary;
                let hover_color: Hsla = if danger { on_primary } else { p.text };
                div()
                    .id(id)
                    .group(group.clone())
                    .w(px(40.))
                    .h_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .hover(move |style| style.bg(hover_bg))
                    .on_click(move |event, window, cx| on_click(event, window, cx))
                    .child(
                        div()
                            .text_color(icon_color)
                            .text_size(px(12.))
                            .group_hover(group, move |style| style.text_color(hover_color))
                            .child(icon),
                    )
                    .aria_label(label)
            };
            bar = bar
                .child(control(
                    "window-minimize",
                    IconName::WindowMinimize,
                    strings.minimize(),
                    false,
                    Box::new(cx.listener(|_, _, window, _| window.minimize_window())),
                ))
                .child(control(
                    "window-maximize",
                    if maximized {
                        IconName::WindowRestore
                    } else {
                        IconName::WindowMaximize
                    },
                    if maximized {
                        strings.restore()
                    } else {
                        strings.maximize()
                    },
                    false,
                    Box::new(cx.listener(|_, _, window, _| window.zoom_window())),
                ))
                .child(control(
                    "window-close",
                    IconName::WindowClose,
                    strings.close(),
                    true,
                    Box::new(cx.listener(|this, _, window, cx| this.request_close(window, cx))),
                ));
        }
        bar.into_any_element()
    }
}
