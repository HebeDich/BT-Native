//! P0/P1 Security Vault, Danger Command Guard, SFTP Transfer Queue, External Editor Auto-Upload,
//! Multi-Format Remote File Preview, OTP Authenticator, SSH Keygen, Multi-Client Importer,
//! Generic Encrypted Cloud Sync (WebDAV / S3 / GitHub Gist), and AI Config Settings.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use bt_core::{
    AiProviderKind, CommandRiskLevel, CredentialAutofillRule, GenericSyncBackend, OtpAlgorithm,
    OtpEntry, OtpKind, PreviewContent, SshKeyKind, TransferDirection, TransferStatus,
    assess_command_risk, build_encrypted_portable_snapshot, build_remote_preview,
    deploy_public_key_to_host, export_diagnostics_bundle, file_sha256_hex, generate_ssh_keypair,
    import_sessions_from_path, parse_otpauth_uri, pull_generic_cloud_sync,
    push_generic_cloud_sync, restore_encrypted_portable_snapshot, spawn_external_edit_watcher,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme as _, Sizable as _, StyledExt as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::Input,
    text::TextView,
    v_flex,
};
use gpui_kit::prelude::*;
use gpui_kit::{
    ClipboardItem, Context, Image as GpuiImage, ImageFormat as GpuiImageFormat, IntoElement,
    ObjectFit, ParentElement, PathPromptOptions, Styled, Window, div, img, px,
};
use uuid::Uuid;

use crate::features::{DangerCommandConfirm, DangerDispatchTarget, RemotePreviewModal};
use crate::state::WorkspaceTab;
use crate::workspace::MainWorkspace;

impl MainWorkspace {
    // -------------------------------------------------------------------------
    // 1. Deterministic Local Command Risk Guard (Guards Terminal / Broadcast / Batch / AI)
    // -------------------------------------------------------------------------

    pub fn dispatch_command_with_risk_guard(
        &mut self,
        command: String,
        target: DangerDispatchTarget,
        target_summary: impl Into<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let risk = assess_command_risk(&command);
        if self.settings.danger_command_guard && risk.level >= CommandRiskLevel::High {
            self.vault.pending_danger = Some(DangerCommandConfirm {
                command,
                risk,
                target_summary: target_summary.into(),
                target,
            });
            cx.notify();
            return;
        }
        self.execute_approved_command(command, target, Some(window), cx);
    }

    pub fn confirm_pending_danger_command(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(pending) = self.vault.pending_danger.take() else {
            return;
        };
        self.execute_approved_command(pending.command, pending.target, Some(window), cx);
    }

    fn execute_approved_command(
        &mut self,
        command: String,
        target: DangerDispatchTarget,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) {
        self.ai_notes.cmd_history.record(&command);
        match target {
            DangerDispatchTarget::TerminalSingle { tab_id } => {
                if let Some(WorkspaceTab::Terminal(tab)) =
                    self.tabs.iter().find(|t| t.id() == tab_id)
                {
                    if let Some(p) = tab.active_pane() {
                        let mut payload = command.into_bytes();
                        payload.push(b'\r');
                        p.view.read(cx).send_bytes(payload);
                        let v = p.view.clone();
                        if let Some(w) = window {
                            v.update(cx, |tv, cx| tv.focus(w, cx));
                        }
                    }
                }
                self.set_status("已发送命令到当前终端", cx);
            }
            DangerDispatchTarget::TerminalBroadcastAll => {
                self.broadcast_snippet_to_all_terminals(0, &command, cx);
            }
            DangerDispatchTarget::TerminalTabMultiline { tab_id } => {
                if let Some(w) = window {
                    self.dispatch_multiline_cmd_unchecked(tab_id, w, cx);
                }
            }
            DangerDispatchTarget::BatchSelectedScript => {
                self.run_selected_batch_script_unchecked(cx);
            }
        }
    }

