//! 中間欄的 issue 頁：說明、留言與能對它做的事，不必開網頁。左邊是對話，右邊是指派、標籤與里程碑，
//! 跟 MR 頁同一種畫法；側欄的 issue 分頁照舊，查到的是同一份。

use std::collections::HashMap;
use std::path::PathBuf;

use super::super::cards::{self, age, listed, section};
use super::super::picking::{self, FILTER, Picked, Picking};
use super::super::send::{Done, Sender};
use super::super::{heading, place};
use super::view::edit as edit_action;
use super::{Asked, SHOW, Shelf, edit, question};
use crate::actions::Context;
use crate::actions::inspect;
use crate::actions::remote::tracker::Change;
use crate::model::approval::edit::Edit;
use am_core::locale::{tr, tr_in};
use am_core::trf;
use am_forge::Forge;
use am_forge::tracker::issue::Detail;
use am_plugin::{Action, Field, Method, Plugin, Prompt, Query, Response, TabRow};

/// 這個功能的代號；不在側欄的任何分頁裡
pub const PAGE: &str = "issue-page";

const BODY: &str = "description";
const COMPOSER: &str = "composer";
const RENAME: &str = "rename";
const RENAMED: &str = "renamed";
const REVISE: &str = "revise";
const REVISED: &str = "revise-ask";
const DROP: &str = "revise-cancel";

/// 哪個 repo、哪一家的幾號
type Which = (PathBuf, Forge, u64);

/// 正在改的說明
#[derive(Debug)]
struct Draft {
    /// 開始改時網站上的
    before: String,
    text: String,
}

/// 一個 issue 在這一頁上打到一半的東西：看別的再回來還在
#[derive(Debug, Default)]
struct Sheet {
    comment: String,
    description: Option<Draft>,
    picking: Option<Picking>,
    /// 送成幾次了：寫在留言框的代號裡，換了代號框就清空
    sent: u32,
}

#[derive(Debug)]
pub struct Page {
    context: Context,
    shelf: Shelf,
    sender: Sender,
    reading: Option<Which>,
    sheets: HashMap<Which, Sheet>,
}

/// 欄位的代號帶著是哪一個 issue：晚到的字不會寫到別的上面
fn comment_field(which: &Which, sent: u32) -> String {
    format!("comment:{}/{sent}", which.2)
}

fn description_field(which: &Which) -> String {
    format!("{BODY}:{}", which.2)
}

/// 標題下面的一行
fn headline(one: &Detail) -> String {
    let ticket = &one.ticket;
    let state = if ticket.open { tr_in("state", "Open") } else { tr("Closed") };
    let parts = [state.to_owned(), ticket.author.clone(), age(&ticket.updated)];
    parts.into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join(" · ")
}

fn talk(which: &Which, sheet: &Sheet, one: &Detail) -> Vec<TabRow> {
    let shown = || cards::description(BODY, &one.ticket.author, &one.body, Some(Action::new(REVISE, tr("Edit"))));
    let editing = |draft: &Draft| {
        let buttons = vec![Action::new(REVISED, tr("Save changes…")).checked(true), Action::new(DROP, tr("Cancel"))];
        cards::writing(BODY, (&description_field(which), tr("Description"), &draft.text), buttons)
    };
    let mut all = vec![sheet.description.as_ref().map_or_else(shown, editing)];
    all.push(heading(tr("Comments"), one.comments.len()));
    let notes = one.comments.iter().enumerate();
    all.extend(notes.map(|(at, note)| cards::note(format!("note:{at}"), &note.author, &note.at, &note.body)));
    let state = if one.ticket.open {
        Action::new("close", tr("Close issue…"))
    } else {
        Action::new("reopen", tr("Reopen issue…"))
    };
    let buttons = vec![Action::new("comment", tr("Comment…")).checked(true), state];
    let field = comment_field(which, sheet.sent);
    all.push(cards::writing(COMPOSER, (&field, tr("Leave a comment (markdown)"), &sheet.comment), buttons));
    all
}

fn facts(one: &Detail) -> Vec<TabRow> {
    let ticket = &one.ticket;
    let milestone: Vec<String> = Some(ticket.milestone.clone()).filter(|name| !name.is_empty()).into_iter().collect();
    let all = [(tr("Assignees"), &ticket.assignees), (tr("Labels"), &ticket.labels), (tr("Milestone"), &milestone)];
    all.into_iter().flat_map(|(title, names)| [vec![section(title, edit_action())], listed(names)].concat()).collect()
}

