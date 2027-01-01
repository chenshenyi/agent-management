//! 網站上的一則留言：讀它現在的內容、把內容換掉。代號帶著它是哪一種，因為 GitHub 三種留言在不同的地方。

use serde_json::{Value, json};

use crate::Forge;
use crate::api::Site;
use crate::board::text;

/// GitHub 留在程式碼上的、MR 下面的、一份 review 的總評，與 GitLab 的
pub const LINE: &str = "line";
pub const TALK: &str = "talk";
pub const SUMMARY: &str = "review";
pub const NOTE: &str = "note";
/// GitLab 的 issue 留言：跟 MR 的放在不同的地方，代號也各自算
pub const ISSUE: &str = "issue-note";

/// `line:12` 之類的代號
#[must_use]
pub fn id(kind: &str, number: &Value) -> String {
    number.as_u64().map_or_default(|number| format!("{kind}:{number}"))
}

/// 用什麼方法、在哪裡改；`target` 是 MR 或 issue 的號碼，看不懂的代號是 `None`
#[must_use]
pub fn place(forge: Forge, target: &str, id: &str) -> Option<(&'static str, String)> {
    let (kind, number) = id.split_once(':')?;
    if number.is_empty() || !number.chars().all(|one| one.is_ascii_digit()) {
        return None;
    }
    Some(match (forge, kind) {
        (Forge::GitHub, LINE) => ("PATCH", format!("pulls/comments/{number}")),
        (Forge::GitHub, TALK) => ("PATCH", format!("issues/comments/{number}")),
        (Forge::GitHub, SUMMARY) => ("PUT", format!("pulls/{target}/reviews/{number}")),
        (Forge::GitLab, NOTE) => ("PUT", format!("merge_requests/{target}/notes/{number}")),
        (Forge::GitLab, ISSUE) => ("PUT", format!("issues/{target}/notes/{number}")),
        _ => return None,
    })
}

/// 它現在的內容
///
/// # Errors
///
/// 刪掉了、沒登入或連不上。
pub fn read(site: &Site<'_>, endpoint: &str) -> Result<String, String> {
    site.get(endpoint).map(|found| text(&found, "body"))
}

/// 換成 `body`；回傳它的網址，網站沒給就是空的
///
/// # Errors
///
/// 不是自己寫的、刪掉了、沒登入或連不上。
pub fn update(site: &Site<'_>, (method, endpoint): (&str, &str), body: &str) -> Result<String, String> {
    site.send(method, endpoint, Some(&json!({ "body": body }))).map(|found| text(&found, "html_url"))
}

#[cfg(test)]
mod tests {
    use super::place;
    use crate::Forge;

    #[test]
    fn each_kind_of_comment_is_changed_in_its_own_place() {
        let at = |forge, id| place(forge, "7", id).map(|(_, endpoint)| endpoint);
        assert_eq!(at(Forge::GitHub, "line:5").as_deref(), Some("pulls/comments/5"));
        assert_eq!(at(Forge::GitHub, "talk:5").as_deref(), Some("issues/comments/5"));
        assert_eq!(place(Forge::GitHub, "7", "review:5"), Some(("PUT", "pulls/7/reviews/5".to_owned())));
        assert_eq!(at(Forge::GitLab, "note:5").as_deref(), Some("merge_requests/7/notes/5"));
        assert_eq!(at(Forge::GitLab, "issue-note:5").as_deref(), Some("issues/7/notes/5"));
        for id in ["note:5", "issue-note:5", "line:", "line:5/../6", "5"] {
            assert_eq!(at(Forge::GitHub, id), None, "{id}");
        }
    }
}
