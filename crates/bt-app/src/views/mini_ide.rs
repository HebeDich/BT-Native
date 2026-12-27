//! OxideTerm Mini IDE (`IDE(mini)`) — Full Native GPUI Remote Project Workbench.
//!
//! Migrated from `oxideterm-gpui-ide` & `oxideterm-ide-core`:
//! - Resizable nested remote project file tree with Git status indicators (`M`/`A`/`?`)
//! - Multi-tab syntax-highlighted code editor (`syntect`), pin tabs, dirty indicator, auto-save, word wrap
//! - Native Markdown preview (`源码` / `预览` / `分栏`) via `gpui-kit` `TextView::markdown`
//! - Quick Open (`Ctrl+P`) fuzzy file finder & Project-Wide Search (`Ctrl+Shift+F`) via SSH `rg`/`grep` + SFTP fallback
//! - Remote Folder Picker, Tree Upload/Download/New/Rename/Delete, Save Conflict detection, Dirty Close guard
//! - Bottom Status Bar with Git branch, cursor `Ln/Col`, 11-encoding picker (Reopen / Save As), and LF/CRLF/CR picker

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use bt_core::{
    IdeSearchMatch, IdeSearchQuery, LineEnding, ProjectFileIndex, RemoteDirEntry,
    SUPPORTED_FILE_ENCODINGS, SshClient, TextFileFormat, decode_text_bytes,
    detect_remote_git_branch, detect_remote_git_status, encode_text_bytes,
    index_remote_project_files, search_remote_project,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme as _, Sizable as _, StyledExt as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{Editor, EditorState, Input, Position},
    text::TextView,
    v_flex,
};
use gpui_kit::prelude::*;
use gpui_kit::{
    ClipboardItem, Context, InteractiveElement, IntoElement, MouseButton, ParentElement,
    PathPromptOptions, SharedString, StatefulInteractiveElement, Styled, Window, div, px, rgb,
};
use uuid::Uuid;

use crate::state::{
    ActivitySection, IdeDeleteConfirm, IdeDirtyCloseConfirm, IdeEncodingMenuMode,
    IdeFolderPickerState, IdeOpenFile, IdeSaveConflict, IdeTabContextMenu, IdeTreeContextMenu,
    IdeTreeInlineAction, MarkdownViewMode, MiniIdeTab, WorkspaceTab, detect_language_from_path,
};
use crate::workspace::MainWorkspace;

impl MainWorkspace {
    /// Opens an OxideTerm Mini IDE tab for `ssh_id`, optionally reusing an existing `SshClient` & `SftpClient`.
    pub fn open_mini_ide_for_host(
        &mut self,
        ssh_id: i64,
        initial_root: Option<String>,
        origin_terminal_tab_id: Option<Uuid>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(host) = self.ssh_hosts.iter().find(|h| h.ssh_id == ssh_id).cloned() else {
            return;
        };

        // Try reusing an already connected SSH/SFTP handle for this host (OxideTerm "Connect once, reuse everywhere")
        let reused = origin_terminal_tab_id
            .and_then(|tid| {
                self.tabs.iter().find_map(|t| match t {
                    WorkspaceTab::Terminal(tt) if tt.id == tid => tt.active_pane().and_then(|p| {
                        Some((p.ssh_client.clone()?, p.sftp.clone()?))
                    }),
                    _ => None,
                })
            })
            .or_else(|| {
                self.tabs.iter().find_map(|t| match t {
                    WorkspaceTab::Terminal(tt) => tt.panes.iter().find_map(|p| {
                        if p.ssh_id == ssh_id {
                            Some((p.ssh_client.clone()?, p.sftp.clone()?))
                        } else {
                            None
                        }
                    }),
                    WorkspaceTab::MiniIde(m) if m.ssh_id == ssh_id => {
                        Some((m.ssh_client.clone()?, m.sftp.clone()?))
                    }
                    _ => None,
                })
            });

        let ide_id = Uuid::new_v4();
        let host_label: SharedString =
            format!("{}@{}:{}", host.username, host.host, host.port).into();
        let root_initial = initial_root
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "/".to_string());

        let tab = MiniIdeTab {
            id: ide_id,
            ssh_id,
            title: format!("IDE · {}", host.title).into(),
            host_label,
            ssh_client: reused.as_ref().map(|(c, _)| c.clone()),
            sftp: reused.as_ref().map(|(_, s)| s.clone()),
            origin_terminal_tab_id,
            root_path: root_initial.clone(),
            git_branch: None,
            git_status: HashMap::new(),
            tree_width: 268.0,
            expanded_dirs: HashSet::from([root_initial.clone()]),
            dir_cache: HashMap::new(),
            loading_dirs: HashSet::new(),
            selected_tree_path: None,
            connecting: true,
            connected: reused.is_some(),
            error_msg: None,
            status_msg: "正在加载远程项目...".into(),
            open_files: Vec::new(),
            active_file_id: None,
            quick_open_open: false,
            file_index: ProjectFileIndex::new(&root_initial),
            indexing_files: false,
            quick_open_selected: 0,
            search_open: false,
            search_case_sensitive: false,
            search_regex: false,
            search_searching: false,
            search_results: Vec::new(),
            search_truncated: false,
            goto_line_open: false,
            folder_picker: None,
            tree_inline_action: None,
            tree_context_menu: None,
            tab_context_menu: None,
            encoding_menu: None,
            eol_menu_open: false,
            save_conflict: None,
            dirty_close_confirm: None,
            delete_confirm: None,
            transfer_status: None,
        };

        self.tabs.push(WorkspaceTab::MiniIde(tab));
        self.active_tab_id = Some(ide_id);
        self.active_section = ActivitySection::Terminals;
        self.hide_inactive_webviews(cx);
        self.set_status(format!("正在打开 Mini IDE: {} ({root_initial})", host.title), cx);

        let services = self.services.clone();
        let show_hidden = self.settings.ide_show_hidden_files;
        let requested_root = root_initial;
        let jump_chain = self.resolve_jump_chain_for(host.ssh_id);
        let connect_opts = self.build_ssh_connect_options(&host);
        let _ = window;

