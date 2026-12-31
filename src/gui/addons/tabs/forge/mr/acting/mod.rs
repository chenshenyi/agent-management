//! 在分頁上直接做的：合併、review、關閉、把合併過的套到目前分支，與停在一半的 cherry-pick、revert。
//! 會改到網站的一律先在確認框看過，才走核可的 `send_now`；紀錄留在「核可」。

use std::path::{Path, PathBuf};

use clap::ValueEnum;

use super::panel::{self, PANEL, Panel, What};
use super::{Requests, rows};
use crate::actions::approval::send_now;
use crate::actions::inspect::Target;
use crate::actions::remote::{self, apply};
use crate::gui::inspector::changes_running;
use crate::model::approval::Content;
use crate::model::approval::kind::MergeWay;
use am_core::locale::tr;
use am_core::trf;
use am_forge::Forge;
use am_forge::address::Address;
use am_forge::pull::merge::{self, Merging};
use am_git::rewrite::Apply;
use am_git::sync::{self, Operation};
use am_plugin::{Action, Confirm, Query, Response, TabRow};

/// 列與卡片送回來的動作
pub(super) const OPEN_MERGE: &str = "merge-open";
pub(super) const OPEN_REVIEW: &str = "review-open";
pub(super) const ASK_CLOSE: &str = "close-ask";
pub(super) const ASK_PICK: &str = "pick-ask";
pub(super) const ASK_REVERT: &str = "revert-ask";
const CLOSE: &str = "close-send";
const PICK: &str = "pick-send";
const REVERT: &str = "revert-send";
const RESUME: &str = "operation-continue";
const ASK_ABORT: &str = "operation-abort-ask";
const ABORT: &str = "operation-abort";

fn way_named(name: &str) -> Option<MergeWay> {
    MergeWay::value_variants().iter().copied().find(|one| one.name() == name)
}

const fn prefix(forge: Forge) -> &'static str {
    match forge {
        Forge::GitHub => "github",
        Forge::GitLab => "gitlab",
    }
}

/// 對網站上的 MR 做的事要用哪個分類送
fn category(forge: Forge, what: &str) -> String {
    let name = match (forge, what) {
        (Forge::GitHub, "close") => "pr-close",
        (Forge::GitLab, "close") => "mr-close",
        (_, other) => other,
    };
    format!("{}:{name}", prefix(forge))
}

fn merging(tab: &Requests, directory: &Path, number: u64) -> (bool, Option<Result<Merging, String>>) {
    tab.details.known(&(directory.to_path_buf(), tab.forge, number.to_string()))
}

/// 開著卡片就查它要的東西
fn look_up(tab: &Requests, directory: &Path, number: u64, force: bool) {
    let asked = (directory.to_path_buf(), tab.forge, number.to_string());
    let (top, which, _) = asked.clone();
    tab.details.refresh(&asked, force, move || merge::merging(&top, which, number));
}

/// 點的那一列是哪個 MR；沒有點列（按鈕）是目前分支的
fn number(tab: &Requests, directory: &Path, query: &Query) -> Option<u64> {
    let url = match query.item.as_deref().map(rows::target) {
        Some((_, url)) if !url.is_empty() && url != PANEL => url.to_owned(),
        _ => tab.current(directory)?.request.url,
    };
    Address::parse(&url).map(|one| one.number)
}

/// 背景做一件改網站的事，做完重查
fn send_card(tab: &mut Requests, directory: &Path, what: &'static str, name: &str, wording: Content) {
    let (context, place, boards, details) =
        (tab.context.clone(), directory.to_path_buf(), tab.boards.clone(), tab.details.clone());
    let (key, name) = (tab.key(directory), category(tab.forge, name));
    let number = (directory.to_path_buf(), tab.forge, wording.target.clone());
    tab.sending = tab.working.busy().is_none();
    tab.work(directory, what, move || {
        let done = send_now(&context, &place, &name, wording);
        boards.outdated(&key);
        details.forget(&number);
        done.map(|item| item.note)
    });
}

fn pick(tab: &mut Requests, directory: &Path, number: u64, how: Apply) {
    let (place, forge) = (directory.to_path_buf(), tab.forge);
    let what = match how {
        Apply::CherryPick => tr("Cherry-picking…"),
        Apply::Revert => tr("Reverting…"),
    };
    tab.touched = true;
    tab.work(directory, what, move || apply::request(&Target::open(&place)?, forge, number, how));
}

