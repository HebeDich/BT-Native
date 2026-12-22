//! Proxy Pool management view (HTTP / HTTPS / SOCKS5 Add, Edit, Connectivity Test, Delete).

use bt_core::ProxyType;
use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme as _, Sizable as _, StyledExt as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::Input,
    v_flex,
};
use gpui_kit::prelude::*;
use gpui_kit::{
    Context, InteractiveElement, IntoElement, ParentElement, StatefulInteractiveElement, Styled,
    Window, div, px,
};

use crate::workspace::MainWorkspace;

impl MainWorkspace {
    pub fn render_proxies_view(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = cx.theme().clone();
        let proxies = self.proxies.clone();
        let relay_str = self
            .services
            .socks5_addr
            .map(|a| format!("socks5://{a}"))
            .unwrap_or_else(|| "未启动".into());
        let ptype = self.proxy_form_type;
        let editing = self.editing_proxy_id > 0;

        v_flex()
            .size_full()
            .p_4()
            .gap_3()
            .child(
                h_flex()
                    .justify_between()
                    .items_center()
                    .child(
                        v_flex()
                            .child(
                                div()
                                    .text_base()
                                    .font_semibold()
                                    .text_color(theme.foreground)
                                    .child("代理池管理"),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child(format!("内置本地 SOCKS5 中继服务: {relay_str}")),
                            ),
                    ),
            )
            // Add / Edit Proxy Form
            .child(
                v_flex()
                    .p_3()
                    .gap_2()
                    .rounded(px(6.0))
                    .bg(theme.secondary)
                    .border_1()
                    .border_color(theme.border)
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(div().flex_1().child(Input::new(&self.px_name)))
                            .child(div().flex_1().child(Input::new(&self.px_ip)))
                            .child(div().w(px(90.0)).child(Input::new(&self.px_port))),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(
                                Button::new("px-type-http")
                                    .xsmall()
                                    .label("HTTP")
                                    .when(ptype == ProxyType::Http, |b| b.primary())
                                    .when(ptype != ProxyType::Http, |b| b.outline())
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.proxy_form_type = ProxyType::Http;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("px-type-https")
                                    .xsmall()
                                    .label("HTTPS")
                                    .when(ptype == ProxyType::Https, |b| b.primary())
                                    .when(ptype != ProxyType::Https, |b| b.outline())
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.proxy_form_type = ProxyType::Https;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("px-type-socks5")
                                    .xsmall()
                                    .label("SOCKS5")
                                    .when(ptype == ProxyType::Socks5, |b| b.primary())
                                    .when(ptype != ProxyType::Socks5, |b| b.outline())
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.proxy_form_type = ProxyType::Socks5;
                                        cx.notify();
                                    })),
                            )
                            .child(div().flex_1().child(Input::new(&self.px_user)))
                            .child(div().flex_1().child(Input::new(&self.px_pass)))
                            .when(editing, |el| {
                                el.child(
                                    Button::new("btn-cancel-proxy")
                                        .ghost()
                                        .small()
                                        .label("取消")
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.reset_proxy_form(window, cx);
                                            cx.notify();
                                        })),
                                )
                            })
                            .child(
                                Button::new("btn-save-proxy")
                                    .primary()
                                    .small()
                                    .icon(if editing { IconName::Save } else { IconName::Plus })
                                    .label(if editing { "更新代理" } else { "添加代理" })
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.save_proxy_form(window, cx);
                                    })),
                            ),
                    ),
            )
            // Proxy Table List
            .child(
                div()
                    .id("proxies-scroll")
                    .flex_1()
                    .overflow_y_scroll()
                    .child(if proxies.is_empty() {
                        div()
                            .p_6()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child("暂无代理记录，上方表单可添加 HTTP / HTTPS / SOCKS5 代理。")
                            .into_any_element()
                    } else {
                        v_flex()
                            .gap_2()
                            .children(proxies.into_iter().map(|p| {
                                let pid = p.proxy_id;
                                let p_edit = p.clone();
                                let lat = self.proxy_latencies.get(&pid).cloned();
                                h_flex()
                                    .p_3()
                                    .rounded(px(6.0))
                                    .bg(theme.background)
                                    .border_1()
                                    .border_color(theme.border)
                                    .justify_between()
                                    .items_center()
                                    .child(
                                        v_flex()
                                            .gap_0p5()
                                            .child(
                                                h_flex()
                                                    .gap_2()
                                                    .items_center()
                                                    .child(
                                                        div()
                                                            .text_sm()
                                                            .font_semibold()
                                                            .text_color(theme.foreground)
                                                            .child(p.proxy_name.clone()),
                                                    )
                                                    .child(
                                                        div()
                                                            .px_1p5()
                                                            .py_0p5()
                                                            .rounded(px(4.0))
                                                            .bg(theme.secondary)
                                                            .text_xs()
                                                            .text_color(theme.muted_foreground)
                                                            .child(p.proxy_type.scheme().to_uppercase()),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(theme.muted_foreground)
                                                    .child(format!("{}:{}", p.proxy_ip, p.proxy_port)),
                                            ),
                                    )
                                    .child(
                                        h_flex()
                                            .gap_1p5()
                                            .items_center()
                                            .when_some(lat, |el, msg| {
                                                el.child(
                                                    div()
                                                        .text_xs()
                                                        .text_color(theme.info)
                                                        .child(msg),
                                                )
                                            })
                                            .child(
                                                Button::new(format!("test-px-{pid}"))
                                                    .outline()
                                                    .xsmall()
                                                    .icon(IconName::Wifi)
                                                    .label("测速")
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.test_proxy(pid, cx);
                                                    })),
                                            )
                                            .child(
                                                Button::new(format!("edit-px-{pid}"))
                                                    .ghost()
                                                    .xsmall()
                                                    .icon(IconName::Pencil)
                                                    .on_click(cx.listener(move |this, _, window, cx| {
                                                        this.begin_edit_proxy(p_edit.clone(), window, cx);
                                                    })),
                                            )
                                            .child(
                                                Button::new(format!("del-px-{pid}"))
                                                    .ghost()
                                                    .xsmall()
                                                    .icon(IconName::Trash)
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.delete_proxy(pid, cx);
                                                    })),
                                            ),
                                    )
                            }))
                            .into_any_element()
                    }),
            )
    }
}