        cx.spawn(async move |this, cx| {
            let tokio = services.tokio.clone();
            let res = tokio
                .spawn(async move {
                    let (ssh, sftp) = match reused {
                        Some(pair) => pair,
                        None => {
                            let proxy = services.db.get_proxy(host.proxy_id).ok().flatten();
                            let client = Arc::new(
                                SshClient::connect_with_options(
                                    &host,
                                    proxy.as_ref(),
                                    &jump_chain,
                                    connect_opts,
                                )
                                .await?,
                            );
                            let sftp = client.open_sftp().await?;
                            (client, sftp)
                        }
                    };

                    // Resolve `$HOME` when opened with default `/` and user is non-root or home exists
                    let resolved_root = if requested_root == "/" {
                        let (out, _, _) = ssh.exec("pwd").await.unwrap_or_default();
                        let p = out.trim();
                        if p.starts_with('/') && !p.is_empty() {
                            p.to_string()
                        } else {
                            "/".to_string()
                        }
                    } else {
                        requested_root
                    };

                    let entries = sftp.list_dir(&resolved_root).await?;
                    let git_branch = detect_remote_git_branch(&ssh, &resolved_root).await;
                    let git_status = detect_remote_git_status(&ssh, &resolved_root).await;
                    let indexed_files = index_remote_project_files(
                        Some(&ssh),
                        &sftp,
                        &resolved_root,
                        show_hidden,
                        2000,
                    )
                    .await;

                    Ok::<_, bt_core::BtError>((
                        ssh,
                        sftp,
                        resolved_root,
                        entries,
                        git_branch,
                        git_status,
                        indexed_files,
                    ))
                })
                .await
                .unwrap_or_else(|e| Err(bt_core::BtError::Ssh(e.to_string())));

            let _ = this.update(cx, |ws, cx| {
                if let Some(WorkspaceTab::MiniIde(ide)) =
                    ws.tabs.iter_mut().find(|t| t.id() == ide_id)
                {
                    ide.connecting = false;
                    match res {
                        Ok((ssh, sftp, root, entries, branch, git_stat, files)) => {
                            ide.ssh_client = Some(ssh);
                            ide.sftp = Some(sftp);
                            ide.root_path = root.clone();
                            ide.connected = true;
                            ide.error_msg = None;
                            ide.git_branch = branch;
                            ide.git_status = git_stat;
                            ide.expanded_dirs.clear();
                            ide.expanded_dirs.insert(root.clone());
                            ide.dir_cache.clear();
                            ide.dir_cache.insert(root.clone(), entries);
                            ide.file_index = ProjectFileIndex::new(&root);
                            ide.file_index.set_files(files);
                            ide.status_msg = format!("SFTP 就绪 · {}", ide.project_name());
                        }
                        Err(e) => {
                            ide.connected = false;
                            ide.error_msg = Some(format!("Mini IDE 连接失败: {e}"));
                            ide.status_msg = "连接失败".into();
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Converts/opens the currently active SSH terminal into OxideTerm Mini IDE using its CWD.
    pub fn convert_terminal_to_mini_ide(
        &mut self,
        term_tab_id: Uuid,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let info = self.tabs.iter().find_map(|t| match t {
            WorkspaceTab::Terminal(tt) if tt.id == term_tab_id => {
                let p = tt.active_pane()?;
                let cwd = p.view.read(cx).emulator().last_cwd();
                let root = if !cwd.is_empty() {
                    cwd
                } else if !p.sftp_path.is_empty() {
                    p.sftp_path.clone()
                } else {
                    "/".into()
                };
                Some((p.ssh_id, root))
            }
            _ => None,
        });
        let Some((ssh_id, root)) = info else {
            self.set_status("请先打开并连接到一台 Linux SSH 主机终端", cx);
            return;
        };
        self.open_mini_ide_for_host(ssh_id, Some(root), Some(term_tab_id), window, cx);
    }

    pub fn ide_refresh_tree(&mut self, ide_id: Uuid, cx: &mut Context<Self>) {
        let (ssh, sftp, root, expanded) = match self.tabs.iter().find(|t| t.id() == ide_id) {
            Some(WorkspaceTab::MiniIde(ide)) => (
                ide.ssh_client.clone(),
                ide.sftp.clone(),
                ide.root_path.clone(),
                ide.expanded_dirs.iter().cloned().collect::<Vec<_>>(),
            ),
            _ => return,
        };
        let Some(sftp) = sftp else { return };
        let show_hidden = self.settings.ide_show_hidden_files;
        let tokio = self.services.tokio.clone();
        cx.spawn(async move |this, cx| {
            let res = tokio
                .spawn(async move {
                    let mut cache = HashMap::new();
                    for dir in expanded {
                        if let Ok(list) = sftp.list_dir(&dir).await {
                            cache.insert(dir, list);
                        }
                    }
                    let (branch, git_stat) = match ssh.as_ref() {
                        Some(c) => (
                            detect_remote_git_branch(c, &root).await,
                            detect_remote_git_status(c, &root).await,
                        ),
                        None => (None, HashMap::new()),
                    };
                    let files = index_remote_project_files(
                        ssh.as_deref(),
                        &sftp,
                        &root,
                        show_hidden,
                        2000,
                    )
                    .await;
                    (cache, branch, git_stat, files)
                })
                .await;

            if let Ok((cache, branch, git_stat, files)) = res {
                let _ = this.update(cx, |ws, cx| {
                    if let Some(WorkspaceTab::MiniIde(ide)) =
                        ws.tabs.iter_mut().find(|t| t.id() == ide_id)
                    {
                        for (k, v) in cache {
                            ide.dir_cache.insert(k, v);
                        }
                        ide.git_branch = branch;
                        ide.git_status = git_stat;
                        ide.file_index.set_files(files);
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub fn ide_toggle_dir(&mut self, ide_id: Uuid, dir_path: String, cx: &mut Context<Self>) {
        let needs_load = if let Some(WorkspaceTab::MiniIde(ide)) =
            self.tabs.iter_mut().find(|t| t.id() == ide_id)
        {
            if ide.expanded_dirs.contains(&dir_path) {
                ide.expanded_dirs.remove(&dir_path);
                false
            } else {
                ide.expanded_dirs.insert(dir_path.clone());
                if !ide.dir_cache.contains_key(&dir_path) {
                    ide.loading_dirs.insert(dir_path.clone());
                    true
                } else {
                    false
                }
            }
        } else {
            return;
        };
        cx.notify();

        if !needs_load {
            return;
        }
        let sftp = self.tabs.iter().find_map(|t| match t {
            WorkspaceTab::MiniIde(ide) if ide.id == ide_id => ide.sftp.clone(),
            _ => None,
        });
        let Some(sftp) = sftp else { return };
        let tokio = self.services.tokio.clone();
        cx.spawn(async move |this, cx| {
            let p = dir_path.clone();
            let res = tokio.spawn(async move { sftp.list_dir(&p).await }).await;
            let _ = this.update(cx, |ws, cx| {
                if let Some(WorkspaceTab::MiniIde(ide)) =
                    ws.tabs.iter_mut().find(|t| t.id() == ide_id)
                {
                    ide.loading_dirs.remove(&dir_path);
                    if let Ok(Ok(entries)) = res {
                        ide.dir_cache.insert(dir_path, entries);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn ide_switch_root_folder(&mut self, ide_id: Uuid, new_root: String, cx: &mut Context<Self>) {
        let clean = if new_root.trim().is_empty() {
            "/".to_string()
        } else {
            new_root.trim().to_string()
        };
        let (ssh, sftp) = match self.tabs.iter_mut().find(|t| t.id() == ide_id) {
            Some(WorkspaceTab::MiniIde(ide)) => {
                ide.folder_picker = None;
                ide.root_path = clean.clone();
                ide.expanded_dirs.clear();
                ide.expanded_dirs.insert(clean.clone());
                ide.dir_cache.clear();
                ide.file_index = ProjectFileIndex::new(&clean);
                ide.status_msg = format!("已切换目录: {clean}");
                (ide.ssh_client.clone(), ide.sftp.clone())
            }
            _ => return,
        };
        cx.notify();
        let Some(sftp) = sftp else { return };
        let show_hidden = self.settings.ide_show_hidden_files;
        let tokio = self.services.tokio.clone();
        cx.spawn(async move |this, cx| {
            let root = clean.clone();
            let res = tokio
                .spawn(async move {
                    let entries = sftp.list_dir(&root).await?;
                    let (branch, git_stat) = match ssh.as_ref() {
                        Some(c) => (
                            detect_remote_git_branch(c, &root).await,
                            detect_remote_git_status(c, &root).await,
                        ),
                        None => (None, HashMap::new()),
                    };
                    let files = index_remote_project_files(
                        ssh.as_deref(),
                        &sftp,
                        &root,
                        show_hidden,
                        2000,
                    )
                    .await;
                    Ok::<_, bt_core::BtError>((entries, branch, git_stat, files))
                })
                .await
                .unwrap_or_else(|e| Err(bt_core::BtError::Sftp(e.to_string())));

            let _ = this.update(cx, |ws, cx| {
                if let Some(WorkspaceTab::MiniIde(ide)) =
                    ws.tabs.iter_mut().find(|t| t.id() == ide_id)
                {
                    match res {
                        Ok((entries, branch, git_stat, files)) => {
                            ide.dir_cache.insert(clean, entries);
                            ide.git_branch = branch;
                            ide.git_status = git_stat;
                            ide.file_index.set_files(files);
                            ide.status_msg = format!("SFTP 就绪 · {}", ide.project_name());
                        }
                        Err(e) => {
                            ide.status_msg = format!("读取目录失败: {e}");
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn ide_open_folder_picker(
        &mut self,
        ide_id: Uuid,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let cur = match self.tabs.iter().find(|t| t.id() == ide_id) {
            Some(WorkspaceTab::MiniIde(ide)) => ide.root_path.clone(),
            _ => return,
        };
        self.ide_folder_path_input
            .update(cx, |s, cx| s.set_value(cur.clone(), window, cx));
        self.ide_folder_picker_load(ide_id, cur, cx);
    }

    pub fn ide_folder_picker_load(&mut self, ide_id: Uuid, path: String, cx: &mut Context<Self>) {
        let sftp = match self.tabs.iter_mut().find(|t| t.id() == ide_id) {
            Some(WorkspaceTab::MiniIde(ide)) => {
                ide.folder_picker = Some(IdeFolderPickerState {
                    current_path: path.clone(),
                    entries: Vec::new(),
                    loading: true,
                    error: None,
                });
                ide.sftp.clone()
            }
            _ => return,
        };
        cx.notify();
        let Some(sftp) = sftp else { return };
        let tokio = self.services.tokio.clone();
        cx.spawn(async move |this, cx| {
            let p = path.clone();
            let res = tokio
                .spawn(async move {
                    let entries = sftp.list_dir(&p).await?;
                    Ok::<_, bt_core::BtError>(
                        entries.into_iter().filter(|e| e.is_dir).collect::<Vec<_>>(),
                    )
                })
                .await
                .unwrap_or_else(|e| Err(bt_core::BtError::Sftp(e.to_string())));

            let _ = this.update(cx, |ws, cx| {
                if let Some(WorkspaceTab::MiniIde(ide)) =
                    ws.tabs.iter_mut().find(|t| t.id() == ide_id)
                {
                    if let Some(fp) = ide.folder_picker.as_mut() {
                        fp.loading = false;
                        match res {
                            Ok(dirs) => {
                                fp.entries = dirs;
                                fp.error = None;
                            }
                            Err(e) => fp.error = Some(e.to_string()),
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Opens a remote file inside `MiniIdeTab` (or activates its existing tab) with optional line/col jump.
    pub fn ide_open_file(
        &mut self,
        ide_id: Uuid,
        remote_path: String,
        jump_to: Option<(u32, u32)>,
        override_encoding: Option<&'static str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Trigger auto-save on previous active tab if enabled
        if self.settings.ide_auto_save {
            if let Some(prev_id) = self.tabs.iter().find_map(|t| match t {
                WorkspaceTab::MiniIde(ide) if ide.id == ide_id => ide.active_file_id,
                _ => None,
            }) {
                let is_dirty = self.tabs.iter().any(|t| match t {
                    WorkspaceTab::MiniIde(ide) if ide.id == ide_id => ide
                        .open_files
                        .iter()
                        .any(|f| f.id == prev_id && f.is_dirty(cx)),
                    _ => false,
                });
                if is_dirty {
                    self.ide_save_file(ide_id, prev_id, false, cx);
                }
            }
        }

        // Check if already open (when not forcing reopen with another encoding)
        if override_encoding.is_none() {
            let existing = self.tabs.iter_mut().find_map(|t| match t {
                WorkspaceTab::MiniIde(ide) if ide.id == ide_id => {
                    ide.quick_open_open = false;
                    let f = ide.open_files.iter().find(|f| f.remote_path == remote_path)?;
                    let fid = f.id;
                    let ed = f.editor.clone();
                    ide.active_file_id = Some(fid);
                    Some((fid, ed))
                }
                _ => None,
            });
            if let Some((_fid, ed)) = existing {
                if let Some((line, col)) = jump_to {
                    let pos = Position::new(line.saturating_sub(1), col.saturating_sub(1));
                    ed.update(cx, |s, cx| {
                        s.set_cursor_position(pos, window, cx);
                        s.focus(window, cx);
                    });
                } else {
                    ed.update(cx, |s, cx| s.focus(window, cx));
                }
                cx.notify();
                return;
            }
        }

        let sftp = match self.tabs.iter().find(|t| t.id() == ide_id) {
            Some(WorkspaceTab::MiniIde(ide)) => ide.sftp.clone(),
            _ => return,
        };
        let Some(sftp) = sftp else { return };

        let lang = detect_language_from_path(&remote_path);
        let filename = remote_path
            .rsplit('/')
            .next()
            .unwrap_or(&remote_path)
            .to_string();
        let word_wrap = self.settings.ide_word_wrap;

        // Reuse existing tab ID if reopening with a different encoding
        let (file_id, editor_state) = if override_encoding.is_some() {
            match self.tabs.iter_mut().find_map(|t| match t {
                WorkspaceTab::MiniIde(ide) if ide.id == ide_id => {
                    let f = ide
                        .open_files
                        .iter_mut()
                        .find(|f| f.remote_path == remote_path)?;
                    f.loading = true;
                    f.error_msg = None;
                    Some((f.id, f.editor.clone()))
                }
                _ => None,
            }) {
                Some(pair) => pair,
                None => return,
            }
        } else {
            let fid = Uuid::new_v4();
            let ed = cx.new(|cx| {
                EditorState::new(window, cx)
                    .language(lang)
                    .line_number(true)
                    .searchable(true)
                    .soft_wrap(word_wrap)
                    .default_value("Loading...")
            });
            if let Some(WorkspaceTab::MiniIde(ide)) =
                self.tabs.iter_mut().find(|t| t.id() == ide_id)
            {
                ide.quick_open_open = false;
                ide.open_files.push(IdeOpenFile {
                    id: fid,
                    remote_path: remote_path.clone(),
                    filename,
                    language: lang,
                    editor: ed.clone(),
                    saved_text: String::new(),
                    saved_mtime: 0,
                    format: TextFileFormat::default(),
                    pinned: false,
                    loading: true,
                    saving: false,
                    error_msg: None,
                    markdown_mode: MarkdownViewMode::Source,
                });
                ide.active_file_id = Some(fid);
            }
            (fid, ed)
        };
        cx.notify();

        let tokio = self.services.tokio.clone();
        let window_handle = window.window_handle();
        let path_clone = remote_path.clone();

        cx.spawn(async move |this, cx| {
            let res = tokio
                .spawn(async move {
                    let stat = sftp.stat(&path_clone).await.ok();
                    let mtime = stat.map(|s| s.modified_at).unwrap_or(0);
                    let bytes = sftp.read_file_bytes(&path_clone).await?;
                    let (text, fmt) = decode_text_bytes(&bytes, override_encoding)?;
                    Ok::<_, bt_core::BtError>((text, fmt, mtime))
                })
                .await
                .unwrap_or_else(|e| Err(bt_core::BtError::Sftp(e.to_string())));

            let _ = window_handle.update(cx, |_, window, cx| {
                let _ = this.update(cx, |ws, cx| {
                    match res {
                        Ok((content, fmt, mtime)) => {
                            editor_state.update(cx, |ed, cx| {
                                ed.set_value(content.clone(), window, cx);
                                if let Some((line, col)) = jump_to {
                                    ed.set_cursor_position(
                                        Position::new(line.saturating_sub(1), col.saturating_sub(1)),
                                        window,
                                        cx,
                                    );
                                }
                                ed.focus(window, cx);
                            });
                            if let Some(WorkspaceTab::MiniIde(ide)) =
                                ws.tabs.iter_mut().find(|t| t.id() == ide_id)
                            {
                                if let Some(f) = ide.open_files.iter_mut().find(|f| f.id == file_id)
                                {
                                    f.saved_text = content;
                                    f.saved_mtime = mtime;
                                    f.format = fmt;
                                    f.loading = false;
                                    f.error_msg = None;
                                }
                            }
                        }
                        Err(e) => {
                            if let Some(WorkspaceTab::MiniIde(ide)) =
                                ws.tabs.iter_mut().find(|t| t.id() == ide_id)
                            {
                                if let Some(f) = ide.open_files.iter_mut().find(|f| f.id == file_id)
                                {
                                    f.loading = false;
                                    f.error_msg = Some(e.to_string());
                                }
                            }
                        }
                    }
                    cx.notify();
                });
            });
        })
        .detach();
    }

    /// Saves an open Mini IDE file back to the remote host, with remote `mtime` conflict detection.
    pub fn ide_save_file(
        &mut self,
        ide_id: Uuid,
        file_id: Uuid,
        force_overwrite: bool,
        cx: &mut Context<Self>,
    ) {
        let (sftp, path, text, format, expected_mtime) =
            match self.tabs.iter_mut().find(|t| t.id() == ide_id) {
                Some(WorkspaceTab::MiniIde(ide)) => {
                    let Some(sftp) = ide.sftp.clone() else {
                        return;
                    };
                    let Some(f) = ide.open_files.iter_mut().find(|f| f.id == file_id) else {
                        return;
                    };
                    if f.loading || f.saving {
                        return;
                    }
                    f.saving = true;
                    let content = f.editor.read(cx).value().to_string();
                    (
                        sftp,
                        f.remote_path.clone(),
                        content,
                        f.format.clone(),
                        f.saved_mtime,
                    )
                }
                _ => return,
            };
        cx.notify();

        let tokio = self.services.tokio.clone();
        cx.spawn(async move |this, cx| {
            let p_clone = path.clone();
            let text_clone = text.clone();
            let res = tokio
                .spawn(async move {
                    if !force_overwrite && expected_mtime > 0 {
                        if let Ok(st) = sftp.stat(&p_clone).await {
                            if st.modified_at > expected_mtime {
                                return Ok(Err(st.modified_at));
                            }
                        }
                    }
                    let encoded = encode_text_bytes(&text_clone, &format);
                    sftp.write_file_bytes(&p_clone, &encoded).await?;
                    let new_mtime = sftp
                        .stat(&p_clone)
                        .await
                        .map(|s| s.modified_at)
                        .unwrap_or(expected_mtime);
                    Ok::<_, bt_core::BtError>(Ok(new_mtime))
                })
                .await
                .unwrap_or_else(|e| Err(bt_core::BtError::Sftp(e.to_string())));

            let _ = this.update(cx, |ws, cx| {
                let mut toast: Option<String> = None;
                if let Some(WorkspaceTab::MiniIde(ide)) =
                    ws.tabs.iter_mut().find(|t| t.id() == ide_id)
                {
                    if let Some(f) = ide.open_files.iter_mut().find(|f| f.id == file_id) {
                        f.saving = false;
                        match res {
                            Ok(Ok(new_mtime)) => {
                                f.saved_text = text;
                                f.saved_mtime = new_mtime;
                                ide.save_conflict = None;
                                ide.status_msg = format!(
                                    "已保存 {} · {}",
                                    f.filename,
                                    chrono::Local::now().format("%H:%M:%S")
                                );
                                toast = Some(format!("Mini IDE 已保存: {path}"));
                            }
                            Ok(Err(remote_mtime)) => {
                                ide.save_conflict = Some(IdeSaveConflict {
                                    file_id,
                                    remote_path: path.clone(),
                                    local_mtime: expected_mtime,
                                    remote_mtime,
                                });
                                toast = Some("检测到远端文件已变更，请处理保存冲突".into());
                            }
                            Err(e) => {
                                ide.status_msg = format!("保存失败: {e}");
                                toast = Some(format!("Mini IDE 保存失败: {e}"));
                            }
                        }
                    }
                }
                if let Some(m) = toast {
                    ws.set_status(m, cx);
                } else {
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn ide_request_close_files(
        &mut self,
        ide_id: Uuid,
        file_ids: Vec<Uuid>,
        return_to_terminal: bool,
        cx: &mut Context<Self>,
    ) {
        let dirty: Vec<Uuid> = match self.tabs.iter().find(|t| t.id() == ide_id) {
            Some(WorkspaceTab::MiniIde(ide)) => file_ids
                .iter()
                .copied()
                .filter(|fid| {
                    ide.open_files
                        .iter()
                        .any(|f| f.id == *fid && f.is_dirty(cx))
                })
                .collect(),
            _ => return,
        };

        if !dirty.is_empty() {
            if let Some(WorkspaceTab::MiniIde(ide)) =
                self.tabs.iter_mut().find(|t| t.id() == ide_id)
            {
                ide.dirty_close_confirm = Some(IdeDirtyCloseConfirm {
                    file_ids,
                    return_to_terminal,
                });
            }
            cx.notify();
            return;
        }

        self.ide_force_close_files(ide_id, &file_ids, return_to_terminal, cx);
    }

    pub fn ide_force_close_files(
        &mut self,
        ide_id: Uuid,
        file_ids: &[Uuid],
        return_to_terminal: bool,
        cx: &mut Context<Self>,
    ) {
        let return_target = if let Some(WorkspaceTab::MiniIde(ide)) =
            self.tabs.iter_mut().find(|t| t.id() == ide_id)
        {
            ide.dirty_close_confirm = None;
            ide.open_files.retain(|f| !file_ids.contains(&f.id));
            if ide
                .active_file_id
                .is_some_and(|aid| !ide.open_files.iter().any(|f| f.id == aid))
            {
                ide.active_file_id = ide.open_files.last().map(|f| f.id);
            }
            if return_to_terminal {
                ide.origin_terminal_tab_id
            } else {
                None
            }
        } else {
            None
        };

        if return_to_terminal {
            self.close_tab(ide_id, cx);
            if let Some(tid) = return_target {
                if self.tabs.iter().any(|t| t.id() == tid) {
                    self.active_tab_id = Some(tid);
                    self.active_section = ActivitySection::Terminals;
                }
            }
        }
        cx.notify();
    }

    pub fn ide_run_project_search(&mut self, ide_id: Uuid, cx: &mut Context<Self>) {
        let pattern = self.ide_search_input.read(cx).value().trim().to_string();
        if pattern.is_empty() {
            return;
        }
        let (ssh, sftp, root, case_sensitive, regex_mode) =
            match self.tabs.iter_mut().find(|t| t.id() == ide_id) {
                Some(WorkspaceTab::MiniIde(ide)) => {
                    ide.search_searching = true;
                    ide.search_results.clear();
                    (
                        ide.ssh_client.clone(),
                        ide.sftp.clone(),
                        ide.root_path.clone(),
                        ide.search_case_sensitive,
                        ide.search_regex,
                    )
                }
                _ => return,
            };
        cx.notify();
        let Some(sftp) = sftp else { return };
        let include_hidden = self.settings.ide_show_hidden_files;
        let query = IdeSearchQuery {
            root_path: root,
            pattern,
            regex: regex_mode,
            case_sensitive,
            include_hidden,
            include_globs: Vec::new(),
            exclude_globs: Vec::new(),
            max_results: 200,
        };
        let tokio = self.services.tokio.clone();
        cx.spawn(async move |this, cx| {
            let res = tokio
                .spawn(async move { search_remote_project(ssh.as_deref(), &sftp, &query).await })
                .await
                .unwrap_or_else(|e| Err(bt_core::BtError::Ssh(e.to_string())));

            let _ = this.update(cx, |ws, cx| {
                if let Some(WorkspaceTab::MiniIde(ide)) =
                    ws.tabs.iter_mut().find(|t| t.id() == ide_id)
                {
                    ide.search_searching = false;
                    match res {
                        Ok((hits, truncated)) => {
                            ide.search_results = hits;
                            ide.search_truncated = truncated;
                        }
                        Err(e) => {
                            ide.status_msg = format!("项目搜索失败: {e}");
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn ide_submit_tree_inline_action(
        &mut self,
        ide_id: Uuid,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let name = self.ide_tree_name_input.read(cx).value().trim().to_string();
        if name.is_empty() {
            return;
        }
        let (action, sftp) = match self.tabs.iter_mut().find(|t| t.id() == ide_id) {
            Some(WorkspaceTab::MiniIde(ide)) => (ide.tree_inline_action.take(), ide.sftp.clone()),
            _ => return,
        };
        let (Some(action), Some(sftp)) = (action, sftp) else {
            return;
        };
        self.ide_tree_name_input
            .update(cx, |s, cx| s.set_value("", window, cx));

        let tokio = self.services.tokio.clone();
        let win_h = window.window_handle();
        cx.spawn(async move |this, cx| {
            let open_after = match &action {
                IdeTreeInlineAction::NewFile { parent_dir } => {
                    Some(format!("{}/{}", parent_dir.trim_end_matches('/'), name))
                }
                _ => None,
            };
            let res = tokio
                .spawn(async move {
                    match action {
                        IdeTreeInlineAction::NewFile { parent_dir } => {
                            let target = format!("{}/{}", parent_dir.trim_end_matches('/'), name);
                            sftp.touch(&target).await
                        }
                        IdeTreeInlineAction::NewFolder { parent_dir } => {
                            let target = format!("{}/{}", parent_dir.trim_end_matches('/'), name);
                            sftp.create_dir(&target).await
                        }
                        IdeTreeInlineAction::Rename { old_path, .. } => {
                            let parent = old_path
                                .rsplit_once('/')
                                .map(|(p, _)| p)
                                .unwrap_or("");
                            let new_path = format!("{parent}/{name}");
                            sftp.rename(&old_path, &new_path).await
                        }
                    }
                })
                .await
                .unwrap_or_else(|e| Err(bt_core::BtError::Sftp(e.to_string())));

            let _ = win_h.update(cx, |_, window, cx| {
                let _ = this.update(cx, |ws, cx| match res {
                    Ok(_) => {
                        ws.ide_refresh_tree(ide_id, cx);
                        if let Some(p) = open_after {
                            ws.ide_open_file(ide_id, p, None, None, window, cx);
                        }
                        ws.set_status("Mini IDE 文件操作已完成", cx);
                    }
                    Err(e) => ws.set_status(format!("Mini IDE 文件操作失败: {e}"), cx),
                });
            });
        })
        .detach();
    }

    pub fn ide_tree_upload_file(&mut self, ide_id: Uuid, target_dir: String, cx: &mut Context<Self>) {
        let sftp = self.tabs.iter().find_map(|t| match t {
            WorkspaceTab::MiniIde(ide) if ide.id == ide_id => ide.sftp.clone(),
            _ => None,
        });
        let Some(sftp) = sftp else { return };
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("选择要上传到 Mini IDE 目录的文件".into()),
        });
        let tokio = self.services.tokio.clone();
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = rx.await else { return };
            let Some(local_path) = paths.into_iter().next() else { return };
            let fname = local_path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| "uploaded_file".into());
            let remote_dest = format!("{}/{}", target_dir.trim_end_matches('/'), fname);

            let _ = this.update(cx, |ws, cx| {
                if let Some(WorkspaceTab::MiniIde(ide)) =
                    ws.tabs.iter_mut().find(|t| t.id() == ide_id)
                {
                    ide.transfer_status = Some(format!("正在上传 {fname}..."));
                }
                cx.notify();
            });

            let res = tokio
                .spawn(async move { sftp.upload_file(&local_path, &remote_dest).await })
                .await
                .unwrap_or_else(|e| Err(bt_core::BtError::Sftp(e.to_string())));

            let _ = this.update(cx, |ws, cx| {
                if let Some(WorkspaceTab::MiniIde(ide)) =
                    ws.tabs.iter_mut().find(|t| t.id() == ide_id)
                {
                    ide.transfer_status = None;
                }
                match res {
                    Ok(sz) => {
                        ws.ide_refresh_tree(ide_id, cx);
                        ws.set_status(format!("已上传 {fname} ({sz} B)"), cx);
                    }
                    Err(e) => ws.set_status(format!("上传失败: {e}"), cx),
                }
            });
        })
        .detach();
    }

    pub fn ide_tree_download_file(&mut self, ide_id: Uuid, remote_path: String, cx: &mut Context<Self>) {
        let sftp = self.tabs.iter().find_map(|t| match t {
            WorkspaceTab::MiniIde(ide) if ide.id == ide_id => ide.sftp.clone(),
            _ => None,
        });
        let Some(sftp) = sftp else { return };
        let fname = remote_path
            .rsplit('/')
            .next()
            .unwrap_or("download.txt")
            .to_string();
        let rx = cx.prompt_for_new_path(&self.services.downloads_dir, Some(&fname));
        let tokio = self.services.tokio.clone();
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(dest))) = rx.await else { return };
            let _ = this.update(cx, |ws, cx| {
                if let Some(WorkspaceTab::MiniIde(ide)) =
                    ws.tabs.iter_mut().find(|t| t.id() == ide_id)
                {
                    ide.transfer_status = Some(format!("正在下载 {fname}..."));
                }
                cx.notify();
            });
            let rp = remote_path.clone();
            let res = tokio
                .spawn(async move { sftp.download_file(&rp, &dest).await })
                .await
                .unwrap_or_else(|e| Err(bt_core::BtError::Sftp(e.to_string())));

            let _ = this.update(cx, |ws, cx| {
                if let Some(WorkspaceTab::MiniIde(ide)) =
                    ws.tabs.iter_mut().find(|t| t.id() == ide_id)
                {
                    ide.transfer_status = None;
                }
                match res {
                    Ok(sz) => ws.set_status(format!("已下载 {fname} ({sz} B)"), cx),
                    Err(e) => ws.set_status(format!("下载失败: {e}"), cx),
                }
            });
        })
        .detach();
    }

    pub fn ide_confirm_delete_entry(&mut self, ide_id: Uuid, cx: &mut Context<Self>) {
        let (target, sftp) = match self.tabs.iter_mut().find(|t| t.id() == ide_id) {
            Some(WorkspaceTab::MiniIde(ide)) => (ide.delete_confirm.take(), ide.sftp.clone()),
            _ => return,
        };
        let (Some(del), Some(sftp)) = (target, sftp) else {
            return;
        };
        let tokio = self.services.tokio.clone();
        cx.spawn(async move |this, cx| {
            let path = del.path.clone();
            let res = tokio
                .spawn(async move {
                    if del.is_dir {
                        sftp.remove_dir(&path).await
                    } else {
                        sftp.remove_file(&path).await
                    }
                })
                .await
                .unwrap_or_else(|e| Err(bt_core::BtError::Sftp(e.to_string())));

            let _ = this.update(cx, |ws, cx| match res {
                Ok(_) => {
                    if let Some(WorkspaceTab::MiniIde(ide)) =
                        ws.tabs.iter_mut().find(|t| t.id() == ide_id)
                    {
                        ide.open_files.retain(|f| f.remote_path != del.path);
                        if ide
                            .active_file_id
                            .is_some_and(|aid| !ide.open_files.iter().any(|f| f.id == aid))
                        {
                            ide.active_file_id = ide.open_files.last().map(|f| f.id);
                        }
                    }
                    ws.ide_refresh_tree(ide_id, cx);
                    ws.set_status(format!("已删除: {}", del.name), cx);
                }
                Err(e) => ws.set_status(format!("删除失败: {e}"), cx),
            });
        })
        .detach();
    }

    // -------------------------------------------------------------------------
    // OxideTerm Mini IDE Main Renderer (matching `docs/screenshots/miniIDE/miniide.png`)
    // -------------------------------------------------------------------------

    pub fn render_mini_ide_stage(
        &mut self,
        ide_id: Uuid,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        let theme = cx.theme().clone();
        let Some(WorkspaceTab::MiniIde(ide)) = self.tabs.iter().find(|t| t.id() == ide_id) else {
            return div().size_full().into_any_element();
        };

        let origin_term = ide.origin_terminal_tab_id;
        let root_path = ide.root_path.clone();
        let connecting = ide.connecting;
        let error_msg = ide.error_msg.clone();
        let quick_open = ide.quick_open_open;
        let search_open = ide.search_open;
        let folder_picker = ide.folder_picker.clone();
        let tree_ctx = ide.tree_context_menu.clone();
        let tab_ctx = ide.tab_context_menu.clone();
        let enc_menu = ide.encoding_menu;
        let eol_menu = ide.eol_menu_open;
        let save_conflict = ide.save_conflict.clone();
        let dirty_confirm = ide.dirty_close_confirm.clone();
        let del_confirm = ide.delete_confirm.clone();

        let body = if connecting {
            v_flex()
                .flex_1()
                .size_full()
                .items_center()
                .justify_center()
                .gap_2()
                .child(div().text_sm().font_semibold().child("正在加载远程项目工作区..."))
                .child(
                    div()
                        .font_family(theme.mono_font_family.clone())
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(root_path.clone()),
                )
                .into_any_element()
        } else if let Some(err) = error_msg {
            v_flex()
                .flex_1()
                .size_full()
                .items_center()
                .justify_center()
                .gap_3()
                .child(div().text_sm().font_semibold().text_color(theme.danger).child(err))
                .child(
                    Button::new(format!("ide-retry-{ide_id}"))
                        .outline()
                        .small()
                        .icon(IconName::RefreshCw)
                        .label("重试连接")
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.ide_refresh_tree(ide_id, cx);
                        })),
                )
                .into_any_element()
        } else {
            v_flex()
                .flex_1()
                .size_full()
                .min_h(px(0.0))
                .overflow_hidden()
                .child(
                    h_flex()
                        .flex_1()
                        .w_full()
                        .min_h(px(0.0))
                        .overflow_hidden()
                        .child(self.render_ide_tree_panel(ide_id, cx))
                        .when(search_open, |row| {
                            row.child(self.render_ide_project_search_panel(ide_id, cx))
                        })
                        .child(self.render_ide_editor_area(ide_id, cx)),
                )
                .child(self.render_ide_status_bar(ide_id, cx))
                .into_any_element()
        };

        let mut root = v_flex()
            .id(format!("mini-ide-root-{ide_id}"))
            .relative()
            .size_full()
            .bg(theme.background)
            .overflow_hidden()
            .when(origin_term.is_some(), |el| {
                el.child(
                    h_flex()
                        .h(px(34.0))
                        .px_3()
                        .bg(theme.sidebar)
                        .border_b_1()
                        .border_color(theme.border)
                        .justify_between()
                        .items_center()
                        .child(
                            h_flex()
                                .gap_2()
                                .items_center()
                                .child(div().text_color(theme.primary).child(IconName::Code))
                                .child(
                                    div()
                                        .font_family(theme.mono_font_family.clone())
                                        .text_xs()
                                        .text_color(theme.foreground)
                                        .child(root_path.clone()),
                                ),
                        )
                        .child(
                            Button::new(format!("ide-return-term-{ide_id}"))
                                .outline()
                                .xsmall()
                                .icon(IconName::Terminal)
                                .label("返回终端")
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let all_ids: Vec<Uuid> = this
                                        .tabs
                                        .iter()
                                        .find_map(|t| match t {
                                            WorkspaceTab::MiniIde(ide) if ide.id == ide_id => {
                                                Some(ide.open_files.iter().map(|f| f.id).collect())
                                            }
                                            _ => None,
                                        })
                                        .unwrap_or_default();
                                    this.ide_request_close_files(ide_id, all_ids, true, cx);
                                })),
                        ),
                )
            })
            .child(body);

        if quick_open {
            root = root.child(self.render_ide_quick_open_modal(ide_id, cx));
        }
        if let Some(fp) = folder_picker {
            root = root.child(self.render_ide_folder_picker_modal(ide_id, fp, cx));
        }
        if let Some(menu) = tree_ctx {
            root = root.child(self.render_ide_tree_context_menu(ide_id, menu, window, cx));
        }
        if let Some(menu) = tab_ctx {
            root = root.child(self.render_ide_tab_context_menu(ide_id, menu, window, cx));
        }
        if let Some(mode) = enc_menu {
            root = root.child(self.render_ide_encoding_popup(ide_id, mode, cx));
        }
        if eol_menu {
            root = root.child(self.render_ide_eol_popup(ide_id, cx));
        }
        if let Some(conflict) = save_conflict {
            root = root.child(self.render_ide_save_conflict_modal(ide_id, conflict, cx));
        }
        if let Some(dc) = dirty_confirm {
            root = root.child(self.render_ide_dirty_close_modal(ide_id, dc, cx));
        }
        if let Some(del) = del_confirm {
            root = root.child(self.render_ide_delete_confirm_modal(ide_id, del, cx));
        }

        root.into_any_element()
    }

    fn render_ide_tree_panel(&self, ide_id: Uuid, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let Some(WorkspaceTab::MiniIde(ide)) = self.tabs.iter().find(|t| t.id() == ide_id) else {
            return div().into_any_element();
        };

        let width = ide.tree_width.clamp(200.0, 480.0);
        let project_name = ide.project_name();
        let root_path = ide.root_path.clone();
        let root_for_nf = root_path.clone();
        let root_for_nd = root_path.clone();
        let show_hidden = self.settings.ide_show_hidden_files;
        let inline_action = ide.tree_inline_action.clone();
        let selected_path = ide.selected_tree_path.clone();
        let git_status = ide.git_status.clone();

        // Flatten expanded tree rows
        let mut flat_rows: Vec<(RemoteDirEntry, usize, bool)> = Vec::new();
        fn walk_tree(
            dir: &str,
            depth: usize,
            ide: &MiniIdeTab,
            show_hidden: bool,
            out: &mut Vec<(RemoteDirEntry, usize, bool)>,
        ) {
            let Some(entries) = ide.dir_cache.get(dir) else {
                return;
            };
            for e in entries {
                if !show_hidden && e.name.starts_with('.') {
                    continue;
                }
                let expanded = e.is_dir && ide.expanded_dirs.contains(&e.full_path);
                out.push((e.clone(), depth, expanded));
                if expanded {
                    walk_tree(&e.full_path, depth + 1, ide, show_hidden, out);
                }
            }
        }
        walk_tree(&root_path, 0, ide, show_hidden, &mut flat_rows);

        v_flex()
            .w(px(width))
            .h_full()
            .flex_shrink_0()
            .bg(theme.sidebar)
            .border_r_1()
            .border_color(theme.border)
            // Aligned 36px project header (matches OxideTerm miniide.png)
            .child(
                h_flex()
                    .h(px(36.0))
                    .px_2p5()
                    .gap_1()
                    .border_b_1()
                    .border_color(theme.border)
                    .justify_between()
                    .items_center()
                    .child(
                        h_flex()
                            .flex_1()
                            .min_w(px(0.0))
                            .gap_1p5()
                            .items_center()
                            .child(div().text_color(theme.info).child(IconName::FolderOpen))
                            .child(
                                div()
                                    .text_xs()
                                    .font_semibold()
                                    .text_color(theme.foreground)
                                    .truncate()
                                    .child(project_name),
                            ),
                    )
                    .child(
                        h_flex()
                            .flex_shrink_0()
                            .gap_0p5()
                            .items_center()
                            .child(
                                Button::new(format!("ide-qo-{ide_id}"))
                                    .ghost()
                                    .xsmall()
                                    .icon(IconName::ListFilter)
                                    .tooltip("按名称快速打开文件 (Ctrl+P)")
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        if let Some(WorkspaceTab::MiniIde(m)) =
                                            this.tabs.iter_mut().find(|t| t.id() == ide_id)
                                        {
                                            m.quick_open_open = true;
                                            m.quick_open_selected = 0;
                                        }
                                        this.ide_quick_open_input
                                            .update(cx, |s, cx| {
                                                s.set_value("", window, cx);
                                                s.focus(window, cx);
                                            });
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new(format!("ide-srch-{ide_id}"))
                                    .ghost()
                                    .xsmall()
                                    .icon(IconName::Search)
                                    .tooltip("在项目中搜索文本 (Ctrl+Shift+F)")
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        let opened = if let Some(WorkspaceTab::MiniIde(m)) =
                                            this.tabs.iter_mut().find(|t| t.id() == ide_id)
                                        {
                                            m.search_open = !m.search_open;
                                            m.search_open
                                        } else {
                                            false
                                        };
                                        if opened {
                                            this.ide_search_input
                                                .update(cx, |s, cx| s.focus(window, cx));
                                        }
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new(format!("ide-nf-{ide_id}"))
                                    .ghost()
                                    .xsmall()
                                    .icon(IconName::FilePlus)
                                    .tooltip("新建文件")
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        if let Some(WorkspaceTab::MiniIde(m)) =
                                            this.tabs.iter_mut().find(|t| t.id() == ide_id)
                                        {
                                            m.tree_inline_action = Some(IdeTreeInlineAction::NewFile {
                                                parent_dir: root_for_nf.clone(),
                                            });
                                        }
                                        this.ide_tree_name_input
                                            .update(cx, |s, cx| {
                                                s.set_value("", window, cx);
                                                s.focus(window, cx);
                                            });
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new(format!("ide-nd-{ide_id}"))
                                    .ghost()
                                    .xsmall()
                                    .icon(IconName::FolderPlus)
                                    .tooltip("新建目录")
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        if let Some(WorkspaceTab::MiniIde(m)) =
                                            this.tabs.iter_mut().find(|t| t.id() == ide_id)
                                        {
                                            m.tree_inline_action =
                                                Some(IdeTreeInlineAction::NewFolder {
                                                    parent_dir: root_for_nd.clone(),
                                                });
                                        }
                                        this.ide_tree_name_input
                                            .update(cx, |s, cx| {
                                                s.set_value("", window, cx);
                                                s.focus(window, cx);
                                            });
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new(format!("ide-chd-{ide_id}"))
                                    .ghost()
                                    .xsmall()
                                    .icon(IconName::FolderOpen)
                                    .tooltip("切换远程项目目录")
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.ide_open_folder_picker(ide_id, window, cx);
                                    })),
                            )
                            .child(
                                Button::new(format!("ide-ref-{ide_id}"))
                                    .ghost()
                                    .xsmall()
                                    .icon(IconName::RefreshCw)
                                    .tooltip("刷新目录树与 Git 状态")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.ide_refresh_tree(ide_id, cx);
                                    })),
                            ),
                    ),
            )
            // Inline New File / New Folder / Rename prompt
            .when_some(inline_action, |el, action| {
                let title = match &action {
                    IdeTreeInlineAction::NewFile { .. } => "新建文件",
                    IdeTreeInlineAction::NewFolder { .. } => "新建目录",
                    IdeTreeInlineAction::Rename { .. } => "重命名",
                };
                el.child(
                    v_flex()
                        .p_2()
                        .gap_1()
                        .bg(theme.secondary)
                        .border_b_1()
                        .border_color(theme.border)
                        .child(div().text_xs().font_semibold().child(title))
                        .child(
                            h_flex()
                                .gap_1()
                                .child(div().flex_1().child(Input::new(&self.ide_tree_name_input)))
                                .child(
                                    Button::new(format!("ide-inl-ok-{ide_id}"))
                                        .primary()
                                        .xsmall()
                                        .icon(IconName::Check)
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.ide_submit_tree_inline_action(ide_id, window, cx);
                                        })),
                                )
                                .child(
                                    Button::new(format!("ide-inl-no-{ide_id}"))
                                        .ghost()
                                        .xsmall()
                                        .icon(IconName::X)
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            if let Some(WorkspaceTab::MiniIde(m)) =
                                                this.tabs.iter_mut().find(|t| t.id() == ide_id)
                                            {
                                                m.tree_inline_action = None;
                                            }
                                            cx.notify();
                                        })),
                                ),
                        ),
                )
            })
            // Tree rows
            .child(
                div()
                    .id(format!("ide-tree-scroll-{ide_id}"))
                    .flex_1()
                    .overflow_y_scroll()
                    .py_1()
                    .child(if flat_rows.is_empty() {
                        div()
                            .p_4()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child("目录为空或正在加载...")
                            .into_any_element()
                    } else {
                        v_flex()
                            .children(flat_rows.into_iter().enumerate().map(|(i, (entry, depth, expanded))| {
                                let full_path = entry.full_path.clone();
                                let path_ctx = entry.full_path.clone();
                                let name_ctx = entry.name.clone();
                                let is_dir = entry.is_dir;
                                let is_sel = selected_path.as_deref() == Some(full_path.as_str());
                                let git_ch = git_status.get(&full_path).copied();
                                let indent_px = 8.0 + (depth as f32) * 14.0;
                                let (badge_txt, badge_hex) = file_extension_badge(&entry.name);

                                h_flex()
                                    .id(format!("ide-tr-{ide_id}-{i}"))
                                    .h(px(24.0))
                                    .pl(px(indent_px))
                                    .pr_2()
                                    .gap_1p5()
                                    .items_center()
                                    .justify_between()
                                    .bg(if is_sel {
                                        theme.list_active
                                    } else {
                                        theme.sidebar
                                    })
                                    .hover(|s| s.bg(theme.list_hover))
                                    .cursor_pointer()
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(move |this, _, window, cx| {
                                            if let Some(WorkspaceTab::MiniIde(m)) =
                                                this.tabs.iter_mut().find(|t| t.id() == ide_id)
                                            {
                                                m.selected_tree_path = Some(full_path.clone());
                                                m.tree_context_menu = None;
                                            }
                                            if is_dir {
                                                this.ide_toggle_dir(ide_id, full_path.clone(), cx);
                                            } else {
                                                this.ide_open_file(
                                                    ide_id,
                                                    full_path.clone(),
                                                    None,
                                                    None,
                                                    window,
                                                    cx,
                                                );
                                            }
                                        }),
                                    )
                                    .on_mouse_down(
                                        MouseButton::Right,
                                        cx.listener(move |this, ev: &gpui_kit::MouseDownEvent, _, cx| {
                                            if let Some(WorkspaceTab::MiniIde(m)) =
                                                this.tabs.iter_mut().find(|t| t.id() == ide_id)
                                            {
                                                m.selected_tree_path = Some(path_ctx.clone());
                                                m.tree_context_menu = Some(IdeTreeContextMenu {
                                                    path: path_ctx.clone(),
                                                    is_dir,
                                                    name: name_ctx.clone(),
                                                    x: f32::from(ev.position.x),
                                                    y: f32::from(ev.position.y),
                                                });
                                            }
                                            cx.stop_propagation();
                                            cx.notify();
                                        }),
                                    )
                                    .child(
                                        h_flex()
                                            .flex_1()
                                            .min_w(px(0.0))
                                            .gap_1()
                                            .items_center()
                                            .child(if is_dir {
                                                div()
                                                    .w(px(14.0))
                                                    .text_color(theme.muted_foreground)
                                                    .child(if expanded {
                                                        IconName::ChevronDown
                                                    } else {
                                                        IconName::ChevronRight
                                                    })
                                                    .into_any_element()
                                            } else {
                                                div().w(px(14.0)).into_any_element()
                                            })
                                            .child(if is_dir {
                                                div()
                                                    .text_color(theme.info)
                                                    .child(if expanded {
                                                        IconName::FolderOpen
                                                    } else {
                                                        IconName::Folder
                                                    })
                                                    .into_any_element()
                                            } else {
                                                div()
                                                    .w(px(16.0))
                                                    .font_family(theme.mono_font_family.clone())
                                                    .text_xs()
                                                    .font_bold()
                                                    .text_color(rgb(badge_hex))
                                                    .child(badge_txt)
                                                    .into_any_element()
                                            })
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w(px(0.0))
                                                    .text_xs()
                                                    .text_color(if git_ch == Some('M') {
                                                        theme.warning
                                                    } else if git_ch == Some('?') || git_ch == Some('A') {
                                                        theme.success
                                                    } else {
                                                        theme.foreground
                                                    })
                                                    .truncate()
                                                    .child(entry.name),
                                            ),
                                    )
                                    .when_some(git_ch, |el, ch| {
                                        el.child(
                                            div()
                                                .font_family(theme.mono_font_family.clone())
                                                .text_xs()
                                                .font_semibold()
                                                .text_color(if ch == 'M' {
                                                    theme.warning
                                                } else if ch == '?' || ch == 'A' {
                                                    theme.success
                                                } else {
                                                    theme.danger
                                                })
                                                .child(ch.to_string()),
                                        )
                                    })
                            }))
                            .into_any_element()
                    }),
            )
            .into_any_element()
    }

    fn render_ide_project_search_panel(
        &self,
        ide_id: Uuid,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = cx.theme().clone();
        let Some(WorkspaceTab::MiniIde(ide)) = self.tabs.iter().find(|t| t.id() == ide_id) else {
            return div().into_any_element();
        };
        let case_s = ide.search_case_sensitive;
        let regex_m = ide.search_regex;
        let searching = ide.search_searching;
        let truncated = ide.search_truncated;
        let root = ide.root_path.trim_end_matches('/').to_string();

        // Group matches by file path
        let mut grouped: BTreeMap<String, Vec<IdeSearchMatch>> = BTreeMap::new();
        for m in &ide.search_results {
            grouped.entry(m.path.clone()).or_default().push(m.clone());
        }
        let total_hits = ide.search_results.len();

        v_flex()
            .w(px(300.0))
            .h_full()
            .flex_shrink_0()
            .bg(theme.sidebar)
            .border_r_1()
            .border_color(theme.border)
            .child(
                h_flex()
                    .h(px(36.0))
                    .px_2p5()
                    .border_b_1()
                    .border_color(theme.border)
                    .justify_between()
                    .items_center()
                    .child(
                        div()
                            .text_xs()
                            .font_semibold()
                            .child(format!("项目搜索 ({total_hits}{})", if truncated { "+" } else { "" })),
                    )
                    .child(
                        Button::new(format!("ide-srch-cls-{ide_id}"))
                            .ghost()
                            .xsmall()
                            .icon(IconName::X)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(WorkspaceTab::MiniIde(m)) =
                                    this.tabs.iter_mut().find(|t| t.id() == ide_id)
                                {
                                    m.search_open = false;
                                }
                                cx.notify();
                            })),
                    ),
            )
            .child(
                v_flex()
                    .p_2()
                    .gap_1p5()
                    .border_b_1()
                    .border_color(theme.border)
                    .child(
                        h_flex()
                            .gap_1()
                            .child(div().flex_1().child(Input::new(&self.ide_search_input).cleanable(true)))
                            .child(
                                Button::new(format!("ide-srch-go-{ide_id}"))
                                    .primary()
                                    .xsmall()
                                    .icon(IconName::Search)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.ide_run_project_search(ide_id, cx);
                                    })),
                            ),
                    )
                    .child(
                        h_flex()
                            .gap_1()
                            .child(
                                Button::new(format!("ide-srch-case-{ide_id}"))
                                    .xsmall()
                                    .when(case_s, |b| b.primary())
                                    .when(!case_s, |b| b.outline())
                                    .label("Aa 区分大小写")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if let Some(WorkspaceTab::MiniIde(m)) =
                                            this.tabs.iter_mut().find(|t| t.id() == ide_id)
                                        {
                                            m.search_case_sensitive = !m.search_case_sensitive;
                                        }
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new(format!("ide-srch-re-{ide_id}"))
                                    .xsmall()
                                    .when(regex_m, |b| b.primary())
                                    .when(!regex_m, |b| b.outline())
                                    .label(".* 正则")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if let Some(WorkspaceTab::MiniIde(m)) =
                                            this.tabs.iter_mut().find(|t| t.id() == ide_id)
                                        {
                                            m.search_regex = !m.search_regex;
                                        }
                                        cx.notify();
                                    })),
                            ),
                    ),
            )
            .child(
                div()
                    .id(format!("ide-srch-results-{ide_id}"))
                    .flex_1()
                    .overflow_y_scroll()
                    .p_1p5()
                    .child(if searching {
                        div()
                            .p_3()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child("正在搜索远程项目文件...")
                            .into_any_element()
                    } else if grouped.is_empty() {
                        div()
                            .p_3()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child("输入关键词后按 Enter 或点击搜索")
                            .into_any_element()
                    } else {
                        v_flex()
                            .gap_2()
                            .children(grouped.into_iter().enumerate().map(|(fi, (file_path, hits))| {
                                let rel = file_path
                                    .strip_prefix(&root)
                                    .unwrap_or(&file_path)
                                    .trim_start_matches('/')
                                    .to_string();
                                v_flex()
                                    .gap_0p5()
                                    .child(
                                        div()
                                            .px_1p5()
                                            .text_xs()
                                            .font_semibold()
                                            .text_color(theme.foreground)
                                            .truncate()
                                            .child(format!("{rel} ({})", hits.len())),
                                    )
                                    .children(hits.into_iter().enumerate().map(|(mi, hit)| {
                                        let p = hit.path.clone();
                                        let ln = hit.line;
                                        let col = hit.column;
                                        h_flex()
                                            .id(format!("ide-hit-{ide_id}-{fi}-{mi}"))
                                            .px_2()
                                            .py_0p5()
                                            .gap_1p5()
                                            .rounded(px(4.0))
                                            .cursor_pointer()
                                            .hover(|s| s.bg(theme.list_hover))
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.ide_open_file(
                                                    ide_id,
                                                    p.clone(),
                                                    Some((ln, col)),
                                                    None,
                                                    window,
                                                    cx,
                                                );
                                            }))
                                            .child(
                                                div()
                                                    .flex_shrink_0()
                                                    .font_family(theme.mono_font_family.clone())
                                                    .text_xs()
                                                    .text_color(theme.primary)
                                                    .child(format!("{ln}:")),
                                            )
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w(px(0.0))
                                                    .font_family(theme.mono_font_family.clone())
                                                    .text_xs()
                                                    .text_color(theme.muted_foreground)
                                                    .truncate()
                                                    .child(hit.preview.trim().to_string()),
                                            )
                                    }))
                            }))
                            .into_any_element()
                    }),
            )
            .into_any_element()
    }

    fn render_ide_editor_area(&self, ide_id: Uuid, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let Some(WorkspaceTab::MiniIde(ide)) = self.tabs.iter().find(|t| t.id() == ide_id) else {
            return div().flex_1().into_any_element();
        };

        let active_id = ide.active_file_id;
        let goto_open = ide.goto_line_open;
        let tabs_meta: Vec<(Uuid, String, bool, bool, bool)> = ide
            .open_files
            .iter()
            .map(|f| (f.id, f.filename.clone(), f.is_dirty(cx), f.pinned, f.loading))
            .collect();

        let active_info = ide.active_file().map(|f| {
            (
                f.id,
                f.editor.clone(),
                f.is_markdown(),
                f.markdown_mode,
                f.loading,
                f.error_msg.clone(),
                f.editor.read(cx).value().to_string(),
            )
        });

        let ide_font_size = self
            .settings
            .ide_font_size
            .unwrap_or(self.settings.terminal_font_size)
            .clamp(10.0, 28.0);
        let ide_font_family: SharedString = if !self.settings.ide_font_family.trim().is_empty() {
            self.settings.ide_font_family.clone().into()
        } else {
            theme.mono_font_family.clone()
        };

        v_flex()
            .flex_1()
            .min_w(px(0.0))
            .h_full()
            .overflow_hidden()
            // Aligned 36px Editor Tab Strip (matching OxideTerm miniide.png)
            .child(
                h_flex()
                    .h(px(36.0))
                    .w_full()
                    .bg(theme.sidebar)
                    .border_b_1()
                    .border_color(theme.border)
                    .justify_between()
                    .items_center()
                    .child(
                        h_flex()
                            .id(format!("ide-tabstrip-{ide_id}"))
                            .flex_1()
                            .h_full()
                            .min_w(px(0.0))
                            .overflow_x_scroll()
                            .items_center()
                            .children(tabs_meta.into_iter().map(|(fid, name, dirty, pinned, loading)| {
                                let is_active = active_id == Some(fid);
                                let (badge_txt, badge_hex) = file_extension_badge(&name);
                                h_flex()
                                    .id(format!("ide-ftab-{fid}"))
                                    .relative()
                                    .h_full()
                                    .px_3()
                                    .gap_1p5()
                                    .flex_shrink_0()
                                    .items_center()
                                    .bg(if is_active {
                                        theme.background
                                    } else {
                                        theme.sidebar
                                    })
                                    .border_r_1()
                                    .border_color(theme.border)
                                    .cursor_pointer()
                                    .hover(|s| s.bg(theme.list_hover))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(move |this, ev: &gpui_kit::MouseDownEvent, window, cx| {
                                            if let Some(WorkspaceTab::MiniIde(m)) =
                                                this.tabs.iter_mut().find(|t| t.id() == ide_id)
                                            {
                                                m.tab_context_menu = None;
                                                if ev.click_count >= 2 {
                                                    if let Some(f) = m.open_files.iter_mut().find(|f| f.id == fid) {
                                                        f.pinned = !f.pinned;
                                                    }
                                                } else {
                                                    m.active_file_id = Some(fid);
                                                    if let Some(f) = m.open_files.iter().find(|f| f.id == fid) {
                                                        let ed = f.editor.clone();
                                                        ed.update(cx, |s, cx| s.focus(window, cx));
                                                    }
                                                }
                                            }
                                            cx.notify();
                                        }),
                                    )
                                    .on_mouse_down(
                                        MouseButton::Middle,
                                        cx.listener(move |this, _, _, cx| {
                                            this.ide_request_close_files(ide_id, vec![fid], false, cx);
                                            cx.stop_propagation();
                                        }),
                                    )
                                    .on_mouse_down(
                                        MouseButton::Right,
                                        cx.listener(move |this, ev: &gpui_kit::MouseDownEvent, _, cx| {
                                            if let Some(WorkspaceTab::MiniIde(m)) =
                                                this.tabs.iter_mut().find(|t| t.id() == ide_id)
                                            {
                                                m.tab_context_menu = Some(IdeTabContextMenu {
                                                    file_id: fid,
                                                    x: f32::from(ev.position.x),
                                                    y: f32::from(ev.position.y),
                                                });
                                            }
                                            cx.stop_propagation();
                                            cx.notify();
                                        }),
                                    )
                                    .when(pinned, |el| {
                                        el.child(div().text_color(theme.primary).child(IconName::Pin))
                                    })
                                    .child(
                                        div()
                                            .font_family(theme.mono_font_family.clone())
                                            .text_xs()
                                            .font_bold()
                                            .text_color(rgb(badge_hex))
                                            .child(badge_txt),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(if is_active {
                                                theme.foreground
                                            } else {
                                                theme.muted_foreground
                                            })
                                            .child(name),
                                    )
                                    .when(dirty && !loading, |el| {
                                        el.child(
                                            div()
                                                .size(px(6.0))
                                                .rounded_full()
                                                .bg(theme.primary),
                                        )
                                    })
                                    .child(
                                        Button::new(format!("ide-ftab-cls-{fid}"))
                                            .ghost()
                                            .xsmall()
                                            .icon(IconName::X)
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.ide_request_close_files(
                                                    ide_id,
                                                    vec![fid],
                                                    false,
                                                    cx,
                                                );
                                            })),
                                    )
                                    .when(is_active, |el| {
                                        el.child(
                                            div()
                                                .absolute()
                                                .left_0()
                                                .right_0()
                                                .bottom_0()
                                                .h(px(2.0))
                                                .bg(theme.primary),
                                        )
                                    })
                            })),
                    )
                    // Right tab strip actions (Markdown Preview toggle + Go-to-Line + Save)
                    .when_some(active_info.as_ref(), |bar, (fid, _, is_md, md_mode, _, _, _)| {
                        let fid = *fid;
                        let is_md = *is_md;
                        let md_mode = *md_mode;
                        bar.child(
                            h_flex()
                                .flex_shrink_0()
                                .px_2()
                                .gap_1()
                                .items_center()
                                .when(is_md, |el| {
                                    el.child(
                                        Button::new(format!("ide-md-toggle-{fid}"))
                                            .outline()
                                            .xsmall()
                                            .icon(IconName::Eye)
                                            .label(match md_mode {
                                                MarkdownViewMode::Source => "Markdown 预览",
                                                MarkdownViewMode::Preview => "分栏预览",
                                                MarkdownViewMode::Split => "仅源码",
                                            })
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                if let Some(WorkspaceTab::MiniIde(m)) =
                                                    this.tabs.iter_mut().find(|t| t.id() == ide_id)
                                                {
                                                    if let Some(f) = m.open_files.iter_mut().find(|f| f.id == fid) {
                                                        f.markdown_mode = match f.markdown_mode {
                                                            MarkdownViewMode::Source => MarkdownViewMode::Preview,
                                                            MarkdownViewMode::Preview => MarkdownViewMode::Split,
                                                            MarkdownViewMode::Split => MarkdownViewMode::Source,
                                                        };
                                                    }
                                                }
                                                cx.notify();
                                            })),
                                    )
                                })
                                .child(
                                    Button::new(format!("ide-goto-btn-{fid}"))
                                        .ghost()
                                        .xsmall()
                                        .label("跳行")
                                        .tooltip("跳转到指定行号 (Ctrl+G)")
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            if let Some(WorkspaceTab::MiniIde(m)) =
                                                this.tabs.iter_mut().find(|t| t.id() == ide_id)
                                            {
                                                m.goto_line_open = !m.goto_line_open;
                                            }
                                            this.ide_goto_input
                                                .update(cx, |s, cx| s.focus(window, cx));
                                            cx.notify();
                                        })),
                                )
                                .child(
                                    Button::new(format!("ide-save-btn-{fid}"))
                                        .primary()
                                        .xsmall()
                                        .icon(IconName::Save)
                                        .label("保存 (Ctrl+S)")
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.ide_save_file(ide_id, fid, false, cx);
                                        })),
                                ),
                        )
                    }),
            )
            // Optional Go-to-Line bar (`Ctrl+G`)
            .when(goto_open, |el| {
                el.child(
                    h_flex()
                        .h(px(32.0))
                        .px_3()
                        .gap_2()
                        .bg(theme.secondary)
                        .border_b_1()
                        .border_color(theme.border)
                        .items_center()
                        .child(div().text_xs().text_color(theme.muted_foreground).child("跳转到行号:"))
                        .child(div().w(px(120.0)).child(Input::new(&self.ide_goto_input)))
                        .child(
                            Button::new(format!("ide-goto-ok-{ide_id}"))
                                .primary()
                                .xsmall()
                                .label("跳转")
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    let raw = this.ide_goto_input.read(cx).value().trim().to_string();
                                    if let Ok(line) = raw.parse::<u32>() {
                                        if let Some(WorkspaceTab::MiniIde(m)) =
                                            this.tabs.iter_mut().find(|t| t.id() == ide_id)
                                        {
                                            m.goto_line_open = false;
                                            if let Some(f) = m.active_file() {
                                                let ed = f.editor.clone();
                                                ed.update(cx, |s, cx| {
                                                    s.set_cursor_position(
                                                        Position::new(line.saturating_sub(1), 0),
                                                        window,
                                                        cx,
                                                    );
                                                    s.focus(window, cx);
                                                });
                                            }
                                        }
                                    }
                                    cx.notify();
                                })),
                        )
                        .child(
                            Button::new(format!("ide-goto-x-{ide_id}"))
                                .ghost()
                                .xsmall()
                                .icon(IconName::X)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if let Some(WorkspaceTab::MiniIde(m)) =
                                        this.tabs.iter_mut().find(|t| t.id() == ide_id)
                                    {
                                        m.goto_line_open = false;
                                    }
                                    cx.notify();
                                })),
                        ),
                )
            })
            // Main editor / Markdown preview / empty state stage
            .child(div().flex_1().w_full().min_h(px(0.0)).overflow_hidden().child(
                match active_info {
                    None => v_flex()
                        .size_full()
                        .items_center()
                        .justify_center()
                        .gap_3()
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
                                .child(IconName::Code),
                        )
                        .child(
                            div()
                                .text_sm()
                                .font_semibold()
                                .text_color(theme.foreground)
                                .child("OxideTerm Mini IDE"),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child("从左侧文件树点击文件打开，或按 Ctrl+P 快速查找文件 / Ctrl+Shift+F 全项目搜索。"),
                        )
                        .into_any_element(),
                    Some((_, _, _, _, true, _, _)) => div()
                        .size_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child("正在从远端读取文件...")
                        .into_any_element(),
                    Some((_, _, _, _, false, Some(err), _)) => v_flex()
                        .size_full()
                        .items_center()
                        .justify_center()
                        .gap_2()
                        .child(div().text_sm().font_semibold().text_color(theme.warning).child("无法打开此文件"))
                        .child(div().text_xs().text_color(theme.muted_foreground).child(err))
                        .into_any_element(),
                    Some((fid, _ed, true, MarkdownViewMode::Preview, false, None, md_text)) => div()
                        .id(format!("ide-md-prev-{fid}"))
                        .size_full()
                        .overflow_y_scroll()
                        .p_6()
                        .child(TextView::markdown(format!("md-view-{fid}"), md_text).selectable(true))
                        .into_any_element(),
                    Some((fid, ed, true, MarkdownViewMode::Split, false, None, md_text)) => h_flex()
                        .size_full()
                        .overflow_hidden()
                        .child(
                            div()
                                .flex_1()
                                .h_full()
                                .border_r_1()
                                .border_color(theme.border)
                                .child(
                                    Editor::new(&ed)
                                        .h_full()
                                        .bordered(false)
                                        .font_family(ide_font_family)
                                        .text_size(px(ide_font_size)),
                                ),
                        )
                        .child(
                            div()
                                .id(format!("ide-md-split-{fid}"))
                                .flex_1()
                                .h_full()
                                .overflow_y_scroll()
                                .p_5()
                                .child(
                                    TextView::markdown(format!("md-split-{fid}"), md_text)
                                        .selectable(true),
                                ),
                        )
                        .into_any_element(),
                    Some((_, ed, _, _, false, None, _)) => div()
                        .size_full()
                        .child(
                            Editor::new(&ed)
                                .h_full()
                                .bordered(false)
                                .font_family(ide_font_family)
                                .text_size(px(ide_font_size)),
                        )
                        .into_any_element(),
                },
            ))
            .into_any_element()
    }

    /// Bottom `24px` IDE Status Bar (matching OxideTerm `miniide.png`!).
    fn render_ide_status_bar(&self, ide_id: Uuid, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let Some(WorkspaceTab::MiniIde(ide)) = self.tabs.iter().find(|t| t.id() == ide_id) else {
            return div().into_any_element();
        };

        let dirty_count = ide.dirty_count(cx);
        let host_label = ide.host_label.clone();
        let branch = ide.git_branch.clone();
        let indexing = ide.indexing_files;
        let transfer = ide.transfer_status.clone();
        let status_msg = ide.status_msg.clone();

        let active_meta = ide.active_file().map(|f| {
            let pos = f.editor.read(cx).cursor_position();
            (
                f.remote_path.clone(),
                f.language,
                pos.line + 1,
                pos.character + 1,
                format!(
                    "{}{}",
                    f.format.encoding,
                    if f.format.has_bom { " BOM" } else { "" }
                ),
                f.format.line_ending.label().to_string(),
            )
        });

        h_flex()
            .h(px(24.0))
            .w_full()
            .px_2p5()
            .bg(theme.sidebar)
            .border_t_1()
            .border_color(theme.border)
            .justify_between()
            .items_center()
            .text_xs()
            .text_color(theme.muted_foreground)
            .child(
                h_flex()
                    .gap_2p5()
                    .items_center()
                    .child(
                        div()
                            .font_family(theme.mono_font_family.clone())
                            .text_color(theme.muted_foreground)
                            .child(host_label),
                    )
                    .child(
                        div()
                            .font_medium()
                            .text_color(theme.foreground)
                            .child(if indexing {
                                "正在索引项目文件...".to_string()
                            } else {
                                status_msg
                            }),
                    )
                    .when_some(branch, |el, br| {
                        el.child(
                            h_flex()
                                .gap_1()
                                .items_center()
                                .text_color(theme.info)
                                .child(IconName::GitBranch)
                                .child(br),
                        )
                    })
                    .when(dirty_count > 0, |el| {
                        el.child(
                            div()
                                .text_color(theme.warning)
                                .child(format!("{dirty_count} 个未保存")),
                        )
                    })
                    .when_some(transfer, |el, msg| {
                        el.child(div().text_color(theme.primary).child(msg))
                    }),
            )
            .when_some(active_meta, |bar, (path, lang, ln, col, enc, eol)| {
                bar.child(
                    h_flex()
                        .gap_2p5()
                        .items_center()
                        .child(
                            div()
                                .font_family(theme.mono_font_family.clone())
                                .max_w(px(320.0))
                                .truncate()
                                .child(path),
                        )
                        .child(
                            div()
                                .font_family(theme.mono_font_family.clone())
                                .child(format!("Ln {ln}, Col {col}")),
                        )
                        .child(div().child(lang.to_uppercase()))
                        .child(
                            div()
                                .id(format!("ide-enc-btn-{ide_id}"))
                                .px_1()
                                .rounded(px(3.0))
                                .cursor_pointer()
                                .hover(|s| s.bg(theme.list_hover).text_color(theme.foreground))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if let Some(WorkspaceTab::MiniIde(m)) =
                                        this.tabs.iter_mut().find(|t| t.id() == ide_id)
                                    {
                                        m.eol_menu_open = false;
                                        m.encoding_menu = if m.encoding_menu.is_some() {
                                            None
                                        } else {
                                            Some(IdeEncodingMenuMode::Reopen)
                                        };
                                    }
                                    cx.notify();
                                }))
                                .child(enc),
                        )
                        .child(
                            div()
                                .id(format!("ide-eol-btn-{ide_id}"))
                                .px_1()
                                .rounded(px(3.0))
                                .cursor_pointer()
                                .hover(|s| s.bg(theme.list_hover).text_color(theme.foreground))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if let Some(WorkspaceTab::MiniIde(m)) =
                                        this.tabs.iter_mut().find(|t| t.id() == ide_id)
                                    {
                                        m.encoding_menu = None;
                                        m.eol_menu_open = !m.eol_menu_open;
                                    }
                                    cx.notify();
                                }))
                                .child(eol),
                        ),
                )
            })
            .into_any_element()
    }

    // -------------------------------------------------------------------------
    // Mini IDE Modals & Context Menus (Quick Open, Folder Picker, Encoding/EOL, Conflicts)
    // -------------------------------------------------------------------------

    fn render_ide_quick_open_modal(&self, ide_id: Uuid, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let query = self.ide_quick_open_input.read(cx).value().trim().to_string();
        let (root, results) = match self.tabs.iter().find(|t| t.id() == ide_id) {
            Some(WorkspaceTab::MiniIde(ide)) => {
                let list = if query.is_empty() {
                    let open: Vec<String> = ide
                        .open_files
                        .iter()
                        .rev()
                        .map(|f| f.remote_path.clone())
                        .collect();
                    if open.is_empty() {
                        ide.file_index.matches("", 40)
                    } else {
                        open
                    }
                } else {
                    ide.file_index.matches(&query, 60)
                };
                (ide.root_path.trim_end_matches('/').to_string(), list)
            }
            _ => return div().into_any_element(),
        };

        div()
            .id("ide-qo-backdrop")
            .absolute()
            .inset_0()
            .bg(gpui_kit::rgba(0x00000066))
            .flex()
            .items_start()
            .justify_center()
            .pt(px(48.0))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    if let Some(WorkspaceTab::MiniIde(m)) =
                        this.tabs.iter_mut().find(|t| t.id() == ide_id)
                    {
                        m.quick_open_open = false;
                    }
                    cx.notify();
                }),
            )
            .child(
                v_flex()
                    .w(px(520.0))
                    .max_h(px(420.0))
                    .rounded(px(8.0))
                    .bg(theme.popover)
                    .border_1()
                    .border_color(theme.border)
                    .overflow_hidden()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(
                        h_flex()
                            .h(px(40.0))
                            .px_3()
                            .gap_2()
                            .items_center()
                            .border_b_1()
                            .border_color(theme.border)
                            .child(div().text_color(theme.muted_foreground).child(IconName::Search))
                            .child(
                                div()
                                    .flex_1()
                                    .child(Input::new(&self.ide_quick_open_input).cleanable(true)),
                            ),
                    )
                    .child(
                        div()
                            .id("ide-qo-scroll")
                            .flex_1()
                            .overflow_y_scroll()
                            .p_1p5()
                            .child(if results.is_empty() {
                                div()
                                    .py_6()
                                    .text_center()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child("未找到匹配文件")
                                    .into_any_element()
                            } else {
                                v_flex()
                                    .gap_0p5()
                                    .children(results.into_iter().enumerate().map(|(i, full)| {
                                        let rel = full
                                            .strip_prefix(&root)
                                            .unwrap_or(&full)
                                            .trim_start_matches('/')
                                            .to_string();
                                        let base = rel.rsplit('/').next().unwrap_or(&rel).to_string();
                                        let (badge, hex) = file_extension_badge(&base);
                                        h_flex()
                                            .id(format!("ide-qo-item-{i}"))
                                            .h(px(28.0))
                                            .px_2()
                                            .gap_2()
                                            .rounded(px(4.0))
                                            .items_center()
                                            .cursor_pointer()
                                            .hover(|s| s.bg(theme.list_hover))
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.ide_open_file(
                                                    ide_id,
                                                    full.clone(),
                                                    None,
                                                    None,
                                                    window,
                                                    cx,
                                                );
                                            }))
                                            .child(
                                                div()
                                                    .w(px(18.0))
                                                    .font_family(theme.mono_font_family.clone())
                                                    .text_xs()
                                                    .font_bold()
                                                    .text_color(rgb(hex))
                                                    .child(badge),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .font_medium()
                                                    .text_color(theme.foreground)
                                                    .child(base),
                                            )
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w(px(0.0))
                                                    .text_xs()
                                                    .text_color(theme.muted_foreground)
                                                    .truncate()
                                                    .child(rel),
                                            )
                                    }))
                                    .into_any_element()
                            }),
                    ),
            )
            .into_any_element()
    }

    fn render_ide_folder_picker_modal(
        &self,
        ide_id: Uuid,
        fp: IdeFolderPickerState,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = cx.theme().clone();
        let cur = fp.current_path.clone();
        let parent = {
            let t = cur.trim_end_matches('/');
            match t.rfind('/') {
                Some(0) | None => "/".to_string(),
                Some(pos) => t[..pos].to_string(),
            }
        };

        div()
            .id("ide-fp-backdrop")
            .absolute()
            .inset_0()
            .bg(gpui_kit::rgba(0x00000077))
            .flex()
            .items_center()
            .justify_center()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    if let Some(WorkspaceTab::MiniIde(m)) =
                        this.tabs.iter_mut().find(|t| t.id() == ide_id)
                    {
                        m.folder_picker = None;
                    }
                    cx.notify();
                }),
            )
            .child(
                v_flex()
                    .w(px(500.0))
                    .p_4()
                    .gap_3()
                    .rounded(px(8.0))
                    .bg(theme.popover)
                    .border_1()
                    .border_color(theme.border)
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(div().text_sm().font_semibold().child("选择远程项目目录"))
                    .child(
                        h_flex()
                            .gap_1p5()
                            .child(
                                Button::new("ide-fp-up")
                                    .outline()
                                    .small()
                                    .icon(IconName::ArrowLeft)
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.ide_folder_path_input
                                            .update(cx, |s, cx| s.set_value(parent.clone(), window, cx));
                                        this.ide_folder_picker_load(ide_id, parent.clone(), cx);
                                    })),
                            )
                            .child(div().flex_1().child(Input::new(&self.ide_folder_path_input)))
                            .child(
                                Button::new("ide-fp-go")
                                    .outline()
                                    .small()
                                    .label("前往")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let p = this
                                            .ide_folder_path_input
                                            .read(cx)
                                            .value()
                                            .trim()
                                            .to_string();
                                        if !p.is_empty() {
                                            this.ide_folder_picker_load(ide_id, p, cx);
                                        }
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .id("ide-fp-list")
                            .h(px(240.0))
                            .rounded(px(6.0))
                            .bg(theme.background)
                            .border_1()
                            .border_color(theme.border)
                            .overflow_y_scroll()
                            .p_1()
                            .child(if fp.loading {
                                div()
                                    .p_4()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child("正在读取目录...")
                                    .into_any_element()
                            } else if let Some(err) = fp.error {
                                div()
                                    .p_4()
                                    .text_xs()
                                    .text_color(theme.danger)
                                    .child(err)
                                    .into_any_element()
                            } else {
                                v_flex()
                                    .gap_0p5()
                                    .children(fp.entries.into_iter().enumerate().map(|(i, d)| {
                                        let path = d.full_path.clone();
                                        h_flex()
                                            .id(format!("ide-fp-dir-{i}"))
                                            .h(px(28.0))
                                            .px_2()
                                            .gap_2()
                                            .rounded(px(4.0))
                                            .items_center()
                                            .cursor_pointer()
                                            .hover(|s| s.bg(theme.list_hover))
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.ide_folder_path_input.update(cx, |s, cx| {
                                                    s.set_value(path.clone(), window, cx)
                                                });
                                                this.ide_folder_picker_load(
                                                    ide_id,
                                                    path.clone(),
                                                    cx,
                                                );
                                            }))
                                            .child(div().text_color(theme.info).child(IconName::Folder))
                                            .child(div().text_xs().child(d.name))
                                    }))
                                    .into_any_element()
                            }),
                    )
                    .child(
                        h_flex()
                            .justify_end()
                            .gap_2()
                            .child(
                                Button::new("ide-fp-cancel")
                                    .outline()
                                    .small()
                                    .label("取消")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if let Some(WorkspaceTab::MiniIde(m)) =
                                            this.tabs.iter_mut().find(|t| t.id() == ide_id)
                                        {
                                            m.folder_picker = None;
                                        }
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("ide-fp-confirm")
                                    .primary()
                                    .small()
                                    .icon(IconName::Check)
                                    .label("打开此目录")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let p = this
                                            .ide_folder_path_input
                                            .read(cx)
                                            .value()
                                            .trim()
                                            .to_string();
                                        let target = if p.is_empty() { cur.clone() } else { p };
                                        this.ide_switch_root_folder(ide_id, target, cx);
                                    })),
                            ),
                    ),
            )
    }

    fn render_ide_tree_context_menu(
        &self,
        ide_id: Uuid,
        menu: IdeTreeContextMenu,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = cx.theme().clone();
        let vp = window.viewport_size();
        let x = menu.x.min((f32::from(vp.width) - 210.0).max(8.0)).max(8.0);
        let y = menu.y.min((f32::from(vp.height) - 260.0).max(8.0)).max(8.0);
        let target_dir = if menu.is_dir {
            menu.path.clone()
        } else {
            menu.path
                .rsplit_once('/')
                .map(|(p, _)| if p.is_empty() { "/".to_string() } else { p.to_string() })
                .unwrap_or_else(|| "/".to_string())
        };

        let p_open = menu.path.clone();
        let p_copy = menu.path.clone();
        let p_ren = menu.path.clone();
        let n_ren = menu.name.clone();
        let p_dl = menu.path.clone();
        let p_del = menu.path.clone();
        let n_del = menu.name.clone();
        let td_nf = target_dir.clone();
        let td_nd = target_dir.clone();
        let td_up = target_dir.clone();
        let is_dir = menu.is_dir;

        let mk_row = |id: &'static str, icon: IconName, label: &'static str, danger: bool| {
            h_flex()
                .id(id)
                .h(px(28.0))
                .px_2p5()
                .gap_2()
                .rounded(px(4.0))
                .items_center()
                .cursor_pointer()
                .hover(|s| s.bg(theme.list_hover))
                .child(
                    div()
                        .text_color(if danger {
                            theme.danger
                        } else {
                            theme.muted_foreground
                        })
                        .child(icon),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(if danger {
                            theme.danger
                        } else {
                            theme.foreground
                        })
                        .child(label),
                )
        };

        div()
            .id("ide-tcm-backdrop")
            .absolute()
            .inset_0()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    if let Some(WorkspaceTab::MiniIde(m)) =
                        this.tabs.iter_mut().find(|t| t.id() == ide_id)
                    {
                        m.tree_context_menu = None;
                    }
                    cx.notify();
                }),
            )
            .child(
                v_flex()
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .w(px(196.0))
                    .p_1()
                    .rounded(px(7.0))
                    .bg(theme.popover)
                    .border_1()
                    .border_color(theme.border)
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .when(!is_dir, |el| {
                        el.child(mk_row("itcm-open", IconName::Code, "在编辑器打开", false).on_click(
                            cx.listener(move |this, _, window, cx| {
                                if let Some(WorkspaceTab::MiniIde(m)) =
                                    this.tabs.iter_mut().find(|t| t.id() == ide_id)
                                {
                                    m.tree_context_menu = None;
                                }
                                this.ide_open_file(ide_id, p_open.clone(), None, None, window, cx);
                            }),
                        ))
                    })
                    .child(mk_row("itcm-nf", IconName::FilePlus, "新建文件", false).on_click(
                        cx.listener(move |this, _, window, cx| {
                            if let Some(WorkspaceTab::MiniIde(m)) =
                                this.tabs.iter_mut().find(|t| t.id() == ide_id)
                            {
                                m.tree_context_menu = None;
                                m.tree_inline_action = Some(IdeTreeInlineAction::NewFile {
                                    parent_dir: td_nf.clone(),
                                });
                            }
                            this.ide_tree_name_input.update(cx, |s, cx| {
                                s.set_value("", window, cx);
                                s.focus(window, cx);
                            });
                            cx.notify();
                        }),
                    ))
                    .child(mk_row("itcm-nd", IconName::FolderPlus, "新建目录", false).on_click(
                        cx.listener(move |this, _, window, cx| {
                            if let Some(WorkspaceTab::MiniIde(m)) =
                                this.tabs.iter_mut().find(|t| t.id() == ide_id)
                            {
                                m.tree_context_menu = None;
                                m.tree_inline_action = Some(IdeTreeInlineAction::NewFolder {
                                    parent_dir: td_nd.clone(),
                                });
                            }
                            this.ide_tree_name_input.update(cx, |s, cx| {
                                s.set_value("", window, cx);
                                s.focus(window, cx);
                            });
                            cx.notify();
                        }),
                    ))
                    .child(mk_row("itcm-ren", IconName::Pencil, "重命名", false).on_click(
                        cx.listener(move |this, _, window, cx| {
                            if let Some(WorkspaceTab::MiniIde(m)) =
                                this.tabs.iter_mut().find(|t| t.id() == ide_id)
                            {
                                m.tree_context_menu = None;
                                m.tree_inline_action = Some(IdeTreeInlineAction::Rename {
                                    old_path: p_ren.clone(),
                                    is_dir,
                                });
                            }
                            this.ide_tree_name_input.update(cx, |s, cx| {
                                s.set_value(n_ren.clone(), window, cx);
                                s.focus(window, cx);
                            });
                            cx.notify();
                        }),
                    ))
                    .child(mk_row("itcm-cp", IconName::Copy, "复制远端路径", false).on_click(
                        cx.listener(move |this, _, _, cx| {
                            if let Some(WorkspaceTab::MiniIde(m)) =
                                this.tabs.iter_mut().find(|t| t.id() == ide_id)
                            {
                                m.tree_context_menu = None;
                            }
                            cx.write_to_clipboard(ClipboardItem::new_string(p_copy.clone()));
                            this.set_status(format!("已复制路径: {p_copy}"), cx);
                        }),
                    ))
                    .child(div().my_1().h(px(1.0)).w_full().bg(theme.border))
                    .child(mk_row("itcm-up", IconName::Upload, "上传本地文件到此目录", false).on_click(
                        cx.listener(move |this, _, _, cx| {
                            if let Some(WorkspaceTab::MiniIde(m)) =
                                this.tabs.iter_mut().find(|t| t.id() == ide_id)
                            {
                                m.tree_context_menu = None;
                            }
                            this.ide_tree_upload_file(ide_id, td_up.clone(), cx);
                        }),
                    ))
                    .when(!is_dir, |el| {
                        el.child(mk_row("itcm-dl", IconName::Download, "下载到本地...", false).on_click(
                            cx.listener(move |this, _, _, cx| {
                                if let Some(WorkspaceTab::MiniIde(m)) =
                                    this.tabs.iter_mut().find(|t| t.id() == ide_id)
                                {
                                    m.tree_context_menu = None;
                                }
                                this.ide_tree_download_file(ide_id, p_dl.clone(), cx);
                            }),
                        ))
                    })
                    .child(div().my_1().h(px(1.0)).w_full().bg(theme.border))
                    .child(mk_row("itcm-del", IconName::Trash, "删除", true).on_click(
                        cx.listener(move |this, _, _, cx| {
                            if let Some(WorkspaceTab::MiniIde(m)) =
                                this.tabs.iter_mut().find(|t| t.id() == ide_id)
                            {
                                m.tree_context_menu = None;
                                m.delete_confirm = Some(IdeDeleteConfirm {
                                    path: p_del.clone(),
                                    is_dir,
                                    name: n_del.clone(),
                                });
                            }
                            cx.notify();
                        }),
                    )),
            )
    }

    fn render_ide_tab_context_menu(
        &self,
        ide_id: Uuid,
        menu: IdeTabContextMenu,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = cx.theme().clone();
        let vp = window.viewport_size();
        let x = menu.x.min((f32::from(vp.width) - 180.0).max(8.0)).max(8.0);
        let y = menu.y.min((f32::from(vp.height) - 180.0).max(8.0)).max(8.0);
        let fid = menu.file_id;

        div()
            .id("ide-tabcm-backdrop")
            .absolute()
            .inset_0()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    if let Some(WorkspaceTab::MiniIde(m)) =
                        this.tabs.iter_mut().find(|t| t.id() == ide_id)
                    {
                        m.tab_context_menu = None;
                    }
                    cx.notify();
                }),
            )
            .child(
                v_flex()
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .w(px(164.0))
                    .p_1()
                    .rounded(px(7.0))
                    .bg(theme.popover)
                    .border_1()
                    .border_color(theme.border)
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(
                        Button::new("itab-pin")
                            .ghost()
                            .xsmall()
                            .icon(IconName::Pin)
                            .label("固定 / 取消固定")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(WorkspaceTab::MiniIde(m)) =
                                    this.tabs.iter_mut().find(|t| t.id() == ide_id)
                                {
                                    m.tab_context_menu = None;
                                    if let Some(f) = m.open_files.iter_mut().find(|f| f.id == fid) {
                                        f.pinned = !f.pinned;
                                    }
                                }
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("itab-save")
                            .ghost()
                            .xsmall()
                            .icon(IconName::Save)
                            .label("保存")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(WorkspaceTab::MiniIde(m)) =
                                    this.tabs.iter_mut().find(|t| t.id() == ide_id)
                                {
                                    m.tab_context_menu = None;
                                }
                                this.ide_save_file(ide_id, fid, false, cx);
                            })),
                    )
                    .child(
                        Button::new("itab-cls")
                            .ghost()
                            .xsmall()
                            .icon(IconName::X)
                            .label("关闭标签")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(WorkspaceTab::MiniIde(m)) =
                                    this.tabs.iter_mut().find(|t| t.id() == ide_id)
                                {
                                    m.tab_context_menu = None;
                                }
                                this.ide_request_close_files(ide_id, vec![fid], false, cx);
                            })),
                    )
                    .child(
                        Button::new("itab-cls-oth")
                            .ghost()
                            .xsmall()
                            .label("关闭其他标签")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let others: Vec<Uuid> = this
                                    .tabs
                                    .iter_mut()
                                    .find_map(|t| match t {
                                        WorkspaceTab::MiniIde(m) if m.id == ide_id => {
                                            m.tab_context_menu = None;
                                            Some(
                                                m.open_files
                                                    .iter()
                                                    .filter(|f| f.id != fid && !f.pinned)
                                                    .map(|f| f.id)
                                                    .collect(),
                                            )
                                        }
                                        _ => None,
                                    })
                                    .unwrap_or_default();
                                this.ide_request_close_files(ide_id, others, false, cx);
                            })),
                    )
                    .child(
                        Button::new("itab-cls-all")
                            .ghost()
                            .xsmall()
                            .label("关闭全部标签")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let all: Vec<Uuid> = this
                                    .tabs
                                    .iter_mut()
                                    .find_map(|t| match t {
                                        WorkspaceTab::MiniIde(m) if m.id == ide_id => {
                                            m.tab_context_menu = None;
                                            Some(m.open_files.iter().map(|f| f.id).collect())
                                        }
                                        _ => None,
                                    })
                                    .unwrap_or_default();
                                this.ide_request_close_files(ide_id, all, false, cx);
                            })),
                    ),
            )
    }

    fn render_ide_encoding_popup(
        &self,
        ide_id: Uuid,
        mode: IdeEncodingMenuMode,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = cx.theme().clone();
        let active_info = self.tabs.iter().find_map(|t| match t {
            WorkspaceTab::MiniIde(ide) if ide.id == ide_id => {
                let f = ide.active_file()?;
                Some((f.id, f.remote_path.clone(), f.format.clone()))
            }
            _ => None,
        });
        let Some((fid, path, cur_fmt)) = active_info else {
            return div().into_any_element();
        };

        div()
            .id("ide-enc-backdrop")
            .absolute()
            .inset_0()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    if let Some(WorkspaceTab::MiniIde(m)) =
                        this.tabs.iter_mut().find(|t| t.id() == ide_id)
                    {
                        m.encoding_menu = None;
                    }
                    cx.notify();
                }),
            )
            .child(
                v_flex()
                    .absolute()
                    .right(px(56.0))
                    .bottom(px(30.0))
                    .w(px(240.0))
                    .p_2()
                    .gap_1()
                    .rounded(px(7.0))
                    .bg(theme.popover)
                    .border_1()
                    .border_color(theme.border)
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(
                        h_flex()
                            .gap_1()
                            .child(
                                Button::new("enc-m-reopen")
                                    .xsmall()
                                    .when(mode == IdeEncodingMenuMode::Reopen, |b| b.primary())
                                    .when(mode != IdeEncodingMenuMode::Reopen, |b| b.outline())
                                    .label("重新打开")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if let Some(WorkspaceTab::MiniIde(m)) =
                                            this.tabs.iter_mut().find(|t| t.id() == ide_id)
                                        {
                                            m.encoding_menu = Some(IdeEncodingMenuMode::Reopen);
                                        }
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("enc-m-save")
                                    .xsmall()
                                    .when(mode == IdeEncodingMenuMode::SaveAs, |b| b.primary())
                                    .when(mode != IdeEncodingMenuMode::SaveAs, |b| b.outline())
                                    .label("转换保存")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if let Some(WorkspaceTab::MiniIde(m)) =
                                            this.tabs.iter_mut().find(|t| t.id() == ide_id)
                                        {
                                            m.encoding_menu = Some(IdeEncodingMenuMode::SaveAs);
                                        }
                                        cx.notify();
                                    })),
                            ),
                    )
                    .children(SUPPORTED_FILE_ENCODINGS.iter().enumerate().map(|(i, &(enc, bom))| {
                        let sel = cur_fmt.encoding == enc && cur_fmt.has_bom == bom;
                        let lbl = if bom { format!("{enc} BOM") } else { enc.to_string() };
                        let p = path.clone();
                        h_flex()
                            .id(format!("ide-enc-opt-{i}"))
                            .h(px(24.0))
                            .px_2()
                            .rounded(px(4.0))
                            .items_center()
                            .justify_between()
                            .cursor_pointer()
                            .hover(|s| s.bg(theme.list_hover))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                if let Some(WorkspaceTab::MiniIde(m)) =
                                    this.tabs.iter_mut().find(|t| t.id() == ide_id)
                                {
                                    m.encoding_menu = None;
                                    if mode == IdeEncodingMenuMode::SaveAs {
                                        if let Some(f) = m.open_files.iter_mut().find(|f| f.id == fid) {
                                            f.format.encoding = enc.to_string();
                                            f.format.has_bom = bom;
                                        }
                                    }
                                }
                                if mode == IdeEncodingMenuMode::Reopen {
                                    this.ide_open_file(ide_id, p.clone(), None, Some(enc), window, cx);
                                } else {
                                    this.ide_save_file(ide_id, fid, false, cx);
                                }
                            }))
                            .child(div().text_xs().child(lbl))
                            .when(sel, |el| el.child(div().text_color(theme.primary).child(IconName::Check)))
                    })),
            )
            .into_any_element()
    }

    fn render_ide_eol_popup(&self, ide_id: Uuid, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let active_info = self.tabs.iter().find_map(|t| match t {
            WorkspaceTab::MiniIde(ide) if ide.id == ide_id => {
                let f = ide.active_file()?;
                Some((f.id, f.format.line_ending))
            }
            _ => None,
        });
        let Some((fid, cur_eol)) = active_info else {
            return div().into_any_element();
        };

        div()
            .id("ide-eol-backdrop")
            .absolute()
            .inset_0()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    if let Some(WorkspaceTab::MiniIde(m)) =
                        this.tabs.iter_mut().find(|t| t.id() == ide_id)
                    {
                        m.eol_menu_open = false;
                    }
                    cx.notify();
                }),
            )
            .child(
                v_flex()
                    .absolute()
                    .right(px(10.0))
                    .bottom(px(30.0))
                    .w(px(130.0))
                    .p_1()
                    .rounded(px(7.0))
                    .bg(theme.popover)
                    .border_1()
                    .border_color(theme.border)
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .children([LineEnding::Lf, LineEnding::CrLf, LineEnding::Cr].into_iter().map(|eol| {
                        let sel = eol == cur_eol;
                        h_flex()
                            .id(format!("ide-eol-{:?}", eol))
                            .h(px(26.0))
                            .px_2()
                            .rounded(px(4.0))
                            .items_center()
                            .justify_between()
                            .cursor_pointer()
                            .hover(|s| s.bg(theme.list_hover))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(WorkspaceTab::MiniIde(m)) =
                                    this.tabs.iter_mut().find(|t| t.id() == ide_id)
                                {
                                    m.eol_menu_open = false;
                                    if let Some(f) = m.open_files.iter_mut().find(|f| f.id == fid) {
                                        f.format.line_ending = eol;
                                    }
                                }
                                cx.notify();
                            }))
                            .child(div().text_xs().child(eol.label()))
                            .when(sel, |el| el.child(div().text_color(theme.primary).child(IconName::Check)))
                    })),
            )
            .into_any_element()
    }

    fn render_ide_save_conflict_modal(
        &self,
        ide_id: Uuid,
        conflict: IdeSaveConflict,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = cx.theme().clone();
        let fid = conflict.file_id;
        let path = conflict.remote_path.clone();

        div()
            .id("ide-conflict-backdrop")
            .absolute()
            .inset_0()
            .bg(gpui_kit::rgba(0x00000077))
            .flex()
            .items_center()
            .justify_center()
            .child(
                v_flex()
                    .w(px(440.0))
                    .p_4()
                    .gap_3()
                    .rounded(px(8.0))
                    .bg(theme.popover)
                    .border_1()
                    .border_color(theme.border)
                    .child(div().text_sm().font_semibold().text_color(theme.warning).child("远端文件已被修改（保存冲突）"))
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(format!(
                                "文件 {} 在您打开后被外部修改（本地基线 mtime={}，远端当前 mtime={}）。请选择强制覆盖远端或重新加载远端最新内容。",
                                conflict.remote_path,
                                conflict.local_mtime,
                                conflict.remote_mtime,
                            )),
                    )
                    .child(
                        h_flex()
                            .justify_end()
                            .gap_2()
                            .child(
                                Button::new("ide-conf-cancel")
                                    .outline()
                                    .small()
                                    .label("取消")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if let Some(WorkspaceTab::MiniIde(m)) =
                                            this.tabs.iter_mut().find(|t| t.id() == ide_id)
                                        {
                                            m.save_conflict = None;
                                        }
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("ide-conf-reload")
                                    .outline()
                                    .small()
                                    .label("重新加载远端")
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        if let Some(WorkspaceTab::MiniIde(m)) =
                                            this.tabs.iter_mut().find(|t| t.id() == ide_id)
                                        {
                                            m.save_conflict = None;
                                        }
                                        this.ide_open_file(ide_id, path.clone(), None, Some("UTF-8"), window, cx);
                                    })),
                            )
                            .child(
                                Button::new("ide-conf-overwrite")
                                    .primary()
                                    .small()
                                    .label("强制覆盖远端")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.ide_save_file(ide_id, fid, true, cx);
                                    })),
                            ),
                    ),
            )
    }

    fn render_ide_dirty_close_modal(
        &self,
        ide_id: Uuid,
        dc: IdeDirtyCloseConfirm,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = cx.theme().clone();
        let ids_save = dc.file_ids.clone();
        let ids_discard = dc.file_ids.clone();
        let ret = dc.return_to_terminal;

        div()
            .id("ide-dirty-backdrop")
            .absolute()
            .inset_0()
            .bg(gpui_kit::rgba(0x00000077))
            .flex()
            .items_center()
            .justify_center()
            .child(
                v_flex()
                    .w(px(420.0))
                    .p_4()
                    .gap_3()
                    .rounded(px(8.0))
                    .bg(theme.popover)
                    .border_1()
                    .border_color(theme.border)
                    .child(div().text_sm().font_semibold().child("存在未保存的修改"))
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child("关闭前是否保存已修改的远程文件？"),
                    )
                    .child(
                        h_flex()
                            .justify_end()
                            .gap_2()
                            .child(
                                Button::new("ide-dc-cancel")
                                    .outline()
                                    .small()
                                    .label("取消")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if let Some(WorkspaceTab::MiniIde(m)) =
                                            this.tabs.iter_mut().find(|t| t.id() == ide_id)
                                        {
                                            m.dirty_close_confirm = None;
                                        }
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("ide-dc-discard")
                                    .outline()
                                    .small()
                                    .label("不保存")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.ide_force_close_files(ide_id, &ids_discard, ret, cx);
                                    })),
                            )
                            .child(
                                Button::new("ide-dc-save")
                                    .primary()
                                    .small()
                                    .label("保存并关闭")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        for &fid in &ids_save {
                                            this.ide_save_file(ide_id, fid, false, cx);
                                        }
                                        this.ide_force_close_files(ide_id, &ids_save, ret, cx);
                                    })),
                            ),
                    ),
            )
    }

    fn render_ide_delete_confirm_modal(
        &self,
        ide_id: Uuid,
        del: IdeDeleteConfirm,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = cx.theme().clone();
        div()
            .id("ide-del-backdrop")
            .absolute()
            .inset_0()
            .bg(gpui_kit::rgba(0x00000077))
            .flex()
            .items_center()
            .justify_center()
            .child(
                v_flex()
                    .w(px(400.0))
                    .p_4()
                    .gap_3()
                    .rounded(px(8.0))
                    .bg(theme.popover)
                    .border_1()
                    .border_color(theme.border)
                    .child(div().text_sm().font_semibold().text_color(theme.danger).child("确认删除远端条目"))
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(format!("即将永久删除远端{}「{}」({}): 此操作不可撤销。", if del.is_dir { "目录" } else { "文件" }, del.name, del.path)),
                    )
                    .child(
                        h_flex()
                            .justify_end()
                            .gap_2()
                            .child(
                                Button::new("ide-del-no")
                                    .outline()
                                    .small()
                                    .label("取消")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if let Some(WorkspaceTab::MiniIde(m)) =
                                            this.tabs.iter_mut().find(|t| t.id() == ide_id)
                                        {
                                            m.delete_confirm = None;
                                        }
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("ide-del-yes")
                                    .primary()
                                    .small()
                                    .icon(IconName::Trash)
                                    .label("确认删除")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.ide_confirm_delete_entry(ide_id, cx);
                                    })),
                            ),
                    ),
            )
    }
}

