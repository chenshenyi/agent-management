//! 左邊的內文與對話：一則一張卡片，可以回覆、標成解決、改自己的，最下面是留言框。
//! 這裡只決定要送什麼，問使用者與送出在 `desk`。

use super::{RESOLVED, Sheet, age};
use crate::actions::remote::tracker::Act;
use crate::gui::addons::tabs::forge::mr::desk::panel::reference;
use crate::gui::addons::tabs::forge::mr::desk::{ASK_CLOSE, Question};
use crate::model::approval::edit::Edit;
use am_core::locale::tr;
use am_core::{trf, trn};
use am_forge::board::feedback::visible;
use am_forge::pull::detail::Detail;
use am_forge::pull::talk::Talk;
use am_plugin::{Action, Field, Query, TabRow};

/// 一則的代號開頭，後面是第幾串與第幾則
const NOTE: &str = "note:";
const BODY: &str = "description";
const COMPOSER: &str = "composer";
/// 輸入框
const COMMENT: &str = "comment";
const DRAFT: &str = "writing";

const REPLY: &str = "reply";
const RESOLVE: &str = "resolve";
const REOPEN: &str = "unresolve";
const CHANGE: &str = "revise";
const SEND_COMMENT: &str = "comment-ask";
const SEND_DRAFT: &str = "writing-ask";
const DROP: &str = "writing-cancel";

/// 正在哪裡寫什麼
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum About {
    Reply {
        thread: String,
        about: String,
    },
    /// 改自己的一則
    Note {
        id: String,
    },
    Description,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Writing {
    about: About,
    /// 開始改時網站上的
    before: String,
    text: String,
}

fn find<'detail>(one: &'detail Detail, item: &str) -> Option<(&'detail Talk, usize)> {
    let (talk, note) = item.strip_prefix(NOTE)?.rsplit_once('/')?;
    Some((one.talks.iter().find(|one| one.comment.url == talk)?, note.parse().ok()?))
}

/// 頁上的動作。`Ok(Some)` 是要問使用者的一件事，`Ok(None)` 是這裡不管或已經處理好了
pub(super) fn act(sheet: &mut Sheet, one: &Detail, query: &Query) -> Result<Option<Question>, String> {
    let item = query.item.as_deref().unwrap_or_default();
    let input = || query.input.clone().unwrap_or_default();
    let Some(action) = query.action.as_deref() else {
        return Ok(None);
    };
    if let Some(field) = action.strip_prefix("set:") {
        // 欄位的代號帶著是哪個 MR、哪一則，晚到的字不會寫到別的上面
        if field == comment_field(one, sheet.sent) {
            sheet.comment = input();
        } else if let Some(writing) = sheet.writing.as_mut().filter(|now| field == draft_field(one, now)) {
            writing.text = input();
        }
        return Ok(None);
    }
    match action {
        REPLY => {
            sheet.writing = find(one, item).map(|(talk, _)| Writing {
                about: About::Reply { thread: talk.reply.clone(), about: talk.about() },
                before: String::new(),
                text: String::new(),
            });
        }
        CHANGE if item == BODY => {
            sheet.writing =
                Some(Writing { about: About::Description, before: one.body.clone(), text: one.body.clone() });
        }
        CHANGE => {
            let note = find(one, item).and_then(|(talk, at)| talk.comment.notes.get(at)).filter(|note| note.mine);
            sheet.writing = note.map(|note| Writing {
                about: About::Note { id: note.id.clone() },
                before: note.body.clone(),
                text: note.body.clone(),
            });
        }
        DROP => sheet.writing = None,
        RESOLVE | REOPEN => {
            return Ok(find(one, item).map(|(talk, _)| resolved(one, talk, action == RESOLVE)));
        }
        SEND_COMMENT => return said(&sheet.comment).map(|body| Some(commented(one, body))),
        SEND_DRAFT => return sheet.writing.as_ref().map(|now| written(one, now)).transpose(),
        _ => {}
    }
    Ok(None)
}

fn said(text: &str) -> Result<String, String> {
    let body = text.trim();
    if body.is_empty() { Err(tr("Write the comment first").to_owned()) } else { Ok(body.to_owned()) }
}

fn commented(one: &Detail, body: String) -> Question {
    Question {
        title: trf!("Comment on {reference}?", reference = one.reference()),
        text: body.clone(),
        act: Act::Comment { body },
        warning: "",
        label: tr("Comment"),
    }
}

fn resolved(one: &Detail, talk: &Talk, done: bool) -> Question {
    let about = talk.about();
    let reference = one.reference();
    Question {
        title: if done {
            trf!("Mark the conversation as resolved on {reference}?", reference)
        } else {
            trf!("Reopen the conversation on {reference}?", reference)
        },
        text: about.clone(),
        act: Act::Resolve { thread: talk.thread.clone(), about, done },
        warning: "",
        label: if done { tr("Resolve") } else { tr("Reopen") },
    }
}

fn written(one: &Detail, now: &Writing) -> Result<Question, String> {
    let reference = reference(&one.address);
    // 說明可以清空，其他的要有字
    let body = if now.about == About::Description { now.text.clone() } else { said(&now.text)? };
    if body == now.before {
        return Err(tr("Nothing has been changed yet").to_owned());
    }
    let (act, title, label) = match &now.about {
        About::Reply { thread, about } => {
            let act = Act::Reply { thread: thread.clone(), about: about.clone(), body: body.clone() };
            (act, trf!("Reply on {reference}?", reference), tr("Reply"))
        }
        About::Note { id } => {
            let act = Act::Revise { note: id.clone(), before: now.before.clone(), body: body.clone() };
            (act, trf!("Save the changed comment on {reference}?", reference), tr("Save changes"))
        }
        About::Description => {
            let edit = Edit { describe: true, ..Edit::default() };
            let act = Act::Edit { edit, body: body.clone(), before: now.before.clone() };
            (act, trf!("Save the new description of {reference}?", reference), tr("Save changes"))
        }
    };
    Ok(Question { act, title, text: body, warning: "", label })
}

