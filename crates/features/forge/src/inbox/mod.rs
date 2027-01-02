//! 一台主機上等使用者看的通知，不分 repo：GitHub 是未讀的通知、GitLab 是還沒做的待辦。
//! 讀過沒有用網站自己的紀錄，這裡不另外記。

mod github;
mod gitlab;

use std::path::Path;

use serde::Serialize;
use serde_json::Value;

use crate::Forge;
use crate::api::Site;
use crate::board::text;
use am_core::locale::{tr, tr_in};

/// 一台主機最多列幾則，最近的在前
pub const MOST: usize = 100;

/// 通知說的是什麼
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Kind {
    #[serde(rename = "mr")]
    Request,
    Issue,
    Release,
    Commit,
    Pipeline,
    Discussion,
    #[default]
    Other,
}

/// 一則通知
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    pub forge: Forge,
    pub host: String,
    /// 網站上的代號；GitHub 的是一串對話，之後有新動靜還是同一個
    pub id: String,
    /// `owner/repo`；GitLab 群組的待辦是群組，跟哪個 repo 都無關的（金鑰快過期）是空的
    pub place: String,
    pub kind: Kind,
    /// `#12`、`!12`；沒有號碼的是空的
    pub reference: String,
    pub title: String,
    /// 沒有自己的網頁時是 repo 裡最接近的那一頁
    pub url: String,
    /// 為什麼收到，網站寫的那個字（`review_requested`、`mentioned`…）
    pub reason: String,
    /// 最近一次有動靜（RFC 3339）
    pub at: String,
}

impl Notice {
    /// 好幾台主機放在一起也分得出來的代號：`github.com:123`
    #[must_use]
    pub fn code(&self) -> String {
        format!("{}:{}", self.host, self.id)
    }

    /// repo 的網頁；不屬於哪個 repo 是空的
    #[must_use]
    pub fn web(&self) -> String {
        if self.place.is_empty() { String::new() } else { format!("https://{}/{}", self.host, self.place) }
    }

    /// 號碼；不是 MR 或 issue 是 `None`
    #[must_use]
    pub fn number(&self) -> Option<u64> {
        self.reference.get(1..)?.parse().ok()
    }

    /// 只是因為關注整個 repo 才收到的，不是找使用者
    #[must_use]
    pub fn only_watching(&self) -> bool {
        self.reason == "subscribed"
    }

    /// 為什麼收到，給使用者看的；不認得的是空的
    #[must_use]
    pub fn why(&self) -> &'static str {
        match self.reason.as_str() {
            "review_requested" => tr("Waiting for your review"),
            "approval_requested" | "approval_required" | "added_approver" => tr("Waiting for your approval"),
            "assign" | "assigned" => tr("Assigned to you"),
            "mention" | "mentioned" | "team_mention" | "directly_addressed" => tr("Mentioned you"),
            "author" | "comment" | "state_change" | "manual" => tr("Taking part"),
            "subscribed" => tr("Watching the repo"),
            "ci_activity" => tr("Run finished"),
            "build_failed" => tr("Checks failed"),
            "unmergeable" => tr("Cannot be merged"),
            "merge_train_removed" => tr("Taken off the merge train"),
            "review_submitted" => tr("Reviewed"),
            "review_approved" => tr_in("review", "Approved"),
            "review_changes_requested" => tr("Changes requested"),
            "security_alert" => tr("Security alert"),
            "marked" => tr("Added by you"),
            _ => "",
        }
    }

    /// `why` 的語意色
    #[must_use]
    pub fn tone(&self) -> &'static str {
        match self.reason.as_str() {
            "review_requested" | "approval_requested" | "approval_required" | "added_approver" => "warning",
            "build_failed" | "unmergeable" | "review_changes_requested" | "security_alert" => "danger",
            "assign" | "assigned" | "mention" | "mentioned" | "team_mention" | "directly_addressed" => "accent",
            _ => "",
        }
    }
}

/// `host` 上還沒看的，最近的在前，最多 [`MOST`] 則。`directory` 只是在哪裡執行
///
/// # Errors
///
/// 工具沒安裝、沒登入、登入的權限讀不到通知或連不上。
pub fn list(directory: &Path, forge: Forge, host: &str) -> Result<Vec<Notice>, String> {
    let site = Site::on(directory, forge, host);
    let mut found = match forge {
        Forge::GitHub => github::list(&site, host)?,
        Forge::GitLab => gitlab::list(&site, host)?,
    };
    found.sort_by(|one, other| other.at.cmp(&one.at));
    Ok(found)
}

/// 把 `host` 上代號 `id` 的那一則標成已讀（GitLab 是把待辦做完）
///
/// # Errors
///
/// 代號不是數字，或同 [`list`]。
pub fn read(directory: &Path, forge: Forge, host: &str, id: &str) -> Result<(), String> {
    // 代號會放進網址
    if id.is_empty() || !id.bytes().all(|one| one.is_ascii_digit()) {
        return Err(tr("Not the ID of a notification").to_owned());
    }
    let (method, endpoint) = match forge {
        Forge::GitHub => ("PATCH", format!("notifications/threads/{id}")),
        Forge::GitLab => ("POST", format!("todos/{id}/mark_as_done")),
    };
    Site::on(directory, forge, host).write(method, &endpoint, None).map(drop)
}

/// release 的標籤：GitHub 的通知只給它在 API 上的號碼。GitLab 沒有這種待辦
///
/// # Errors
///
/// 同 [`list`]。
pub fn release_tag(directory: &Path, one: &Notice) -> Result<String, String> {
    let repository = format!("{}/{}", one.host, one.place);
    let found = Site::named(directory, one.forge, &repository).get(&format!("releases/{}", github::release(one)?))?;
    Some(text(&found, "tag_name")).filter(|tag| !tag.is_empty()).ok_or_else(puzzled)
}

fn puzzled() -> String {
    tr("Could not understand the response of the site").to_owned()
}

/// 清單裡的每一則；不是清單就是看不懂，不當成沒有
fn each(answer: &Value) -> Result<&Vec<Value>, String> {
    answer.as_array().ok_or_else(puzzled)
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::read;
    use crate::Forge;

    #[test]
    fn only_a_number_goes_into_the_address() {
        for id in ["", "1/2", "../user", "a"] {
            assert!(read(Path::new("/"), Forge::GitHub, "github.com", id).is_err(), "{id:?}");
        }
    }
}
