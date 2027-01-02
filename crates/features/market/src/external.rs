//! 外部 plugin 的格式：市集清單、plugin 自己的說明、跟 plugin 行程交換的訊息。都是別人寫的資料，先檢查再用。

use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};

use crate::prebuilt::{Artifact, Artifacts};
use am_core::locale::tr;
use am_core::trf;
use am_plugin::Target;
use serde::{Deserialize, Serialize};

/// 這一版的通訊協定
pub const PROTOCOL: u32 = 2;
/// 常駐連線的版本：一個行程一直開著，一行一個請求、一行一個回答
pub const PERSISTENT: u32 = 3;
/// 用 `[[rules]]` 的語言定義宣告這一版，只有 `data` 級能用：讀不懂它的 App 拒絕安裝與更新，裝好的照舊
pub const DATA_RULES: u32 = 4;
/// 回答可以請主程式打開網址、複製文字、列資料夾讓使用者挑，請求多帶資料夾的層級；一樣是一個請求一個行程
pub const HOST_ACTIONS: u32 = 5;
/// 協定 5 加上接進主程式其他地方：命令列子命令、引用、網頁工具列按鈕
pub const HOOKS: u32 = 6;
/// 市集清單在 repo 裡的位置
pub const MARKETPLACE_FILE: &str = ".agent-management/marketplace.json";
/// plugin 資料夾裡的說明檔
pub const MANIFEST_FILE: &str = "plugin.json";
/// 同一個 plugin 兩次查詢至少隔幾秒
pub const MIN_INTERVAL: u64 = 5;

#[derive(Debug, Clone, Deserialize)]
pub struct Marketplace {
    pub name: String,
    pub plugins: Vec<Listed>,
    /// 放在這個 repo 旁邊的其他 repo（只寫名稱）：各自也是市集，跟著這個一起加入與更新
    #[serde(default)]
    pub related: Vec<String>,
}

/// 市集裡列出的一個 plugin
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct Listed {
    pub name: String,
    /// repo 裡的資料夾（相對路徑）
    pub source: String,
    #[serde(default)]
    pub description: String,
    /// 市集上的分類：`language`、`theme`、`locale` 各列在設定的語法上色、主題、語系頁，其他（含沒寫）列在核心 plugin
    #[serde(default)]
    pub category: String,
    /// 語系代號 → 那個語言的說明
    #[serde(default)]
    pub locales: BTreeMap<String, String>,
}

/// plugin 能放東西的地方
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Extension {
    /// 狀態列右邊的一格
    Statusbar,
    /// 側欄 repo 與 worktree 卡片上的一段字
    Card,
    /// 右側欄的一個分頁
    Tab,
    /// 一個語言的語法上色（只限 `data` 級）
    Language,
    /// 一個主題（只限 `data` 級）：一份語意色彩檔
    Theme,
    /// 整個 App 的一種語言（只限 `data` 級）：一份英文原文對翻譯的檔
    Locale,
    /// 側欄篩選的一個選項（回答哪些 repo 與 worktree 符合）
    Filter,
}

/// plugin 能做到什麼程度
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Level {
    /// 只有資料檔：不建置、不執行
    Data,
    /// 在沙箱裡執行，只有同意的權限
    #[default]
    Sandbox,
    /// 不進沙箱，跟使用者自己跑一個程式一樣
    Full,
}

impl Level {
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Data => tr("Data (runs no code)"),
            Self::Sandbox => tr("Sandboxed (only the permissions you allow)"),
            Self::Full => tr("Fully trusted (outside the sandbox)"),
        }
    }
}

/// 依賴另一個 plugin（內建的 id，或同一個市集裡的名稱）
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct Requirement {
    pub name: String,
    /// cargo 寫法的版本要求
    #[serde(default = "any_version")]
    pub version: String,
}

