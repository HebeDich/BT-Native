//! P1 AI Terminal Assistant (Ask / Agent + Risk-Assessed Command Cards + Explain Recent Output)
//! and Markdown Ops Notes Tree Workbench.

use bt_core::{AiChatMessage, AiProviderKind, CommandRiskLevel, OpsNote, send_ai_chat};
use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme as _, Sizable as _, StyledExt as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{Input, Textarea},
    text::TextView,
    v_flex,
};
use gpui_kit::prelude::*;
use gpui_kit::{Context, InteractiveElement, IntoElement, ParentElement, StatefulInteractiveElement, Styled, Window, div, px};

use crate::features::DangerDispatchTarget;
use crate::state::WorkspaceTab;
use crate::workspace::MainWorkspace;

impl MainWorkspace {
    pub fn send_ai_prompt_action(
        &mut self,
        override_prompt: Option<String>,
        include_terminal_context: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let prompt = match override_prompt {
            Some(p) => p,
            None => {
                let v = self.ai_notes.chat_input.read(cx).value().trim().to_string();
                self.ai_notes
                    .chat_input
                    .update(cx, |s, cx| s.set_value("", window, cx));
                v
            }
        };
        if prompt.is_empty() || self.ai_notes.thinking {
            return;
        }

        let ctx_lines = self.ai_notes.ai_config.terminal_output_lines.clamp(10, 200);
        let term_ctx = if include_terminal_context {
            self.active_tab_id.and_then(|aid| {
                self.tabs.iter().find_map(|t| match t {
                    WorkspaceTab::Terminal(tt) if tt.id == aid => {
                        Some(tt.active_pane()?.view.read(cx).recent_output_text(ctx_lines))
                    }
                    _ => None,
                })
            })
        } else {
            None
        };

        self.ai_notes.messages.push(AiChatMessage::user(prompt));
        self.ai_notes.thinking = true;
        cx.notify();

        let cfg = self.ai_notes.ai_config.clone();
        let history = self.ai_notes.messages.clone();
        let agent_mode = self.ai_notes.agent_mode;
        let tokio = self.services.tokio.clone();

        cx.spawn(async move |this, cx| {
            let res = tokio
                .spawn(async move {
                    send_ai_chat(&cfg, &history, term_ctx.as_deref(), agent_mode).await
                })
                .await
                .unwrap_or_else(|e| Err(bt_core::BtError::PanelApi(e.to_string())));
            let _ = this.update(cx, |ws, cx| {
                ws.ai_notes.thinking = false;
                match res {
                    Ok(reply) => ws.ai_notes.messages.push(reply),
                    Err(e) => ws.ai_notes.messages.push(AiChatMessage::assistant(format!(
                        "⚠ 请求失败：{e}\n\n请在「设置 → AI 助手」检查 Provider、Base URL、Model 与 API Key。"
                    ))),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn save_ai_config_action(&mut self, cx: &mut Context<Self>) {
        self.ai_notes.ai_config.base_url = self.ai_notes.ai_url_input.read(cx).value().trim().to_string();
        self.ai_notes.ai_config.api_key = self.ai_notes.ai_key_input.read(cx).value().trim().to_string();
        self.ai_notes.ai_config.model = self.ai_notes.ai_model_input.read(cx).value().trim().to_string();
        let _ = self
            .services
            .db
            .save_json_meta("ai_config", &self.ai_notes.ai_config, true);
        self.set_status("AI 助手配置已加密保存", cx);
    }

    /// Right-rail AI Assistant Drawer (`Ask` / `Agent` + Recent Output Explain + Risk Command Cards).
    pub fn render_ai_assistant_drawer(&self, cx: &mut Context<Self>) -> gpui_kit::AnyElement {
        let theme = cx.theme().clone();
        let agent = self.ai_notes.agent_mode;
        let thinking = self.ai_notes.thinking;
        let msgs = self.ai_notes.messages.clone();
        let active_tab_id = self.active_tab_id;

        v_flex()
            .size_full()
            .p_2()
            .gap_2()
            .overflow_hidden()
            // Mode bar & quick actions
            .child(
                h_flex()
                    .justify_between()
                    .items_center()
                    .gap_1()
                    .child(
                        h_flex()
                            .gap_1()
                            .child(
                                Button::new("ai-mode-ask")
                                    .xsmall()
                                    .when(!agent, |b| b.primary())
                                    .when(agent, |b| b.outline())
                                    .label("Ask 问答")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.ai_notes.agent_mode = false;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("ai-mode-agent")
                                    .xsmall()
                                    .when(agent, |b| b.primary())
                                    .when(!agent, |b| b.outline())
                                    .label("Agent 运维")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.ai_notes.agent_mode = true;
                                        cx.notify();
                                    })),
                            ),
                    )
                    .child(
                        h_flex()
                            .gap_1()
                            .child(
                                Button::new("ai-explain-recent")
                                    .outline()
                                    .xsmall()
                                    .icon(IconName::Sparkles)
                                    .label("解释最近输出")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.send_ai_prompt_action(
                                            Some("请分析当前终端最近的输出或报错原因，并给出安全的排查与修复命令。".into()),
                                            true,
                                            window,
                                            cx,
                                        );
                                    })),
                            )
                            .child(
                                Button::new("ai-clear-chat")
                                    .ghost()
                                    .xsmall()
                                    .icon(IconName::Trash)
                                    .tooltip("清空对话")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.ai_notes.messages.clear();
                                        cx.notify();
                                    })),
                            ),
                    ),
            )
            // Messages scroll
            .child(
                v_flex()
                    .id("ai-chat-scroll")
                    .flex_1()
                    .w_full()
                    .overflow_y_scroll()
                    .gap_2()
                    .when(msgs.is_empty(), |el| {
                        el.child(
                            v_flex()
                                .p_3()
                                .gap_1()
                                .rounded(px(6.0))
                                .bg(theme.background)
                                .border_1()
                                .border_color(theme.border)
                                .child(div().text_xs().font_semibold().child("AI 终端运维助手"))
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(theme.muted_foreground)
                                        .child(format!(
                                            "当前引擎: {} ({})。所有推荐命令会自动通过本地高危命令风险检测，需审批后再发往终端。",
                                            self.ai_notes.ai_config.provider.label(),
                                            self.ai_notes.ai_config.model
                                        )),
                                ),
                        )
                    })
                    .children(msgs.into_iter().map(|m| {
                        let is_user = m.role == "user";
                        v_flex()
                            .p_2()
                            .gap_1p5()
                            .rounded(px(6.0))
                            .bg(if is_user {
                                theme.primary.opacity(0.12)
                            } else {
                                theme.background
                            })
                            .border_1()
                            .border_color(if is_user {
                                theme.primary.opacity(0.35)
                            } else {
                                theme.border
                            })
                            .child(
                                div()
                                    .text_xs()
                                    .font_semibold()
                                    .text_color(if is_user {
                                        theme.primary
                                    } else {
                                        theme.foreground
                                    })
                                    .child(if is_user { "你" } else { "AI 助手" }),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme.foreground)
                                    .child(m.content),
                            )
                            .children(m.commands.into_iter().enumerate().map(|(ci, card)| {
                                let cmd_run = card.command.clone();
                                let cmd_fill = card.command.clone();
                                let risk_col = match card.risk.level {
                                    CommandRiskLevel::Low => theme.success,
                                    CommandRiskLevel::Medium => theme.info,
                                    CommandRiskLevel::High => theme.warning,
                                    CommandRiskLevel::Critical => theme.danger,
                                };
                                v_flex()
                                    .p_2()
                                    .gap_1()
                                    .rounded(px(5.0))
                                    .bg(theme.secondary)
                                    .border_1()
                                    .border_color(risk_col.opacity(0.5))
                                    .child(
                                        h_flex()
                                            .justify_between()
                                            .items_center()
                                            .child(
                                                div()
                                                    .px_1p5()
                                                    .py_0p5()
                                                    .rounded(px(3.0))
                                                    .bg(risk_col.opacity(0.16))
                                                    .text_xs()
                                                    .font_semibold()
                                                    .text_color(risk_col)
                                                    .child(format!(
                                                        "{} · {}",
                                                        card.risk.level.label(),
                                                        card.risk.reason
                                                    )),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .font_family(theme.mono_font_family.clone())
                                            .text_xs()
                                            .child(card.command),
                                    )
                                    .child(
                                        h_flex()
                                            .gap_1()
                                            .child(
                                                Button::new(format!("ai-run-{}-{ci}", m.id))
                                                    .primary()
                                                    .xsmall()
                                                    .icon(IconName::Play)
                                                    .label("审批执行")
                                                    .on_click(cx.listener(move |this, _, window, cx| {
                                                        if let Some(tid) = active_tab_id {
                                                            this.dispatch_command_with_risk_guard(
                                                                cmd_run.clone(),
                                                                DangerDispatchTarget::TerminalSingle { tab_id: tid },
                                                                "AI 推荐命令 -> 当前终端",
                                                                window,
                                                                cx,
                                                            );
                                                        } else {
                                                            this.set_status("请先打开一个 SSH 终端标签页", cx);
                                                        }
                                                    })),
                                            )
                                            .child(
                                                Button::new(format!("ai-fill-{}-{ci}", m.id))
                                                    .outline()
                                                    .xsmall()
                                                    .label("填入命令栏")
                                                    .on_click(cx.listener(move |this, _, window, cx| {
                                                        this.term_cmd_input.update(cx, |s, cx| {
                                                            s.set_value(cmd_fill.clone(), window, cx);
                                                        });
                                                        this.set_status("已填入底部命令栏，可编辑后发送", cx);
                                                    })),
                                            ),
                                    )
                            }))
                    }))
                    .when(thinking, |el| {
                        el.child(
                            div()
                                .text_xs()
                                .text_color(theme.info)
                                .child("AI 正在分析终端上下文并生成方案..."),
                        )
                    }),
            )
            // Chat composer
            .child(
                h_flex()
                    .gap_1p5()
                    .child(div().flex_1().child(Input::new(&self.ai_notes.chat_input)))
                    .child(
                        Button::new("ai-send-btn")
                            .primary()
                            .small()
                            .icon(IconName::Play)
                            .label("发送")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.send_ai_prompt_action(None, true, window, cx);
                            })),
                    ),
            )
            .into_any_element()
    }

    // -------------------------------------------------------------------------
    // Markdown Ops Notes Workbench
    // -------------------------------------------------------------------------

    pub fn select_ops_note(&mut self, note_id: String, window: &mut Window, cx: &mut Context<Self>) {
        self.flush_current_note_to_db(cx);
        if let Some(note) = self.ai_notes.notes.iter().find(|n| n.id == note_id).cloned() {
            self.ai_notes.active_note_id = Some(note.id);
            self.ai_notes
                .note_title_input
                .update(cx, |s, cx| s.set_value(note.title, window, cx));
            self.ai_notes
                .note_folder_input
                .update(cx, |s, cx| s.set_value(note.folder, window, cx));
            self.ai_notes
                .note_editor
                .update(cx, |s, cx| s.set_value(note.content, window, cx));
            cx.notify();
        }
    }

    pub fn flush_current_note_to_db(&mut self, cx: &gpui_kit::App) {
        let Some(aid) = self.ai_notes.active_note_id.clone() else {
            return;
        };
        let title = self.ai_notes.note_title_input.read(cx).value().trim().to_string();
        let folder = self.ai_notes.note_folder_input.read(cx).value().trim().to_string();
        let content = self.ai_notes.note_editor.read(cx).value().to_string();
        if let Some(note) = self.ai_notes.notes.iter_mut().find(|n| n.id == aid) {
            if !title.is_empty() {
                note.title = title;
            }
            note.folder = if folder.is_empty() { "默认".into() } else { folder };
            note.content = content;
            note.updated_at = chrono::Utc::now().timestamp();
            let _ = self
                .services
                .db
                .save_json_meta("ops_notes", &self.ai_notes.notes, false);
        }
    }

    pub fn render_notes_view(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = cx.theme().clone();
        let q = self
            .ai_notes
            .note_search_input
            .read(cx)
            .value()
            .trim()
            .to_ascii_lowercase();
        let active_id = self.ai_notes.active_note_id.clone();
        let preview = self.ai_notes.note_preview;
        let notes: Vec<OpsNote> = self
            .ai_notes
            .notes
            .iter()
            .filter(|n| {
                q.is_empty()
                    || n.title.to_ascii_lowercase().contains(&q)
                    || n.folder.to_ascii_lowercase().contains(&q)
                    || n.content.to_ascii_lowercase().contains(&q)
            })
            .cloned()
            .collect();
        let md_content = self.ai_notes.note_editor.read(cx).value().to_string();

        h_flex()
            .size_full()
            .overflow_hidden()
            // Left tree sidebar
            .child(
                v_flex()
                    .w(px(250.0))
                    .h_full()
                    .p_2p5()
                    .gap_2()
                    .bg(theme.sidebar)
                    .border_r_1()
                    .border_color(theme.border)
                    .child(
                        h_flex()
                            .justify_between()
                            .items_center()
                            .child(div().text_sm().font_semibold().child("运维笔记"))
                            .child(
                                Button::new("note-new-btn")
                                    .primary()
                                    .xsmall()
                                    .icon(IconName::Plus)
                                    .label("新建")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.flush_current_note_to_db(cx);
                                        let note = OpsNote::new("未命名运维笔记", "默认");
                                        let id = note.id.clone();
                                        this.ai_notes.notes.insert(0, note);
                                        let _ = this.services.db.save_json_meta(
                                            "ops_notes",
                                            &this.ai_notes.notes,
                                            false,
                                        );
                                        this.select_ops_note(id, window, cx);
                                    })),
                            ),
                    )
                    .child(Input::new(&self.ai_notes.note_search_input).cleanable(true))
                    .child(
                        v_flex()
                            .id("notes-list-scroll")
                            .flex_1()
                            .overflow_y_scroll()
                            .gap_1()
                            .children(notes.into_iter().map(|n| {
                                let nid = n.id.clone();
                                let selected = active_id.as_deref() == Some(&n.id);
                                v_flex()
                                    .id(format!("note-row-{nid}"))
                                    .p_2()
                                    .gap_0p5()
                                    .rounded(px(5.0))
                                    .cursor_pointer()
                                    .bg(if selected {
                                        theme.list_active
                                    } else {
                                        theme.background
                                    })
                                    .border_1()
                                    .border_color(if selected {
                                        theme.primary
                                    } else {
                                        theme.border
                                    })
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.select_ops_note(nid.clone(), window, cx);
                                    }))
                                    .child(div().text_xs().font_semibold().truncate().child(n.title))
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(theme.muted_foreground)
                                            .child(n.folder),
                                    )
                            })),
                    ),
            )
            // Right editor / Markdown preview pane
            .child(
                v_flex()
                    .flex_1()
                    .h_full()
                    .p_3()
                    .gap_2()
                    .overflow_hidden()
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(div().flex_1().child(Input::new(&self.ai_notes.note_title_input)))
                            .child(div().w(px(120.0)).child(Input::new(&self.ai_notes.note_folder_input)))
                            .child(
                                Button::new("note-toggle-preview")
                                    .outline()
                                    .small()
                                    .label(if preview { "编辑源码" } else { "Markdown 预览" })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.flush_current_note_to_db(cx);
                                        this.ai_notes.note_preview = !this.ai_notes.note_preview;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("note-save-btn")
                                    .primary()
                                    .small()
                                    .icon(IconName::Save)
                                    .label("保存")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.flush_current_note_to_db(cx);
                                        this.set_status("运维笔记已保存", cx);
                                    })),
                            )
                            .when_some(active_id.clone(), |el, aid| {
                                el.child(
                                    Button::new("note-del-btn")
                                        .danger()
                                        .small()
                                        .icon(IconName::Trash)
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.ai_notes.notes.retain(|n| n.id != aid);
                                            let _ = this.services.db.save_json_meta(
                                                "ops_notes",
                                                &this.ai_notes.notes,
                                                false,
                                            );
                                            this.ai_notes.active_note_id = None;
                                            if let Some(first) = this.ai_notes.notes.first().cloned() {
                                                this.select_ops_note(first.id, window, cx);
                                            }
                                            this.set_status("已删除笔记", cx);
                                        })),
                                )
                            }),
                    )
                    .child(if preview {
                        div()
                            .id("note-md-preview-scroll")
                            .flex_1()
                            .w_full()
                            .p_3()
                            .rounded(px(6.0))
                            .bg(theme.background)
                            .border_1()
                            .border_color(theme.border)
                            .overflow_y_scroll()
                            .child(TextView::markdown("ops-note-md", md_content).selectable(true))
                            .into_any_element()
                    } else {
                        div()
                            .flex_1()
                            .w_full()
                            .child(Textarea::new(&self.ai_notes.note_editor).h_full())
                            .into_any_element()
                    }),
            )
    }

    pub fn set_ai_provider_preset(
        &mut self,
        provider: AiProviderKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ai_notes.ai_config.provider = provider;
        let url = provider.default_base_url().to_string();
        let model = provider.default_model().to_string();
        self.ai_notes.ai_config.base_url = url.clone();
        self.ai_notes.ai_config.model = model.clone();
        self.ai_notes
            .ai_url_input
            .update(cx, |s, cx| s.set_value(url, window, cx));
        self.ai_notes
            .ai_model_input
            .update(cx, |s, cx| s.set_value(model, window, cx));
        self.save_ai_config_action(cx);
    }
}
