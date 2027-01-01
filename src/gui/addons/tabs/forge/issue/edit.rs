//! 改一個 issue 的標籤、指派的人與里程碑：網站上有的列成勾選框。儲存時只送跟打開時不同的那幾個，
//! 別人同時加上的其他標籤不會被拿掉。

use std::iter;
use std::path::Path;

use super::{Issues, listing_key};
use crate::actions::remote::tracker::Change;
use crate::model::approval::edit::Edit;
use am_core::locale::tr;
use am_core::trf;
use am_forge::Forge;
use am_forge::tracker::choices::{Choices, choices};
use am_forge::tracker::issue::Ticket;
use am_plugin::{Action, Field, Response, TabRow};

/// 列的代號開頭，後面是名稱
const LABEL: &str = "label:";
const PERSON: &str = "person:";
const MILESTONE: &str = "milestone:";
/// 篩選框的代號
pub(super) const FILTER: &str = "pick";

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Picked {
    labels: Vec<String>,
    people: Vec<String>,
    /// 空的是沒有
    milestone: String,
}

impl Picked {
    fn of(one: &Ticket) -> Self {
        Self { labels: one.labels.clone(), people: one.assignees.clone(), milestone: one.milestone.clone() }
    }
}

#[derive(Debug)]
pub(super) struct Editing {
    /// 正在改的那一個；斷線、重查失敗時表單還在
    pub ticket: Ticket,
    pub forge: Forge,
    /// 打開時網站上的，與現在勾的
    before: Picked,
    now: Picked,
    pub filter: String,
}

fn flip(names: &mut Vec<String>, name: &str) {
    if let Some(at) = names.iter().position(|one| one == name) {
        names.remove(at);
    } else {
        names.push(name.to_owned());
    }
}

/// 在 `names` 裡、不在 `others` 裡的
fn beyond(names: &[String], others: &[String]) -> Vec<String> {
    names.iter().filter(|one| !others.contains(one)).cloned().collect()
}

impl Editing {
    pub(super) fn new(one: &Ticket, forge: Forge) -> Self {
        let before = Picked::of(one);
        Self { ticket: one.clone(), forge, now: before.clone(), before, filter: String::new() }
    }

    /// 還沒動過時，網站上的新樣子讀好了就照它；動過之後不換，勾到一半的不會跑掉
    pub(super) fn follow(&mut self, one: &Ticket) {
        self.ticket = one.clone();
        if self.now == self.before {
            self.before = Picked::of(one);
            self.now = self.before.clone();
        }
    }

    pub(super) fn toggle(&mut self, item: &str) {
        if let Some(name) = item.strip_prefix(LABEL) {
            flip(&mut self.now.labels, name);
        } else if let Some(name) = item.strip_prefix(PERSON) {
            flip(&mut self.now.people, name);
        } else if let Some(name) = item.strip_prefix(MILESTONE) {
            // 只能在一個里程碑裡：再點一次就是拿掉
            self.now.milestone = if self.now.milestone == name { String::new() } else { name.to_owned() };
        }
    }

    fn change(&self) -> Edit {
        let (before, now) = (&self.before, &self.now);
        Edit {
            add_labels: beyond(&now.labels, &before.labels),
            remove_labels: beyond(&before.labels, &now.labels),
            assign: beyond(&now.people, &before.people),
            unassign: beyond(&before.people, &now.people),
            milestone: (now.milestone != before.milestone).then(|| now.milestone.clone()),
            ..Edit::default()
        }
    }

    /// 一段：打開時就有的在前面（不在網站的清單上也列，例如已關閉的里程碑），接著網站上其他的
    fn section(&self, title: &str, prefix: &str, [before, now, offered]: [&[String]; 3]) -> Vec<TabRow> {
        let wanted = self.filter.trim().to_lowercase();
        let all = before.iter().cloned().chain(beyond(offered, before));
        let names: Vec<String> = all.filter(|name| name.to_lowercase().contains(&wanted)).collect();
        if names.is_empty() && !wanted.is_empty() {
            return Vec::new();
        }
        let heading = TabRow { text: title.to_owned(), strong: true, ..TabRow::default() };
        let none = names.is_empty().then(|| TabRow::note(tr("None")));
        let one = |name: String| {
            // 命令列工具用逗號分開標籤，帶逗號的送不了
            let fixed = prefix == LABEL && name.contains(',');
            TabRow {
                id: if fixed { String::new() } else { format!("{prefix}{name}") },
                checked: (!fixed).then(|| now.contains(&name)),
                detail: if fixed { tr("Change it on the website").to_owned() } else { String::new() },
                text: name,
                depth: 1,
                ..TabRow::default()
            }
        };
        iter::once(heading).chain(none).chain(names.into_iter().map(one)).collect()
    }

    fn rows(&self, offered: &Choices) -> Vec<TabRow> {
        let (before, now) = (&self.before, &self.now);
        let single = |name: &str| (!name.is_empty()).then(|| name.to_owned()).into_iter().collect::<Vec<_>>();
        let [was, is] = [&before.milestone, &now.milestone].map(|name| single(name));
        [
            self.section(tr("Labels"), LABEL, [&before.labels, &now.labels, &offered.labels]),
            self.section(tr("Assignees"), PERSON, [&before.people, &now.people, &offered.people]),
            self.section(tr("Milestone"), MILESTONE, [&was, &is, &offered.milestones]),
        ]
        .concat()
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
    let (one, edit) = (&editing.ticket, editing.change());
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
    response.rows.extend(editing.rows(&offered));
    response.fields = vec![Field::text(FILTER, tr("Filter labels, people and milestones"), &editing.filter)];
    response.commands = vec![Action::new("save", tr("Save changes")), Action::new("cancel", tr("Cancel"))];
    loading
}
