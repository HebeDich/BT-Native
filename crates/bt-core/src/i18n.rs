//! Lightweight multi-language i18n engine compatible with `aaPanel/bt-client` language packs:
//! - Built-in dictionaries for `zh` (简体中文), `cht` (繁體中文), `en` (English), `jp` (日本語), `kor` (한국어)
//! - Optional dynamic overlay from `<data_dir>/languages/<lang>/client.json` & `server.json`
//!   using `bt-client`'s exact MD5-hash lookup (`public.js:lang()`), unlocking all 36 `bt-client` packs.

use std::collections::HashMap;
use std::path::Path;

use crate::crypto::md5_hex;

#[derive(Debug, Clone)]
pub struct LanguageInfo {
    pub code: &'static str,
    pub title: &'static str,
}

pub const BUILTIN_LANGUAGES: &[LanguageInfo] = &[
    LanguageInfo { code: "zh", title: "简体中文" },
    LanguageInfo { code: "en", title: "English" },
    LanguageInfo { code: "cht", title: "繁體中文" },
    LanguageInfo { code: "jp", title: "日本語" },
    LanguageInfo { code: "kor", title: "한국어" },
];

#[derive(Debug, Clone, Default)]
pub struct I18nCatalog {
    pub lang: String,
    /// Optional external `bt-client` language pack (`md5(zh_text) -> translated`).
    external_md5: HashMap<String, String>,
    /// Optional direct key->text entries from external `client.json`.
    external_direct: HashMap<String, String>,
}

impl I18nCatalog {
    pub fn load(lang: &str, data_dir: &Path) -> Self {
        let mut catalog = Self {
            lang: lang.to_string(),
            external_md5: HashMap::new(),
            external_direct: HashMap::new(),
        };
        let lang_dir = data_dir.join("languages").join(lang);
        for fname in ["server.json", "client.json"] {
            let path = lang_dir.join(fname);
            if let Ok(raw) = std::fs::read_to_string(&path) {
                if let Ok(map) = serde_json::from_str::<HashMap<String, serde_json::Value>>(&raw) {
                    for (k, v) in map {
                        if let Some(s) = v.as_str() {
                            if k.len() == 32 && k.chars().all(|c| c.is_ascii_hexdigit()) {
                                catalog.external_md5.insert(k.to_ascii_lowercase(), s.to_string());
                            } else {
                                catalog.external_direct.insert(k, s.to_string());
                            }
                        }
                    }
                }
            }
        }
        catalog
    }

    /// Translates a Chinese source phrase into the active language.
    pub fn t(&self, zh: &str) -> String {
        if self.lang == "zh" || self.lang.is_empty() {
            return zh.to_string();
        }
        if let Some(v) = self.external_direct.get(zh) {
            return v.clone();
        }
        if !self.external_md5.is_empty() {
            let h = md5_hex(zh);
            if let Some(v) = self.external_md5.get(&h) {
                return v.clone();
            }
        }
        if let Some(v) = lookup_builtin(&self.lang, zh) {
            return v.to_string();
        }
        zh.to_string()
    }
}