/// 改說明：要送什麼與確認框
fn described(one: &Detail, draft: &Draft) -> Option<Asked> {
    let ticket = &one.ticket;
    (draft.text != draft.before).then(|| {
        let edit = Edit { describe: true, ..Edit::default() };
        let (body, before) = (draft.text.clone(), draft.before.clone());
        let title = trf!("Save the new description of {reference}?", reference = ticket.reference);
        (Change::Edit { number: ticket.number, edit, body, before }, (title, draft.text.clone(), tr("Save changes")))
    })
}

impl Page {
    pub(super) fn new(context: Context, shelf: Shelf) -> Self {
        Self { context, shelf, sender: Sender::default(), reading: None, sheets: HashMap::new() }
    }

    /// 送出去的那件事做完了：清掉送出的那份草稿
    fn settle(&mut self) -> String {
        let Some(Done { directory, sent: Some(change), problem, .. }) = self.sender.take() else {
            return String::new();
        };
        if let Some(problem) = problem {
            return problem;
        }
        let (number, edit, body) = match &change {
            Change::Comment { number, body } | Change::Close { number, comment: body } => (*number, None, body),
            Change::Edit { number, edit, body, .. } => (*number, Some(edit), body),
            Change::Reopen { .. }
            | Change::Open { .. }
            | Change::NewMilestone { .. }
            | Change::CloseMilestone { .. }
            | Change::ReopenMilestone { .. }
            | Change::Release { .. }
            | Change::OpenRequest { .. }
            | Change::Request { .. } => return String::new(),
        };
        let sheets = self.sheets.iter_mut().filter(|((top, _, which), _)| *top == directory && *which == number);
        for (_, sheet) in sheets {
            match edit {
                None if sheet.comment.trim() == body => {
                    sheet.comment.clear();
                    sheet.sent = sheet.sent.wrapping_add(1);
                }
                Some(edit) if edit.describe => sheet.description = None,
                // 改名不會收起勾到一半的表單
                Some(edit) if edit.title.is_none() => sheet.picking = None,
                None | Some(_) => {}
            }
        }
        String::new()
    }

    fn set(which: &Which, sheet: &mut Sheet, field: &str, text: String) {
        if field == comment_field(which, sheet.sent) {
            sheet.comment = text;
        } else if field == description_field(which) {
            if let Some(draft) = &mut sheet.description {
                draft.text = text;
            }
        } else if let Some(picking) = sheet.picking.as_mut().filter(|_| field == FILTER) {
            picking.filter = text;
        }
    }

    /// 要送的先寫進確認框；回傳要問的，或不能送的原因
    fn asked(sheet: &Sheet, one: &Detail, action: &str, input: &str) -> Result<Asked, String> {
        let unchanged = || tr("Nothing has been changed yet").to_owned();
        match action {
            REVISED => sheet.description.as_ref().and_then(|draft| described(one, draft)).ok_or_else(unchanged),
            RENAMED => {
                let title = Some(input.trim()).filter(|title| !title.is_empty() && *title != one.ticket.title);
                let title = title.ok_or_else(unchanged)?.to_owned();
                Ok(edit::question(&one.ticket, Edit { title: Some(title), ..Edit::default() }))
            }
            "save" => {
                let changed = sheet.picking.as_ref().map(Picking::change).filter(|change| !change.is_empty());
                Ok(edit::question(&one.ticket, changed.ok_or_else(unchanged)?))
            }
            _ => question(&one.ticket, action, &sheet.comment),
        }
    }

