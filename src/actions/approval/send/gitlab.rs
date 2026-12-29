//! GitLab 的一份 review：先把每一則放成草稿，再一次公開，對方只收到一次通知。
//! 任何一步失敗就把放上去的草稿刪掉，讓網站回到送之前的樣子。

use serde_json::{Value, json};

use super::gate;
use super::unsure;
use crate::model::approval::{Content, Inline, Item, Verdict};
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::trn;
use am_forge::api::Site;
use am_forge::{Forge, NO_ANSWER};

/// 一份 review 送到哪裡
struct Review<'item> {
    site: Site<'item>,
    /// `merge_requests/7`
    place: String,
    content: &'item Content,
}

/// 意見在 GitLab 的位置：只有新增的行給新的行號，刪掉的給舊的，沒改的兩個都要
fn position(refs: &Value, one: &Inline) -> Value {
    let mut made = refs.clone();
    if let Some(fields) = made.as_object_mut() {
        let old = if one.old_path.is_empty() { &one.path } else { &one.old_path };
        let (before, after) = if one.removed { (Some(one.line), None) } else { (one.other, Some(one.line)) };
        fields.insert("position_type".to_owned(), "text".into());
        fields.insert("old_path".to_owned(), old.as_str().into());
        fields.insert("new_path".to_owned(), one.path.as_str().into());
        fields.extend(before.map(|line| ("old_line".to_owned(), line.into())));
        fields.extend(after.map(|line| ("new_line".to_owned(), line.into())));
    }
    made
}

/// 要放的草稿：每一則意見，最後是總評
fn drafts(content: &Content, refs: &Value) -> Vec<Value> {
    let lines = content.comments.iter().map(|one| json!({ "note": one.body, "position": position(refs, one) }));
    let summary = (!content.body.is_empty()).then(|| json!({ "note": content.body }));
    lines.chain(summary).collect()
}

impl Review<'_> {
    fn post(&self, what: &str, body: &Value) -> Result<Value, String> {
        self.site.send("POST", &format!("{}/{what}", self.place), Some(body))
    }

    /// 這個人在這個 MR 上還沒公開的草稿有幾則：公開時會一起送出去，所以要是沒有的
    fn unsent(&self) -> Result<usize, String> {
        let all = self.site.get(&format!("{}/draft_notes?per_page=100", self.place))?;
        Ok(all.as_array().map_or(0, Vec::len))
    }

    /// 刪掉剛放上去的；刪不掉的留在網站上，只有使用者自己看得到
    fn take_back(&self, made: &[u64]) -> bool {
        let gone = |id: &u64| self.site.send("DELETE", &format!("{}/draft_notes/{id}", self.place), None).is_ok();
        // 每一則都要試
        made.iter().filter(|id| !gone(id)).count() == 0
    }

    fn place_drafts(&self, wanted: &[Value]) -> Result<Vec<u64>, (Vec<u64>, String)> {
        let mut made = Vec::new();
        for one in wanted {
            match self.post("draft_notes", one) {
                Ok(answer) => made.extend(answer.get("id").and_then(Value::as_u64)),
                Err(reason) => return Err((made, reason)),
            }
        }
        Ok(made)
    }

    /// 核准還沒核准過的；回傳這次有沒有核准
    fn approve(&self) -> Result<bool, String> {
        let now = self.site.get(&format!("{}/approvals", self.place))?;
        if now.get("user_has_approved").and_then(Value::as_bool) == Some(true) {
            return Ok(false);
        }
        self.post("approve", &json!({ "sha": self.content.commit })).map(|_| true)
    }

    fn publish(&self) -> Result<(), String> {
        let state = match self.content.verdict.unwrap_or_default() {
            Verdict::RequestChanges => json!({ "reviewer_state": "requested_changes" }),
            Verdict::Comment | Verdict::Approve => json!({ "reviewer_state": "reviewed" }),
        };
        self.post("draft_notes/bulk_publish", &state).map(drop)
    }

    /// 網站有沒有記下「要求修改」；舊版 GitLab 或不是 reviewer 時不會
    fn blocks(&self) -> bool {
        let recorded = || {
            let account = self.site.account().ok()?;
            let all = self.site.get(&format!("{}/reviewers", self.place)).ok()?;
            let own = all
                .as_array()?
                .iter()
                .find(|one| one.pointer("/user/username").and_then(Value::as_str) == Some(account.as_str()))?;
            Some(own.get("state").and_then(Value::as_str) == Some("requested_changes"))
        };
        recorded().unwrap_or_default()
    }

    fn send(&self, refs: &Value) -> Outcome {
        let left = self.unsent().map_err(Problem::Fatal)?;
        if left > 0 {
            return Err(Problem::Refused(trn!(
                count = left,
                "Nothing was sent: you have {count} unpublished draft comment on this MR in GitLab, and it would go out together with this review. Publish or delete it there first."
                    | "Nothing was sent: you have {count} unpublished draft comments on this MR in GitLab, and they would go out together with this review. Publish or delete them there first."
            )));
        }
        let failed = |made: &[u64], reason: String| {
            let remains = if self.take_back(made) {
                ""
            } else {
                tr(". Some comments are still there as your drafts; delete them on GitLab before trying again")
            };
            Problem::Fatal(format!("{reason}{remains}"))
        };
        let made = self.place_drafts(&drafts(self.content, refs)).map_err(|(made, reason)| failed(&made, reason))?;
        // 核准排在公開前面：最常被拒絕的是它，拒絕時還沒有人看到任何東西
        let approve = self.content.verdict == Some(Verdict::Approve);
        let approved = approve && self.approve().map_err(|reason| failed(&made, reason))?;
        if made.is_empty() {
            return Ok(());
        }
        self.publish().map_err(|reason| {
            if reason == NO_ANSWER.tr() {
                return Problem::Fatal(unsure(&reason));
            }
            let undone = !approved || self.post("unapprove", &json!({})).is_ok();
            let problem = failed(&made, reason);
            if undone { problem } else { Problem::Fatal(format!("{problem}{}", tr(". The MR stays approved"))) }
        })
    }
}