fn pick_question(tab: &Requests, directory: &Path, number: u64, how: Apply) -> Option<Confirm> {
    let target = Target::open(directory).ok()?;
    let branch = sync::upstream(target.repository().ok()?).branch;
    let reference = format!("{}{number}", tab.forge.sigil());
    let (title, text, label, action) = match how {
        Apply::CherryPick => (
            trf!("Cherry-pick {reference}", reference),
            trf!(
                "Apply the changes of {reference} to {branch} as new local commits? Nothing is pushed.",
                reference,
                branch
            ),
            tr("Cherry-pick"),
            PICK,
        ),
        Apply::Revert => (
            trf!("Revert {reference}", reference),
            trf!("Make local commits on {branch} that undo {reference}? Nothing is pushed.", branch, reference),
            tr("Revert"),
            REVERT,
        ),
    };
    let busy = changes_running(&tab.context, &target);
    let warning = if busy { tr("An agent is working in this repo right now") } else { "" };
    Some(Confirm {
        title,
        text,
        warning: warning.to_owned(),
        label: label.to_owned(),
        action: action.to_owned(),
        item: number.to_string(),
    })
}

/// 是這裡的動作就做掉
pub(super) fn acting(tab: &mut Requests, directory: &Path, query: &Query, response: &mut Response) {
    let Some(action) = query.action.as_deref() else {
        return;
    };
    let item = query.item.as_deref().unwrap_or_default();
    let first = item.split(':').next().unwrap_or_default();
    let confirmed_action =
        [CLOSE, PICK, REVERT, RESUME, ABORT, panel::MERGE].contains(&action) || action.starts_with(panel::REVIEWED);
    // 一次只做一件：按了沒反應會以為送出去了
    if confirmed_action && tab.working.busy().is_some() {
        tr("Still working on the last one; try again in a moment").clone_into(&mut response.message);
        return;
    }
    match action {
        OPEN_MERGE | OPEN_REVIEW => {
            let what = if action == OPEN_MERGE { What::Merge } else { What::Review };
            if let Some(number) = number(tab, directory, query) {
                tab.panel = Some((directory.to_path_buf(), Panel::new(what, number)));
                look_up(tab, directory, number, true);
            }
        }
        ASK_CLOSE => response.confirm = number(tab, directory, query).map(|number| close_question(tab, number)),
        ASK_PICK | ASK_REVERT => {
            let how = if action == ASK_PICK { Apply::CherryPick } else { Apply::Revert };
            response.confirm =
                number(tab, directory, query).and_then(|number| pick_question(tab, directory, number, how));
        }
        CLOSE => {
            let wording = Content { target: first.to_owned(), ..Content::default() };
            send_card(tab, directory, tr("Closing the MR…"), "close", wording);
        }
        PICK | REVERT => {
            let how = if action == PICK { Apply::CherryPick } else { Apply::Revert };
            if let Ok(number) = first.parse() {
                pick(tab, directory, number, how);
            }
        }
        RESUME | ABORT => {
            let place = directory.to_path_buf();
            let resume = action == RESUME;
            tab.touched = true;
            tab.work(directory, if resume { tr("Continuing…") } else { tr("Aborting…") }, move || {
                let target = Target::open(&place)?;
                if resume { remote::resume(&target) } else { remote::abort(&target) }
            });
        }
        ASK_ABORT => response.confirm = Some(abort_question()),
        _ => on_panel(tab, directory, action, query, response),
    }
    if confirmed_action {
        confirmed(tab, directory, action, item, response);
    }
}

/// 確認框同意了的合併與 review；代號裡帶著使用者看到的那個 commit
fn confirmed(tab: &mut Requests, directory: &Path, action: &str, item: &str, response: &mut Response) {
    let verdict = action.strip_prefix(panel::REVIEWED).and_then(panel::verdict);
    if action != panel::MERGE && verdict.is_none() {
        return;
    }
    let mut parts = item.split(':');
    let (number, commit) = (parts.next().unwrap_or_default(), parts.next().unwrap_or_default());
    // 寫的字只屬於打開它的那個 MR
    let mine = |(place, shown): &&(PathBuf, Panel)| place == directory && shown.number.to_string() == number;
    let body = tab.panel.as_ref().filter(mine);
    if verdict.is_some() && body.is_none() {
        tr("That review card is no longer open; nothing was sent").clone_into(&mut response.message);
        return;
    }
    let wording = Content {
        title: title(tab, directory, number),
        body: body.filter(|_| verdict.is_some()).map_or_default(|(_, one)| one.body.trim().to_owned()),
        target: number.to_owned(),
        commit: commit.to_owned(),
        verdict,
        method: parts.next().and_then(way_named),
        delete_branch: parts.next().map(|one| one == "1"),
        ..Content::default()
    };
    if verdict.is_none() {
        send_card(tab, directory, tr("Merging…"), "merge", wording);
    } else {
        send_card(tab, directory, tr("Sending the review…"), "submit-review", wording);
    }
}

