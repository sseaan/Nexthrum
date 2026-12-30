use gpui_kit::component::StyledExt as _;
use gpui_kit::component::{
    Icon, IconName, Sizable as _, Size as ComponentSize, box_shadow,
    button::{Button, ButtonVariants as _},
    checkbox::Checkbox,
};
use gpui_kit::prelude::*;
use gpui_kit::*;

use crate::app::{ConfirmDialog, DesktopApp, ToastKind};
use crate::theme::palette;

impl DesktopApp {
    pub(crate) fn render_confirm_dialog(&mut self, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let strings = self.strings();
        let dialog = self.confirm.clone();
        let Some(dialog) = dialog else {
            return div();
        };
        let cancel = strings.cancel();
        let (title, body, confirm_label, danger_icon) = match &dialog {
            ConfirmDialog::ClearAll { .. } => (
                strings.clear_title(),
                strings.clear_body(),
                strings.confirm_clear(),
                IconName::TriangleAlert,
            ),
            ConfirmDialog::DeleteMessage { .. } => (
                strings.delete_title(),
                strings.delete_body(),
                strings.confirm_delete(),
                IconName::Delete,
            ),
        };

        let mut card = div()
            .id("confirm-dialog")
            .role(Role::AlertDialog)
            .aria_label(SharedString::from(title))
            .aria_description(SharedString::from(body))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .w_full()
            .max_w(px(340.))
            .p_4()
            .rounded(px(12.))
            .bg(p.raised)
            .border_1()
            .border_color(p.border)
            .shadow(vec![box_shadow(
                px(0.),
                px(12.),
                px(32.),
                px(0.),
                p.shadow_popover,
            )])
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2p5()
                    .child(
                        div()
                            .size(px(30.))
                            .flex_shrink_0()
                            .rounded(px(8.))
                            .bg(p.danger_soft)
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(
                                Icon::new(danger_icon)
                                    .with_size(ComponentSize::Size(px(15.)))
                                    .text_color(p.danger),
                            ),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .text_size(px(15.))
                            .font_semibold()
                            .line_height(relative(1.35))
                            .text_color(p.text)
                            .child(title),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .text_size(px(13.))
                    .line_height(relative(1.55))
                    .text_color(p.text_secondary)
                    .child(body),
            );

        if let ConfirmDialog::ClearAll { sync_server } = dialog {
            let label: SharedString = strings.clear_sync().into();
            card = card.child(
                div()
                    .w_full()
                    .rounded(px(8.))
                    .border_1()
                    .border_color(p.border)
                    .bg(p.hover)
                    .px_2p5()
                    .py_2()
                    .child(
                        Checkbox::new("clear-sync-server")
                            .checked(sync_server)
                            .w_full()
                            .accessibility_label(label.clone())
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.))
                                    .text_size(px(13.))
                                    .line_height(relative(1.45))
                                    .text_color(p.text)
                                    .child(label),
                            )
                            .on_change(cx.listener(|this, checked: &bool, _, cx| {
                                if let Some(ConfirmDialog::ClearAll { sync_server }) =
                                    &mut this.confirm
                                {
                                    *sync_server = *checked;
                                }
                                cx.notify();
                            })),
                    ),
            );
        }

        card = card.child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_end()
                .gap_2()
                .pt_1()
                .child(
                    Button::new("confirm-cancel")
                        .secondary()
                        .label(cancel)
                        .accessibility_label(cancel)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.confirm = None;
                            cx.notify();
                        })),
                )
                .child(
                    Button::new("confirm-danger")
                        .danger()
                        .label(confirm_label)
                        .accessibility_label(confirm_label)
                        .on_click(cx.listener(|this, _, _, cx| this.confirm_dialog(cx))),
                ),
        );

        div()
            .absolute()
            .top(px(0.))
            .left(px(0.))
            .w_full()
            .h_full()
            .bg(p.overlay)
            .flex()
            .items_center()
            .justify_center()
            .p_4()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.confirm = None;
                    cx.notify();
                }),
            )
            .child(card)
    }

    pub(crate) fn render_toast(&mut self, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let Some(toast) = self.toast.clone() else {
            return div();
        };
        let (icon, color, badge_bg) = match toast.kind {
            ToastKind::Success => (IconName::CircleCheck, p.success, p.hover),
            ToastKind::Error => (IconName::CircleX, p.danger, p.danger_soft),
        };
        div()
            .absolute()
            .bottom(px(40.))
            .left(px(0.))
            .w_full()
            .px_4()
            .flex()
            .justify_center()
            .child(
                div()
                    .id("toast")
                    .role(Role::Alert)
                    .aria_label(toast.message.clone())
                    .w_full()
                    .max_w(px(340.))
                    .min_w(px(0.))
                    .px_3()
                    .py_2p5()
                    .rounded(px(12.))
                    .bg(p.raised)
                    .border_1()
                    .border_color(p.border)
                    .shadow(vec![box_shadow(
                        px(0.),
                        px(8.),
                        px(24.),
                        px(0.),
                        p.shadow_popover,
                    )])
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2p5()
                    .child(
                        div()
                            .size(px(24.))
                            .flex_shrink_0()
                            .rounded(px(7.))
                            .bg(badge_bg)
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(
                                Icon::new(icon)
                                    .with_size(ComponentSize::Size(px(14.)))
                                    .text_color(color),
                            ),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .text_size(px(13.))
                            .line_height(relative(1.45))
                            .text_color(p.text)
                            .child(toast.message),
                    ),
            )
    }
}
