//! 合併 MR 與合併後刪掉網站上的分支。本機的分支與 checkout 一律不動，所以不用 `gh pr merge --delete-branch`
//! （它在 repo 裡會切換分支、刪掉本機的），合併成功後另外打 API 刪。
//! 合併成功之後的任何失敗都只寫在結果裡，不算整件失敗：不然紀錄會被拿掉，看起來像沒合併。

use serde_json::{Value, json};

use super::{failed, steps};
use crate::model::approval::Item;
use crate::model::approval::kind::MergeWay;
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::trf;
use am_forge::Forge;
use am_forge::api::{Site, encoded};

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

/// GitLab 走 API：`glab mr merge` 送不出「不要 squash」「不要刪分支」
pub fn gitlab(item: &Item) -> Outcome<String> {
    let content = &item.content;
    let site = Site::named(&item.directory, Forge::GitLab, &content.repository);
    let place = format!("merge_requests/{}", content.target);
    let now = site.get(&place).map_err(Problem::Fatal)?;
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
    }
    let answer = site.send("PUT", &format!("{place}/merge"), Some(&body)).map_err(failed)?;
    let note = if answer.get("state").and_then(Value::as_str) != Some("merged") {
        tr("GitLab accepted the merge but has not finished it yet")
    } else if content.delete_branch == Some(true) && fork {
        tr("Merged. The branch is on a fork, so it was not deleted")
    } else {
        tr("Merged")
    };
    let url = answer.get("web_url").and_then(Value::as_str).unwrap_or_default();
    Ok(format!("{note}\n{url}"))
}
