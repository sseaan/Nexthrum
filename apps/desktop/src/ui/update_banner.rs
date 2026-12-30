use gpui_kit::component::{
    Icon, IconName, Sizable as _, Size as ComponentSize,
    button::{Button, ButtonVariants as _},
};
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexthrum_platform::UpdateState;

use crate::app::DesktopApp;
use crate::theme::palette;

impl DesktopApp {
    pub(crate) fn render_update_banner(&mut self, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let strings = self.strings();
        let state = self.update_state.clone();
        let (icon, text, accent, text_color, bg) = match &state {
            UpdateState::Idle => return div(),
            UpdateState::Checking => (
                IconName::Loader,
                if strings.is_chinese() {
                    "正在检查更新…".to_string()
                } else {
                    "Checking for updates…".to_string()
                },
                p.text_muted,
                p.text_secondary,
                p.hover,
            ),
            UpdateState::Available(version) => (
                IconName::Info,
                strings.update_available(version),
                p.primary,
                p.text,
                p.primary_soft,
            ),
            UpdateState::Downloading => (
                IconName::Loader,
                strings.update_downloading().to_string(),
                p.primary,
                p.text_secondary,
                p.primary_soft,
            ),
            UpdateState::Ready => (
                IconName::CircleCheck,
                strings.update_ready().to_string(),
                p.success,
                p.text,
                p.hover,
            ),
            UpdateState::Failed(error) => (
                IconName::CircleAlert,
                strings.update_failed(error),
                p.danger,
                p.danger,
                p.danger_soft,
            ),
        };
        let can_install = matches!(state, UpdateState::Available(_));
        let can_restart = matches!(state, UpdateState::Ready);
        let can_dismiss = matches!(
            state,
            UpdateState::Available(_) | UpdateState::Failed(_) | UpdateState::Checking
        );
        let install_label = strings.update_install();
        let restart_label = strings.update_restart();
        let later_label = strings.update_later();
        let has_actions = can_install || can_restart || can_dismiss;

        let actions = div()
            .w_full()
            .flex()
            .flex_row()
            .items_center()
            .justify_end()
            .gap_1p5()
            .when(can_install, |this| {
                this.child(
                    Button::new("update-install")
                        .primary()
                        .small()
                        .label(install_label)
                        .on_click(cx.listener(|this, _, _, _| {
                            if let Some(platform) = this.platform.as_mut() {
                                platform.updater.download();
                            }
                        })),
                )
            })
            .when(can_restart, |this| {
                this.child(
                    Button::new("update-restart")
                        .primary()
                        .small()
                        .label(restart_label)
                        .on_click(cx.listener(|this, _, _, _| {
                            if let Some(platform) = this.platform.as_mut() {
                                platform.updater.install();
                            }
                        })),
                )
            })
            .when(can_dismiss, |this| {
                this.child(
                    Button::new("update-dismiss")
                        .ghost()
                        .small()
                        .label(later_label)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.update_dismissed = true;
                            cx.notify();
                        })),
                )
            });

        div().flex_shrink_0().w_full().px_3().pt_2().child(
            div()
                .w_full()
                .rounded(px(12.))
                .bg(bg)
                .border_1()
                .border_color(p.border)
                .px_3()
                .py_2p5()
                .flex()
                .flex_col()
                .gap_2()
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_row()
                        .items_start()
                        .gap_2p5()
                        .child(
                            div()
                                .h(px(18.))
                                .flex_shrink_0()
                                .flex()
                                .items_center()
                                .child(
                                    Icon::new(icon)
                                        .with_size(ComponentSize::Size(px(15.)))
                                        .text_color(accent),
                                ),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.))
                                .text_size(px(12.))
                                .line_height(px(18.))
                                .text_color(text_color)
                                .child(SharedString::from(text)),
                        ),
                )
                .when(has_actions, |this| this.child(actions)),
        )
    }
}