fn lookup_builtin(lang: &str, zh: &str) -> Option<&'static str> {
    let idx = match lang {
        "en" => 0,
        "cht" => 1,
        "jp" => 2,
        "kor" => 3,
        _ => return None,
    };
    // (zh, [en, cht, jp, kor])
    const TABLE: &[(&str, [&str; 4])] = &[
        ("宝塔面板管理", ["BT Panels", "寶塔面板管理", "BTパネル管理", "BT 패널 관리"]),
        ("SSH / RDP 终端工作台", ["SSH / RDP Workbench", "SSH / RDP 終端工作台", "SSH / RDP ターミナル", "SSH / RDP 터미널"]),
        ("批量运维中心", ["Batch Operations", "批次維運中心", "一括運用センター", "일괄 작업 센터"]),
        ("代理池管理", ["Proxy Pool", "代理池管理", "プロキシプール", "프록시 풀"]),
        ("会话录像回放", ["Session Recordings", "會話錄影回放", "セッション録画再生", "세션 녹화 재생"]),
        ("OxideTerm 扩展与设置", ["Extensions & Settings", "擴充與設定", "拡張と設定", "확장 및 설정"]),
        ("添加面板", ["Add Panel", "新增面板", "パネル追加", "패널 추가"]),
        ("一键装面板", ["1-Click Install", "一鍵裝面板", "ワンクリック導入", "원클릭 설치"]),
        ("刷新负载", ["Refresh Load", "重新整理負載", "負荷更新", "부하 새로고침"]),
        ("导入", ["Import", "匯入", "インポート", "가져오기"]),
        ("导出", ["Export", "匯出", "エクスポート", "내보내기"]),
        ("隐藏IP", ["Hide IP", "隱藏IP", "IPを隠す", "IP 숨기기"]),
        ("显示IP", ["Show IP", "顯示IP", "IPを表示", "IP 표시"]),
        ("全部", ["All", "全部", "すべて", "전체"]),
        ("默认", ["Default", "預設", "デフォルト", "기본값"]),
        ("管理分组", ["Manage Groups", "管理分組", "グループ管理", "그룹 관리"]),
        ("打开面板", ["Open Panel", "開啟面板", "パネルを開く", "패널 열기"]),
        ("编辑", ["Edit", "編輯", "編集", "편집"]),
        ("删除", ["Delete", "刪除", "削除", "삭제"]),
        ("新建", ["New", "新增", "新規", "새로 만들기"]),
        ("取消", ["Cancel", "取消", "キャンセル", "취소"]),
        ("保存", ["Save", "儲存", "保存", "저장"]),
        ("测试连接", ["Test", "測試連線", "接続テスト", "연결 테스트"]),
        ("SFTP 文件管理器", ["SFTP File Manager", "SFTP 檔案管理員", "SFTPファイル管理", "SFTP 파일 관리자"]),
        ("主机实时监控 (/proc)", ["Host Monitor (/proc)", "主機即時監控 (/proc)", "ホスト監視 (/proc)", "호스트 모니터링 (/proc)"]),
        ("快捷命令 & 广播发送", ["Snippets & Broadcast", "快捷指令與廣播", "スニペット＆一括送信", "스니펫 및 브로드캐스트"]),
        ("会话录像审计", ["Session Recording", "會話錄影稽核", "セッション録画監査", "세션 녹화 감사"]),
        ("面板下载管理器", ["Panel Downloads", "面板下載管理員", "ダウンロード管理", "다운로드 관리자"]),
        ("批量脚本", ["Batch Scripts", "批次腳本", "一括スクリプト", "일괄 스크립트"]),
        ("批量计划任务", ["Batch Crontab", "批次排程任務", "一括Cronタスク", "일괄 크론 작업"]),
        ("批量软件管理", ["Batch Software", "批次軟體管理", "一括ソフト管理", "일괄 소프트웨어"]),
        ("界面语言", ["Language", "介面語言", "表示言語", "표시 언어"]),
        ("外观与终端", ["Appearance & Terminal", "外觀與終端", "外観とターミナル", "외관 및 터미널"]),
        ("系统托盘与更新", ["System Tray & Updates", "系統匣與更新", "トレイと更新", "트레이 및 업데이트"]),
        ("立即锁屏", ["Lock Now", "立即鎖屏", "今すぐロック", "지금 잠금"]),
        ("检查更新", ["Check for Updates", "檢查更新", "アップデート確認", "업데이트 확인"]),
        ("关闭其他", ["Close Others", "關閉其他", "他を閉じる", "다른 탭 닫기"]),
        ("关闭全部", ["Close All", "關閉全部", "すべて閉じる", "모두 닫기"]),
    ];
    TABLE
        .iter()
        .find(|(k, _)| *k == zh)
        .map(|(_, arr)| arr[idx])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn translates_builtin_languages() {
        let en = I18nCatalog::load("en", Path::new("nonexistent"));
        assert_eq!(en.t("宝塔面板管理"), "BT Panels");
        let jp = I18nCatalog::load("jp", Path::new("nonexistent"));
        assert_eq!(jp.t("批量计划任务"), "一括Cronタスク");
        let zh = I18nCatalog::load("zh", Path::new("nonexistent"));
        assert_eq!(zh.t("导入"), "导入");
    }
}