    fn act(&mut self, which: &Which, query: &Query, response: &mut Response) {
        let (top, forge, number) = which;
        let item = query.item.as_deref().unwrap_or_default();
        let text = query.input.as_deref().unwrap_or_default();
        let detail = self.shelf.details.found(&Shelf::detail_key(top, *forge, *number));
        let sheet = self.sheets.entry(which.clone()).or_default();
        let action = match query.action.as_deref() {
            None | Some("toggle") => {
                if let Some(picking) = sheet.picking.as_mut().filter(|_| picking::is(item)) {
                    picking.toggle(item);
                }
                return;
            }
            Some(action) => action,
        };
        if let Some(field) = action.strip_prefix("set:") {
            return Self::set(which, sheet, field, text.to_owned());
        }
        if action == "send" {
            let (answers, which) = (self.shelf.clone(), which.clone());
            return self.sender.agree(&self.context, item, move |_| answers.changed(&which.0, which.1, Some(which.2)));
        }
        let Some(one) = detail else {
            return;
        };
        match action {
            "refresh" => self.shelf.look(top, *forge, *number, true),
            "web" => {
                if let Err(problem) = inspect::open_url(&one.ticket.url) {
                    response.message = problem.to_string();
                }
            }
            "hand" => self.sender.hand_over(&self.context, top, one.ticket.url, query.session.clone()),
            "edit" => sheet.picking = Some(Picking::new(Picked::of_issue(&one.ticket))),
            "cancel" => sheet.picking = None,
            REVISE => sheet.description = Some(Draft { before: one.body.clone(), text: one.body }),
            DROP => sheet.description = None,
            RENAME => {
                response.prompt = Some(Prompt {
                    title: trf!("New title for {reference}", reference = one.ticket.reference),
                    value: one.ticket.title,
                    action: RENAMED.to_owned(),
                    item: String::new(),
                });
            }
            "comment" | "close" | "reopen" | "save" | REVISED | RENAMED => {
                match Self::asked(sheet, &one, action, text) {
                    Ok((change, texts)) => response.confirm = Some(self.sender.ask((top, *forge), change, texts)),
                    Err(said) => response.message = said,
                }
            }
            _ => {}
        }
    }

    fn show(&mut self, which: &Which, response: &mut Response) {
        let (top, forge, number) = which;
        self.shelf.look(top, *forge, *number, false);
        let key = Shelf::detail_key(top, *forge, *number);
        let (loading, found) = self.shelf.details.known(&key);
        let busy = self.sender.busy();
        response.pending |= loading || busy.is_some();
        let sheet = self.sheets.entry(which.clone()).or_default();
        match found {
            Some(Ok(one)) => {
                let ticket = &one.ticket;
                response.lines.extend(self.shelf.details.problem(&key));
                response.summary = format!("{} {}", ticket.reference, ticket.title);
                response.lines.push(headline(&one));
                response.commands = vec![Action::new("hand", tr("Hand to agent")).disabled(busy.is_some())];
                response.more = vec![Action::new("web", tr("Open on the web")), Action::new(RENAME, tr("Rename…"))];
                response.rows = talk(which, sheet, &one);
                response.lower = facts(&one);
                if let Some(picking) = &mut sheet.picking {
                    let (reading, offered) = self.shelf.offered(top, *forge, false, &mut response.lines);
                    response.pending |= reading;
                    picking.follow(Picked::of_issue(ticket));
                    let hint = tr("Filter labels, people and milestones");
                    response.fields = vec![Field::text(FILTER, hint, &picking.filter)];
                    response.lower = picking.rows(&offered);
                    response.footer =
                        vec![Action::new("save", tr("Save changes")), Action::new("cancel", tr("Cancel"))];
                }
            }
            Some(Err(problem)) => response.lines.push(problem),
            None => {}
        }
        response.lines.extend(busy.map(str::to_owned));
        response.lines.extend(self.sender.said(top));
        if loading && response.rows.is_empty() {
            response.lines.push(tr("Loading…").to_owned());
        }
    }
}

impl Plugin for Page {
    fn call(&mut self, _method: Method, query: &Query) -> Result<Response, String> {
        self.context.refresh();
        let (top, forge) = place(&self.context, query)?;
        self.sender.follow(&top, query);
        let mut response = Response::default();
        if let Some(number) =
            query.action.as_deref().and_then(|one| one.strip_prefix(SHOW)).and_then(|one| one.parse().ok())
        {
            self.shelf.look(&top, forge, number, true);
            self.reading = Some((top, forge, number));
        } else if let Some(which) = self.reading.clone() {
            self.act(&which, query, &mut response);
        }
        let problem = self.settle();
        if !problem.is_empty() {
            response.message = problem;
        }
        if let Some(which) = self.reading.clone() {
            self.show(&which, &mut response);
        }
        response.corner = vec![Action::new("refresh", tr("Refresh")).icon("refresh")];
        Ok(response)
    }
}

#[cfg(test)]
mod tests;