/// 送出；回傳給使用者看的一句話與 MR 的網址
pub fn submit(item: &Item) -> Outcome<String> {
    let content = &item.content;
    let site = Site::named(&item.directory, Forge::GitLab, &content.repository);
    let review = Review { site, place: format!("merge_requests/{}", content.target), content };
    let now = site.get(&review.place).map_err(Problem::Fatal)?;
    let named = |key: &str| now.get(key).and_then(Value::as_str).unwrap_or_default();
    gate::current(named("state") == "opened", named("sha"), &content.commit)?;
    let refs = now.get("diff_refs").cloned().unwrap_or_default();
    review.send(&refs)?;
    let note = if content.verdict == Some(Verdict::RequestChanges) && !review.blocks() {
        tr(
            "Sent as comments, but GitLab did not record that you request changes: only a reviewer of the MR can, and older versions cannot",
        )
    } else {
        tr("Sent")
    };
    Ok(format!("{note}\n{}", named("web_url")))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::drafts;
    use crate::model::approval::{Content, Inline};

    #[test]
    fn each_line_is_named_the_way_gitlab_wants() {
        let refs = json!({ "base_sha": "a", "start_sha": "b", "head_sha": "c" });
        let line =
            |line, other, removed| Inline { path: "new.rs".to_owned(), line, other, removed, ..Inline::default() };
        let renamed = Inline { old_path: "old.rs".to_owned(), ..line(5, Some(4), false) };
        let comments = vec![line(3, None, false), line(3, None, true), renamed];
        let made = drafts(&Content { body: "sum".to_owned(), comments, ..Content::default() }, &refs);
        let numbers = |at: usize| {
            let place = &made[at]["position"];
            (place["old_line"].as_u64(), place["new_line"].as_u64(), place["old_path"].as_str())
        };
        assert_eq!(numbers(0), (None, Some(3), Some("new.rs")));
        assert_eq!(numbers(1), (Some(3), None, Some("new.rs")));
        assert_eq!(numbers(2), (Some(4), Some(5), Some("old.rs")));
        assert_eq!(made[0]["position"]["base_sha"], "a");
        assert_eq!(made[3], json!({ "note": "sum" }));
    }
}
