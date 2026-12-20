//! 外部 plugin 的格式：市集清單、plugin 自己的說明、跟 plugin 行程交換的訊息。都是別人寫的資料，先檢查再用。

use std::path::{Component, Path};

use serde::{Deserialize, Serialize};

/// 這一版的通訊協定
pub const PROTOCOL: u32 = 2;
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
}

/// 市集裡列出的一個 plugin
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct Listed {
    pub name: String,
    /// repo 裡的資料夾（相對路徑）
    pub source: String,
    #[serde(default)]
    pub description: String,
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
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct Manifest {
    pub protocol: u32,
    pub name: String,
    pub title: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub tags: Vec<String>,
    /// cargo 的套件與執行檔名稱
    pub bin: String,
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
}

/// 給 plugin 行程的請求（stdin 一個 JSON）
#[derive(Debug, Clone, Serialize)]
pub struct Request<'data> {
    pub protocol: u32,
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
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Target {
    pub path: String,
    pub branch: String,
}

/// plugin 的回答（stdout 一個 JSON）；每種請求用得到的欄位不同
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
pub struct Response {
    pub text: String,
    pub lines: Vec<String>,
    pub actions: Vec<Action>,
    pub message: String,
    pub chips: Vec<Chip>,
    /// 分頁：輸入框的提示字（沒有是不顯示輸入框）與各列
    pub placeholder: String,
    pub rows: Vec<TabRow>,
    /// 請主程式在中間欄打開檔案（分頁的資料夾裡的）
    pub open: Option<Open>,
}

/// 分頁的一列
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
pub struct TabRow {
    pub id: String,
    pub text: String,
    /// 右邊的小字
    pub detail: String,
    pub depth: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct Open {
    /// 相對分頁的資料夾
    pub path: String,
    #[serde(default)]
    pub line: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct Action {
    pub id: String,
    pub title: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct Chip {
    pub path: String,
    pub text: String,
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

/// 使用者給的來源：`擁有者/repo` 換成 GitHub 網址，其他（網址、本機路徑）照用
///
/// # Errors
///
/// 來源是空的或以 `-` 開頭。
pub fn source_url(source: &str) -> Result<String, String> {
    let source = source.trim();
    if source.is_empty() || source.starts_with('-') {
        return Err(format!("不是可用的來源：{source}"));
    }
    let part = |one: &str| {
        !one.is_empty()
            && !one.starts_with('.')
            && one.chars().all(|letter| letter.is_ascii_alphanumeric() || "-_.".contains(letter))
    };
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
        .ok_or_else(|| format!("要寫成 名稱@市集：{spec}"))
}

#[cfg(test)]
mod tests {
    use super::{parse_spec, source_url, valid_name, valid_source};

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
}