fn any_version() -> String {
    "*".to_owned()
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct Manifest {
    pub protocol: u32,
    pub name: String,
    pub title: String,
    /// 分頁與清單上的圖示（主程式認得的名稱）
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub icon: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub tags: Vec<String>,
    /// cargo 的套件與執行檔名稱（`data` 級沒有）
    #[serde(default)]
    pub bin: String,
    #[serde(default)]
    pub level: Level,
    /// `data` 級的語言定義檔（plugin 資料夾裡的相對路徑）
    #[serde(default)]
    pub language: String,
    /// `data` 級：主題檔的路徑
    #[serde(default)]
    pub theme: String,
    /// `data` 級：語系檔的路徑
    #[serde(default)]
    pub locale: String,
    /// 這個 plugin 自己的翻譯：語系代號 → 檔案（plugin 資料夾裡的相對路徑）；安裝時只複製要的
    #[serde(default)]
    pub locales: BTreeMap<String, String>,
    /// 安裝、更新、停用或解除安裝後，要重新啟動視窗才生效
    #[serde(default)]
    pub restart: bool,
    #[serde(default)]
    pub requires: Vec<Requirement>,
    pub contributes: Vec<Extension>,
    /// 要哪些權限（`plugins::sandbox` 認得的）；安裝時逐項同意
    #[serde(default)]
    pub permissions: Vec<String>,
    /// 幾秒查一次
    #[serde(default)]
    pub interval: u64,
    /// 取代哪個內建 plugin：安裝時停用它，解除安裝時加回
    #[serde(default)]
    pub replaces: Option<String>,
    /// 協定 6：`agent-management <名稱> …` 交給它（本程式自己的命令優先）
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub commands: Vec<String>,
    /// 協定 6：`<名稱>:<代號>` 的引用交給它
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub refers: Vec<String>,
    /// 協定 6：網頁工具列上的按鈕
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub web_actions: Vec<WebAction>,
    /// 預建執行檔：有這台電腦、這一版的就下載，不必建置（`data` 級沒有）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artifacts: Option<Artifacts>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct WebAction {
    pub id: String,
    /// 滑過時的說明（語系檔的 `messages` 可以翻譯）
    pub title: String,
    #[serde(default)]
    pub icon: String,
}

impl Manifest {
    /// 回答可以請主程式代做事（打開網址、複製、列資料夾）的協定
    #[must_use]
    pub const fn host_actions(&self) -> bool {
        self.protocol == HOST_ACTIONS || self.protocol == HOOKS
    }

    /// 接進主程式其他地方的宣告只有協定 6 能寫，名稱要合規定
    #[must_use]
    pub fn hooks_valid(&self) -> bool {
        let none = self.commands.is_empty() && self.refers.is_empty() && self.web_actions.is_empty();
        let names = self.commands.iter().chain(&self.refers).chain(self.web_actions.iter().map(|one| &one.id));
        none || (self.protocol == HOOKS && names.into_iter().all(|one| valid_name(one)))
    }

    /// 安裝時要下載的預建執行檔；沒有就從原始碼建置
    #[must_use]
    pub fn prebuilt(&self) -> Option<&Artifact> {
        self.artifacts.as_ref()?.pick(&self.version)
    }
}

/// 給 plugin 行程的請求（stdin 一個 JSON）
#[derive(Debug, Clone, Serialize)]
pub struct Request<'data> {
    pub protocol: u32,
    /// 常駐連線才有：回答要帶同一個編號
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<u64>,
    pub method: &'data str,
    /// plugin 可以寫東西的資料夾
    pub data: &'data Path,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub action: Option<&'data str>,
    #[serde(skip_serializing_if = "<[Target]>::is_empty")]
    pub targets: &'data [Target],
    /// 分頁：目前看的資料夾與輸入框的字
    #[serde(skip_serializing_if = "Option::is_none")]
    pub directory: Option<&'data Path>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub input: Option<&'data str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub item: Option<&'data str>,
    /// 分頁：目前選到的 session
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session: Option<&'data str>,
    /// 協定 5：要看哪些資料夾，由外到內，最後一個是 `directory`（正規化過；worktree 走主要 repo 的層級）
    #[serde(skip_serializing_if = "<[PathBuf]>::is_empty")]
    pub levels: &'data [PathBuf],
    /// 協定 5：有沒有內建的網頁可以打開網址
    #[serde(skip_serializing_if = "Option::is_none")]
    pub webview: Option<bool>,
    /// 協定 6 的子命令：命令名稱與後面的參數
    #[serde(skip_serializing_if = "<[String]>::is_empty")]
    pub args: &'data [String],
    /// 要用哪個語言回答；沒有翻譯可用時是 `en`
    pub locale: &'data str,
    /// 那個語言的翻譯（plugin 的語系檔裡的 `messages`）
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub messages: &'data BTreeMap<String, String>,
}

