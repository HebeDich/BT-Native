//! SQLite storage layer schema-compatible with `aaPanel/bt-client` (`data/data.db`),
//! supporting transparent `BTx:` AES-128-ECB field encryption and encrypted JSON backup import/export.

use std::path::Path;
use std::sync::Arc;

use parking_lot::Mutex;
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};

use crate::cloud::CloudSyncConfig;
use crate::crypto::{
    decrypt_db_field, default_import_export_decrypt, default_import_export_encrypt,
    derive_db_aes_key, encrypt_db_field, md5_hex,
};
use crate::error::{BtError, Result};
use crate::models::{
    AppSettings, BatchCrontab, BatchExecRecord, BatchScript, BatchSoftware, CommonShell,
    PanelAuthType, PanelDownload, PanelGroup, PanelInfo, ProxyInfo, ProxyType, ScreenRecording,
    SshAuthType, SshGroup, SshHostInfo,
};

#[derive(Clone)]
pub struct BtDatabase {
    conn: Arc<Mutex<Connection>>,
    aes_key: Arc<Mutex<Option<String>>>,
}

#[derive(Debug, Serialize, Deserialize)]
struct PanelBackupGroup {
    group: PanelGroup,
    panel_list: Vec<PanelInfo>,
}

#[derive(Debug, Serialize, Deserialize)]
struct SshBackupGroup {
    group: SshGroup,
    ssh_data: Vec<SshHostInfo>,
}