fn file_extension_badge(filename: &str) -> (&'static str, u32) {
    let lower = filename.to_ascii_lowercase();
    if lower.ends_with(".rs") {
        ("rs", 0xea580c)
    } else if lower.ends_with(".ts") || lower.ends_with(".tsx") {
        ("ts", 0x3b82f6)
    } else if lower.ends_with(".js") || lower.ends_with(".jsx") || lower.ends_with(".mjs") {
        ("js", 0xeab308)
    } else if lower.ends_with(".py") {
        ("py", 0x22c55e)
    } else if lower.ends_with(".go") {
        ("go", 0x06b6d4)
    } else if lower.ends_with(".c") || lower.ends_with(".h") {
        ("h", 0x60a5fa)
    } else if lower.ends_with(".cpp") || lower.ends_with(".hpp") || lower.ends_with(".cc") {
        ("c+", 0x3b82f6)
    } else if lower.ends_with(".json") {
        ("{}", 0xf59e0b)
    } else if lower.ends_with(".toml") || lower.ends_with(".yaml") || lower.ends_with(".yml") {
        ("cf", 0xa855f7)
    } else if lower.ends_with(".md") || lower.ends_with(".markdown") {
        ("md", 0x38bdf8)
    } else if lower.ends_with(".sh") || lower.ends_with(".bash") || lower.ends_with(".zsh") {
        ("sh", 0x4ade80)
    } else if lower.ends_with(".sql") {
        ("db", 0xf97316)
    } else if lower.ends_with(".html") || lower.ends_with(".htm") {
        ("<>", 0xef4444)
    } else if lower.ends_with(".css") || lower.ends_with(".scss") {
        ("#", 0x0ea5e9)
    } else if lower == "dockerfile" || lower.ends_with(".dockerfile") {
        ("dk", 0x2563eb)
    } else {
        ("·", 0x9ca3af)
    }
}
