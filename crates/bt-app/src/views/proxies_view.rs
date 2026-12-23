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

use crate::state::ConfirmAction;
use crate::workspace::MainWorkspace;

impl MainWorkspace {
    pub fn render_proxies_view(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = cx.theme().clone();
        let mono = theme.mono_font_family.clone();
        let proxies = self.proxies.clone();
        let relay_ok = self.services.socks5_addr.is_some();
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
                            .gap_0p5()
                            .child(
                                div()
                                    .text_base()
                                    .font_semibold()
                                    .text_color(theme.foreground)
                                    .child("代理池管理"),
                            )
                            .child(
                                h_flex()
                                    .gap_1p5()
                                    .items_center()
                                    .child(
                                        div()
                                            .size(px(6.0))
                                            .rounded_full()
                                            .bg(if relay_ok {
                                                theme.success
                                            } else {
                                                theme.muted_foreground
                                            }),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(theme.muted_foreground)
                                            .child(if relay_ok {
                                                "本地转发中继已就绪 · 可为每台面板与主机独立指定代理出口"
                                            } else {
                                                "本地转发中继未启动"
                                            }),
                                    ),
                            ),
                    ),
            )
            // Add / Edit Proxy Form
            .child(
                v_flex()
                    .p_3p5()
                    .gap_2p5()
                    .rounded(px(8.0))
                    .bg(theme.secondary)
                    .border_1()
                    .border_color(theme.border)
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(div().flex_1().child(Input::new(&self.px_name)))
                            .child(div().flex_1().child(Input::new(&self.px_ip)))
                            .child(div().w(px(96.0)).child(Input::new(&self.px_port))),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .flex_wrap()
                            .child(
                                Button::new("px-type-http")
                                    .xsmall()
                                    .label("HTTP")
                                    .when(ptype == ProxyType::Http, |b| b.primary())
                                    .when(ptype != ProxyType::Http, |b| b.outline())
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.proxy_form_type = ProxyType::Http;
                                        let cur = this.px_port.read(cx).value().trim().to_string();
                                        if matches!(cur.as_str(), "" | "1080" | "8443") {
                                            this.px_port.update(cx, |s, cx| s.set_value("8080", window, cx));
                                        }
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("px-type-https")
                                    .xsmall()
                                    .label("HTTPS")
                                    .when(ptype == ProxyType::Https, |b| b.primary())
                                    .when(ptype != ProxyType::Https, |b| b.outline())
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.proxy_form_type = ProxyType::Https;
                                        let cur = this.px_port.read(cx).value().trim().to_string();
                                        if matches!(cur.as_str(), "" | "1080" | "8080") {
                                            this.px_port.update(cx, |s, cx| s.set_value("8443", window, cx));
                                        }
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("px-type-socks5")
                                    .xsmall()
                                    .label("SOCKS5")
                                    .when(ptype == ProxyType::Socks5, |b| b.primary())
                                    .when(ptype != ProxyType::Socks5, |b| b.outline())
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.proxy_form_type = ProxyType::Socks5;
                                        let cur = this.px_port.read(cx).value().trim().to_string();
                                        if matches!(cur.as_str(), "" | "8080" | "8443") {
                                            this.px_port.update(cx, |s, cx| s.set_value("1080", window, cx));
                                        }
                                        cx.notify();
                                    })),
                            )
                            .child(div().flex_1().child(Input::new(&self.px_user)))
                            .child(div().flex_1().child(Input::new(&self.px_pass).mask_toggle()))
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
            // Proxy Card List
            .child(
                div()
                    .id("proxies-scroll")
                    .flex_1()
                    .overflow_y_scroll()
                    .child(if proxies.is_empty() {
                        v_flex()
                            .w_full()
                            .py_16()
                            .items_center()
                            .justify_center()
                            .gap_2p5()
                            .child(
                                div()
                                    .size(px(48.0))
                                    .rounded_full()
                                    .bg(theme.secondary)
                                    .border_1()
                                    .border_color(theme.border)
                                    .text_color(theme.muted_foreground)
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(IconName::Shield),
                            )
                            .child(
                                div()
                                    .text_sm()
                                    .font_semibold()
                                    .text_color(theme.foreground)
                                    .child("暂无代理节点"),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child("在上方添加 HTTP / HTTPS / SOCKS5 代理后，即可在面板与主机表单中选择绑定。"),
                            )
                            .into_any_element()
                    } else {
                        v_flex()
                            .gap_2()
                            .children(proxies.into_iter().map(|p| {
                                let pid = p.proxy_id;
                                let p_edit = p.clone();
                                let del_name = p.proxy_name.clone();
                                let lat = self.proxy_latencies.get(&pid).cloned();
                                let panel_refs = self.panels.iter().filter(|x| x.proxy_id == pid).count();
                                let ssh_refs = self.ssh_hosts.iter().filter(|x| x.proxy_id == pid).count();
                                h_flex()
                                    .p_3p5()
                                    .rounded(px(8.0))
                                    .bg(theme.background)
                                    .border_1()
                                    .border_color(theme.border)
                                    .hover(|s| s.border_color(theme.primary.opacity(0.5)))
                                    .justify_between()
                                    .items_center()
                                    .child(
                                        v_flex()
                                            .gap_1()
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
                                                    )
                                                    .when(panel_refs + ssh_refs > 0, |el| {
                                                        el.child(
                                                            div()
                                                                .px_1p5()
                                                                .py_0p5()
                                                                .rounded(px(4.0))
                                                                .bg(theme.info.opacity(0.12))
                                                                .text_xs()
                                                                .text_color(theme.info)
                                                                .child(format!("{panel_refs} 面板 · {ssh_refs} 主机")),
                                                        )
                                                    }),
                                            )
                                            .child(
                                                div()
                                                    .font_family(mono.clone())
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
                                                let (fg, bg) = if msg.starts_with("可用") {
                                                    (theme.success, theme.success.opacity(0.14))
                                                } else if msg.starts_with("失败") {
                                                    (theme.danger, theme.danger.opacity(0.14))
                                                } else {
                                                    (theme.muted_foreground, theme.secondary)
                                                };
                                                el.child(
                                                    div()
                                                        .px_2()
                                                        .py_0p5()
                                                        .rounded(px(4.0))
                                                        .bg(bg)
                                                        .text_xs()
                                                        .text_color(fg)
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
                                                    .tooltip("编辑代理")
                                                    .on_click(cx.listener(move |this, _, window, cx| {
                                                        this.begin_edit_proxy(p_edit.clone(), window, cx);
                                                    })),
                                            )
                                            .child(
                                                Button::new(format!("del-px-{pid}"))
                                                    .ghost()
                                                    .xsmall()
                                                    .icon(IconName::Trash)
                                                    .tooltip("删除代理")
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.request_confirm(
                                                            ConfirmAction::DeleteProxy {
                                                                id: pid,
                                                                name: del_name.clone(),
                                                            },
                                                            cx,
                                                        );
                                                    })),
                                            ),
                                    )
                            }))
                            .into_any_element()
                    }),
            )
    }
}