fn comment_field(one: &Detail, sent: u32) -> String {
    format!("{COMMENT}:{}/{sent}", one.address)
}

fn draft_field(one: &Detail, now: &Writing) -> String {
    let about = match &now.about {
        About::Reply { thread, .. } => format!("reply/{thread}"),
        About::Note { id } => format!("note/{id}"),
        About::Description => BODY.to_owned(),
    };
    format!("{DRAFT}:{}:{about}", one.address)
}

/// 寫到一半的輸入框
fn draft(one: &Detail, now: &Writing, depth: u32) -> TabRow {
    let (hint, label) = match now.about {
        About::Reply { .. } => (tr("Your reply (markdown)"), tr("Reply…")),
        About::Note { .. } => (tr("Your comment (markdown)"), tr("Save changes…")),
        About::Description => (tr("Description"), tr("Save changes…")),
    };
    TabRow {
        id: DRAFT.to_owned(),
        card: true,
        depth,
        field: Some(Field { multiline: true, ..Field::text(&draft_field(one, now), hint, &now.text) }),
        buttons: vec![Action::new(SEND_DRAFT, label).checked(true), Action::new(DROP, tr("Cancel"))],
        ..TabRow::default()
    }
}

fn description(sheet: &Sheet, one: &Detail) -> TabRow {
    if let Some(now) = sheet.writing.as_ref().filter(|now| now.about == About::Description) {
        return draft(one, now, 0);
    }
    let body = visible(&one.body);
    TabRow {
        id: BODY.to_owned(),
        card: true,
        label: one.author.clone(),
        body: if body.is_empty() { tr("No description").to_owned() } else { body },
        aside: if one.mine { vec![Action::new(CHANGE, tr("Edit"))] } else { Vec::new() },
        ..TabRow::default()
    }
}

/// 一串：第一則寫著在哪一行，回覆縮一層；能按的放在最後一則
fn talk(sheet: &Sheet, one: &Detail, talk: &Talk) -> Vec<TabRow> {
    let last = talk.comment.notes.len().saturating_sub(1);
    let place = talk.comment.place();
    let marks = [
        Some(place).filter(|place| !place.is_empty()),
        talk.outdated.then(|| tr("outdated").to_owned()),
        talk.resolved.then(|| tr("resolved").to_owned()),
    ];
    let marks = marks.into_iter().flatten().collect::<Vec<_>>().join(" · ");
    let mut rows = Vec::new();
    for (at, note) in talk.comment.notes.iter().enumerate() {
        let depth = u32::from(at > 0);
        let changing = |now: &&Writing| now.about == About::Note { id: note.id.clone() };
        if let Some(now) = sheet.writing.as_ref().filter(changing) {
            rows.push(draft(one, now, depth));
            continue;
        }
        let mut buttons = Vec::new();
        if at == last && !talk.reply.is_empty() {
            buttons.push(Action::new(REPLY, tr("Reply")));
        }
        if at == last && !talk.thread.is_empty() {
            buttons.push(if talk.resolved {
                Action::new(REOPEN, tr("Reopen…"))
            } else {
                Action::new(RESOLVE, tr("Resolve…"))
            });
        }
        rows.push(TabRow {
            id: format!("{NOTE}{}/{at}", talk.comment.url),
            card: true,
            depth,
            label: note.author.clone(),
            detail: age(&note.at),
            meta: if at == 0 { marks.clone() } else { String::new() },
            body: visible(&note.body),
            aside: if note.mine { vec![Action::new(CHANGE, tr("Edit"))] } else { Vec::new() },
            buttons,
            ..TabRow::default()
        });
    }
    let replying = |now: &&Writing| matches!(&now.about, About::Reply { thread, .. } if *thread == talk.reply);
    rows.extend(sheet.writing.as_ref().filter(replying).map(|now| draft(one, now, 1)));
    rows
}

pub(super) fn rows(sheet: &Sheet, one: &Detail) -> Vec<TabRow> {
    let mut all = vec![description(sheet, one)];
    let resolved = one.talks.iter().filter(|talk| talk.resolved).count();
    let open = one.unresolved();
    let count = if open == 0 { String::new() } else { trn!(open, "{open} unresolved" | "{open} unresolved") };
    all.push(TabRow {
        text: tr("Conversation").to_owned(),
        strong: true,
        detail: count,
        detail_tone: "warning".to_owned(),
        ..TabRow::default()
    });
    if resolved > 0 {
        let text = trn!(resolved, "{resolved} resolved conversation" | "{resolved} resolved conversations");
        all.push(TabRow { id: RESOLVED.to_owned(), text, expanded: Some(sheet.resolved), ..TabRow::default() });
    }
    let shown = one.talks.iter().filter(|talk| sheet.resolved || !talk.resolved);
    all.extend(shown.flat_map(|found| talk(sheet, one, found)));
    let mut buttons = vec![Action::new(SEND_COMMENT, tr("Comment…")).checked(true)];
    if one.state.is_open() {
        buttons.push(Action::new(ASK_CLOSE, tr("Close MR…")));
    }
    all.push(TabRow {
        id: COMPOSER.to_owned(),
        card: true,
        field: Some(Field {
            multiline: true,
            ..Field::text(&comment_field(one, sheet.sent), tr("Leave a comment (markdown)"), &sheet.comment)
        }),
        buttons,
        ..TabRow::default()
    });
    all
}