    pub fn render_danger_command_modal(&self, cx: &mut Context<Self>) -> gpui_kit::AnyElement {
        let Some(pending) = self.vault.pending_danger.clone() else {
            return div().into_any_element();
        };
        let theme = cx.theme().clone();
        let is_crit = pending.risk.level == CommandRiskLevel::Critical;
        let accent = if is_crit { theme.danger } else { theme.warning };

        div()
            .id("danger-cmd-backdrop")
            .absolute()
            .inset_0()
            .bg(gpui_kit::hsla(0.0, 0.0, 0.0, 0.56))
            .flex()
            .items_center()
            .justify_center()
            .p_6()
            .occlude()
            .child(
                v_flex()
                    .w(px(480.0))
                    .max_w_full()
                    .rounded(px(10.0))
                    .bg(theme.background)
                    .border_1()
                    .border_color(accent)
                    .overflow_hidden()
                    .child(
                        h_flex()
                            .px_4()
                            .py_3()
                            .gap_2()
                            .items_center()
                            .bg(accent.opacity(0.14))
                            .border_b_1()
                            .border_color(accent.opacity(0.4))
                            .child(div().text_color(accent).child(IconName::TriangleAlert))
                            .child(
                                div()
                                    .text_sm()
                                    .font_semibold()
                                    .text_color(accent)
                                    .child(format!(
                                        "高危命令本地风险拦截 ({})",
                                        pending.risk.level.label()
                                    )),
                            ),
                    )
                    .child(
                        v_flex()
                            .p_4()
                            .gap_2()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme.foreground)
                                    .child(format!("风险原因：{}", pending.risk.reason)),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child(format!("执行目标：{}", pending.target_summary)),
                            )
                            .child(
                                div()
                                    .p_2p5()
                                    .rounded(px(5.0))
                                    .bg(theme.secondary)
                                    .border_1()
                                    .border_color(theme.border)
                                    .font_family(theme.mono_font_family.clone())
                                    .text_xs()
                                    .text_color(accent)
                                    .child(pending.command),
                            ),
                    )
                    .child(
                        h_flex()
                            .px_4()
                            .py_3()
                            .bg(theme.secondary.opacity(0.5))
                            .border_t_1()
                            .border_color(theme.border)
                            .justify_end()
                            .gap_2()
                            .child(
                                Button::new("danger-cmd-cancel")
                                    .outline()
                                    .small()
                                    .label("取消执行")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.vault.pending_danger = None;
                                        this.set_status("已拦截并取消高危命令执行", cx);
                                    })),
                            )
                            .child(
                                Button::new("danger-cmd-proceed")
                                    .danger()
                                    .small()
                                    .label("我确认风险，强制执行")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.confirm_pending_danger_command(window, cx);
                                    })),
                            ),
                    ),
            )
            .into_any_element()
    }

    // -------------------------------------------------------------------------
    // 2. SFTP Transfer Queue, Folder Upload/Download, External Editor Watcher & Preview
    // -------------------------------------------------------------------------

    pub fn sftp_enqueue_folder_upload(&mut self, tab_id: Uuid, cx: &mut Context<Self>) {
        let Some((sftp, cur_dir)) = self.tabs.iter().find_map(|t| match t {
            WorkspaceTab::Terminal(tt) if tt.id == tab_id => {
                let p = tt.active_pane()?;
                Some((p.sftp.clone()?, p.sftp_path.clone()))
            }
            _ => None,
        }) else {
            self.set_status("当前终端 SFTP 通道未就绪", cx);
            return;
        };
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: true,
            prompt: Some(format!("选择要递归上传到 {cur_dir} 的本地文件夹").into()),
        });
        let queue = self.transfers.queue.clone();
        let rt = self.services.tokio.handle().clone();
        let preserve = self.settings.sftp_preserve_timestamps;
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(dirs))) = rx.await else { return };
            let count = dirs.len();
            for d in dirs {
                let name = d
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("folder");
                let remote = format!("{}/{}", cur_dir.trim_end_matches('/'), name);
                queue.enqueue(
                    &rt,
                    sftp.clone(),
                    TransferDirection::Upload,
                    d,
                    remote,
                    true,
                    preserve,
                );
            }
            let _ = this.update(cx, |ws, cx| {
                ws.right_tool = crate::state::RightToolSection::Transfers;
                ws.right_drawer_open = true;
                ws.set_status(format!("已加入 {count} 个文件夹递归上传队列"), cx);
            });
        })
        .detach();
    }

    pub fn sftp_enqueue_folder_download(
        &mut self,
        tab_id: Uuid,
        remote_dir: String,
        cx: &mut Context<Self>,
    ) {
        let Some(sftp) = self.tabs.iter().find_map(|t| match t {
            WorkspaceTab::Terminal(tt) if tt.id == tab_id => tt.active_pane()?.sftp.clone(),
            _ => None,
        }) else {
            return;
        };
        let folder_name = remote_dir
            .trim_end_matches('/')
            .rsplit('/')
            .next()
            .unwrap_or("download")
            .to_string();
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(format!("选择保存远程目录 {remote_dir} 的本地目标文件夹").into()),
        });
        let queue = self.transfers.queue.clone();
        let rt = self.services.tokio.handle().clone();
        let preserve = self.settings.sftp_preserve_timestamps;
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = rx.await else { return };
            let Some(dest_parent) = paths.into_iter().next() else { return };
            let local_dest = dest_parent.join(&folder_name);
            queue.enqueue(
                &rt,
                sftp,
                TransferDirection::Download,
                local_dest,
                remote_dir,
                true,
                preserve,
            );
            let _ = this.update(cx, |ws, cx| {
                ws.right_tool = crate::state::RightToolSection::Transfers;
                ws.right_drawer_open = true;
                ws.set_status(format!("已加入文件夹「{folder_name}」递归下载队列"), cx);
            });
        })
        .detach();
    }

    /// Downloads remote file to a private temp workspace, opens it with the OS default local editor
    /// (e.g. VSCode / Notepad++), and monitors its SHA-256 hash to auto-upload every saved change!
    pub fn sftp_open_external_editor(
        &mut self,
        tab_id: Uuid,
        remote_path: String,
        cx: &mut Context<Self>,
    ) {
        let Some(sftp) = self.tabs.iter().find_map(|t| match t {
            WorkspaceTab::Terminal(tt) if tt.id == tab_id => tt.active_pane()?.sftp.clone(),
            _ => None,
        }) else {
            return;
        };
        let fname = remote_path
            .rsplit('/')
            .next()
            .unwrap_or("remote_file.txt")
            .to_string();
        let edit_dir = self
            .services
            .data_dir
            .join("external_edit")
            .join(Uuid::new_v4().simple().to_string());
        let local_path = edit_dir.join(&fname);

        // Stop previous watcher for the same remote path if any
        if let Some(prev) = self.transfers.external_watchers.remove(&remote_path) {
            prev.store(true, Ordering::Relaxed);
        }
        let stop_flag = Arc::new(AtomicBool::new(false));
        self.transfers
            .external_watchers
            .insert(remote_path.clone(), stop_flag.clone());

        let tokio = self.services.tokio.clone();
        let rt_handle = self.services.tokio.handle().clone();
        let rpath_clone = remote_path.clone();
        self.set_status(format!("正在下载 {fname} 并启动本机编辑器监控回传..."), cx);

        cx.spawn(async move |this, cx| {
            let lpath = local_path.clone();
            let sftp_dl = sftp.clone();
            let rp_dl = rpath_clone.clone();
            let dl_res = tokio
                .spawn(async move {
                    sftp_dl.download_file(&rp_dl, &lpath).await?;
                    file_sha256_hex(&lpath)
                })
                .await
                .unwrap_or_else(|e| Err(bt_core::BtError::Sftp(e.to_string())));

            let _ = this.update(cx, |ws, cx| match dl_res {
                Ok(hash) => {
                    let _ = open::that(&local_path);
                    let rp_log = rpath_clone.clone();
                    spawn_external_edit_watcher(
                        &rt_handle,
                        sftp,
                        local_path.clone(),
                        rpath_clone,
                        hash,
                        stop_flag,
                        move |res| match res {
                            Ok(n) => tracing::info!("external edit auto-uploaded {rp_log} ({n} B)"),
                            Err(e) => tracing::warn!("external edit auto-upload failed for {rp_log}: {e}"),
                        },
                    );
                    ws.set_status(
                        format!("已用本机编辑器打开 {fname}，保存后将通过 SHA-256 指纹监听自动回传 SFTP"),
                        cx,
                    );
                }
                Err(e) => ws.set_status(format!("外部编辑下载失败: {e}"), cx),
            });
        })
        .detach();
    }

    /// Loads remote file bytes off the render thread and opens multi-format Read-Only Preview modal.
    pub fn sftp_open_preview(&mut self, tab_id: Uuid, remote_path: String, cx: &mut Context<Self>) {
        let Some(sftp) = self.tabs.iter().find_map(|t| match t {
            WorkspaceTab::Terminal(tt) if tt.id == tab_id => tt.active_pane()?.sftp.clone(),
            _ => None,
        }) else {
            return;
        };
        let title = remote_path
            .rsplit('/')
            .next()
            .unwrap_or(&remote_path)
            .to_string();
        self.set_status(format!("正在加载远程预览 {title}..."), cx);
        let tokio = self.services.tokio.clone();
        let rp = remote_path.clone();
        cx.spawn(async move |this, cx| {
            let res = tokio
                .spawn(async move {
                    let bytes = sftp.read_file_bytes(&rp).await?;
                    Ok::<_, bt_core::BtError>(build_remote_preview(&rp, &bytes))
                })
                .await
                .unwrap_or_else(|e| Err(bt_core::BtError::Sftp(e.to_string())));
            let _ = this.update(cx, |ws, cx| match res {
                Ok(content) => {
                    ws.transfers.preview_modal = Some(RemotePreviewModal {
                        title,
                        remote_path,
                        content,
                    });
                    cx.notify();
                }
                Err(e) => ws.set_status(format!("远程预览失败: {e}"), cx),
            });
        })
        .detach();
    }

    pub fn render_transfers_drawer(&self, cx: &mut Context<Self>) -> gpui_kit::AnyElement {
        let theme = cx.theme().clone();
        let items = self.transfers.queue.snapshot();
        let active_watchers = self.transfers.external_watchers.len();

        v_flex()
            .size_full()
            .p_2()
            .gap_2()
            .overflow_hidden()
            .child(
                h_flex()
                    .justify_between()
                    .items_center()
                    .child(
                        div()
                            .text_xs()
                            .font_semibold()
                            .child(format!("SFTP 传输队列 ({})", items.len())),
                    )
                    .child(
                        h_flex()
                            .gap_1()
                            .child(
                                Button::new("tr-clear-done")
                                    .ghost()
                                    .xsmall()
                                    .label("清理已完成")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.transfers.queue.clear_finished();
                                        cx.notify();
                                    })),
                            ),
                    ),
            )
            .when(active_watchers > 0, |el| {
                el.child(
                    h_flex()
                        .p_1p5()
                        .rounded(px(4.0))
                        .bg(theme.info.opacity(0.12))
                        .justify_between()
                        .items_center()
                        .child(
                            div()
                                .text_xs()
                                .text_color(theme.info)
                                .child(format!("外部编辑自动回传监听中: {active_watchers} 个文件")),
                        )
                        .child(
                            Button::new("tr-stop-watchers")
                                .ghost()
                                .xsmall()
                                .label("停止监听")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    for (_, flag) in this.transfers.external_watchers.drain() {
                                        flag.store(true, Ordering::Relaxed);
                                    }
                                    this.set_status("已停止所有外部编辑器自动回传监听", cx);
                                })),
                        ),
                )
            })
            .child(
                v_flex()
                    .id("transfers-scroll")
                    .flex_1()
                    .overflow_y_scroll()
                    .gap_1p5()
                    .when(items.is_empty(), |el| {
                        el.child(
                            div()
                                .p_3()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child("暂无传输任务。在 SFTP 面板上传/下载文件或文件夹后，将在此实时显示进度、速率并支持暂停、恢复与重试。"),
                        )
                    })
                    .children(items.into_iter().map(|it| {
                        let id = it.id;
                        let pct = (it.progress_ratio() * 100.0).round() as u32;
                        let speed_str = if it.speed_bps >= 1_048_576 {
                            format!("{:.1} MB/s", it.speed_bps as f64 / 1_048_576.0)
                        } else if it.speed_bps > 0 {
                            format!("{:.0} KB/s", it.speed_bps as f64 / 1024.0)
                        } else {
                            String::new()
                        };
                        let st_color = match it.status {
                            TransferStatus::Completed => theme.success,
                            TransferStatus::Failed => theme.danger,
                            TransferStatus::Running => theme.primary,
                            TransferStatus::Paused => theme.warning,
                            _ => theme.muted_foreground,
                        };
                        v_flex()
                            .p_2()
                            .gap_1()
                            .rounded(px(5.0))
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
                                            .truncate()
                                            .child(format!(
                                                "[{}] {}{}",
                                                it.direction.label(),
                                                it.label,
                                                if it.is_dir { "/" } else { "" }
                                            )),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(st_color)
                                            .child(format!("{} {pct}% {speed_str}", it.status.label())),
                                    ),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .h(px(4.0))
                                    .rounded(px(2.0))
                                    .bg(theme.secondary)
                                    .overflow_hidden()
                                    .child(
                                        div()
                                            .h_full()
                                            .w(gpui_kit::relative(it.progress_ratio().clamp(0.0, 1.0)))
                                            .bg(st_color),
                                    ),
                            )
                            .when_some(it.error.clone(), |el, err| {
                                el.child(div().text_xs().text_color(theme.danger).child(err))
                            })
                            .child(
                                h_flex()
                                    .gap_1()
                                    .when(it.status == TransferStatus::Running, |el| {
                                        el.child(
                                            Button::new(format!("tr-pause-{id}"))
                                                .outline()
                                                .xsmall()
                                                .label("暂停")
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.transfers.queue.pause(id);
                                                    cx.notify();
                                                })),
                                        )
                                    })
                                    .when(it.status == TransferStatus::Paused, |el| {
                                        el.child(
                                            Button::new(format!("tr-res-{id}"))
                                                .primary()
                                                .xsmall()
                                                .label("继续")
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.transfers.queue.resume(id);
                                                    cx.notify();
                                                })),
                                        )
                                    })
                                    .when(
                                        matches!(
                                            it.status,
                                            TransferStatus::Failed | TransferStatus::Cancelled
                                        ),
                                        |el| {
                                            el.child(
                                                Button::new(format!("tr-retry-{id}"))
                                                    .primary()
                                                    .xsmall()
                                                    .label("重试")
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        let rt = this.services.tokio.handle().clone();
                                                        this.transfers.queue.retry(&rt, id);
                                                        cx.notify();
                                                    })),
                                            )
                                        },
                                    )
                                    .when(
                                        matches!(
                                            it.status,
                                            TransferStatus::Queued
                                                | TransferStatus::Running
                                                | TransferStatus::Paused
                                        ),
                                        |el| {
                                            el.child(
                                                Button::new(format!("tr-can-{id}"))
                                                    .ghost()
                                                    .xsmall()
                                                    .label("取消")
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.transfers.queue.cancel(id);
                                                        cx.notify();
                                                    })),
                                            )
                                        },
                                    ),
                            )
                    })),
            )
            .into_any_element()
    }

    pub fn render_remote_preview_modal(&self, cx: &mut Context<Self>) -> gpui_kit::AnyElement {
        let Some(modal) = self.transfers.preview_modal.clone() else {
            return div().into_any_element();
        };
        let theme = cx.theme().clone();

        let body: gpui_kit::AnyElement = match &modal.content {
            PreviewContent::Markdown(md) => div()
                .id("prev-md-scroll")
                .flex_1()
                .p_4()
                .overflow_y_scroll()
                .child(TextView::markdown("remote-preview-md", md.clone()).selectable(true))
                .into_any_element(),
            PreviewContent::JsonPretty(txt) | PreviewContent::Text { text: txt, .. } => div()
                .id("prev-txt-scroll")
                .flex_1()
                .p_3()
                .overflow_y_scroll()
                .font_family(theme.mono_font_family.clone())
                .text_xs()
                .child(txt.clone())
                .into_any_element(),
            PreviewContent::CsvTable {
                headers,
                rows,
                truncated,
            } => v_flex()
                .id("prev-csv-scroll")
                .flex_1()
                .p_3()
                .gap_1()
                .overflow_y_scroll()
                .child(
                    h_flex()
                        .p_1p5()
                        .bg(theme.secondary)
                        .border_b_1()
                        .border_color(theme.border)
                        .gap_2()
                        .children(headers.iter().map(|h| {
                            div()
                                .flex_1()
                                .min_w(px(60.0))
                                .text_xs()
                                .font_semibold()
                                .truncate()
                                .child(h.clone())
                        })),
                )
                .children(rows.iter().take(120).map(|row| {
                    h_flex()
                        .p_1()
                        .border_b_1()
                        .border_color(theme.border.opacity(0.4))
                        .gap_2()
                        .children(row.iter().map(|cell| {
                            div()
                                .flex_1()
                                .min_w(px(60.0))
                                .text_xs()
                                .truncate()
                                .child(cell.clone())
                        }))
                }))
                .when(*truncated, |el| {
                    el.child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child("（表格已截断，仅预览前 120 行）"),
                    )
                })
                .into_any_element(),
            PreviewContent::Image {
                width,
                height,
                format,
                bytes,
            } => {
                let gpui_fmt = match format.to_ascii_lowercase().as_str() {
                    "png" => Some(GpuiImageFormat::Png),
                    "jpeg" | "jpg" => Some(GpuiImageFormat::Jpeg),
                    "webp" => Some(GpuiImageFormat::Webp),
                    "gif" => Some(GpuiImageFormat::Gif),
                    "bmp" => Some(GpuiImageFormat::Bmp),
                    "ico" => Some(GpuiImageFormat::Ico),
                    _ => None,
                };
                v_flex()
                    .flex_1()
                    .p_4()
                    .gap_2()
                    .items_center()
                    .justify_center()
                    .overflow_hidden()
                    .when_some(gpui_fmt, |el, fmt| {
                        let image = Arc::new(GpuiImage::from_bytes(fmt, bytes.clone()));
                        el.child(
                            img(image)
                                .max_w_full()
                                .max_h(px(400.0))
                                .object_fit(ObjectFit::Contain)
                                .rounded(px(4.0)),
                        )
                    })
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(format!(
                                "{format} · {width} × {height} px · {:.1} KB",
                                bytes.len() as f64 / 1024.0
                            )),
                    )
                    .into_any_element()
            }
            PreviewContent::Unsupported { reason } => div()
                .flex_1()
                .p_6()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child(reason.clone())
                .into_any_element(),
        };

        div()
            .id("remote-preview-backdrop")
            .absolute()
            .inset_0()
            .bg(gpui_kit::hsla(0.0, 0.0, 0.0, 0.55))
            .flex()
            .items_center()
            .justify_center()
            .p_6()
            .occlude()
            .child(
                v_flex()
                    .w(px(760.0))
                    .h(px(540.0))
                    .max_w_full()
                    .rounded(px(10.0))
                    .bg(theme.background)
                    .border_1()
                    .border_color(theme.border)
                    .overflow_hidden()
                    .child(
                        h_flex()
                            .h(px(36.0))
                            .px_3()
                            .bg(theme.secondary)
                            .border_b_1()
                            .border_color(theme.border)
                            .justify_between()
                            .items_center()
                            .child(
                                div()
                                    .text_xs()
                                    .font_semibold()
                                    .truncate()
                                    .child(format!("只读预览 · {} ({})", modal.title, modal.remote_path)),
                            )
                            .child(
                                Button::new("prev-modal-close")
                                    .ghost()
                                    .xsmall()
                                    .icon(IconName::X)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.transfers.preview_modal = None;
                                        cx.notify();
                                    })),
                            ),
                    )
                    .child(body),
            )
            .into_any_element()
    }

    // -------------------------------------------------------------------------
    // 3. Multi-Client Session Importer (Xshell / MobaXterm / WindTerm / ~/.ssh/config / ...)
    // -------------------------------------------------------------------------

    pub fn import_external_sessions_dialog(&mut self, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(
                "选择要导入的会话文件 (~/.ssh/config, .xsh, .mxtsessions, .sessions, .xml, .json)"
                    .into(),
            ),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = rx.await else { return };
            let Some(path) = paths.into_iter().next() else { return };
            let parsed = import_sessions_from_path(&path);
            let _ = this.update(cx, |ws, cx| match parsed {
                Ok(report) => {
                    let mut imported = 0usize;
                    for h in report.hosts {
                        if ws.services.db.upsert_ssh_host(&h).is_ok() {
                            imported += 1;
                        }
                    }
                    ws.ssh_hosts = ws.services.db.list_ssh_hosts(None, None).unwrap_or_default();
                    ws.set_status(
                        format!(
                            "已从 {} 导入 {imported} 台主机 (跳过 {})",
                            report.detected_format, report.skipped
                        ),
                        cx,
                    );
                }
                Err(e) => ws.set_status(format!("导入外部会话失败: {e}"), cx),
            });
        })
        .detach();
    }

    // -------------------------------------------------------------------------
    // 4. OTP, SSH Keygen, Autofill, Generic Cloud Sync & AI Settings Page
    // -------------------------------------------------------------------------

    pub fn export_diagnostics_dialog(&mut self, cx: &mut Context<Self>) {
        let settings = self.settings.clone();
        let panels = self.panels.len();
        let ssh_cnt = self.ssh_hosts.len();
        let tab_cnt = self.tabs.len();
        let last_status = self.status_message.to_string();
        let rx = cx.prompt_for_new_path(
            &self.services.downloads_dir,
            Some("bt-native-diagnostics.json.gz"),
        );
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(dest))) = rx.await else { return };
            let res = export_diagnostics_bundle(&dest, &settings, panels, ssh_cnt, tab_cnt, &last_status);
            let _ = this.update(cx, |ws, cx| match res {
                Ok(sz) => ws.set_status(format!("已导出脱敏诊断包 ({sz} B) -> {}", dest.display()), cx),
                Err(e) => ws.set_status(format!("导出诊断包失败: {e}"), cx),
            });
        })
        .detach();
    }

    pub fn render_vault_ai_settings_page(&self, cx: &mut Context<Self>) -> gpui_kit::AnyElement {
        let theme = cx.theme().clone();
        let otps = self.vault.otp_entries.clone();
        let af_rules = self.vault.autofill_rules.clone();
        let key_kind = self.vault.keygen_kind;
        let gen_kp = self.vault.generated_keypair.clone();
        let gsync_backend = self.vault.generic_sync.backend;
        let ai_provider = self.ai_notes.ai_config.provider;

        v_flex()
            .gap_4()
            // A. AI Assistant Provider Settings
            .child(
                v_flex()
                    .p_3()
                    .gap_2()
                    .rounded(theme.radius)
                    .bg(theme.secondary)
                    .border_1()
                    .border_color(theme.border)
                    .child(div().text_sm().font_semibold().child("AI 终端运维助手配置"))
                    .child(
                        h_flex().gap_1().flex_wrap().children(
                            [
                                AiProviderKind::OpenAiCompatible,
                                AiProviderKind::DeepSeek,
                                AiProviderKind::Anthropic,
                                AiProviderKind::Ollama,
                            ]
                            .into_iter()
                            .map(|p| {
                                Button::new(format!("ai-prov-{p:?}"))
                                    .xsmall()
                                    .when(ai_provider == p, |b| b.primary())
                                    .when(ai_provider != p, |b| b.outline())
                                    .label(p.label())
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.set_ai_provider_preset(p, window, cx);
                                    }))
                            }),
                        ),
                    )
                    .child(
                        h_flex()
                            .gap_1p5()
                            .child(div().flex_1().child(Input::new(&self.ai_notes.ai_url_input)))
                            .child(div().w(px(180.0)).child(Input::new(&self.ai_notes.ai_model_input))),
                    )
                    .child(
                        h_flex()
                            .gap_1p5()
                            .child(div().flex_1().child(Input::new(&self.ai_notes.ai_key_input).mask_toggle()))
                            .child(
                                Button::new("ai-cfg-save")
                                    .primary()
                                    .small()
                                    .label("保存 AI 配置")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.save_ai_config_action(cx);
                                    })),
                            ),
                    ),
            )
            // B. Built-in OTP Authenticator (TOTP / HOTP)
            .child(
                v_flex()
                    .p_3()
                    .gap_2()
                    .rounded(theme.radius)
                    .bg(theme.secondary)
                    .border_1()
                    .border_color(theme.border)
                    .child(div().text_sm().font_semibold().child(format!(
                        "内置 OTP 双因素验证器 (TOTP/HOTP · {})",
                        otps.len()
                    )))
                    .child(
                        h_flex()
                            .gap_1p5()
                            .child(div().flex_1().child(Input::new(&self.vault.otp_uri_input)))
                            .child(
                                Button::new("otp-import-uri")
                                    .outline()
                                    .small()
                                    .label("解析 otpauth://")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        let uri = this.vault.otp_uri_input.read(cx).value().trim().to_string();
                                        match parse_otpauth_uri(&uri) {
                                            Ok(entry) => {
                                                this.vault.otp_entries.push(entry);
                                                let _ = this.services.db.save_json_meta(
                                                    "otp_entries",
                                                    &this.vault.otp_entries,
                                                    true,
                                                );
                                                this.vault.otp_uri_input.update(cx, |s, cx| s.set_value("", window, cx));
                                                this.set_status("OTP 令牌已导入并加密保存", cx);
                                            }
                                            Err(e) => this.set_status(format!("解析 OTP URI 失败: {e}"), cx),
                                        }
                                    })),
                            ),
                    )
                    .child(
                        h_flex()
                            .gap_1p5()
                            .child(div().w(px(170.0)).child(Input::new(&self.vault.otp_label_input)))
                            .child(div().flex_1().child(Input::new(&self.vault.otp_secret_input).mask_toggle()))
                            .child(
                                Button::new("otp-add-manual")
                                    .primary()
                                    .small()
                                    .icon(IconName::Plus)
                                    .label("添加 TOTP")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        let label = this.vault.otp_label_input.read(cx).value().trim().to_string();
                                        let secret = this.vault.otp_secret_input.read(cx).value().trim().to_string();
                                        let entry = OtpEntry {
                                            id: Uuid::new_v4().simple().to_string(),
                                            label: if label.is_empty() { "TOTP".into() } else { label },
                                            issuer: "BT-Native".into(),
                                            secret,
                                            kind: OtpKind::Totp,
                                            algorithm: OtpAlgorithm::Sha1,
                                            digits: 6,
                                            period: 30,
                                            counter: 0,
                                            bound_ssh_id: None,
                                        };
                                        match entry.generate_now() {
                                            Ok(_) => {
                                                this.vault.otp_entries.push(entry);
                                                let _ = this.services.db.save_json_meta(
                                                    "otp_entries",
                                                    &this.vault.otp_entries,
                                                    true,
                                                );
                                                this.vault.otp_label_input.update(cx, |s, cx| s.set_value("", window, cx));
                                                this.vault.otp_secret_input.update(cx, |s, cx| s.set_value("", window, cx));
                                                this.set_status("TOTP 令牌已添加", cx);
                                            }
                                            Err(e) => this.set_status(format!("无效 Base32 Secret: {e}"), cx),
                                        }
                                    })),
                            ),
                    )
                    .children({
                        let linux_hosts: Vec<(i64, String)> = self
                            .ssh_hosts
                            .iter()
                            .filter(|h| !h.os_type.eq_ignore_ascii_case("windows"))
                            .map(|h| (h.ssh_id, h.title.clone()))
                            .collect();
                        otps.into_iter().map(|entry| {
                        let oid = entry.id.clone();
                        let oid_bind = entry.id.clone();
                        let oid_del = entry.id.clone();
                        let (code, rem) = entry
                            .generate_now()
                            .unwrap_or_else(|_| ("------".into(), 0));
                        let code_copy = code.clone();
                        let bound_label = entry
                            .bound_ssh_id
                            .and_then(|bid| linux_hosts.iter().find(|(id, _)| *id == bid))
                            .map(|(_, t)| format!("自动填码: {t}"))
                            .unwrap_or_else(|| "绑定主机: 无".into());
                        let hosts_cycle = linux_hosts.clone();
                        h_flex()
                            .p_2()
                            .rounded(px(4.0))
                            .bg(theme.background)
                            .border_1()
                            .border_color(theme.border)
                            .justify_between()
                            .items_center()
                            .child(
                                v_flex()
                                    .gap_0p5()
                                    .child(div().text_xs().font_semibold().child(format!(
                                        "{} ({})",
                                        entry.label, entry.issuer
                                    )))
                                    .child(
                                        div()
                                            .font_family(theme.mono_font_family.clone())
                                            .text_sm()
                                            .font_bold()
                                            .text_color(theme.primary)
                                            .child(format!("{code}  ({rem}s)")),
                                    ),
                            )
                            .child(
                                h_flex()
                                    .gap_1()
                                    .child(
                                        Button::new(format!("otp-bind-{oid_bind}"))
                                            .outline()
                                            .xsmall()
                                            .label(bound_label)
                                            .tooltip("点击轮换绑定目标 SSH 主机，SSH 登录二次验证将自动填充此 OTP 码")
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                if let Some(e) = this
                                                    .vault
                                                    .otp_entries
                                                    .iter_mut()
                                                    .find(|x| x.id == oid_bind)
                                                {
                                                    if hosts_cycle.is_empty() {
                                                        e.bound_ssh_id = None;
                                                    } else {
                                                        let next = match e.bound_ssh_id {
                                                            None => Some(hosts_cycle[0].0),
                                                            Some(cur) => {
                                                                let pos = hosts_cycle
                                                                    .iter()
                                                                    .position(|(id, _)| *id == cur);
                                                                match pos {
                                                                    Some(i) if i + 1 < hosts_cycle.len() => {
                                                                        Some(hosts_cycle[i + 1].0)
                                                                    }
                                                                    _ => None,
                                                                }
                                                            }
                                                        };
                                                        e.bound_ssh_id = next;
                                                    }
                                                }
                                                let _ = this.services.db.save_json_meta(
                                                    "otp_entries",
                                                    &this.vault.otp_entries,
                                                    true,
                                                );
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        Button::new(format!("otp-cp-{oid}"))
                                            .outline()
                                            .xsmall()
                                            .icon(IconName::Copy)
                                            .label("复制")
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                cx.write_to_clipboard(ClipboardItem::new_string(
                                                    code_copy.clone(),
                                                ));
                                                this.set_status("已复制 OTP 验证码", cx);
                                            })),
                                    )
                                    .child(
                                        Button::new(format!("otp-del-{oid_del}"))
                                            .ghost()
                                            .xsmall()
                                            .icon(IconName::Trash)
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.vault
                                                    .otp_entries
                                                    .retain(|e| e.id != oid_del);
                                                let _ = this.services.db.save_json_meta(
                                                    "otp_entries",
                                                    &this.vault.otp_entries,
                                                    true,
                                                );
                                                cx.notify();
                                            })),
                                    ),
                            )
                        })
                        .collect::<Vec<_>>()
                    }),
            )
            // C. In-App SSH Keypair Generator + Deploy to Active Host
            .child(
                v_flex()
                    .p_3()
                    .gap_2()
                    .rounded(theme.radius)
                    .bg(theme.secondary)
                    .border_1()
                    .border_color(theme.border)
                    .child(div().text_sm().font_semibold().child("SSH 密钥对生成器 & 一键部署公钥"))
                    .child(
                        h_flex()
                            .gap_1p5()
                            .items_center()
                            .children(
                                [SshKeyKind::Ed25519, SshKeyKind::EcdsaP256, SshKeyKind::Rsa]
                                    .into_iter()
                                    .map(|k| {
                                        Button::new(format!("kg-kind-{k:?}"))
                                            .xsmall()
                                            .when(key_kind == k, |b| b.primary())
                                            .when(key_kind != k, |b| b.outline())
                                            .label(k.label())
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.vault.keygen_kind = k;
                                                cx.notify();
                                            }))
                                    }),
                            )
                            .child(div().w(px(150.0)).child(Input::new(&self.vault.keygen_comment_input)))
                            .child(div().w(px(140.0)).child(Input::new(&self.vault.keygen_pass_input).mask_toggle()))
                            .child(
                                Button::new("kg-gen-btn")
                                    .primary()
                                    .small()
                                    .label("生成密钥对")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        let comment = this.vault.keygen_comment_input.read(cx).value().to_string();
                                        let pass = this.vault.keygen_pass_input.read(cx).value().to_string();
                                        match generate_ssh_keypair(this.vault.keygen_kind, &comment, &pass) {
                                            Ok(kp) => {
                                                this.vault.generated_keypair = Some(kp);
                                                this.set_status("已生成新的 OpenSSH 密钥对", cx);
                                            }
                                            Err(e) => this.set_status(format!("生成密钥失败: {e}"), cx),
                                        }
                                    })),
                            ),
                    )
                    .when_some(gen_kp, |el, kp| {
                        let pub_cp = kp.public_openssh.clone();
                        let priv_cp = kp.private_openssh.clone();
                        let pub_deploy = kp.public_openssh.clone();
                        el.child(
                            v_flex()
                                .p_2()
                                .gap_1()
                                .rounded(px(5.0))
                                .bg(theme.background)
                                .border_1()
                                .border_color(theme.border)
                                .child(
                                    div()
                                        .font_family(theme.mono_font_family.clone())
                                        .text_xs()
                                        .text_color(theme.info)
                                        .child(format!("指纹: {} ({})", kp.fingerprint_sha256, kp.algorithm)),
                                )
                                .child(
                                    div()
                                        .font_family(theme.mono_font_family.clone())
                                        .text_xs()
                                        .truncate()
                                        .child(kp.public_openssh),
                                )
                                .child(
                                    h_flex()
                                        .gap_1p5()
                                        .child(
                                            Button::new("kg-cp-pub")
                                                .outline()
                                                .xsmall()
                                                .label("复制公钥")
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    cx.write_to_clipboard(ClipboardItem::new_string(pub_cp.clone()));
                                                    this.set_status("已复制 OpenSSH 公钥", cx);
                                                })),
                                        )
                                        .child(
                                            Button::new("kg-cp-priv")
                                                .outline()
                                                .xsmall()
                                                .label("复制私钥")
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    cx.write_to_clipboard(ClipboardItem::new_string(priv_cp.clone()));
                                                    this.set_status("已复制 OpenSSH 私钥 PEM", cx);
                                                })),
                                        )
                                        .child(
                                            Button::new("kg-deploy-active")
                                                .primary()
                                                .xsmall()
                                                .label("一键部署到当前活跃 SSH 主机")
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    let ssh = this.active_tab_id.and_then(|id| this.active_ssh_client_of(id));
                                                    let Some(ssh) = ssh else {
                                                        this.set_status("请先打开并连接一个 SSH 终端", cx);
                                                        return;
                                                    };
                                                    let pk = pub_deploy.clone();
                                                    let tokio = this.services.tokio.clone();
                                                    cx.spawn(async move |this, cx| {
                                                        let res = tokio
                                                            .spawn(async move { deploy_public_key_to_host(&ssh, &pk).await })
                                                            .await
                                                            .unwrap_or_else(|e| Err(bt_core::BtError::Ssh(e.to_string())));
                                                        let _ = this.update(cx, |ws, cx| match res {
                                                            Ok(msg) => ws.set_status(msg, cx),
                                                            Err(e) => ws.set_status(format!("部署公钥失败: {e}"), cx),
                                                        });
                                                    })
                                                    .detach();
                                                })),
                                        ),
                                ),
                        )
                    }),
            )
            // D. Generic Encrypted Cloud Sync (WebDAV / S3 / GitHub Gist)
            .child(
                v_flex()
                    .p_3()
                    .gap_2()
                    .rounded(theme.radius)
                    .bg(theme.secondary)
                    .border_1()
                    .border_color(theme.border)
                    .child(div().text_sm().font_semibold().child("通用端到端加密云同步 (WebDAV / S3 / GitHub Gist)"))
                    .child(
                        h_flex().gap_1().children(
                            [
                                GenericSyncBackend::WebDav,
                                GenericSyncBackend::S3Compatible,
                                GenericSyncBackend::GitHubGist,
                            ]
                            .into_iter()
                            .map(|b| {
                                Button::new(format!("gs-bk-{b:?}"))
                                    .xsmall()
                                    .when(gsync_backend == b, |btn| btn.primary())
                                    .when(gsync_backend != b, |btn| btn.outline())
                                    .label(b.label())
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.vault.generic_sync.backend = b;
                                        cx.notify();
                                    }))
                            }),
                        ),
                    )
                    .child(Input::new(&self.vault.gsync_url_input))
                    .child(
                        h_flex()
                            .gap_1p5()
                            .child(div().w(px(140.0)).child(Input::new(&self.vault.gsync_user_input)))
                            .child(div().flex_1().child(Input::new(&self.vault.gsync_token_input).mask_toggle()))
                            .child(div().w(px(180.0)).child(Input::new(&self.vault.gsync_pass_input).mask_toggle())),
                    )
                    .child(
                        h_flex()
                            .gap_1p5()
                            .child(
                                Button::new("gs-push-btn")
                                    .primary()
                                    .small()
                                    .icon(IconName::Upload)
                                    .label("加密推送快照")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.vault.generic_sync.endpoint_url = this.vault.gsync_url_input.read(cx).value().trim().to_string();
                                        this.vault.generic_sync.username = this.vault.gsync_user_input.read(cx).value().trim().to_string();
                                        this.vault.generic_sync.secret_token = this.vault.gsync_token_input.read(cx).value().trim().to_string();
                                        this.vault.generic_sync.encryption_passphrase = this.vault.gsync_pass_input.read(cx).value().to_string();
                                        let _ = this.services.db.save_json_meta("generic_sync_config", &this.vault.generic_sync, true);
                                        let blob = match build_encrypted_portable_snapshot(&this.services.db, &this.vault.generic_sync.encryption_passphrase) {
                                            Ok(b) => b,
                                            Err(e) => {
                                                this.set_status(format!("构建加密快照失败: {e}"), cx);
                                                return;
                                            }
                                        };
                                        let cfg = this.vault.generic_sync.clone();
                                        let tokio = this.services.tokio.clone();
                                        cx.spawn(async move |this, cx| {
                                            let res = tokio
                                                .spawn(async move { push_generic_cloud_sync(&cfg, &blob).await })
                                                .await
                                                .unwrap_or_else(|e| Err(bt_core::BtError::PanelApi(e.to_string())));
                                            let _ = this.update(cx, |ws, cx| match res {
                                                Ok(msg) => ws.set_status(msg, cx),
                                                Err(e) => ws.set_status(format!("云推送失败: {e}"), cx),
                                            });
                                        })
                                        .detach();
                                    })),
                            )
                            .child(
                                Button::new("gs-pull-btn")
                                    .outline()
                                    .small()
                                    .icon(IconName::Download)
                                    .label("拉取并解密恢复")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.vault.generic_sync.endpoint_url = this.vault.gsync_url_input.read(cx).value().trim().to_string();
                                        this.vault.generic_sync.username = this.vault.gsync_user_input.read(cx).value().trim().to_string();
                                        this.vault.generic_sync.secret_token = this.vault.gsync_token_input.read(cx).value().trim().to_string();
                                        this.vault.generic_sync.encryption_passphrase = this.vault.gsync_pass_input.read(cx).value().to_string();
                                        let _ = this.services.db.save_json_meta("generic_sync_config", &this.vault.generic_sync, true);
                                        let cfg = this.vault.generic_sync.clone();
                                        let services = this.services.clone();
                                        cx.spawn(async move |this, cx| {
                                            let tokio = services.tokio.clone();
                                            let pass = cfg.encryption_passphrase.clone();
                                            let res = tokio
                                                .spawn(async move {
                                                    let blob = pull_generic_cloud_sync(&cfg).await?;
                                                    restore_encrypted_portable_snapshot(&services.db, &blob, &pass)
                                                })
                                                .await
                                                .unwrap_or_else(|e| Err(bt_core::BtError::PanelApi(e.to_string())));
                                            let _ = this.update(cx, |ws, cx| match res {
                                                Ok((p, h)) => {
                                                    ws.reload_all_inventories(cx);
                                                    ws.set_status(format!("通用云同步恢复成功: 面板 +{p}, SSH 主机 +{h}"), cx);
                                                }
                                                Err(e) => ws.set_status(format!("云拉取恢复失败: {e}"), cx),
                                            });
                                        })
                                        .detach();
                                    })),
                            )
                            .child(
                                Button::new("ext-imp-sessions")
                                    .outline()
                                    .small()
                                    .icon(IconName::Upload)
                                    .label("从 Xshell / Moba / WindTerm / ssh_config 导入")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.import_external_sessions_dialog(cx);
                                    })),
                            ),
                    ),
            )
            // E. Credential Regex Auto-Fill Rules
            .child(
                v_flex()
                    .p_3()
                    .gap_2()
                    .rounded(theme.radius)
                    .bg(theme.secondary)
                    .border_1()
                    .border_color(theme.border)
                    .child(div().text_sm().font_semibold().child(format!(
                        "凭据正则自动填充规则 ({})",
                        af_rules.len()
                    )))
                    .child(
                        h_flex()
                            .gap_1p5()
                            .child(div().w(px(130.0)).child(Input::new(&self.vault.af_name_input)))
                            .child(div().flex_1().child(Input::new(&self.vault.af_regex_input)))
                            .child(div().w(px(150.0)).child(Input::new(&self.vault.af_secret_input).mask_toggle()))
                            .child(
                                Button::new("af-add-btn")
                                    .primary()
                                    .small()
                                    .icon(IconName::Plus)
                                    .label("添加")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        let name = this.vault.af_name_input.read(cx).value().trim().to_string();
                                        let pat = this.vault.af_regex_input.read(cx).value().trim().to_string();
                                        let sec = this.vault.af_secret_input.read(cx).value().to_string();
                                        if pat.is_empty() || sec.is_empty() {
                                            this.set_status("匹配正则与自动填充内容均不能为空", cx);
                                            return;
                                        }
                                        if let Err(e) = regex::Regex::new(&pat) {
                                            this.set_status(format!("无效正则: {e}"), cx);
                                            return;
                                        }
                                        this.vault.autofill_rules.push(CredentialAutofillRule {
                                            id: Uuid::new_v4().simple().to_string(),
                                            name: if name.is_empty() { "自动填充".into() } else { name },
                                            prompt_regex: pat,
                                            secret_value: sec,
                                            append_enter: true,
                                            enabled: true,
                                        });
                                        let _ = this.services.db.save_json_meta(
                                            "credential_autofill_rules",
                                            &this.vault.autofill_rules,
                                            true,
                                        );
                                        this.vault.af_name_input.update(cx, |s, cx| s.set_value("", window, cx));
                                        this.vault.af_secret_input.update(cx, |s, cx| s.set_value("", window, cx));
                                        this.set_status("凭据自动填充规则已保存", cx);
                                    })),
                            ),
                    )
                    .children(af_rules.into_iter().map(|r| {
                        let rid = r.id.clone();
                        h_flex()
                            .p_1p5()
                            .rounded(px(4.0))
                            .bg(theme.background)
                            .border_1()
                            .border_color(theme.border)
                            .justify_between()
                            .items_center()
                            .child(
                                div()
                                    .font_family(theme.mono_font_family.clone())
                                    .text_xs()
                                    .child(format!("{}  /{}/", r.name, r.prompt_regex)),
                            )
                            .child(
                                Button::new(format!("af-del-{rid}"))
                                    .ghost()
                                    .xsmall()
                                    .icon(IconName::Trash)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.vault.autofill_rules.retain(|x| x.id != rid);
                                        let _ = this.services.db.save_json_meta(
                                            "credential_autofill_rules",
                                            &this.vault.autofill_rules,
                                            true,
                                        );
                                        cx.notify();
                                    })),
                            )
                    })),
            )
            .into_any_element()
    }
}
