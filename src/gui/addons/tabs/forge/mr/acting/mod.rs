//! 在分頁上直接做的：對 MR 本身做的交給 `desk`，這裡是把合併過的套到目前分支，與停在一半的 cherry-pick、revert。

use std::iter;
use std::path::Path;

use super::desk::panel::{PANEL, reference};
use super::desk::{Desk, EDIT, filter, save_buttons};
use super::facts::FIELD;
use super::{Requests, rows};
use crate::actions::inspect::Target;
use crate::actions::remote::{self, apply};
use crate::gui::inspector::changes_running;
use am_core::locale::tr;
use am_core::trf;
use am_forge::address::Address;
use am_git::rewrite::Apply;
use am_git::sync::{self, Operation};
use am_plugin::{Action, Confirm, Query, Response, TabRow};

/// 列與卡片送回來的動作
pub(super) const ASK_PICK: &str = "pick-ask";
pub(super) const ASK_REVERT: &str = "revert-ask";
const PICK: &str = "pick-send";
const REVERT: &str = "revert-send";
const RESUME: &str = "operation-continue";
const ASK_ABORT: &str = "operation-abort-ask";
const ABORT: &str = "operation-abort";

/// 點的那一列是哪個 MR；沒有點 MR 的列（按鈕、標籤那幾列）是目前分支的
fn about(tab: &Requests, directory: &Path, query: &Query) -> Option<Address> {
    let picked = query.item.as_deref().and_then(|item| Address::parse(rows::target(item).1));
    picked.or_else(|| tab.address(directory))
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
        safe: true,
    })
}

/// 是這裡的動作就做掉；對 MR 本身做的交給 `desk`
pub(super) fn acting(tab: &mut Requests, directory: &Path, query: &Query, response: &mut Response) {
    let item = query.item.as_deref().unwrap_or_default();
    let address = about(tab, directory, query);
    let field = query.action.is_none() && rows::target(item).0 == FIELD;
    // 點標籤、指派那幾列就是要改
    let asked = if field { &Query { action: Some(EDIT.to_owned()), ..query.clone() } } else { query };
    let hand = tab.hands.entry(directory.to_path_buf()).or_default();
    if tab.desk.act(hand, (directory, address.clone()), asked, response) {
        return;
    }
    let Some(action) = query.action.as_deref() else {
        return;
    };
    // 一次只做一件：按了沒反應會以為做了
    if [PICK, REVERT, RESUME, ABORT].contains(&action) && tab.working.busy().is_some() {
        tr("Still working on the last one; try again in a moment").clone_into(&mut response.message);
        return;
    }
    match action {
        ASK_PICK | ASK_REVERT => {
            let how = if action == ASK_PICK { Apply::CherryPick } else { Apply::Revert };
            response.confirm = address.and_then(|one| pick_question(tab, directory, one.number, how));
        }
        PICK | REVERT => {
            let how = if action == PICK { Apply::CherryPick } else { Apply::Revert };
            if let Ok(number) = item.parse() {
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
        _ => {}
    }
}

/// 送出去的那件事做完了：收起它的卡片或表單，回傳失敗的原因
pub(super) fn settle(tab: &mut Requests) -> String {
    let Some(done) = tab.desk.sender.take() else {
        return String::new();
    };
    Desk::settle(tab.hands.entry(done.directory.clone()).or_default(), &done)
}

/// 開著的卡片，與停在一半的 cherry-pick、revert，放在分頁最上面
pub(super) fn top_rows(tab: &mut Requests, directory: &Path, response: &mut Response) {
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
    let hand = tab.hands.entry(directory.to_path_buf()).or_default();
    top.extend(tab.desk.card(hand, directory, response));
    // 改到一半時整個分頁就是那份表單
    if let Some((address, _)) = &hand.editing {
        let title = TabRow { text: reference(address), strong: true, ..TabRow::default() };
        response.commands = save_buttons();
        response.fields.extend(filter(hand));
        response.rows = iter::once(title).chain(tab.desk.form(hand, directory, response).unwrap_or_default()).collect();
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
        ..Confirm::default()
    }
}

#[cfg(test)]
mod tests;
