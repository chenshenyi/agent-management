//! review 一個 MR：打開（抓下來）、列出檔案、記住看過哪些、關掉。視窗的「改動」分頁與命令列 `review` 共用。
//! 自己寫的意見與送出在 `actions::remark`。

use std::path::{Path, PathBuf};

use jiff::Timestamp;

use super::{request, requested};
use crate::actions::inspect::{self, Target};
use crate::actions::remark::ai;
use crate::actions::{Context, plugins};
use crate::model::remark::State;
use crate::model::review::{Request, Reviews};
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::trf;
use am_explorer::git::history::FileChange;
use am_forge::{Forge, address};
use am_git::request as refs;

pub const PLUGIN: &str = "review";

/// MR 動到的一個檔案
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reviewed {
    pub change: FileChange,
    pub viewed: bool,
}

/// 不再需要的 MR：已經合併或關閉、沒有還沒送出的意見，或打開它的資料夾都不在了
fn stale(context: &Context, all: &Reviews, keep: &str) -> Vec<String> {
    let remarks = context.remarks.load().unwrap_or_default().requests;
    let unsent = |key: &str| remarks.get(key).is_some_and(|found| found.iter().any(|one| one.state == State::Open));
    let gone = |one: &Request| !one.folders.iter().any(|folder| folder.is_dir());
    let entries = all.requests.iter().filter(|(key, _)| *key != keep);
    entries.filter(|(key, one)| gone(one) || !one.state.is_open() && !unsent(key)).map(|(key, _)| key.clone()).collect()
}

/// 刪掉抓下來的 commit；別的資料夾還在看、又跟這裡共用同一份 refs 時留著
fn forget(key: &str, folders: impl IntoIterator<Item = PathBuf>, kept: &[PathBuf]) -> Outcome {
    let used = |folder: &Path| kept.iter().any(|other| other.is_dir() && refs::shared(folder, other));
    folders.into_iter().filter(|one| one.is_dir() && !used(one)).try_for_each(|one| refs::forget(&one, key))
}

/// 這個 repo 可能在哪幾家：主機名稱看不出來的自架兩家都算
pub fn forges(context: &Context, top: &Path) -> Outcome<Vec<Forge>> {
    let all = am_forge::hosts(top);
    let enabled: Vec<Forge> = all.iter().copied().filter(|one| context.enabled(plugins::host(*one))).collect();
    match (enabled.is_empty(), all.first()) {
        (false, _) => Ok(enabled),
        (true, Some(one)) => plugins::require(context, plugins::host(*one)).map(|()| enabled),
        (true, None) => Err(Problem::Refused(tr("Only MRs on GitHub or GitLab can be reviewed here").to_owned())),
    }
}

/// 抓下來並在這個 checkout 打開；已經打開的就是更新到最新的那一版。要連網，在背景執行緒叫。回傳它的名稱
pub fn open(context: &Context, target: &Target, which: &str) -> Outcome<String> {
    plugins::require(context, PLUGIN)?;
    let top = target.repository()?;
    let forges = forges(context, top)?;
    let found = request::fetch(top, &forges, which.trim().trim_start_matches(['#', '!']))?;
    let key = found.pull.address.to_string();
    if !found.pull.state.is_open() {
        // 只是快取，寫不了也照樣打開
        drop(requested::settle(context, &key));
    }
    let mut dropped = Vec::new();
    context.reviews.update(|all| {
        let one = all.requests.entry(key.clone()).or_default();
        let mut folders = one.folders.clone();
        folders.insert(top.to_path_buf());
        *one = Request {
            url: found.pull.url,
            title: found.pull.title,
            author: found.pull.author,
            state: found.pull.state,
            branch: found.pull.branch,
            base: found.pull.base,
            mine: found.mine,
            head: found.version.head,
            start: found.version.start,
            commit: found.version.commit,
            comments: found.comments,
            viewed: one.viewed.clone(),
            folders,
            fetched: Timestamp::now().as_second(),
        };
        for name in stale(context, all, &key) {
            dropped.extend(all.requests.remove(&name).map(|gone| (name, gone)));
        }
        Ok(())
    })?;
    if !dropped.is_empty() {
        context.remarks.update(|all| {
            all.requests.retain(|name, _| !dropped.iter().any(|(gone, one)| gone == name && !one.state.is_open()));
            Ok(())
        })?;
    }
    dropped.into_iter().try_for_each(|(name, one)| {
        forget(&name, one.folders, &[])?;
        ai::forget_request(context, &name)
    })?;
    Ok(key)
}