/// 名稱會拿來當資料夾名與指令參數：只收小寫英數字與 `-`
#[must_use]
pub fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 40
        && !name.starts_with('-')
        && name.chars().all(|one| one.is_ascii_lowercase() || one.is_ascii_digit() || one == '-')
}

/// 市集清單裡的資料夾要留在 repo 裡
#[must_use]
pub fn valid_source(source: &str) -> bool {
    !source.is_empty()
        && Path::new(source).components().all(|one| matches!(one, Component::Normal(_) | Component::CurDir))
}

/// repo 或擁有者的名稱：只有一段，不會跑到別的位置
fn part(one: &str) -> bool {
    !one.is_empty()
        && !one.starts_with(['.', '-'])
        && one.chars().all(|letter| letter.is_ascii_alphanumeric() || "-_.".contains(letter))
}

/// 放在 `url` 旁邊、叫 `repository` 的 repo：同一個擁有者或同一個資料夾
///
/// # Errors
///
/// 名稱不是單獨一段，或看不出 `url` 的上一層。
pub fn beside(url: &str, repository: &str) -> Result<String, String> {
    let url = url.trim_end_matches('/');
    let (parent, own) = url
        .rsplit_once('/')
        .filter(|(parent, _)| part(repository) && !parent.ends_with('/'))
        .ok_or_else(|| trf!("Not a repo next to {url}: {repository}", url, repository))?;
    let suffix = if own.strip_suffix(".git").is_some() { ".git" } else { "" };
    Ok(format!("{parent}/{repository}{suffix}"))
}

/// 使用者給的來源：`擁有者/repo` 換成 GitHub 網址，其他（網址、本機路徑）照用
///
/// # Errors
///
/// 來源是空的或以 `-` 開頭。
pub fn source_url(source: &str) -> Result<String, String> {
    let source = source.trim();
    if source.is_empty() || source.starts_with('-') {
        return Err(trf!("Not a usable source: {source}", source));
    }
    Ok(match source.split_once('/') {
        Some((owner, name)) if part(owner) && part(name) => format!("https://github.com/{owner}/{name}.git"),
        _ => source.to_owned(),
    })
}

/// `名稱@市集`
///
/// # Errors
///
/// 不是 `名稱@市集`，或名稱不合規定。
pub fn parse_spec(spec: &str) -> Result<(&str, &str), String> {
    spec.split_once('@')
        .filter(|(name, market)| valid_name(name) && valid_name(market))
        .ok_or_else(|| trf!("Write it as name@marketplace: {spec}", spec))
}

#[cfg(test)]
mod tests {
    use super::{beside, parse_spec, source_url, valid_name, valid_source};

    #[test]
    fn rejects_names_and_paths_that_could_escape() {
        for name in ["", "-x", "A", "a/b", "..", "a b"] {
            assert!(!valid_name(name), "{name:?}");
        }
        assert!(valid_name("branch-age2"));
        for source in ["", "/etc", "../x", "plugins/../../x"] {
            assert!(!valid_source(source), "{source:?}");
        }
        assert!(valid_source("./plugins/clock"));
        assert_eq!(parse_spec("clock@tests"), Ok(("clock", "tests")));
        assert!(parse_spec("clock").is_err() && parse_spec("../a@b").is_err());
    }

    #[test]
    fn github_shorthand_becomes_a_url() {
        assert_eq!(source_url("me/repo.x").unwrap(), "https://github.com/me/repo.x.git");
        for other in ["https://example.com/a.git", "/tmp/market", "git@github.com:me/x.git", "./local"] {
            assert_eq!(source_url(other).unwrap(), other);
        }
        assert!(source_url("--upload-pack=x").is_err());
    }

    #[test]
    fn related_repos_stay_next_to_the_marketplace() {
        for (url, expected) in [
            ("https://github.com/me/main.git", "https://github.com/me/x.git"),
            ("https://example.com/me/main/", "https://example.com/me/x"),
            ("git@github.com:me/main.git", "git@github.com:me/x.git"),
            ("/tmp/some place/main", "/tmp/some place/x"),
        ] {
            assert_eq!(beside(url, "x").unwrap(), expected);
        }
        for name in ["", "..", "../x", "a/b", "-x", "a b"] {
            assert!(beside("https://github.com/me/main.git", name).is_err(), "{name:?}");
        }
        assert!(beside("main", "x").is_err() && beside("https://main", "x").is_err());
    }
}
