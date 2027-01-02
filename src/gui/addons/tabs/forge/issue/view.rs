//! issue 分頁的畫面：清單的卡片、中間欄看的那一串、欄位與篩選。

use am_core::locale::{tr, tr_in};
use am_core::trf;
use am_forge::tracker::choices::Choices;
use am_forge::tracker::issue::Ticket;
use am_plugin::{Action, Choice, Field, Kind, Response, TabRow};

use super::super::cards::age;
use super::{ISSUE, Issues};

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

/// 欄位與它們下面的按鈕：篩選一直在，看一個 issue 時多留言框，開新的時是表單
pub(super) fn form(tab: &Issues, open: Option<bool>, offered: &Choices, response: &mut Response) {
    let filter = Field::search("filter", tr("Filter by title, number or label"), &tab.shown.text);
    response.fields.push(filter);
    if let Some(draft) = &tab.draft {
        // 命令列工具用逗號分開標籤，帶逗號的送不了
        let labels = offered.labels.iter().filter(|name| !name.contains(',')).map(|name| Choice::named(name)).collect();
        let mut milestones: Vec<_> = offered.milestones.iter().map(|name| Choice::named(name)).collect();
        if !milestones.is_empty() {
            milestones.insert(0, Choice { text: tr("None").to_owned(), ..Choice::default() });
        }
        response.fields.extend([
            Field::named(Kind::Text, "title", tr("Title"), &draft.title),
            Field::named(Kind::Text, "body", tr("Description"), &draft.body).lines(true),
            // 還沒讀到網站上有哪些時是輸入框，好幾個用逗號隔開
            Field::named(Kind::Choices, "labels", tr("Labels"), &draft.labels).optional().options(labels),
            Field::named(Kind::Choice, "milestone", tr("Milestone"), &draft.milestone).optional().options(milestones),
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