/// 在這個 checkout 打開著的
pub fn list(context: &Context, target: &Target) -> Outcome<Vec<(String, Request)>> {
    Ok(target
        .top
        .as_deref()
        .map(|top| context.reviews.load().map(|all| all.opened(top)))
        .transpose()?
        .unwrap_or_default())
}

/// 用號碼（`7`、`#7`、`!7`）、網址或完整的名稱找打開著的
pub fn find(context: &Context, target: &Target, which: &str) -> Outcome<(String, Request)> {
    let wanted = which.trim_start_matches(['#', '!']);
    let numbered = |key: &str| address::split(key).is_some_and(|(_, _, number)| number == wanted);
    let known = |(key, one): &(String, Request)| key == which || one.url == which || numbered(key);
    let mut found = list(context, target)?.into_iter().filter(known);
    match (found.next(), found.next()) {
        (Some(one), None) => Ok(one),
        (None, _) => {
            Err(Problem::Refused(trf!("MR {which} is not open here; open it with `review open` first", which)))
        }
        (Some(_), Some(_)) => Err(Problem::Refused(trf!("{which} matches more than one MR; give its address", which))),
    }
}

/// 動到的檔案與看過了沒
pub fn files(target: &Target, one: &Request) -> Outcome<Vec<Reviewed>> {
    let top = target.repository()?;
    if am_git::commit_of(top, &one.commit).is_none() {
        return Err(Problem::Refused(
            tr("This version is not in this copy of the repo yet; refresh to fetch it").to_owned(),
        ));
    }
    let blobs = refs::blobs(top, &one.commit)?;
    let viewed = |path: &str| one.viewed.get(path).is_some_and(|seen| blobs.get(path) == Some(seen));
    let files = inspect::commit_files(target, &one.commit)?;
    Ok(files.into_iter().map(|change| Reviewed { viewed: viewed(&change.path), change }).collect())
}

/// 勾成看過了，或拿掉；`path` 是資料夾就是裡面這個 MR 動到的全部
pub fn mark(context: &Context, target: &Target, key: &str, path: &str, viewed: bool) -> Outcome {
    plugins::require(context, PLUGIN)?;
    let (_, open) = find(context, target, key)?;
    let missing = || Problem::Refused(trf!("This MR does not touch {path}", path));
    let mut blobs = refs::blobs(target.repository()?, &open.commit)?;
    let inside = |file: &str| file.strip_prefix(path).is_some_and(|rest| rest.is_empty() || rest.starts_with('/'));
    blobs.retain(|file, _| inside(file));
    if blobs.is_empty() {
        return Err(missing());
    }
    context.reviews.update(|all| {
        if let Some(one) = all.requests.get_mut(key) {
            if viewed {
                one.viewed.extend(blobs);
            } else {
                one.viewed.retain(|file, _| !inside(file));
            }
        }
        Ok(())
    })
}

/// 在這個 checkout 關掉；寫好的意見留著，再打開就看得到。哪裡都沒打開了，正在跑的 AI review 也停掉
pub fn close(context: &Context, target: &Target, key: &str) -> Outcome {
    plugins::require(context, PLUGIN)?;
    let top = target.repository()?;
    let (key, _) = find(context, target, key)?;
    let mut kept = Vec::new();
    context.reviews.update(|all| {
        if let Some(one) = all.requests.get_mut(&key) {
            one.folders.remove(top);
            kept.extend(one.folders.iter().cloned());
        }
        if kept.is_empty() {
            all.requests.remove(&key);
        }
        Ok(())
    })?;
    forget(&key, [top.to_path_buf()], &kept)?;
    if kept.is_empty() { ai::forget_request(context, &key) } else { Ok(()) }
}
