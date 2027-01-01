//! 改一個 issue 的標籤、指派的人與里程碑：勾選的表單在 `picking`。

use std::path::Path;

use super::super::picking::{FILTER, Picked, Picking};
use super::{Issues, listing_key};
use crate::actions::remote::tracker::Change;
use am_core::locale::tr;
use am_core::trf;
use am_forge::Forge;
use am_forge::tracker::choices::{Choices, choices};
use am_forge::tracker::issue::Ticket;
use am_plugin::{Action, Field, Response, TabRow};

#[derive(Debug)]
pub(super) struct Editing {
    /// 正在改的那一個；斷線、重查失敗時表單還在
    pub ticket: Ticket,
    pub forge: Forge,
    pub picking: Picking,
}

impl Editing {
    pub(super) fn new(one: &Ticket, forge: Forge) -> Self {
        Self { ticket: one.clone(), forge, picking: Picking::new(Picked::of_issue(one)) }
    }

    pub(super) fn follow(&mut self, one: &Ticket) {
        self.ticket = one.clone();
        self.picking.follow(Picked::of_issue(one));
    }
}

/// 開始改正在看的那一個
pub(super) fn open(tab: &mut Issues, (top, forge): (&Path, Forge), number: u64) {
    let Some(one) = tab.ticket(top, forge, number) else {
        return;
    };
    if tab.reading != Some(number) {
        tab.read(number);
        tab.look_up(top, forge, number, true);
    }
    tab.draft = None;
    tab.editing = Some(Editing::new(&one, forge));
}

/// 儲存：把會改到的寫進確認框
pub(super) fn save(tab: &mut Issues, (top, forge): (&Path, Forge), response: &mut Response) {
    let Some(editing) = &tab.editing else {
        return;
    };
    let (one, edit) = (&editing.ticket, editing.picking.change());
    if edit.is_empty() {
        tr("Nothing has been changed yet").clone_into(&mut response.message);
        return;
    }
    let text = format!("{} {}\n{}\n\n{}", one.reference, one.title, one.url, edit.lines().join("\n"));
    let title = trf!("Save the changes to {reference}?", reference = one.reference);
    let asked = (title, text, tr("Save changes"));
    response.confirm = Some(tab.sender.ask((top, forge), Change::Edit { number: one.number, edit }, asked));
}

/// 正在改的話，整個分頁就是那份表單；回傳網站上有哪些可以選的還在不在讀
pub(super) fn form(tab: &mut Issues, (top, forge): (&Path, Forge), again: bool, response: &mut Response) -> bool {
    let number = tab.editing.as_ref().map(|one| one.ticket.number);
    let latest = number.and_then(|number| tab.ticket(top, forge, number));
    let (key, place) = (listing_key(top, forge, false), top.to_path_buf());
    tab.choices.refresh(&key, again, move || choices(&place, forge));
    let (loading, found) = tab.choices.known(&key);
    let Some(editing) = &mut tab.editing else {
        return false;
    };
    if let Some(latest) = latest {
        editing.follow(&latest);
    }
    let offered = match found {
        Some(Ok(offered)) => offered,
        Some(Err(problem)) => {
            response.lines.push(problem);
            Choices::default()
        }
        None => Choices::default(),
    };
    response.rows = vec![TabRow { pick: false, menu: Vec::new(), ..super::view::card(&editing.ticket, None) }];
    response.rows.extend(editing.picking.rows(&offered));
    response.fields = vec![Field::text(FILTER, tr("Filter labels, people and milestones"), &editing.picking.filter)];
    response.commands = vec![Action::new("save", tr("Save changes")), Action::new("cancel", tr("Cancel"))];
    loading
}