fn title(tab: &Requests, directory: &Path, number: &str) -> String {
    let found = number.parse().ok().and_then(|number| merging(tab, directory, number).1?.ok());
    found.map_or_default(|one| one.title.lines().next().unwrap_or_default().to_owned())
}

fn close_question(tab: &Requests, number: u64) -> Confirm {
    let reference = format!("{}{number}", tab.forge.sigil());
    Confirm {
        title: trf!("Close {reference}", reference),
        text: trf!("Close {reference} without merging it?", reference),
        warning: String::new(),
        label: tr("Close MR").to_owned(),
        action: CLOSE.to_owned(),
        item: number.to_string(),
    }
}

/// 卡片上的勾選、輸入與按鈕
fn on_panel(tab: &mut Requests, directory: &Path, action: &str, query: &Query, response: &mut Response) {
    let Some((place, mut shown)) = tab.panel.clone() else {
        return;
    };
    let now = merging(tab, &place, shown.number).1.and_then(Result::ok);
    if action == panel::HIDE {
        tab.panel = None;
        return;
    }
    if let Some(way) = action.strip_prefix(panel::WAY) {
        shown.way = way_named(way);
    } else if action == panel::DELETE {
        shown.delete = now.as_ref().map(|now| !shown.chosen(now).1);
    } else if action.strip_prefix("set:") == Some(panel::BODY) {
        shown.body = query.input.clone().unwrap_or_default();
    } else if action == panel::ASK_MERGE {
        response.confirm = now.as_ref().map(|now| panel::merge_question(tab.forge, &shown, now));
    } else if let Some(name) = action.strip_prefix(panel::ASK_VERDICT) {
        let missing = name != "approve" && shown.body.trim().is_empty();
        if missing {
            tr("Write what you want to say first").clone_into(&mut response.message);
        } else {
            response.confirm = now.as_ref().and_then(|now| panel::review_question(tab.forge, &shown, now, name));
        }
    }
    if place == directory {
        tab.panel = Some((place, shown));
    }
}

/// 開著的卡片，與停在一半的 cherry-pick、revert，放在分頁最上面
pub(super) fn top_rows(tab: &Requests, directory: &Path, response: &mut Response) {
    let mut top = Vec::new();
    let stopped = Target::open(directory).ok().and_then(|one| sync::unfinished(one.repository().ok()?));
    let stopped = match stopped {
        Some(Operation::CherryPick) => Some(tr("A cherry-pick is unfinished here")),
        Some(Operation::Revert) => Some(tr("A revert is unfinished here")),
        _ => None,
    };
    if let Some(text) = stopped {
        top.push(TabRow {
            id: PANEL.to_owned(),
            card: true,
            text: text.to_owned(),
            body: tr("Resolve the conflicts and stage the files, then continue").to_owned(),
            tone: "warning".to_owned(),
            buttons: vec![
                Action::new(RESUME, tr("Continue")).checked(true).disabled(tab.working.busy().is_some()),
                Action::new(ASK_ABORT, tr("Abort…")).disabled(tab.working.busy().is_some()),
            ],
            ..TabRow::default()
        });
    }
    if let Some((place, shown)) = tab.panel.as_ref().filter(|(place, _)| place == directory) {
        look_up(tab, place, shown.number, false);
        let (loading, found) = merging(tab, place, shown.number);
        // 查著的時候稍後再畫一次：看到的 commit 要跟得上
        response.pending |= loading;
        match found {
            Some(Ok(now)) => top.push(panel::row(tab.forge, shown, &now)),
            Some(Err(problem)) => top.push(panel::failed(&problem)),
            None => response.lines.push(tr("Loading…").to_owned()),
        }
    }
    response.rows.splice(0..0, top);
}

fn abort_question() -> Confirm {
    Confirm {
        title: tr("Abort").to_owned(),
        text: tr("Go back to where it was before it started?").to_owned(),
        warning: tr("Conflicts you already resolved are lost").to_owned(),
        label: tr("Abort").to_owned(),
        action: ABORT.to_owned(),
        item: String::new(),
    }
}

#[cfg(test)]
mod tests;