impl BtDatabase {
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        if let Some(parent) = path.as_ref().parent() {
            std::fs::create_dir_all(parent)?;
        }
        let conn = Connection::open(path)?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        let db = Self {
            conn: Arc::new(Mutex::new(conn)),
            aes_key: Arc::new(Mutex::new(None)),
        };
        db.init_schema()?;
        Ok(db)
    }

    pub fn open_in_memory() -> Result<Self> {
        let conn = Connection::open_in_memory()?;
        let db = Self {
            conn: Arc::new(Mutex::new(conn)),
            aes_key: Arc::new(Mutex::new(None)),
        };
        db.init_schema()?;
        Ok(db)
    }

    /// Sets the active DB encryption key derived from a 32-char password hash
    /// (compatible with `sqlite.js:getAesKey`).
    pub fn set_password_hash(&self, password_hash: Option<&str>) {
        let mut guard = self.aes_key.lock();
        *guard = password_hash.and_then(derive_db_aes_key);
    }

    fn current_key(&self) -> Option<String> {
        self.aes_key.lock().clone()
    }

    fn init_schema(&self) -> Result<()> {
        let conn = self.conn.lock();
        conn.execute_batch(
            r#"
            CREATE TABLE IF NOT EXISTS panel_info (
                panel_id INTEGER PRIMARY KEY AUTOINCREMENT,
                group_id INTEGER DEFAULT 0,
                title TEXT DEFAULT "",
                url TEXT DEFAULT "",
                auth_type INTEGER DEFAULT 0,
                api_token TEXT DEFAULT "",
                admin_path TEXT DEFAULT "",
                username TEXT DEFAULT "",
                password TEXT DEFAULT "",
                addtime INTEGER DEFAULT 0,
                status INTEGER DEFAULT 0,
                ov INTEGER DEFAULT -1,
                server_id TEXT DEFAULT "",
                proxy_id INTEGER DEFAULT 0,
                common_use INTEGER DEFAULT 0,
                area TEXT DEFAULT "",
                current_disk TEXT DEFAULT "",
                end_time INTEGER DEFAULT 0,
                renew_price TEXT DEFAULT ""
            );

            CREATE TABLE IF NOT EXISTS panel_group (
                group_id INTEGER PRIMARY KEY AUTOINCREMENT,
                group_name TEXT DEFAULT ""
            );

            CREATE TABLE IF NOT EXISTS panel_download (
                download_id INTEGER PRIMARY KEY AUTOINCREMENT,
                url TEXT DEFAULT "",
                filename TEXT DEFAULT "",
                file_size INTEGER DEFAULT 0,
                save_path TEXT DEFAULT "",
                start_time INTEGER DEFAULT 0,
                end_time INTEGER DEFAULT 0,
                update_time INTEGER DEFAULT 0,
                time_consuming INTEGER DEFAULT 0,
                progress INTEGER DEFAULT 0,
                received_size INTEGER DEFAULT 0,
                speed TEXT DEFAULT "",
                status INTEGER DEFAULT 0,
                error_msg TEXT DEFAULT ""
            );

            CREATE TABLE IF NOT EXISTS panel_delete (
                delete_id INTEGER PRIMARY KEY AUTOINCREMENT,
                url_hash TEXT DEFAULT "",
                delete_time INTEGER DEFAULT 0
            );

            CREATE TABLE IF NOT EXISTS ssh_info (
                ssh_id INTEGER PRIMARY KEY AUTOINCREMENT,
                group_id INTEGER DEFAULT 0,
                title TEXT DEFAULT "",
                host TEXT DEFAULT "",
                port INTEGER DEFAULT 22,
                auth_type INTEGER DEFAULT 0,
                username TEXT DEFAULT "",
                password TEXT DEFAULT "",
                private_key TEXT DEFAULT "",
                key_passphrase TEXT DEFAULT "",
                addtime INTEGER DEFAULT 0,
                status INTEGER DEFAULT 0,
                proxy_id INTEGER DEFAULT 0,
                common_use INTEGER DEFAULT 0,
                is_recording INTEGER DEFAULT 0,
                os_type TEXT DEFAULT "Linux",
                os_name TEXT DEFAULT "Linux",
                mstsc_options TEXT DEFAULT "{}",
                area TEXT DEFAULT "",
                sort INTEGER DEFAULT 0,
                end_time INTEGER DEFAULT 0,
                renew_price TEXT DEFAULT ""
            );

            CREATE TABLE IF NOT EXISTS ssh_group (
                group_id INTEGER PRIMARY KEY AUTOINCREMENT,
                group_name TEXT DEFAULT ""
            );

            CREATE TABLE IF NOT EXISTS sftp_download (
                download_id INTEGER PRIMARY KEY AUTOINCREMENT,
                ssh_id INTEGER DEFAULT 0,
                src_filename TEXT DEFAULT "",
                filename TEXT DEFAULT "",
                file_size INTEGER DEFAULT 0,
                save_path TEXT DEFAULT "",
                start_time INTEGER DEFAULT 0,
                end_time INTEGER DEFAULT 0,
                update_time INTEGER DEFAULT 0,
                time_consuming INTEGER DEFAULT 0,
                progress INTEGER DEFAULT 0,
                received_size INTEGER DEFAULT 0,
                speed TEXT DEFAULT "",
                status INTEGER DEFAULT 0,
                error_msg TEXT DEFAULT ""
            );

            CREATE TABLE IF NOT EXISTS ssh_delete (
                delete_id INTEGER PRIMARY KEY AUTOINCREMENT,
                host_hash TEXT DEFAULT "",
                delete_time INTEGER DEFAULT 0
            );

            CREATE TABLE IF NOT EXISTS common_shell (
                shell_id INTEGER PRIMARY KEY AUTOINCREMENT,
                title TEXT DEFAULT "",
                content TEXT DEFAULT "",
                total INTEGER DEFAULT 0,
                addtime INTEGER DEFAULT 0
            );

            CREATE TABLE IF NOT EXISTS screen_recording (
                record_id INTEGER PRIMARY KEY AUTOINCREMENT,
                ssh_id INTEGER DEFAULT 0,
                ssh_user TEXT DEFAULT "",
                start_time INTEGER DEFAULT 0,
                end_time INTEGER DEFAULT 0,
                filename TEXT DEFAULT ""
            );

            CREATE TABLE IF NOT EXISTS proxy_info (
                proxy_id INTEGER PRIMARY KEY AUTOINCREMENT,
                proxy_name TEXT DEFAULT "",
                proxy_ip TEXT DEFAULT "",
                proxy_port INTEGER DEFAULT 0,
                proxy_status INTEGER DEFAULT 0,
                proxy_type INTEGER DEFAULT 0,
                proxy_username TEXT DEFAULT "",
                proxy_password TEXT DEFAULT "",
                addtime INTEGER DEFAULT 0,
                update_time INTEGER DEFAULT 0
            );

            CREATE TABLE IF NOT EXISTS logs (
                log_id INTEGER PRIMARY KEY AUTOINCREMENT,
                log_state INTEGER DEFAULT 0,
                log_type INTEGER DEFAULT 0,
                log_time INTEGER DEFAULT 0,
                log_content TEXT DEFAULT ""
            );

            CREATE TABLE IF NOT EXISTS ssh_logs (
                ssh_log_id INTEGER PRIMARY KEY AUTOINCREMENT,
                ssh_id INTEGER DEFAULT 0,
                log_time INTEGER DEFAULT 0,
                log_content TEXT DEFAULT ""
            );

            CREATE TABLE IF NOT EXISTS panel_logs (
                panel_log_id INTEGER PRIMARY KEY AUTOINCREMENT,
                panel_id INTEGER DEFAULT 0,
                log_time INTEGER DEFAULT 0,
                log_content TEXT DEFAULT ""
            );

            CREATE TABLE IF NOT EXISTS panel_load_average (
                load_id INTEGER PRIMARY KEY AUTOINCREMENT,
                panel_id INTEGER DEFAULT 0,
                five_minute TEXT DEFAULT "",
                ten_minute TEXT DEFAULT "",
                fifteen_minute TEXT DEFAULT "",
                cpu_usage TEXT DEFAULT "",
                memory_usage TEXT DEFAULT "",
                network_up TEXT DEFAULT "",
                network_down TEXT DEFAULT "",
                status INTEGER DEFAULT 0,
                update_time INTEGER DEFAULT 0
            );

            CREATE TABLE IF NOT EXISTS ssh_load_average (
                load_id INTEGER PRIMARY KEY AUTOINCREMENT,
                ssh_id INTEGER DEFAULT 0,
                five_minute TEXT DEFAULT "",
                ten_minute TEXT DEFAULT "",
                fifteen_minute TEXT DEFAULT "",
                cpu_usage TEXT DEFAULT "",
                memory_usage TEXT DEFAULT "",
                status INTEGER DEFAULT 0,
                update_time INTEGER DEFAULT 0
            );

            CREATE TABLE IF NOT EXISTS assets_info (
                asset_id INTEGER PRIMARY KEY AUTOINCREMENT,
                asset_type INTEGER DEFAULT 0,
                asset_name TEXT DEFAULT "",
                asset_ip TEXT DEFAULT "",
                asset_status INTEGER DEFAULT 0,
                use_to TEXT DEFAULT "",
                admin TEXT DEFAULT "",
                area TEXT DEFAULT "",
                renew_price TEXT DEFAULT "",
                price TEXT DEFAULT "",
                end_time INTEGER DEFAULT 0,
                content TEXT DEFAULT "",
                addtime INTEGER DEFAULT 0,
                update_time INTEGER DEFAULT 0
            );

            CREATE TABLE IF NOT EXISTS kv_settings (
                key TEXT PRIMARY KEY,
                value TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS batch_scripts (
                script_id INTEGER PRIMARY KEY AUTOINCREMENT,
                name TEXT NOT NULL DEFAULT "",
                category TEXT NOT NULL DEFAULT "通用",
                content TEXT NOT NULL DEFAULT "",
                created_at INTEGER DEFAULT 0
            );

            CREATE TABLE IF NOT EXISTS batch_records (
                record_id INTEGER PRIMARY KEY AUTOINCREMENT,
                script_id INTEGER DEFAULT 0,
                script_name TEXT DEFAULT "",
                ssh_id INTEGER DEFAULT 0,
                host_title TEXT DEFAULT "",
                success INTEGER DEFAULT 0,
                exit_code INTEGER DEFAULT 0,
                output TEXT DEFAULT "",
                duration_ms INTEGER DEFAULT 0,
                executed_at INTEGER DEFAULT 0
            );

            CREATE TABLE IF NOT EXISTS batch_crontabs (
                crontab_id INTEGER PRIMARY KEY AUTOINCREMENT,
                name TEXT NOT NULL DEFAULT "",
                schedule TEXT NOT NULL DEFAULT "0 3 * * *",
                command TEXT NOT NULL DEFAULT "",
                target_ssh_ids TEXT NOT NULL DEFAULT "",
                enabled INTEGER DEFAULT 1,
                last_run_at INTEGER DEFAULT 0,
                created_at INTEGER DEFAULT 0
            );

            CREATE TABLE IF NOT EXISTS batch_software (
                soft_id INTEGER PRIMARY KEY AUTOINCREMENT,
                name TEXT NOT NULL DEFAULT "",
                category TEXT NOT NULL DEFAULT "运维工具",
                version TEXT NOT NULL DEFAULT "latest",
                description TEXT NOT NULL DEFAULT "",
                check_cmd TEXT NOT NULL DEFAULT "",
                install_cmd TEXT NOT NULL DEFAULT "",
                uninstall_cmd TEXT NOT NULL DEFAULT "",
                created_at INTEGER DEFAULT 0
            );
            "#,
        )?;
        // Ensure forward-compatible columns when opening an existing legacy bt-client data.db
        Self::ensure_column(&conn, "panel_info", "current_disk", "TEXT DEFAULT \"\"")?;
        Self::ensure_column(&conn, "panel_info", "end_time", "INTEGER DEFAULT 0")?;
        Self::ensure_column(&conn, "panel_info", "renew_price", "TEXT DEFAULT \"\"")?;
        Self::ensure_column(&conn, "ssh_info", "key_passphrase", "TEXT DEFAULT \"\"")?;
        Self::ensure_column(&conn, "ssh_info", "sort", "INTEGER DEFAULT 0")?;
        Self::ensure_column(&conn, "ssh_info", "end_time", "INTEGER DEFAULT 0")?;
        Self::ensure_column(&conn, "ssh_info", "renew_price", "TEXT DEFAULT \"\"")?;
        Ok(())
    }

    fn ensure_column(conn: &Connection, table: &str, column: &str, spec: &str) -> Result<()> {
        let mut stmt = conn.prepare(&format!("PRAGMA table_info({table})"))?;
        let exists = stmt
            .query_map([], |r| r.get::<_, String>(1))?
            .filter_map(|r| r.ok())
            .any(|name| name == column);
        if !exists {
            conn.execute(&format!("ALTER TABLE {table} ADD COLUMN {column} {spec}"), [])?;
        }
        Ok(())
    }

    // -------------------------------------------------------------------------
    // Panel Groups & Panels
    // -------------------------------------------------------------------------

    pub fn list_panel_groups(&self) -> Result<Vec<PanelGroup>> {
        let conn = self.conn.lock();
        let mut stmt = conn.prepare("SELECT group_id, group_name FROM panel_group ORDER BY group_id ASC")?;
        let rows = stmt
            .query_map([], |r| {
                Ok(PanelGroup {
                    group_id: r.get(0)?,
                    group_name: r.get(1)?,
                })
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn create_panel_group(&self, name: &str) -> Result<i64> {
        let conn = self.conn.lock();
        conn.execute("INSERT INTO panel_group (group_name) VALUES (?1)", params![name])?;
        Ok(conn.last_insert_rowid())
    }

    pub fn delete_panel_group(&self, group_id: i64) -> Result<()> {
        let conn = self.conn.lock();
        conn.execute("UPDATE panel_info SET group_id = 0 WHERE group_id = ?1", params![group_id])?;
        conn.execute("DELETE FROM panel_group WHERE group_id = ?1", params![group_id])?;
        Ok(())
    }

    pub fn rename_panel_group(&self, group_id: i64, new_name: &str) -> Result<()> {
        let conn = self.conn.lock();
        conn.execute(
            "UPDATE panel_group SET group_name = ?1 WHERE group_id = ?2",
            params![new_name, group_id],
        )?;
        Ok(())
    }

    pub fn set_panel_common_use(&self, panel_id: i64, common_use: bool) -> Result<()> {
        let conn = self.conn.lock();
        conn.execute(
            "UPDATE panel_info SET common_use = ?1 WHERE panel_id = ?2",
            params![if common_use { 1 } else { 0 }, panel_id],
        )?;
        Ok(())
    }

    pub fn list_panels(&self, group_id: Option<i64>, search: Option<&str>) -> Result<Vec<PanelInfo>> {
        let conn = self.conn.lock();
        let key = self.current_key();
        let mut sql = String::from(
            "SELECT panel_id, group_id, title, url, auth_type, api_token, admin_path,
                    username, password, addtime, status, ov, server_id, proxy_id,
                    common_use, area, current_disk, end_time, renew_price
             FROM panel_info WHERE 1=1",
        );
        let mut conds: Vec<rusqlite::types::Value> = Vec::new();
        if let Some(gid) = group_id {
            if gid >= 0 {
                sql.push_str(" AND group_id = ?");
                conds.push(gid.into());
            }
        }
        if let Some(q) = search.map(str::trim).filter(|s| !s.is_empty()) {
            sql.push_str(" AND (title LIKE ? OR url LIKE ?)");
            let pat = format!("%{q}%");
            conds.push(pat.clone().into());
            conds.push(pat.into());
        }
        sql.push_str(" ORDER BY common_use DESC, panel_id DESC");

        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt
            .query_map(rusqlite::params_from_iter(conds), |r| {
                Ok(Self::row_to_panel(r, key.as_deref()))
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn get_panel(&self, panel_id: i64) -> Result<Option<PanelInfo>> {
        let conn = self.conn.lock();
        let key = self.current_key();
        let mut stmt = conn.prepare(
            "SELECT panel_id, group_id, title, url, auth_type, api_token, admin_path,
                    username, password, addtime, status, ov, server_id, proxy_id,
                    common_use, area, current_disk, end_time, renew_price
             FROM panel_info WHERE panel_id = ?1",
        )?;
        let res = stmt
            .query_row(params![panel_id], |r| Ok(Self::row_to_panel(r, key.as_deref())))
            .optional()?;
        Ok(res)
    }

    pub fn upsert_panel(&self, panel: &PanelInfo) -> Result<i64> {
        let conn = self.conn.lock();
        let key = self.current_key();
        let k = key.as_deref();
        let api_token = encrypt_db_field(&panel.api_token, k);
        let admin_path = encrypt_db_field(&panel.admin_path, k);
        let username = encrypt_db_field(&panel.username, k);
        let password = encrypt_db_field(&panel.password, k);
        let server_id = encrypt_db_field(&panel.server_id, k);

        if panel.panel_id > 0 {
            conn.execute(
                "UPDATE panel_info SET
                    group_id=?1, title=?2, url=?3, auth_type=?4, api_token=?5,
                    admin_path=?6, username=?7, password=?8, status=?9, ov=?10,
                    server_id=?11, proxy_id=?12, common_use=?13, area=?14,
                    current_disk=?15, end_time=?16, renew_price=?17
                 WHERE panel_id=?18",
                params![
                    panel.group_id,
                    panel.title,
                    panel.url,
                    panel.auth_type as i32,
                    api_token,
                    admin_path,
                    username,
                    password,
                    panel.status,
                    panel.ov,
                    server_id,
                    panel.proxy_id,
                    panel.common_use,
                    panel.area,
                    panel.current_disk,
                    panel.end_time,
                    panel.renew_price,
                    panel.panel_id
                ],
            )?;
            Ok(panel.panel_id)
        } else {
            let now = if panel.addtime > 0 {
                panel.addtime
            } else {
                chrono::Utc::now().timestamp()
            };
            conn.execute(
                "INSERT INTO panel_info (
                    group_id, title, url, auth_type, api_token, admin_path,
                    username, password, addtime, status, ov, server_id,
                    proxy_id, common_use, area, current_disk, end_time, renew_price
                 ) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18)",
                params![
                    panel.group_id,
                    panel.title,
                    panel.url,
                    panel.auth_type as i32,
                    api_token,
                    admin_path,
                    username,
                    password,
                    now,
                    panel.status,
                    panel.ov,
                    server_id,
                    panel.proxy_id,
                    panel.common_use,
                    panel.area,
                    panel.current_disk,
                    panel.end_time,
                    panel.renew_price,
                ],
            )?;
            Ok(conn.last_insert_rowid())
        }
    }

    pub fn delete_panel(&self, panel_id: i64) -> Result<()> {
        let conn = self.conn.lock();
        conn.execute("DELETE FROM panel_info WHERE panel_id = ?1", params![panel_id])?;
        Ok(())
    }

    /// Exports all panel groups & panels in `bt-client`'s encrypted JSON backup format.
    pub fn export_panels_encrypted(&self) -> Result<String> {
        let mut groups = self.list_panel_groups()?;
        groups.push(PanelGroup {
            group_id: 0,
            group_name: "默认".into(),
        });
        let panels = self.list_panels(None, None)?;
        let bundle: Vec<PanelBackupGroup> = groups
            .into_iter()
            .map(|g| {
                let panel_list = panels
                    .iter()
                    .filter(|p| p.group_id == g.group_id)
                    .cloned()
                    .collect();
                PanelBackupGroup {
                    group: g,
                    panel_list,
                }
            })
            .collect();
        let json = serde_json::to_string(&bundle)?;
        default_import_export_encrypt(&json)
    }

    /// Imports panels from either plaintext JSON or `bt-client` default AES-CBC encrypted backup.
    pub fn import_panels_backup(&self, raw: &str) -> Result<usize> {
        let trimmed = raw.trim();
        let json_str = if trimmed.starts_with('[') {
            trimmed.to_string()
        } else {
            default_import_export_decrypt(trimmed)?
        };
        let bundle: Vec<PanelBackupGroup> = serde_json::from_str(&json_str)?;
        let existing_urls: std::collections::HashSet<String> = self
            .list_panels(None, None)?
            .into_iter()
            .map(|p| p.url)
            .collect();
        let mut imported = 0usize;
        for entry in bundle {
            let group_id = if entry.group.group_id > 0 && !entry.group.group_name.trim().is_empty() {
                self.get_or_create_panel_group(entry.group.group_name.trim())?
            } else {
                0
            };
            for mut p in entry.panel_list {
                if p.url.trim().is_empty() || existing_urls.contains(&p.url) {
                    continue;
                }
                p.panel_id = 0;
                p.group_id = group_id;
                p.addtime = chrono::Utc::now().timestamp();
                self.upsert_panel(&p)?;
                imported += 1;
            }
        }
        Ok(imported)
    }

    pub fn get_or_create_panel_group(&self, name: &str) -> Result<i64> {
        {
            let conn = self.conn.lock();
            if let Some(id) = conn
                .query_row(
                    "SELECT group_id FROM panel_group WHERE group_name = ?1",
                    params![name],
                    |r| r.get::<_, i64>(0),
                )
                .optional()?
            {
                return Ok(id);
            }
        }
        self.create_panel_group(name)
    }

    fn row_to_panel(r: &rusqlite::Row<'_>, key: Option<&str>) -> PanelInfo {
        let raw_title: String = r.get(2).unwrap_or_default();
        let url: String = r.get(3).unwrap_or_default();
        PanelInfo {
            panel_id: r.get(0).unwrap_or_default(),
            group_id: r.get(1).unwrap_or_default(),
            title: if raw_title.is_empty() {
                url.clone()
            } else {
                raw_title
            },
            url,
            auth_type: PanelAuthType::from(r.get::<_, i32>(4).unwrap_or(0)),
            api_token: decrypt_db_field(&r.get::<_, String>(5).unwrap_or_default(), key),
            admin_path: decrypt_db_field(&r.get::<_, String>(6).unwrap_or_default(), key),
            username: decrypt_db_field(&r.get::<_, String>(7).unwrap_or_default(), key),
            password: decrypt_db_field(&r.get::<_, String>(8).unwrap_or_default(), key),
            addtime: r.get(9).unwrap_or_default(),
            status: r.get(10).unwrap_or_default(),
            ov: r.get(11).unwrap_or(-1),
            server_id: decrypt_db_field(&r.get::<_, String>(12).unwrap_or_default(), key),
            proxy_id: r.get(13).unwrap_or_default(),
            common_use: r.get(14).unwrap_or_default(),
            area: r.get(15).unwrap_or_default(),
            current_disk: r.get(16).unwrap_or_default(),
            end_time: r.get(17).unwrap_or_default(),
            renew_price: r.get(18).unwrap_or_default(),
        }
    }

    // -------------------------------------------------------------------------
    // Panel Downloads
    // -------------------------------------------------------------------------

    pub fn insert_panel_download(&self, dl: &PanelDownload) -> Result<i64> {
        let conn = self.conn.lock();
        conn.execute(
            "INSERT INTO panel_download (
                url, filename, file_size, save_path, start_time, end_time,
                update_time, time_consuming, progress, received_size, speed, status, error_msg
             ) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13)",
            params![
                dl.url,
                dl.filename,
                dl.file_size,
                dl.save_path,
                dl.start_time,
                dl.end_time,
                dl.update_time,
                dl.time_consuming,
                dl.progress,
                dl.received_size,
                dl.speed,
                dl.status,
                dl.error_msg
            ],
        )?;
        Ok(conn.last_insert_rowid())
    }

    pub fn update_panel_download(&self, dl: &PanelDownload) -> Result<()> {
        let conn = self.conn.lock();
        conn.execute(
            "UPDATE panel_download SET
                file_size=?1, save_path=?2, end_time=?3, update_time=?4,
                time_consuming=?5, progress=?6, received_size=?7, speed=?8,
                status=?9, error_msg=?10
             WHERE download_id=?11",
            params![
                dl.file_size,
                dl.save_path,
                dl.end_time,
                dl.update_time,
                dl.time_consuming,
                dl.progress,
                dl.received_size,
                dl.speed,
                dl.status,
                dl.error_msg,
                dl.download_id
            ],
        )?;
        Ok(())
    }

    pub fn list_panel_downloads(&self, limit: usize) -> Result<Vec<PanelDownload>> {
        let conn = self.conn.lock();
        let mut stmt = conn.prepare(
            "SELECT download_id, url, filename, file_size, save_path, start_time, end_time,
                    update_time, time_consuming, progress, received_size, speed, status, error_msg
             FROM panel_download ORDER BY download_id DESC LIMIT ?1",
        )?;
        let rows = stmt
            .query_map(params![limit as i64], |r| {
                Ok(PanelDownload {
                    download_id: r.get(0)?,
                    url: r.get(1)?,
                    filename: r.get(2)?,
                    file_size: r.get(3)?,
                    save_path: r.get(4)?,
                    start_time: r.get(5)?,
                    end_time: r.get(6)?,
                    update_time: r.get(7)?,
                    time_consuming: r.get(8)?,
                    progress: r.get(9)?,
                    received_size: r.get(10)?,
                    speed: r.get(11)?,
                    status: r.get(12)?,
                    error_msg: r.get(13)?,
                })
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn delete_panel_download(&self, download_id: i64) -> Result<()> {
        let conn = self.conn.lock();
        conn.execute(
            "DELETE FROM panel_download WHERE download_id = ?1",
            params![download_id],
        )?;
        Ok(())
    }

    // -------------------------------------------------------------------------
    // SSH Groups & Hosts
    // -------------------------------------------------------------------------

    pub fn list_ssh_groups(&self) -> Result<Vec<SshGroup>> {
        let conn = self.conn.lock();
        let mut stmt = conn.prepare("SELECT group_id, group_name FROM ssh_group ORDER BY group_id ASC")?;
        let rows = stmt
            .query_map([], |r| {
                Ok(SshGroup {
                    group_id: r.get(0)?,
                    group_name: r.get(1)?,
                })
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn create_ssh_group(&self, name: &str) -> Result<i64> {
        let conn = self.conn.lock();
        conn.execute("INSERT INTO ssh_group (group_name) VALUES (?1)", params![name])?;
        Ok(conn.last_insert_rowid())
    }

    pub fn rename_ssh_group(&self, group_id: i64, new_name: &str) -> Result<()> {
        let conn = self.conn.lock();
        conn.execute(
            "UPDATE ssh_group SET group_name = ?1 WHERE group_id = ?2",
            params![new_name, group_id],
        )?;
        Ok(())
    }

    pub fn delete_ssh_group(&self, group_id: i64) -> Result<()> {
        let conn = self.conn.lock();
        conn.execute("UPDATE ssh_info SET group_id = 0 WHERE group_id = ?1", params![group_id])?;
        conn.execute("DELETE FROM ssh_group WHERE group_id = ?1", params![group_id])?;
        Ok(())
    }

    /// Exports all SSH groups & hosts in `bt-client`'s encrypted JSON backup format (`term.js`).
    pub fn export_ssh_encrypted(&self) -> Result<String> {
        let mut groups = self.list_ssh_groups()?;
        groups.push(SshGroup {
            group_id: 0,
            group_name: "默认".into(),
        });
        let hosts = self.list_ssh_hosts(None, None)?;
        let bundle: Vec<SshBackupGroup> = groups
            .into_iter()
            .map(|g| {
                let ssh_data = hosts
                    .iter()
                    .filter(|h| h.group_id == g.group_id)
                    .cloned()
                    .collect();
                SshBackupGroup { group: g, ssh_data }
            })
            .collect();
        let json = serde_json::to_string(&bundle)?;
        default_import_export_encrypt(&json)
    }

    /// Imports SSH hosts from plaintext JSON or `bt-client` encrypted backup (`term.js`).
    pub fn import_ssh_backup(&self, raw: &str) -> Result<usize> {
        let trimmed = raw.trim();
        let json_str = if trimmed.starts_with('[') {
            trimmed.to_string()
        } else {
            default_import_export_decrypt(trimmed)?
        };
        let bundle: Vec<SshBackupGroup> = serde_json::from_str(&json_str)?;
        let existing: std::collections::HashSet<(String, u16)> = self
            .list_ssh_hosts(None, None)?
            .into_iter()
            .map(|h| (h.host, h.port))
            .collect();
        let mut imported = 0usize;
        for entry in bundle {
            let gid = if entry.group.group_id > 0 && !entry.group.group_name.trim().is_empty() {
                self.get_or_create_ssh_group(entry.group.group_name.trim())?
            } else {
                0
            };
            for mut h in entry.ssh_data {
                if h.host.trim().is_empty() || existing.contains(&(h.host.clone(), h.port)) {
                    continue;
                }
                h.ssh_id = 0;
                h.group_id = gid;
                h.addtime = chrono::Utc::now().timestamp();
                self.upsert_ssh_host(&h)?;
                imported += 1;
            }
        }
        Ok(imported)
    }

    pub fn get_or_create_ssh_group(&self, name: &str) -> Result<i64> {
        {
            let conn = self.conn.lock();
            if let Some(id) = conn
                .query_row(
                    "SELECT group_id FROM ssh_group WHERE group_name = ?1",
                    params![name],
                    |r| r.get::<_, i64>(0),
                )
                .optional()?
            {
                return Ok(id);
            }
        }
        self.create_ssh_group(name)
    }

    pub fn list_ssh_hosts(&self, group_id: Option<i64>, search: Option<&str>) -> Result<Vec<SshHostInfo>> {
        let conn = self.conn.lock();
        let key = self.current_key();
        let mut sql = String::from(
            "SELECT ssh_id, group_id, title, host, port, auth_type, username, password,
                    private_key, key_passphrase, addtime, status, proxy_id, common_use,
                    is_recording, os_type, os_name, mstsc_options, area, sort,
                    end_time, renew_price
             FROM ssh_info WHERE 1=1",
        );
        let mut conds: Vec<rusqlite::types::Value> = Vec::new();
        if let Some(gid) = group_id {
            if gid >= 0 {
                sql.push_str(" AND group_id = ?");
                conds.push(gid.into());
            }
        }
        if let Some(q) = search.map(str::trim).filter(|s| !s.is_empty()) {
            sql.push_str(" AND (title LIKE ? OR host LIKE ?)");
            let pat = format!("%{q}%");
            conds.push(pat.clone().into());
            conds.push(pat.into());
        }
        sql.push_str(" ORDER BY sort DESC, ssh_id DESC");

        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt
            .query_map(rusqlite::params_from_iter(conds), |r| {
                Ok(Self::row_to_ssh(r, key.as_deref()))
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn get_ssh_host(&self, ssh_id: i64) -> Result<Option<SshHostInfo>> {
        let conn = self.conn.lock();
        let key = self.current_key();
        let mut stmt = conn.prepare(
            "SELECT ssh_id, group_id, title, host, port, auth_type, username, password,
                    private_key, key_passphrase, addtime, status, proxy_id, common_use,
                    is_recording, os_type, os_name, mstsc_options, area, sort,
                    end_time, renew_price
             FROM ssh_info WHERE ssh_id = ?1",
        )?;
        let res = stmt
            .query_row(params![ssh_id], |r| Ok(Self::row_to_ssh(r, key.as_deref())))
            .optional()?;
        Ok(res)
    }

    pub fn upsert_ssh_host(&self, host: &SshHostInfo) -> Result<i64> {
        let conn = self.conn.lock();
        let key = self.current_key();
        let k = key.as_deref();
        let username = encrypt_db_field(&host.username, k);
        let password = encrypt_db_field(&host.password, k);
        let private_key = encrypt_db_field(&host.private_key, k);
        let key_passphrase = encrypt_db_field(&host.key_passphrase, k);
        let rec = if host.is_recording { 1 } else { 0 };

        if host.ssh_id > 0 {
            conn.execute(
                "UPDATE ssh_info SET
                    group_id=?1, title=?2, host=?3, port=?4, auth_type=?5, username=?6,
                    password=?7, private_key=?8, key_passphrase=?9, status=?10,
                    proxy_id=?11, common_use=?12, is_recording=?13, os_type=?14,
                    os_name=?15, mstsc_options=?16, area=?17, sort=?18,
                    end_time=?19, renew_price=?20
                 WHERE ssh_id=?21",
                params![
                    host.group_id,
                    host.title,
                    host.host,
                    host.port as i64,
                    host.auth_type as i32,
                    username,
                    password,
                    private_key,
                    key_passphrase,
                    host.status,
                    host.proxy_id,
                    host.common_use,
                    rec,
                    host.os_type,
                    host.os_name,
                    host.mstsc_options,
                    host.area,
                    host.sort,
                    host.end_time,
                    host.renew_price,
                    host.ssh_id
                ],
            )?;
            Ok(host.ssh_id)
        } else {
            let now = if host.addtime > 0 {
                host.addtime
            } else {
                chrono::Utc::now().timestamp()
            };
            conn.execute(
                "INSERT INTO ssh_info (
                    group_id, title, host, port, auth_type, username, password,
                    private_key, key_passphrase, addtime, status, proxy_id, common_use,
                    is_recording, os_type, os_name, mstsc_options, area, sort,
                    end_time, renew_price
                 ) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20,?21)",
                params![
                    host.group_id,
                    host.title,
                    host.host,
                    host.port as i64,
                    host.auth_type as i32,
                    username,
                    password,
                    private_key,
                    key_passphrase,
                    now,
                    host.status,
                    host.proxy_id,
                    host.common_use,
                    rec,
                    host.os_type,
                    host.os_name,
                    host.mstsc_options,
                    host.area,
                    host.sort,
                    host.end_time,
                    host.renew_price,
                ],
            )?;
            Ok(conn.last_insert_rowid())
        }
    }

    pub fn delete_ssh_host(&self, ssh_id: i64) -> Result<()> {
        let conn = self.conn.lock();
        conn.execute("DELETE FROM ssh_info WHERE ssh_id = ?1", params![ssh_id])?;
        Ok(())
    }

    fn row_to_ssh(r: &rusqlite::Row<'_>, key: Option<&str>) -> SshHostInfo {
        let raw_title: String = r.get(2).unwrap_or_default();
        let host: String = r.get(3).unwrap_or_default();
        SshHostInfo {
            ssh_id: r.get(0).unwrap_or_default(),
            group_id: r.get(1).unwrap_or_default(),
            title: if raw_title.is_empty() {
                host.clone()
            } else {
                raw_title
            },
            host,
            port: r.get::<_, i64>(4).unwrap_or(22).clamp(1, 65535) as u16,
            auth_type: SshAuthType::from(r.get::<_, i32>(5).unwrap_or(0)),
            username: decrypt_db_field(&r.get::<_, String>(6).unwrap_or_default(), key),
            password: decrypt_db_field(&r.get::<_, String>(7).unwrap_or_default(), key),
            private_key: decrypt_db_field(&r.get::<_, String>(8).unwrap_or_default(), key),
            key_passphrase: decrypt_db_field(&r.get::<_, String>(9).unwrap_or_default(), key),
            addtime: r.get(10).unwrap_or_default(),
            status: r.get(11).unwrap_or_default(),
            proxy_id: r.get(12).unwrap_or_default(),
            common_use: r.get(13).unwrap_or_default(),
            is_recording: r.get::<_, i32>(14).unwrap_or(0) != 0,
            os_type: r.get(15).unwrap_or_else(|_| "Linux".into()),
            os_name: r.get(16).unwrap_or_else(|_| "Linux".into()),
            mstsc_options: r.get(17).unwrap_or_else(|_| "{}".into()),
            area: r.get(18).unwrap_or_default(),
            sort: r.get(19).unwrap_or_default(),
            end_time: r.get(20).unwrap_or_default(),
            renew_price: r.get(21).unwrap_or_default(),
        }
    }

    // -------------------------------------------------------------------------
    // Proxies
    // -------------------------------------------------------------------------

    pub fn list_proxies(&self) -> Result<Vec<ProxyInfo>> {
        let conn = self.conn.lock();
        let key = self.current_key();
        let mut stmt = conn.prepare(
            "SELECT proxy_id, proxy_name, proxy_ip, proxy_port, proxy_status,
                    proxy_type, proxy_username, proxy_password, addtime, update_time
             FROM proxy_info ORDER BY proxy_id DESC",
        )?;
        let rows = stmt
            .query_map([], |r| Ok(Self::row_to_proxy(r, key.as_deref())))?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn get_proxy(&self, proxy_id: i64) -> Result<Option<ProxyInfo>> {
        if proxy_id <= 0 {
            return Ok(None);
        }
        let conn = self.conn.lock();
        let key = self.current_key();
        let mut stmt = conn.prepare(
            "SELECT proxy_id, proxy_name, proxy_ip, proxy_port, proxy_status,
                    proxy_type, proxy_username, proxy_password, addtime, update_time
             FROM proxy_info WHERE proxy_id = ?1",
        )?;
        let res = stmt
            .query_row(params![proxy_id], |r| Ok(Self::row_to_proxy(r, key.as_deref())))
            .optional()?;
        Ok(res)
    }

    pub fn upsert_proxy(&self, proxy: &ProxyInfo) -> Result<i64> {
        let conn = self.conn.lock();
        let key = self.current_key();
        let k = key.as_deref();
        let user = encrypt_db_field(&proxy.proxy_username, k);
        let pass = encrypt_db_field(&proxy.proxy_password, k);
        let now = chrono::Utc::now().timestamp();
        if proxy.proxy_id > 0 {
            conn.execute(
                "UPDATE proxy_info SET
                    proxy_name=?1, proxy_ip=?2, proxy_port=?3, proxy_status=?4,
                    proxy_type=?5, proxy_username=?6, proxy_password=?7, update_time=?8
                 WHERE proxy_id=?9",
                params![
                    proxy.proxy_name,
                    proxy.proxy_ip,
                    proxy.proxy_port as i64,
                    proxy.proxy_status,
                    proxy.proxy_type as i32,
                    user,
                    pass,
                    now,
                    proxy.proxy_id
                ],
            )?;
            Ok(proxy.proxy_id)
        } else {
            conn.execute(
                "INSERT INTO proxy_info (
                    proxy_name, proxy_ip, proxy_port, proxy_status, proxy_type,
                    proxy_username, proxy_password, addtime, update_time
                 ) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9)",
                params![
                    proxy.proxy_name,
                    proxy.proxy_ip,
                    proxy.proxy_port as i64,
                    proxy.proxy_status,
                    proxy.proxy_type as i32,
                    user,
                    pass,
                    now,
                    now
                ],
            )?;
            Ok(conn.last_insert_rowid())
        }
    }

    pub fn delete_proxy(&self, proxy_id: i64) -> Result<()> {
        let conn = self.conn.lock();
        conn.execute("UPDATE panel_info SET proxy_id = 0 WHERE proxy_id = ?1", params![proxy_id])?;
        conn.execute("UPDATE ssh_info SET proxy_id = 0 WHERE proxy_id = ?1", params![proxy_id])?;
        conn.execute("DELETE FROM proxy_info WHERE proxy_id = ?1", params![proxy_id])?;
        Ok(())
    }

    fn row_to_proxy(r: &rusqlite::Row<'_>, key: Option<&str>) -> ProxyInfo {
        ProxyInfo {
            proxy_id: r.get(0).unwrap_or_default(),
            proxy_name: r.get(1).unwrap_or_default(),
            proxy_ip: r.get(2).unwrap_or_default(),
            proxy_port: r.get::<_, i64>(3).unwrap_or(1080).clamp(1, 65535) as u16,
            proxy_status: r.get(4).unwrap_or_default(),
            proxy_type: ProxyType::from(r.get::<_, i32>(5).unwrap_or(0)),
            proxy_username: decrypt_db_field(&r.get::<_, String>(6).unwrap_or_default(), key),
            proxy_password: decrypt_db_field(&r.get::<_, String>(7).unwrap_or_default(), key),
            addtime: r.get(8).unwrap_or_default(),
            update_time: r.get(9).unwrap_or_default(),
        }
    }

    // -------------------------------------------------------------------------
    // Common Shell Snippets & Screen Recordings
    // -------------------------------------------------------------------------

    pub fn list_common_shells(&self) -> Result<Vec<CommonShell>> {
        let conn = self.conn.lock();
        let mut stmt = conn.prepare(
            "SELECT shell_id, title, content, total, addtime FROM common_shell ORDER BY total DESC, shell_id DESC",
        )?;
        let rows = stmt
            .query_map([], |r| {
                Ok(CommonShell {
                    shell_id: r.get(0)?,
                    title: r.get(1)?,
                    content: r.get(2)?,
                    total: r.get(3)?,
                    addtime: r.get(4)?,
                })
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn upsert_common_shell(&self, shell: &CommonShell) -> Result<i64> {
        let conn = self.conn.lock();
        if shell.shell_id > 0 {
            conn.execute(
                "UPDATE common_shell SET title=?1, content=?2, total=?3 WHERE shell_id=?4",
                params![shell.title, shell.content, shell.total, shell.shell_id],
            )?;
            Ok(shell.shell_id)
        } else {
            let now = chrono::Utc::now().timestamp();
            conn.execute(
                "INSERT INTO common_shell (title, content, total, addtime) VALUES (?1,?2,?3,?4)",
                params![shell.title, shell.content, shell.total, now],
            )?;
            Ok(conn.last_insert_rowid())
        }
    }

    pub fn increment_shell_usage(&self, shell_id: i64) -> Result<()> {
        let conn = self.conn.lock();
        conn.execute(
            "UPDATE common_shell SET total = total + 1 WHERE shell_id = ?1",
            params![shell_id],
        )?;
        Ok(())
    }

    pub fn delete_common_shell(&self, shell_id: i64) -> Result<()> {
        let conn = self.conn.lock();
        conn.execute("DELETE FROM common_shell WHERE shell_id = ?1", params![shell_id])?;
        Ok(())
    }

    pub fn insert_recording(&self, rec: &ScreenRecording) -> Result<i64> {
        let conn = self.conn.lock();
        conn.execute(
            "INSERT INTO screen_recording (ssh_id, ssh_user, start_time, end_time, filename)
             VALUES (?1,?2,?3,?4,?5)",
            params![rec.ssh_id, rec.ssh_user, rec.start_time, rec.end_time, rec.filename],
        )?;
        Ok(conn.last_insert_rowid())
    }

    pub fn finish_recording(&self, record_id: i64, end_time: i64) -> Result<()> {
        let conn = self.conn.lock();
        conn.execute(
            "UPDATE screen_recording SET end_time = ?1 WHERE record_id = ?2",
            params![end_time, record_id],
        )?;
        Ok(())
    }

    pub fn list_recordings(&self, ssh_id: Option<i64>) -> Result<Vec<ScreenRecording>> {
        let conn = self.conn.lock();
        let (sql, param): (&str, Option<i64>) = match ssh_id {
            Some(id) => (
                "SELECT record_id, ssh_id, ssh_user, start_time, end_time, filename
                 FROM screen_recording WHERE ssh_id = ?1 ORDER BY record_id DESC",
                Some(id),
            ),
            None => (
                "SELECT record_id, ssh_id, ssh_user, start_time, end_time, filename
                 FROM screen_recording ORDER BY record_id DESC",
                None,
            ),
        };
        let mut stmt = conn.prepare(sql)?;
        let mapper = |r: &rusqlite::Row<'_>| -> rusqlite::Result<ScreenRecording> {
            Ok(ScreenRecording {
                record_id: r.get(0)?,
                ssh_id: r.get(1)?,
                ssh_user: r.get(2)?,
                start_time: r.get(3)?,
                end_time: r.get(4)?,
                filename: r.get(5)?,
            })
        };
        let rows = match param {
            Some(id) => stmt.query_map(params![id], mapper)?,
            None => stmt.query_map([], mapper)?,
        }
        .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn delete_recording(&self, record_id: i64) -> Result<()> {
        let conn = self.conn.lock();
        conn.execute("DELETE FROM screen_recording WHERE record_id = ?1", params![record_id])?;
        Ok(())
    }

    // -------------------------------------------------------------------------
    // Settings
    // -------------------------------------------------------------------------

    pub fn load_settings(&self) -> Result<AppSettings> {
        let conn = self.conn.lock();
        let raw: Option<String> = conn
            .query_row(
                "SELECT value FROM kv_settings WHERE key = 'app_settings'",
                [],
                |r| r.get(0),
            )
            .optional()?;
        match raw {
            Some(s) => Ok(serde_json::from_str(&s).unwrap_or_default()),
            None => Ok(AppSettings::default()),
        }
    }

    pub fn save_settings(&self, settings: &AppSettings) -> Result<()> {
        let conn = self.conn.lock();
        let json = serde_json::to_string(settings)?;
        conn.execute(
            "INSERT INTO kv_settings (key, value) VALUES ('app_settings', ?1)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![json],
        )?;
        Ok(())
    }

    pub fn seed_defaults_if_empty(&self) -> Result<()> {
        if self.list_common_shells()?.is_empty() {
            let defaults = [
                ("查看系统负载", "uptime && free -h && df -h"),
                ("查看监听端口", "ss -tulnp"),
                ("实时进程监控", "top -bn1 | head -n 20"),
                ("宝塔面板状态", "bt status"),
                ("Docker 容器列表", "docker ps --format 'table {{.Names}}\\t{{.Status}}\\t{{.Ports}}'"),
            ];
            for (title, content) in defaults {
                self.upsert_common_shell(&CommonShell {
                    shell_id: 0,
                    title: title.into(),
                    content: content.into(),
                    total: 0,
                    addtime: 0,
                })?;
            }
        }
        if self.list_batch_scripts()?.is_empty() {
            let default_scripts = [
                ("系统健康巡检", "巡检", "hostname && uptime && free -h && df -hT /"),
                ("清理系统日志与缓存", "维护", "journalctl --vacuum-time=7d && sync"),
                ("检查宝塔与 Nginx 状态", "宝塔", "bt status && (systemctl status nginx --no-pager -l | head -n 15)"),
            ];
            for (name, cat, content) in default_scripts {
                self.upsert_batch_script(&BatchScript {
                    script_id: 0,
                    name: name.into(),
                    category: cat.into(),
                    content: content.into(),
                    created_at: 0,
                })?;
            }
        }
        if self.list_batch_software()?.is_empty() {
            let catalog = [
                (
                    "Trzsz (终端传文件)",
                    "传输工具",
                    "latest",
                    "配合终端内 trz/tsz 命令实现极速拖拽/弹窗传文件",
                    "command -v trz && trz --version",
                    "wget -O /tmp/trzsz.sh http://download.bt.cn/trzsz/trzsz.sh && bash /tmp/trzsz.sh && rm -f /tmp/trzsz.sh",
                    "rm -f /usr/local/bin/trz /usr/local/bin/tsz /usr/local/bin/trzsz",
                ),
                (
                    "Docker CE",
                    "容器运行时",
                    "stable",
                    "官方一键脚本安装 Docker 与 Docker Compose 插件",
                    "docker --version && docker compose version",
                    "curl -fsSL https://get.docker.com | sh && systemctl enable --now docker",
                    "systemctl stop docker || true; (apt-get remove -y docker-ce docker-ce-cli containerd.io || yum remove -y docker-ce docker-ce-cli containerd.io)",
                ),
                (
                    "Nginx",
                    "Web 服务",
                    "system",
                    "通过系统包管理器安装并启动 Nginx",
                    "nginx -v 2>&1 && systemctl is-active nginx",
                    "(apt-get update && apt-get install -y nginx || yum install -y nginx) && systemctl enable --now nginx",
                    "systemctl stop nginx || true; (apt-get remove -y nginx || yum remove -y nginx)",
                ),
                (
                    "Redis Server",
                    "数据库/缓存",
                    "system",
                    "安装并启用 Redis 内存缓存服务",
                    "redis-server --version",
                    "(apt-get update && apt-get install -y redis-server || yum install -y redis) && systemctl enable --now redis-server || systemctl enable --now redis",
                    "(apt-get remove -y redis-server || yum remove -y redis)",
                ),
                (
                    "基础运维工具包 (htop/tmux/jq/curl)",
                    "运维工具",
                    "system",
                    "批量部署常用 Linux 排障与终端复用工具",
                    "for b in htop tmux jq curl; do command -v $b; done",
                    "(apt-get update && apt-get install -y htop tmux jq curl unzip || yum install -y epel-release htop tmux jq curl unzip)",
                    "(apt-get remove -y htop tmux jq || yum remove -y htop tmux jq)",
                ),
                (
                    "宝塔 Linux 面板 LTS",
                    "面板服务",
                    "9.x LTS",
                    "批量安装宝塔面板稳定版 (兼容 bt-client 快捷命令)",
                    "bt status || test -d /www/server/panel",
                    "url=https://download.bt.cn/install/install_lts.sh;if [ -f /usr/bin/curl ];then curl -sSO $url;else wget -O install_lts.sh $url;fi;echo y | bash install_lts.sh bt-client",
                    "echo '请使用 bt 命令手动确认卸载，避免误删生产面板数据'",
                ),
            ];
            for (name, cat, ver, desc, check, inst, uninst) in catalog {
                self.upsert_batch_software(&BatchSoftware {
                    soft_id: 0,
                    name: name.into(),
                    category: cat.into(),
                    version: ver.into(),
                    description: desc.into(),
                    check_cmd: check.into(),
                    install_cmd: inst.into(),
                    uninstall_cmd: uninst.into(),
                    created_at: 0,
                })?;
            }
        }
        Ok(())
    }

    pub fn get_setting_str(&self, key: &str) -> Result<Option<String>> {
        let conn = self.conn.lock();
        conn.query_row("SELECT value FROM kv_settings WHERE key = ?1", params![key], |r| r.get(0))
            .optional()
            .map_err(BtError::from)
    }

    pub fn set_setting_str(&self, key: &str, value: &str) -> Result<()> {
        let conn = self.conn.lock();
        conn.execute(
            "INSERT INTO kv_settings (key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![key, value],
        )?;
        Ok(())
    }

    // -------------------------------------------------------------------------
    // Lock Screen Password & Full DB Re-Encryption (port of `index.js`)
    // -------------------------------------------------------------------------

    pub fn has_lock_password(&self) -> bool {
        self.get_setting_str("lock_password_hash")
            .ok()
            .flatten()
            .is_some_and(|s| !s.is_empty())
    }

    pub fn verify_lock_password(&self, password: &str) -> Result<bool> {
        let Some(stored) = self.get_setting_str("lock_password_hash")? else {
            return Ok(true);
        };
        if stored.is_empty() {
            return Ok(true);
        }
        let salt = self.get_setting_str("lock_password_salt")?.unwrap_or_default();
        let computed = md5_hex(&format!("{}{}", md5_hex(password), salt));
        if computed == stored {
            self.set_password_hash(Some(&computed));
            Ok(true)
        } else {
            Ok(false)
        }
    }

    /// Sets or changes the master lock password and re-encrypts all `panel_info`,
    /// `ssh_info`, and `proxy_info` sensitive columns in-place.
    pub fn set_lock_password(&self, new_password: &str) -> Result<()> {
        if new_password.len() < 4 {
            return Err(BtError::InvalidArgument("锁屏密码长度不能少于 4 位".into()));
        }
        let panels = self.list_panels(None, None)?;
        let hosts = self.list_ssh_hosts(None, None)?;
        let proxies = self.list_proxies()?;

        let salt = self
            .get_setting_str("lock_password_salt")?
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| uuid::Uuid::new_v4().simple().to_string()[..16].to_string());
        let new_hash = md5_hex(&format!("{}{}", md5_hex(new_password), salt));
        self.set_setting_str("lock_password_salt", &salt)?;
        self.set_setting_str("lock_password_hash", &new_hash)?;
        self.set_password_hash(Some(&new_hash));

        for p in &panels {
            self.upsert_panel(p)?;
        }
        for h in &hosts {
            self.upsert_ssh_host(h)?;
        }
        for pr in &proxies {
            self.upsert_proxy(pr)?;
        }
        Ok(())
    }

    /// Disables the lock password and decrypts all sensitive DB rows back to plaintext.
    pub fn clear_lock_password(&self) -> Result<()> {
        let panels = self.list_panels(None, None)?;
        let hosts = self.list_ssh_hosts(None, None)?;
        let proxies = self.list_proxies()?;
        self.set_setting_str("lock_password_hash", "")?;
        self.set_password_hash(None);
        for p in &panels {
            self.upsert_panel(p)?;
        }
        for h in &hosts {
            self.upsert_ssh_host(h)?;
        }
        for pr in &proxies {
            self.upsert_proxy(pr)?;
        }
        Ok(())
    }

    pub fn load_cloud_sync(&self) -> CloudSyncConfig {
        self.get_setting_str("cloud_sync_config")
            .ok()
            .flatten()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    pub fn save_cloud_sync(&self, cfg: &CloudSyncConfig) -> Result<()> {
        self.set_setting_str("cloud_sync_config", &serde_json::to_string(cfg)?)
    }

    /// Loads any JSON-serialized feature catalog (tunnels, jump map, known hosts, OTP, AI config, notes, generic sync).
    pub fn load_json_meta<T: serde::de::DeserializeOwned + Default>(&self, key: &str) -> T {
        let aes = self.current_key();
        self.get_setting_str(key)
            .ok()
            .flatten()
            .and_then(|raw| {
                let plain = decrypt_db_field(&raw, aes.as_deref());
                serde_json::from_str(&plain).ok()
            })
            .unwrap_or_default()
    }

    /// Saves a JSON-serialized feature catalog; when `encrypt` is true and a master lock
    /// password is active, encrypts the payload using `BTx:` AES-128-ECB at rest.
    pub fn save_json_meta<T: serde::Serialize>(
        &self,
        key: &str,
        value: &T,
        encrypt: bool,
    ) -> Result<()> {
        let json = serde_json::to_string(value)?;
        let stored = if encrypt {
            let aes = self.current_key();
            encrypt_db_field(&json, aes.as_deref())
        } else {
            json
        };
        self.set_setting_str(key, &stored)
    }

    // -------------------------------------------------------------------------
    // Batch Scripts & Execution Audit Records
    // -------------------------------------------------------------------------

    pub fn list_batch_scripts(&self) -> Result<Vec<BatchScript>> {
        let conn = self.conn.lock();
        let mut stmt = conn.prepare(
            "SELECT script_id, name, category, content, created_at FROM batch_scripts ORDER BY script_id DESC",
        )?;
        let rows = stmt
            .query_map([], |r| {
                Ok(BatchScript {
                    script_id: r.get(0)?,
                    name: r.get(1)?,
                    category: r.get(2)?,
                    content: r.get(3)?,
                    created_at: r.get(4)?,
                })
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn upsert_batch_script(&self, script: &BatchScript) -> Result<i64> {
        let conn = self.conn.lock();
        if script.script_id > 0 {
            conn.execute(
                "UPDATE batch_scripts SET name=?1, category=?2, content=?3 WHERE script_id=?4",
                params![script.name, script.category, script.content, script.script_id],
            )?;
            Ok(script.script_id)
        } else {
            let now = chrono::Utc::now().timestamp();
            conn.execute(
                "INSERT INTO batch_scripts (name, category, content, created_at) VALUES (?1,?2,?3,?4)",
                params![script.name, script.category, script.content, now],
            )?;
            Ok(conn.last_insert_rowid())
        }
    }

    pub fn delete_batch_script(&self, script_id: i64) -> Result<()> {
        let conn = self.conn.lock();
        conn.execute("DELETE FROM batch_scripts WHERE script_id = ?1", params![script_id])?;
        Ok(())
    }

    pub fn insert_batch_record(&self, rec: &BatchExecRecord) -> Result<i64> {
        let conn = self.conn.lock();
        conn.execute(
            "INSERT INTO batch_records (
                script_id, script_name, ssh_id, host_title, success, exit_code, output, duration_ms, executed_at
             ) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9)",
            params![
                rec.script_id,
                rec.script_name,
                rec.ssh_id,
                rec.host_title,
                if rec.success { 1 } else { 0 },
                rec.exit_code,
                rec.output,
                rec.duration_ms,
                rec.executed_at
            ],
        )?;
        Ok(conn.last_insert_rowid())
    }

    pub fn list_batch_records(&self, limit: usize) -> Result<Vec<BatchExecRecord>> {
        let conn = self.conn.lock();
        let mut stmt = conn.prepare(
            "SELECT record_id, script_id, script_name, ssh_id, host_title, success, exit_code, output, duration_ms, executed_at
             FROM batch_records ORDER BY record_id DESC LIMIT ?1",
        )?;
        let rows = stmt
            .query_map(params![limit as i64], |r| {
                Ok(BatchExecRecord {
                    record_id: r.get(0)?,
                    script_id: r.get(1)?,
                    script_name: r.get(2)?,
                    ssh_id: r.get(3)?,
                    host_title: r.get(4)?,
                    success: r.get::<_, i32>(5)? != 0,
                    exit_code: r.get(6)?,
                    output: r.get(7)?,
                    duration_ms: r.get(8)?,
                    executed_at: r.get(9)?,
                })
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    // -------------------------------------------------------------------------
    // Batch Crontab Tasks
    // -------------------------------------------------------------------------

    pub fn list_batch_crontabs(&self) -> Result<Vec<BatchCrontab>> {
        let conn = self.conn.lock();
        let mut stmt = conn.prepare(
            "SELECT crontab_id, name, schedule, command, target_ssh_ids, enabled, last_run_at, created_at
             FROM batch_crontabs ORDER BY crontab_id DESC",
        )?;
        let rows = stmt
            .query_map([], |r| {
                Ok(BatchCrontab {
                    crontab_id: r.get(0)?,
                    name: r.get(1)?,
                    schedule: r.get(2)?,
                    command: r.get(3)?,
                    target_ssh_ids: r.get(4)?,
                    enabled: r.get::<_, i32>(5)? != 0,
                    last_run_at: r.get(6)?,
                    created_at: r.get(7)?,
                })
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn upsert_batch_crontab(&self, cron: &BatchCrontab) -> Result<i64> {
        let conn = self.conn.lock();
        let en = if cron.enabled { 1 } else { 0 };
        if cron.crontab_id > 0 {
            conn.execute(
                "UPDATE batch_crontabs SET name=?1, schedule=?2, command=?3, target_ssh_ids=?4, enabled=?5, last_run_at=?6
                 WHERE crontab_id=?7",
                params![
                    cron.name,
                    cron.schedule,
                    cron.command,
                    cron.target_ssh_ids,
                    en,
                    cron.last_run_at,
                    cron.crontab_id
                ],
            )?;
            Ok(cron.crontab_id)
        } else {
            let now = chrono::Utc::now().timestamp();
            conn.execute(
                "INSERT INTO batch_crontabs (name, schedule, command, target_ssh_ids, enabled, last_run_at, created_at)
                 VALUES (?1,?2,?3,?4,?5,?6,?7)",
                params![
                    cron.name,
                    cron.schedule,
                    cron.command,
                    cron.target_ssh_ids,
                    en,
                    cron.last_run_at,
                    now
                ],
            )?;
            Ok(conn.last_insert_rowid())
        }
    }

    pub fn touch_batch_crontab_run(&self, crontab_id: i64, ts: i64) -> Result<()> {
        let conn = self.conn.lock();
        conn.execute(
            "UPDATE batch_crontabs SET last_run_at = ?1 WHERE crontab_id = ?2",
            params![ts, crontab_id],
        )?;
        Ok(())
    }

    pub fn delete_batch_crontab(&self, crontab_id: i64) -> Result<()> {
        let conn = self.conn.lock();
        conn.execute(
            "DELETE FROM batch_crontabs WHERE crontab_id = ?1",
            params![crontab_id],
        )?;
        Ok(())
    }

    // -------------------------------------------------------------------------
    // Batch Software Catalog
    // -------------------------------------------------------------------------

    pub fn list_batch_software(&self) -> Result<Vec<BatchSoftware>> {
        let conn = self.conn.lock();
        let mut stmt = conn.prepare(
            "SELECT soft_id, name, category, version, description, check_cmd, install_cmd, uninstall_cmd, created_at
             FROM batch_software ORDER BY soft_id ASC",
        )?;
        let rows = stmt
            .query_map([], |r| {
                Ok(BatchSoftware {
                    soft_id: r.get(0)?,
                    name: r.get(1)?,
                    category: r.get(2)?,
                    version: r.get(3)?,
                    description: r.get(4)?,
                    check_cmd: r.get(5)?,
                    install_cmd: r.get(6)?,
                    uninstall_cmd: r.get(7)?,
                    created_at: r.get(8)?,
                })
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn upsert_batch_software(&self, soft: &BatchSoftware) -> Result<i64> {
        let conn = self.conn.lock();
        if soft.soft_id > 0 {
            conn.execute(
                "UPDATE batch_software SET name=?1, category=?2, version=?3, description=?4, check_cmd=?5, install_cmd=?6, uninstall_cmd=?7
                 WHERE soft_id=?8",
                params![
                    soft.name,
                    soft.category,
                    soft.version,
                    soft.description,
                    soft.check_cmd,
                    soft.install_cmd,
                    soft.uninstall_cmd,
                    soft.soft_id
                ],
            )?;
            Ok(soft.soft_id)
        } else {
            let now = chrono::Utc::now().timestamp();
            conn.execute(
                "INSERT INTO batch_software (name, category, version, description, check_cmd, install_cmd, uninstall_cmd, created_at)
                 VALUES (?1,?2,?3,?4,?5,?6,?7,?8)",
                params![
                    soft.name,
                    soft.category,
                    soft.version,
                    soft.description,
                    soft.check_cmd,
                    soft.install_cmd,
                    soft.uninstall_cmd,
                    now
                ],
            )?;
            Ok(conn.last_insert_rowid())
        }
    }

    pub fn delete_batch_software(&self, soft_id: i64) -> Result<()> {
        let conn = self.conn.lock();
        conn.execute(
            "DELETE FROM batch_software WHERE soft_id = ?1",
            params![soft_id],
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crypto::md5_hex;

    #[test]
    fn encrypted_panel_and_ssh_crud_roundtrip() {
        let db = BtDatabase::open_in_memory().unwrap();
        let hash = md5_hex("my-lock-password");
        db.set_password_hash(Some(&hash));

        let pid = db
            .upsert_panel(&PanelInfo {
                title: "Prod Panel".into(),
                url: "https://192.0.2.10:8888".into(),
                auth_type: PanelAuthType::Api,
                api_token: "example-api-token".into(),
                username: "admin".into(),
                password: "example-panel-password".into(),
                ..Default::default()
            })
            .unwrap();

        let fetched = db.get_panel(pid).unwrap().unwrap();
        assert_eq!(fetched.api_token, "example-api-token");
        assert_eq!(fetched.password, "example-panel-password");

        // Verify field was actually encrypted at rest with BTx: prefix
        {
            let conn = db.conn.lock();
            let raw_token: String = conn
                .query_row(
                    "SELECT api_token FROM panel_info WHERE panel_id = ?1",
                    params![pid],
                    |r| r.get(0),
                )
                .unwrap();
            assert!(raw_token.starts_with("BTx:"));
        }

        // Verify encrypted backup export/import round-trip
        let exported = db.export_panels_encrypted().unwrap();
        assert!(!exported.starts_with('['));

        let db2 = BtDatabase::open_in_memory().unwrap();
        let imported = db2.import_panels_backup(&exported).unwrap();
        assert_eq!(imported, 1);
        assert_eq!(db2.list_panels(None, None).unwrap()[0].title, "Prod Panel");
    }

    #[test]
    fn ssh_and_proxy_crud() {
        let db = BtDatabase::open_in_memory().unwrap();
        let proxy_id = db
            .upsert_proxy(&ProxyInfo {
                proxy_id: 0,
                proxy_name: "HK Socks5".into(),
                proxy_ip: "127.0.0.1".into(),
                proxy_port: 1080,
                proxy_status: 0,
                proxy_type: ProxyType::Socks5,
                proxy_username: "u".into(),
                proxy_password: "p".into(),
                addtime: 0,
                update_time: 0,
            })
            .unwrap();

        let ssh_id = db
            .upsert_ssh_host(&SshHostInfo {
                title: "Web Node 01".into(),
                host: "198.51.100.50".into(),
                port: 2222,
                username: "ubuntu".into(),
                password: "example-ssh-password".into(),
                proxy_id,
                ..Default::default()
            })
            .unwrap();

        let loaded = db.get_ssh_host(ssh_id).unwrap().unwrap();
        assert_eq!(loaded.port, 2222);
        assert_eq!(loaded.proxy_id, proxy_id);
        let proxy = db.get_proxy(proxy_id).unwrap().unwrap();
        assert_eq!(proxy.to_url_string(), "socks5h://u:p@127.0.0.1:1080");

        // Verify SSH encrypted backup roundtrip
        let exported = db.export_ssh_encrypted().unwrap();
        let db2 = BtDatabase::open_in_memory().unwrap();
        let count = db2.import_ssh_backup(&exported).unwrap();
        assert_eq!(count, 1);
        assert_eq!(db2.list_ssh_hosts(None, None).unwrap()[0].host, "198.51.100.50");
    }

    #[test]
    fn lock_password_reencrypts_and_verifies() {
        let db = BtDatabase::open_in_memory().unwrap();
        let pid = db
            .upsert_panel(&PanelInfo {
                title: "Before Lock".into(),
                url: "https://203.0.113.10:8888".into(),
                api_token: "example-plain-token".into(),
                ..Default::default()
            })
            .unwrap();
        assert!(!db.has_lock_password());

        db.set_lock_password("ExampleLock!1").unwrap();
        assert!(db.has_lock_password());
        assert!(!db.verify_lock_password("wrong").unwrap());
        assert!(db.verify_lock_password("ExampleLock!1").unwrap());
        assert_eq!(db.get_panel(pid).unwrap().unwrap().api_token, "example-plain-token");

        db.clear_lock_password().unwrap();
        assert!(!db.has_lock_password());
        assert_eq!(db.get_panel(pid).unwrap().unwrap().api_token, "example-plain-token");
    }

    #[test]
    fn imports_and_exports_original_bt_client_json_byte_compatible() {
        // Exact JSON structure produced by aaPanel/bt-client `electron/controller/panel.js:export()`
        // and `electron/controller/term.js:export()`: integer auth_type (1=Account, 2=Api, 3=AppToken),
        // integer is_recording (0/1), missing key_passphrase, nullable fields.
        let orig_panel_json = r#"[{"group":{"group_id":3,"group_name":"生产集群"},"panel_list":[{"panel_id":7,"group_id":3,"title":"华东节点","url":"https://192.0.2.20:8888","auth_type":2,"api_token":"example-token","admin_path":null,"username":"","password":"","addtime":1700000000,"status":0,"ov":1,"server_id":"srv-1","proxy_id":0,"common_use":1,"area":"CN","current_disk":"/"}]},{"group":{"group_id":0,"group_name":"默认"},"panel_list":[]}]"#;
        let enc_panel = default_import_export_encrypt(orig_panel_json).unwrap();

        let db = BtDatabase::open_in_memory().unwrap();
        let n = db.import_panels_backup(&enc_panel).unwrap();
        assert_eq!(n, 1);
        // Re-importing same backup should NOT duplicate panels or groups
        assert_eq!(db.import_panels_backup(&enc_panel).unwrap(), 0);
        assert_eq!(db.list_panel_groups().unwrap().len(), 1);
        let panels = db.list_panels(None, None).unwrap();
        assert_eq!(panels[0].auth_type, PanelAuthType::Api);
        assert_eq!(panels[0].api_token, "example-token");

        // Verify our export writes integer `auth_type: 2` so original bt-client can read it back!
        let re_exported = db.export_panels_encrypted().unwrap();
        let re_plain = default_import_export_decrypt(&re_exported).unwrap();
        assert!(re_plain.contains(r#""auth_type":2"#));

        // Exact JSON structure produced by aaPanel/bt-client `electron/controller/term.js:export()`
        let orig_ssh_json = r#"[{"group":{"group_id":2,"group_name":"示例分组"},"ssh_data":[{"ssh_id":9,"group_id":2,"title":"Node-01","host":"203.0.113.20","port":2222,"auth_type":0,"username":"root","password":"example-password","private_key":null,"addtime":1700000000,"status":0,"proxy_id":0,"common_use":0,"is_recording":1,"os_type":"Linux","os_name":"Ubuntu","mstsc_options":"{}","area":"HK","sort":5}]}]"#;
        let enc_ssh = default_import_export_encrypt(orig_ssh_json).unwrap();
        let ns = db.import_ssh_backup(&enc_ssh).unwrap();
        assert_eq!(ns, 1);
        let hosts = db.list_ssh_hosts(None, None).unwrap();
        assert_eq!(hosts[0].port, 2222);
        assert_eq!(hosts[0].auth_type, SshAuthType::Password);
        assert!(hosts[0].is_recording);

        // Verify our SSH export writes integer `auth_type: 0` and integer `is_recording: 1`
        let re_ssh = db.export_ssh_encrypted().unwrap();
        let re_ssh_plain = default_import_export_decrypt(&re_ssh).unwrap();
        assert!(re_ssh_plain.contains(r#""auth_type":0"#));
        assert!(re_ssh_plain.contains(r#""is_recording":1"#));
    }

    #[test]
    fn persists_expiration_and_renew_price_with_backup_roundtrip() {
        let db = BtDatabase::open_in_memory().unwrap();
        let pid = db
            .upsert_panel(&PanelInfo {
                title: "Expiring Panel".into(),
                url: "https://192.0.2.30:8888".into(),
                end_time: 1800000000,
                renew_price: "¥99/年".into(),
                ..Default::default()
            })
            .unwrap();
        let sid = db
            .upsert_ssh_host(&SshHostInfo {
                title: "Expiring Host".into(),
                host: "198.51.100.30".into(),
                end_time: 1800000000,
                renew_price: "$5/mo".into(),
                ..Default::default()
            })
            .unwrap();

        let p = db.get_panel(pid).unwrap().unwrap();
        assert_eq!(p.end_time, 1800000000);
        assert_eq!(p.renew_price, "¥99/年");
        let s = db.get_ssh_host(sid).unwrap().unwrap();
        assert_eq!(s.end_time, 1800000000);
        assert_eq!(s.renew_price, "$5/mo");

        let db2 = BtDatabase::open_in_memory().unwrap();
        assert_eq!(db2.import_panels_backup(&db.export_panels_encrypted().unwrap()).unwrap(), 1);
        assert_eq!(db2.import_ssh_backup(&db.export_ssh_encrypted().unwrap()).unwrap(), 1);
        assert_eq!(db2.list_panels(None, None).unwrap()[0].end_time, 1800000000);
        assert_eq!(db2.list_panels(None, None).unwrap()[0].renew_price, "¥99/年");
        assert_eq!(db2.list_ssh_hosts(None, None).unwrap()[0].end_time, 1800000000);
        assert_eq!(db2.list_ssh_hosts(None, None).unwrap()[0].renew_price, "$5/mo");
    }
}
