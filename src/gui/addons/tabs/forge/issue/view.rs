//! issue 分頁的畫面：清單的卡片、中間欄看的那一串、欄位與篩選。

use am_core::locale::{tr, tr_in};
use am_core::{time, trf};
use am_forge::tracker::issue::{Detail, Ticket};
use am_plugin::thread::{Comment, Note, Thread};
use am_plugin::{Action, Field, Response, TabRow};

use super::{ISSUE, Issues};

/// `2026-01-01T00:00:00Z` → 「3 天前」
fn age(updated: &str) -> String {
    updated.parse::<jiff::Timestamp>().map_or_default(|at| time::ago(at.as_second()))
}

pub(super) fn edit() -> Action {
    Action::new("edit", tr("Edit labels, assignees and milestone"))
}

pub(super) fn card(one: &Ticket, reading: Option<u64>) -> TabRow {
    let facts = [one.labels.join(tr(", ")), one.note.clone(), one.milestone.clone()];
    TabRow {
        id: format!("{ISSUE}{}", one.number),
        card: true,
        pick: true,
        label: one.reference.clone(),
        text: one.title.clone(),
        detail: age(&one.updated),
        meta: facts.into_iter().filter(|fact| !fact.is_empty()).collect::<Vec<_>>().join(" · "),
        selected: reading == Some(one.number),
        menu: vec![Action::new("web", tr("Open on the web")), edit(), Action::new("hand", tr("Hand to agent"))],
        refer: format!("issue:{}", one.url),
        ..TabRow::default()
    }
}

/// 中間欄看的那一串：內文是第一則，接著留言。都不能在那裡改
pub(super) fn thread(found: &Detail) -> Thread {
    let one = &found.ticket;
    let state = if one.open { tr_in("state", "Open") } else { tr("Closed") };
    let note = |author: &str, body: &str| Note { author: author.to_owned(), body: body.to_owned(), ..Note::default() };
    let body = if found.body.trim().is_empty() { tr("No description") } else { &found.body };
    let mut notes = vec![note(&one.author, body)];
    notes.extend(found.comments.iter().map(|said| note(&said.author, &said.body)));
    let comment = Comment {
        url: one.url.clone(),
        // 中間欄的標題
        path: format!("{} · {state} · {}", one.reference, one.title),
        notes,
        ..Comment::default()
    };
    Thread { request: one.url.clone(), comment }
}

/// 欄位與它們下面的按鈕：篩選一直在，看一個 issue 時多留言框，開新的時是表單
pub(super) fn form(tab: &Issues, open: Option<bool>, response: &mut Response) {
    let filter = Field::text("filter", tr("Filter by title, number or label"), &tab.shown.text);
    response.fields.push(filter);
    if let Some(draft) = &tab.draft {
        let body = Field { multiline: true, tall: true, ..Field::text("body", tr("Description"), &draft.body) };
        response.fields.extend([
            Field::text("title", tr("Title"), &draft.title),
            body,
            Field::text("labels", tr("Labels, separated by commas (optional)"), &draft.labels),
            Field::text("milestone", tr("Name of the milestone (optional)"), &draft.milestone),
        ]);
        response.commands = vec![Action::new("create", tr("Open issue")), Action::new("cancel", tr("Cancel"))];
        return;
    }
    if let Some(number) = tab.reading {
        let id = format!("comment:{number}");
        let hint = trf!("Comment on #{number}", number);
        let field = Field { multiline: true, replace: tab.clear, ..Field::text(&id, &hint, &tab.comment) };
        response.fields.push(field);
        response.commands = vec![Action::new("comment", tr("Comment")), Action::new("hand", tr("Hand to agent"))];
        response.commands.extend(open.map(|open| {
            if open { Action::new("close", tr("Close issue")) } else { Action::new("reopen", tr("Reopen issue")) }
        }));
    }
}

pub(super) fn rows(tab: &Issues, all: &[Ticket]) -> Vec<TabRow> {
    let wanted = all.iter().filter(|one| (!tab.shown.mine || one.mine) && one.matches(&tab.shown.text));
    wanted.map(|one| card(one, tab.reading)).collect()
}

pub(super) fn filters(tab: &Issues) -> Vec<Action> {
    let option = |id: &str, title: &str, section: &str, on: bool| Action {
        section: section.to_owned(),
        ..Action::new(id, title).checked(on)
    };
    vec![
        option("filter:open", tr_in("state", "Open"), "state", !tab.shown.closed),
        option("filter:closed", tr("Closed"), "state", tab.shown.closed),
        option("filter:mine", tr("Assigned to me"), "state", tab.shown.mine),
    ]
}
