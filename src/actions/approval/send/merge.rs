//! 合併 MR 與合併後刪掉網站上的分支。本機的分支與 checkout 一律不動，所以不用 `gh pr merge --delete-branch`
//! （它在 repo 裡會切換分支、刪掉本機的），合併成功後另外打 API 刪。
//! 合併成功之後的任何失敗都只寫在結果裡，不算整件失敗：不然紀錄會被拿掉，看起來像沒合併。

use serde_json::{Value, json};

use super::{failed, steps};
use crate::model::approval::Item;
use crate::model::approval::kind::{MergeWay, merges_later};
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::trf;
use am_forge::Forge;
use am_forge::api::{Site, encoded};
use am_forge::pull::auto::{self, Done, Waits};

pub fn github(item: &Item) -> Outcome<String> {
    let mut output = String::new();
    for one in steps(item)? {
        output = am_forge::execute(one.command, one.input).map_err(failed)?;
    }
    if item.content.delete_branch != Some(true) {
        return Ok(output);
    }
    let site = Site::named(&item.directory, Forge::GitHub, &item.content.repository);
    let note = remove_branch(&site, &item.content.target, &item.content.commit)
        .unwrap_or_else(|reason| trf!("Merged, but the branch was not deleted: {reason}", reason));
    Ok(format!("{note}\n{output}"))
}

/// 沒有東西要等的不設定：兩家這時候都可能當場合併，而使用者同意的是「之後」。`request` 是網站上現在的那個 MR
fn something_to_wait_for(forge: Forge, request: &Value) -> Outcome {
    if !matches!(auto::waits(forge, &Value::Null, request), Waits::Nothing { .. }) {
        return Ok(());
    }
    let reason = tr(
        "Nothing was sent: the website has nothing to wait for (or is still checking). Merge it now instead, or try again in a moment",
    );
    Err(Problem::Refused(reason.to_owned()))
}

fn set_note(done: Done) -> &'static str {
    match done {
        Done::Set => tr("The website merges it once everything it waits for has passed"),
        Done::Merged => tr("Merged"),
        Done::Accepted => tr("The website accepted it but has not finished yet; look at the MR"),
    }
}

/// 條件都符合之後由 GitHub 合併。分支由 repo 的設定決定刪不刪：合併的時候這裡沒有東西在跑
pub fn later_on_github(item: &Item) -> Outcome<String> {
    let content = &item.content;
    let site = Site::named(&item.directory, Forge::GitHub, &content.repository);
    let pull = site.get(&format!("pulls/{}", content.target)).map_err(Problem::Fatal)?;
    something_to_wait_for(Forge::GitHub, &pull)?;
    let way = content.way().unwrap_or(MergeWay::Merge).name();
    let done = auto::on_github(&site, &pull, way, &content.commit).map_err(failed)?;
    Ok(set_note(done).to_owned())
}

/// 刪掉剛合併的那個 MR 的分支；回傳給使用者看的一句話。`Err` 是查不到或刪不掉
fn remove_branch(site: &Site<'_>, number: &str, seen: &str) -> Result<String, String> {
    let pull = site.get(&format!("pulls/{number}"))?;
    if pull.get("merged").and_then(Value::as_bool) != Some(true) {
        return Ok(tr("Not merged yet (it may be in a merge queue), so the branch was not deleted").to_owned());
    }
    let text = |at: &str| pull.pointer(at).and_then(Value::as_str).unwrap_or_default();
    let (branch, repository) = (text("/head/ref"), text("/head/repo/full_name"));
    if repository.is_empty() || repository != text("/base/repo/full_name") {
        return Ok(tr("Merged. The branch is on a fork, so it was not deleted").to_owned());
    }
    // 別的 MR 正要合併進它：刪掉會連那些 MR 一起關掉
    let based = site.get(&format!("pulls?state=open&per_page=1&base={}", encoded(branch)))?;
    if based.as_array().is_some_and(|all| !all.is_empty()) {
        return Ok(trf!("Merged. Other open MRs merge into {branch}, so it was not deleted", branch));
    }
    let gone = trf!("Merged; the branch {branch} is deleted", branch);
    let path = branch.split('/').map(encoded).collect::<Vec<_>>().join("/");
    let tip = match site.get(&format!("git/ref/heads/{path}")) {
        Ok(found) => found,
        Err(reason) if reason.contains("404") => return Ok(gone),
        Err(reason) => return Err(reason),
    };
    if tip.pointer("/object/sha").and_then(Value::as_str) != Some(seen) {
        return Ok(trf!("Merged. {branch} has newer commits, so it was not deleted", branch));
    }
    match site.send("DELETE", &format!("git/refs/heads/{path}"), None) {
        // 網站設定合併後自己刪的，可能剛好先刪掉
        Err(reason) if !reason.contains("Reference does not exist") => Err(reason),
        _ => Ok(gone),
    }
}

/// GitLab 走 API：`glab mr merge` 送不出「不要 squash」「不要刪分支」。現在合併與之後自動合併是同一個
pub fn gitlab(item: &Item) -> Outcome<String> {
    let content = &item.content;
    let site = Site::named(&item.directory, Forge::GitLab, &content.repository);
    let place = format!("merge_requests/{}", content.target);
    let later = merges_later(&item.kind);
    let now = site.get(&place).map_err(Problem::Fatal)?;
    if later {
        something_to_wait_for(Forge::GitLab, &now)?;
    }
    let flag = |key: &str| now.get(key).and_then(Value::as_bool).unwrap_or_default();
    let fork = now.get("source_project_id") != now.get("target_project_id");
    let squash = content.way().map(|way| way == MergeWay::Squash);
    let delete = content.delete_branch.map(|wanted| wanted && !fork);
    // 合併的 API 只認「要」：MR 上勾著、使用者不要的，先改掉 MR 的設定
    let mut change = serde_json::Map::new();
    if squash == Some(false) && flag("squash") {
        change.insert("squash".to_owned(), false.into());
    }
    if delete == Some(false) && flag("force_remove_source_branch") {
        change.insert("remove_source_branch".to_owned(), false.into());
    }
    if !change.is_empty() {
        site.send("PUT", &place, Some(&Value::Object(change))).map_err(failed)?;
    }
    let mut body = json!({ "sha": content.commit });
    if let Some(fields) = body.as_object_mut() {
        fields.extend(squash.map(|one| ("squash".to_owned(), one.into())));
        fields.extend(delete.map(|one| ("should_remove_source_branch".to_owned(), one.into())));
        if later {
            // 17.11 之前只認得後面那個；只給前面那個會被當成現在就合併
            fields.extend(["auto_merge", "merge_when_pipeline_succeeds"].map(|key| (key.to_owned(), true.into())));
        }
    }
    let answer = site.send("PUT", &format!("{place}/merge"), Some(&body)).map_err(failed)?;
    let merged = answer.get("state").and_then(Value::as_str) == Some("merged");
    let set = answer.get("merge_when_pipeline_succeeds").and_then(Value::as_bool) == Some(true);
    let note = if !merged && later {
        set_note(if set { Done::Set } else { Done::Accepted })
    } else if !merged {
        tr("GitLab accepted the merge but has not finished it yet")
    } else if content.delete_branch == Some(true) && fork {
        tr("Merged. The branch is on a fork, so it was not deleted")
    } else {
        tr("Merged")
    };
    let url = answer.get("web_url").and_then(Value::as_str).unwrap_or_default();
    Ok(format!("{note}\n{url}"))
}
