//! Full Native Rust Multi-Host Batch Operations Center (replacing `electron/controller/batch.js`'s
//! closed-source Go sidecar on port 61415):
//! 1. 批量脚本 (Scripts): CRUD + concurrent `russh` execution + stdout/stderr + audit log
//! 2. 批量计划任务 (Crontab): CRUD + idempotent remote Linux `crontab` sync/remove + immediate run
//! 3. 批量软件管理 (Software): Built-in ops catalog + custom software CRUD + parallel check/install/uninstall

use bt_core::SoftwareAction;
use gpui_kit::assets::IconName;
use gpui_kit::base::Disableable as _;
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

use crate::state::BatchSubTab;
use crate::workspace::MainWorkspace;

impl MainWorkspace {
    pub fn render_batch_view(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = cx.theme().clone();
        let sub = self.batch_sub_tab;
        let hosts = self.ssh_hosts.clone();
        let selected_hosts = self.batch_selected_hosts.clone();
        let running = self.batch_running;
        let results = self.batch_results.clone();
        let records = self.batch_records.clone();

        let tab_btn = |id: &'static str,
                       icon: IconName,
                       label: String,
                       target: BatchSubTab,
                       cx: &mut Context<Self>| {
            let active = sub == target;
            let btn = Button::new(id).small().icon(icon).label(label);
            let btn = if active { btn.primary() } else { btn.ghost() };
            btn.on_click(cx.listener(move |this, _, _, cx| {
                this.batch_sub_tab = target;
                cx.notify();
            }))
        };

        v_flex()
            .size_full()
            .p_4()
            .gap_3()
            .overflow_hidden()
            // Top Header + 3 Sub-Tabs
            .child(
                h_flex()
                    .justify_between()
                    .items_center()
                    .gap_2()
                    .flex_wrap()
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(
                                div()
                                    .text_base()
                                    .font_semibold()
                                    .text_color(theme.foreground)
                                    .child(self.tr("批量运维中心")),
                            )
                            .child(tab_btn(
                                "batch-tab-scripts",
                                IconName::Terminal,
                                self.tr("批量脚本"),
                                BatchSubTab::Scripts,
                                cx,
                            ))
                            .child(tab_btn(
                                "batch-tab-cron",
                                IconName::Clock,
                                self.tr("批量计划任务"),
                                BatchSubTab::Crontab,
                                cx,
                            ))
                            .child(tab_btn(
                                "batch-tab-soft",
                                IconName::Package,
                                self.tr("批量软件管理"),
                                BatchSubTab::Software,
                                cx,
                            )),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child("纯 Rust 并发 russh 引擎 · 无需外部 Go 守护进程"),
                    ),
            )
            // Shared Target Host Selector Bar
            .child(
                v_flex()
                    .p_2p5()
                    .gap_1p5()
                    .rounded(px(6.0))
                    .bg(theme.background)
                    .border_1()
                    .border_color(theme.border)
                    .child(
                        h_flex()
                            .justify_between()
                            .items_center()
                            .child(
                                div()
                                    .text_xs()
                                    .font_semibold()
                                    .text_color(theme.foreground)
                                    .child(format!(
                                        "目标 SSH 主机 (已选 {}/{})",
                                        selected_hosts.len(),
                                        hosts
                                            .iter()
                                            .filter(|h| !h.os_type.eq_ignore_ascii_case("windows"))
                                            .count()
                                    )),
                            )
                            .child(
                                h_flex()
                                    .gap_1()
                                    .child(
                                        Button::new("batch-sel-all")
                                            .ghost()
                                            .xsmall()
                                            .label("全选 Linux")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.batch_selected_hosts = this
                                                    .ssh_hosts
                                                    .iter()
                                                    .filter(|h| !h.os_type.eq_ignore_ascii_case("windows"))
                                                    .map(|h| h.ssh_id)
                                                    .collect();
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        Button::new("batch-sel-none")
                                            .ghost()
                                            .xsmall()
                                            .label("清空")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.batch_selected_hosts.clear();
                                                cx.notify();
                                            })),
                                    ),
                            ),
                    )
                    .child(
                        h_flex()
                            .gap_1()
                            .flex_wrap()
                            .children(
                                hosts
                                    .iter()
                                    .filter(|h| !h.os_type.eq_ignore_ascii_case("windows"))
                                    .map(|h| {
                                        let hid = h.ssh_id;
                                        let checked = selected_hosts.contains(&hid);
                                        let btn = Button::new(format!("bh-{hid}"))
                                            .xsmall()
                                            .label(format!("{} ({})", h.title, h.host));
                                        let btn = if checked { btn.primary() } else { btn.outline() };
                                        btn.on_click(cx.listener(move |this, _, _, cx| {
                                            if !this.batch_selected_hosts.remove(&hid) {
                                                this.batch_selected_hosts.insert(hid);
                                            }
                                            cx.notify();
                                        }))
                                    }),
                            ),
                    ),
            )
            // Main 2-column area: Left = sub-tab catalog, Right = Live Output & Audit History
            .child(
                h_flex()
                    .flex_1()
                    .gap_3()
                    .overflow_hidden()
                    // Left column: sub-tab specific management
                    .child(match sub {
                        BatchSubTab::Scripts => self.render_batch_scripts_pane(running, cx).into_any_element(),
                        BatchSubTab::Crontab => self.render_batch_crontab_pane(running, cx).into_any_element(),
                        BatchSubTab::Software => self.render_batch_software_pane(running, cx).into_any_element(),
                    })
                    // Right column: live concurrent results + SQLite audit history
                    .child(
                        v_flex()
                            .flex_1()
                            .h_full()
                            .gap_2()
                            .overflow_hidden()
                            .child(
                                v_flex()
                                    .flex_1()
                                    .p_2p5()
                                    .gap_1p5()
                                    .rounded(px(6.0))
                                    .bg(theme.background)
                                    .border_1()
                                    .border_color(theme.border)
                                    .overflow_hidden()
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_semibold()
                                            .text_color(theme.foreground)
                                            .child(if running {
                                                "实时并发执行输出 (运行中...)".to_string()
                                            } else {
                                                format!("本次并发输出 ({} 台)", results.len())
                                            }),
                                    )
                                    .child(
                                        div()
                                            .id("batch-out-scroll")
                                            .flex_1()
                                            .overflow_y_scroll()
                                            .child(if results.is_empty() {
                                                div()
                                                    .p_3()
                                                    .text_xs()
                                                    .text_color(theme.muted_foreground)
                                                    .child("在上方勾选目标主机后，在左侧触发脚本、计划任务或软件操作，结果将实时展示在此。")
                                                    .into_any_element()
                                            } else {
                                                v_flex()
                                                    .gap_2()
                                                    .children(results.into_iter().map(|r| {
                                                        let badge_color = if r.success {
                                                            theme.success
                                                        } else {
                                                            theme.danger
                                                        };
                                                        let body = if r.stderr.is_empty() {
                                                            r.stdout
                                                        } else if r.stdout.is_empty() {
                                                            r.stderr
                                                        } else {
                                                            format!("{}\n[stderr]\n{}", r.stdout, r.stderr)
                                                        };
                                                        v_flex()
                                                            .p_2()
                                                            .gap_1()
                                                            .rounded(px(5.0))
                                                            .bg(theme.secondary)
                                                            .border_1()
                                                            .border_color(theme.border)
                                                            .child(
                                                                h_flex()
                                                                    .justify_between()
                                                                    .child(
                                                                        div()
                                                                            .text_xs()
                                                                            .font_semibold()
                                                                            .child(format!("{} ({})", r.host_title, r.host_addr)),
                                                                    )
                                                                    .child(
                                                                        div()
                                                                            .text_xs()
                                                                            .text_color(badge_color)
                                                                            .child(format!(
                                                                                "{} · code={:?} · {} ms",
                                                                                if r.success { "成功" } else { "失败" },
                                                                                r.exit_code,
                                                                                r.duration_ms
                                                                            )),
                                                                    ),
                                                            )
                                                            .child(
                                                                div()
                                                                    .p_1p5()
                                                                    .rounded(px(4.0))
                                                                    .bg(theme.background)
                                                                    .text_xs()
                                                                    .text_color(theme.foreground)
                                                                    .child(if body.is_empty() {
                                                                        "(无输出)".to_string()
                                                                    } else {
                                                                        body
                                                                    }),
                                                            )
                                                    }))
                                                    .into_any_element()
                                            }),
                                    ),
                            )
                            // Audit history
                            .child(
                                v_flex()
                                    .h(px(160.0))
                                    .p_2p5()
                                    .gap_1()
                                    .rounded(px(6.0))
                                    .bg(theme.background)
                                    .border_1()
                                    .border_color(theme.border)
                                    .overflow_hidden()
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_semibold()
                                            .text_color(theme.foreground)
                                            .child(format!("历史执行审计 ({})", records.len())),
                                    )
                                    .child(
                                        div()
                                            .id("batch-hist-scroll")
                                            .flex_1()
                                            .overflow_y_scroll()
                                            .child(v_flex().gap_1().children(records.into_iter().take(20).map(|rec| {
                                                let ts = chrono::DateTime::from_timestamp(rec.executed_at, 0)
                                                    .map(|d| d.format("%m-%d %H:%M:%S").to_string())
                                                    .unwrap_or_default();
                                                h_flex()
                                                    .justify_between()
                                                    .text_xs()
                                                    .child(
                                                        div()
                                                            .text_color(theme.foreground)
                                                            .child(format!("{} · {}", rec.script_name, rec.host_title)),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_color(if rec.success {
                                                                theme.success
                                                            } else {
                                                                theme.danger
                                                            })
                                                            .child(format!(
                                                                "{} ({}ms) · {ts}",
                                                                if rec.success { "OK" } else { "ERR" },
                                                                rec.duration_ms
                                                            )),
                                                    )
                                            }))),
                                    ),
                            ),
                    ),
            )
    }

    fn render_batch_scripts_pane(&mut self, running: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let scripts = self.batch_scripts.clone();
        let selected_id = self.selected_batch_script_id;
        let show_form = self.show_batch_script_form;
        let editing = self.editing_batch_script_id > 0;

        v_flex()
            .w(px(380.0))
            .h_full()
            .gap_2()
            .p_2p5()
            .rounded(px(6.0))
            .bg(theme.background)
            .border_1()
            .border_color(theme.border)
            .overflow_hidden()
            .child(
                h_flex()
                    .justify_between()
                    .items_center()
                    .child(
                        div()
                            .text_xs()
                            .font_semibold()
                            .text_color(theme.foreground)
                            .child(format!("脚本库 ({})", scripts.len())),
                    )
                    .child(
                        h_flex()
                            .gap_1()
                            .child(
                                Button::new("batch-new-script")
                                    .outline()
                                    .xsmall()
                                    .icon(IconName::Plus)
                                    .label(if show_form { "收起" } else { "新建脚本" })
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.show_batch_script_form = !this.show_batch_script_form;
                                        if this.show_batch_script_form {
                                            this.editing_batch_script_id = 0;
                                            this.bs_name.update(cx, |s, cx| s.set_value("", window, cx));
                                            this.bs_cat.update(cx, |s, cx| s.set_value("巡检", window, cx));
                                            this.bs_content.update(cx, |s, cx| s.set_value("", window, cx));
                                        }
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("batch-run-now")
                                    .primary()
                                    .xsmall()
                                    .icon(IconName::Play)
                                    .label(if running { "执行中..." } else { "并发执行" })
                                    .disabled(running)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.run_selected_batch_script(cx);
                                    })),
                            ),
                    ),
            )
            .when(show_form, |el| {
                el.child(
                    v_flex()
                        .p_2()
                        .gap_1p5()
                        .rounded(px(5.0))
                        .bg(theme.secondary)
                        .border_1()
                        .border_color(theme.border)
                        .child(
                            h_flex()
                                .gap_1()
                                .child(div().flex_1().child(Input::new(&self.bs_name)))
                                .child(div().w(px(90.0)).child(Input::new(&self.bs_cat))),
                        )
                        .child(Input::new(&self.bs_content))
                        .child(
                            Button::new("batch-save-script")
                                .primary()
                                .xsmall()
                                .icon(IconName::Save)
                                .label(if editing { "更新脚本" } else { "保存脚本" })
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.save_batch_script(window, cx);
                                })),
                        ),
                )
            })
            .child(
                div()
                    .id("batch-scripts-scroll")
                    .flex_1()
                    .overflow_y_scroll()
                    .child(v_flex().gap_1p5().children(scripts.into_iter().map(|s| {
                        let sid = s.script_id;
                        let s_edit = s.clone();
                        let active = selected_id == Some(sid);
                        v_flex()
                            .id(format!("bs-{sid}"))
                            .p_2()
                            .gap_1()
                            .rounded(px(5.0))
                            .bg(if active { theme.secondary } else { theme.background })
                            .border_1()
                            .border_color(if active { theme.primary } else { theme.border })
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.selected_batch_script_id = Some(sid);
                                cx.notify();
                            }))
                            .child(
                                h_flex()
                                    .justify_between()
                                    .items_center()
                                    .child(
                                        h_flex()
                                            .gap_1p5()
                                            .items_center()
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .font_semibold()
                                                    .text_color(theme.foreground)
                                                    .child(s.name),
                                            )
                                            .child(
                                                div()
                                                    .px_1p5()
                                                    .rounded(px(3.0))
                                                    .bg(theme.sidebar)
                                                    .text_xs()
                                                    .text_color(theme.muted_foreground)
                                                    .child(s.category),
                                            ),
                                    )
                                    .child(
                                        h_flex()
                                            .gap_0p5()
                                            .child(
                                                Button::new(format!("bs-ed-{sid}"))
                                                    .ghost()
                                                    .xsmall()
                                                    .icon(IconName::Pencil)
                                                    .on_click(cx.listener(move |this, _, window, cx| {
                                                        this.begin_edit_batch_script(s_edit.clone(), window, cx);
                                                    })),
                                            )
                                            .child(
                                                Button::new(format!("bs-rm-{sid}"))
                                                    .ghost()
                                                    .xsmall()
                                                    .icon(IconName::Trash)
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.delete_batch_script(sid, cx);
                                                    })),
                                            ),
                                    ),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child(s.content),
                            )
                    }))),
            )
    }

    fn render_batch_crontab_pane(&mut self, running: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let crons = self.batch_crontabs.clone();
        let show_form = self.show_batch_cron_form;
        let editing = self.editing_crontab_id > 0;

        v_flex()
            .w(px(380.0))
            .h_full()
            .gap_2()
            .p_2p5()
            .rounded(px(6.0))
            .bg(theme.background)
            .border_1()
            .border_color(theme.border)
            .overflow_hidden()
            .child(
                h_flex()
                    .justify_between()
                    .items_center()
                    .child(
                        div()
                            .text_xs()
                            .font_semibold()
                            .text_color(theme.foreground)
                            .child(format!("批量计划任务 ({})", crons.len())),
                    )
                    .child(
                        Button::new("batch-new-cron")
                            .primary()
                            .xsmall()
                            .icon(IconName::Plus)
                            .label(if show_form { "收起" } else { "新建任务" })
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.show_batch_cron_form = !this.show_batch_cron_form;
                                if this.show_batch_cron_form {
                                    this.editing_crontab_id = 0;
                                    this.bc_name.update(cx, |s, cx| s.set_value("", window, cx));
                                    this.bc_schedule.update(cx, |s, cx| s.set_value("0 3 * * *", window, cx));
                                    this.bc_command.update(cx, |s, cx| s.set_value("", window, cx));
                                }
                                cx.notify();
                            })),
                    ),
            )
            .when(show_form, |el| {
                el.child(
                    v_flex()
                        .p_2()
                        .gap_1p5()
                        .rounded(px(5.0))
                        .bg(theme.secondary)
                        .border_1()
                        .border_color(theme.border)
                        .child(
                            h_flex()
                                .gap_1()
                                .child(div().flex_1().child(Input::new(&self.bc_name)))
                                .child(div().w(px(120.0)).child(Input::new(&self.bc_schedule))),
                        )
                        .child(Input::new(&self.bc_command))
                        .child(
                            Button::new("batch-save-cron")
                                .primary()
                                .xsmall()
                                .icon(IconName::Save)
                                .label(if editing { "更新计划任务" } else { "保存计划任务" })
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.save_batch_crontab(window, cx);
                                })),
                        ),
                )
            })
            .child(
                div()
                    .id("batch-crons-scroll")
                    .flex_1()
                    .overflow_y_scroll()
                    .child(if crons.is_empty() {
                        div()
                            .p_4()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child("暂无批量计划任务。点击「新建任务」配置 Cron 表达式，支持一键同步写入多台远端 Linux crontab 或立即触发执行。")
                            .into_any_element()
                    } else {
                        v_flex()
                            .gap_1p5()
                            .children(crons.into_iter().map(|c| {
                                let cid = c.crontab_id;
                                let c_edit = c.clone();
                                let last_run = if c.last_run_at > 0 {
                                    chrono::DateTime::from_timestamp(c.last_run_at, 0)
                                        .map(|d| format!("上次: {}", d.format("%m-%d %H:%M")))
                                        .unwrap_or_default()
                                } else {
                                    "尚未执行".into()
                                };
                                v_flex()
                                    .p_2()
                                    .gap_1()
                                    .rounded(px(5.0))
                                    .bg(theme.secondary)
                                    .border_1()
                                    .border_color(theme.border)
                                    .child(
                                        h_flex()
                                            .justify_between()
                                            .items_center()
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .font_semibold()
                                                    .text_color(theme.foreground)
                                                    .child(c.name.clone()),
                                            )
                                            .child(
                                                div()
                                                    .px_1p5()
                                                    .rounded(px(3.0))
                                                    .bg(theme.background)
                                                    .text_xs()
                                                    .text_color(theme.info)
                                                    .child(c.schedule.clone()),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(theme.muted_foreground)
                                            .child(format!("{} · {last_run}", c.command)),
                                    )
                                    .child(
                                        h_flex()
                                            .gap_1()
                                            .flex_wrap()
                                            .child(
                                                Button::new(format!("cron-sync-{cid}"))
                                                    .primary()
                                                    .xsmall()
                                                    .icon(IconName::Upload)
                                                    .label("同步到远端")
                                                    .disabled(running)
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.deploy_crontab_action(cid, true, cx);
                                                    })),
                                            )
                                            .child(
                                                Button::new(format!("cron-run-{cid}"))
                                                    .outline()
                                                    .xsmall()
                                                    .icon(IconName::Play)
                                                    .label("立即执行")
                                                    .disabled(running)
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.run_crontab_now_action(cid, cx);
                                                    })),
                                            )
                                            .child(
                                                Button::new(format!("cron-unsync-{cid}"))
                                                    .ghost()
                                                    .xsmall()
                                                    .label("从远端移除")
                                                    .disabled(running)
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.deploy_crontab_action(cid, false, cx);
                                                    })),
                                            )
                                            .child(
                                                Button::new(format!("cron-ed-{cid}"))
                                                    .ghost()
                                                    .xsmall()
                                                    .icon(IconName::Pencil)
                                                    .on_click(cx.listener(move |this, _, window, cx| {
                                                        this.begin_edit_crontab(c_edit.clone(), window, cx);
                                                    })),
                                            )
                                            .child(
                                                Button::new(format!("cron-rm-{cid}"))
                                                    .ghost()
                                                    .xsmall()
                                                    .icon(IconName::Trash)
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.delete_batch_crontab(cid, cx);
                                                    })),
                                            ),
                                    )
                            }))
                            .into_any_element()
                    }),
            )
    }

    fn render_batch_software_pane(&mut self, running: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let softs = self.batch_software.clone();
        let show_form = self.show_batch_soft_form;

        v_flex()
            .w(px(380.0))
            .h_full()
            .gap_2()
            .p_2p5()
            .rounded(px(6.0))
            .bg(theme.background)
            .border_1()
            .border_color(theme.border)
            .overflow_hidden()
            .child(
                h_flex()
                    .justify_between()
                    .items_center()
                    .child(
                        div()
                            .text_xs()
                            .font_semibold()
                            .text_color(theme.foreground)
                            .child(format!("批量软件商店 ({})", softs.len())),
                    )
                    .child(
                        Button::new("batch-new-soft")
                            .primary()
                            .xsmall()
                            .icon(IconName::Plus)
                            .label(if show_form { "收起" } else { "自定义软件" })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.show_batch_soft_form = !this.show_batch_soft_form;
                                cx.notify();
                            })),
                    ),
            )
            .when(show_form, |el| {
                el.child(
                    v_flex()
                        .p_2()
                        .gap_1()
                        .rounded(px(5.0))
                        .bg(theme.secondary)
                        .border_1()
                        .border_color(theme.border)
                        .child(
                            h_flex()
                                .gap_1()
                                .child(div().flex_1().child(Input::new(&self.bsoft_name)))
                                .child(div().w(px(95.0)).child(Input::new(&self.bsoft_cat))),
                        )
                        .child(Input::new(&self.bsoft_check))
                        .child(Input::new(&self.bsoft_install))
                        .child(Input::new(&self.bsoft_uninstall))
                        .child(
                            Button::new("batch-save-soft")
                                .primary()
                                .xsmall()
                                .icon(IconName::Save)
                                .label("保存到软件库")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.save_batch_software(window, cx);
                                })),
                        ),
                )
            })
            .child(
                div()
                    .id("batch-soft-scroll")
                    .flex_1()
                    .overflow_y_scroll()
                    .child(v_flex().gap_1p5().children(softs.into_iter().map(|sw| {
                        let sid = sw.soft_id;
                        v_flex()
                            .p_2()
                            .gap_1()
                            .rounded(px(5.0))
                            .bg(theme.secondary)
                            .border_1()
                            .border_color(theme.border)
                            .child(
                                h_flex()
                                    .justify_between()
                                    .items_center()
                                    .child(
                                        h_flex()
                                            .gap_1p5()
                                            .items_center()
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .font_semibold()
                                                    .text_color(theme.foreground)
                                                    .child(sw.name),
                                            )
                                            .child(
                                                div()
                                                    .px_1p5()
                                                    .rounded(px(3.0))
                                                    .bg(theme.background)
                                                    .text_xs()
                                                    .text_color(theme.muted_foreground)
                                                    .child(sw.category),
                                            ),
                                    )
                                    .child(
                                        Button::new(format!("soft-rm-{sid}"))
                                            .ghost()
                                            .xsmall()
                                            .icon(IconName::Trash)
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.delete_batch_software(sid, cx);
                                            })),
                                    ),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child(sw.description),
                            )
                            .child(
                                h_flex()
                                    .gap_1()
                                    .child(
                                        Button::new(format!("soft-chk-{sid}"))
                                            .outline()
                                            .xsmall()
                                            .label("检测状态")
                                            .disabled(running)
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.run_software_action(sid, SoftwareAction::Check, cx);
                                            })),
                                    )
                                    .child(
                                        Button::new(format!("soft-inst-{sid}"))
                                            .primary()
                                            .xsmall()
                                            .icon(IconName::Download)
                                            .label("批量安装")
                                            .disabled(running)
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.run_software_action(sid, SoftwareAction::Install, cx);
                                            })),
                                    )
                                    .child(
                                        Button::new(format!("soft-uninst-{sid}"))
                                            .ghost()
                                            .xsmall()
                                            .label("批量卸载")
                                            .disabled(running)
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.run_software_action(sid, SoftwareAction::Uninstall, cx);
                                            })),
                                    ),
                            )
                    }))),
            )
    }
}
