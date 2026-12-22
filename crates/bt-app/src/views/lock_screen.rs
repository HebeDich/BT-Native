//! Startup / manual application lock screen (port of `frontend/src/views/lock/index.vue`).

use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme as _, Sizable as _, StyledExt as _,
    button::{Button, ButtonVariants as _},
    input::Input,
    v_flex,
};
use gpui_kit::prelude::*;
use gpui_kit::{Context, IntoElement, ParentElement, Styled, Window, div, px};

use crate::workspace::MainWorkspace;

impl MainWorkspace {
    pub fn render_lock_screen(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = cx.theme().clone();
        let err = self.lock_error.clone();

        v_flex()
            .size_full()
            .bg(theme.background)
            .items_center()
            .justify_center()
            .child(
                v_flex()
                    .w(px(360.0))
                    .p_6()
                    .gap_4()
                    .rounded(px(8.0))
                    .bg(theme.secondary)
                    .border_1()
                    .border_color(theme.border)
                    .items_center()
                    .child(
                        div()
                            .size(px(44.0))
                            .rounded_full()
                            .bg(theme.primary)
                            .text_color(theme.primary_foreground)
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(IconName::Lock),
                    )
                    .child(
                        v_flex()
                            .items_center()
                            .gap_1()
                            .child(
                                div()
                                    .text_base()
                                    .font_semibold()
                                    .text_color(theme.foreground)
                                    .child("BT-Native 安全锁屏"),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child("输入管理密码以解锁并解密本地 SQLite 凭据库"),
                            ),
                    )
                    .child(
                        div()
                            .w_full()
                            .child(Input::new(&self.lock_password_input).mask_toggle()),
                    )
                    .when(!err.is_empty(), |el| {
                        el.child(div().text_xs().text_color(theme.danger).child(err))
                    })
                    .child(
                        Button::new("btn-unlock-app")
                            .primary()
                            .w_full()
                            .small()
                            .icon(IconName::Check)
                            .label("解锁进入工作台")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.try_unlock_app(window, cx);
                            })),
                    ),
            )
    }
}
