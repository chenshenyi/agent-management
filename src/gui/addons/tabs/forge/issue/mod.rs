//! issue 分頁：清單、在中間欄看內文與留言，留言、關閉、重開、開新的，與交給 agent。改網站的先問使用者。

mod edit;
mod view;

use std::path::{Path, PathBuf};

use super::picking::FILTER;
use super::send::{Done, Sender};
use super::{Lookup, place, sites};
use crate::actions::Context;
use crate::actions::inspect;
use crate::actions::remote::tracker::Change;
use am_core::locale::tr;
use am_core::trf;
use am_forge::Forge;
use am_forge::tracker::choices::Choices;
use am_forge::tracker::issue::{self, Detail, Ticket};
use am_plugin::{Action, Method, Plugin, Query, Response};
use edit::Editing;
use view::thread;

/// 列的代號開頭，後面是號碼
const ISSUE: &str = "issue:";
/// 從別的分頁跳過來看某一個：後面是號碼
pub(super) const SHOW: &str = "show:";

/// 正在寫的新 issue
#[derive(Debug, Default, Clone)]
struct Draft {
    title: String,
    body: String,
    labels: String,
    milestone: String,
}

/// 清單要看哪些
#[derive(Debug, Default)]
struct Shown {
    text: String,
    closed: bool,
    mine: bool,
}

#[derive(Debug)]
pub struct Issues {
    context: Context,
    lists: Lookup<Vec<Ticket>>,
    details: Lookup<Detail>,
    choices: Lookup<Choices>,
    sender: Sender,
    /// 下面這些是在看哪個資料夾時的
    directory: PathBuf,
    shown: Shown,
    /// 正在看哪一個，與它讀好後要不要在中間欄打開
    reading: Option<u64>,
    open_reading: bool,
    comment: String,
    draft: Option<Draft>,
    /// 正在改標籤、指派與里程碑的那一個
    editing: Option<Editing>,
    /// 這次要換掉輸入框裡的字（送出成功後清空）
    clear: bool,
}

/// 清單的兩份：開啟中與已關閉
fn listing_key(top: &Path, forge: Forge, closed: bool) -> (PathBuf, Forge, String) {
    (top.to_path_buf(), forge, if closed { "closed" } else { "open" }.to_owned())
}

impl Issues {
    pub fn new(context: Context) -> Self {
        Self {
            context,
            lists: Lookup::default(),
            details: Lookup::default(),
            choices: Lookup::default(),
            sender: Sender::default(),
            directory: PathBuf::new(),
            shown: Shown::default(),
            reading: None,
            open_reading: false,
            comment: String::new(),
            draft: None,
            editing: None,
            clear: false,
        }
    }

    /// 換了資料夾：上一個的選取與打到一半的字不帶過去；換了一家也不能接著改，號碼不是同一個 issue
    fn arrive(&mut self, directory: &Path, forge: Forge) {
        self.editing.take_if(|one| one.forge != forge);
        if self.directory != directory {
            directory.clone_into(&mut self.directory);
            self.reading = None;
            self.draft = None;
            self.editing = None;
            self.comment.clear();
        }
    }

    fn read(&mut self, number: u64) {
        if self.reading != Some(number) {
            self.comment.clear();
        }
        self.reading = Some(number);
        self.open_reading = true;
        self.draft = None;
        self.editing = None;
    }

    fn detail_key(top: &Path, forge: Forge, number: u64) -> (PathBuf, Forge, String) {
        (top.to_path_buf(), forge, number.to_string())
    }

    fn look_up(&self, top: &Path, forge: Forge, number: u64, again: bool) {
        let place = top.to_path_buf();
        let key = Self::detail_key(top, forge, number);
        self.details.refresh(&key, again, move || issue::detail(&place, forge, number));
    }

    /// 網站上的這個 issue：清單上有就用清單的，不然用打開來看的
    fn ticket(&self, top: &Path, forge: Forge, number: u64) -> Option<Ticket> {
        let listed = [false, true].into_iter().filter_map(|closed| self.lists.found(&listing_key(top, forge, closed)));
        let found = self.details.found(&Self::detail_key(top, forge, number)).map(|one| one.ticket);
        found.or_else(|| listed.flatten().find(|one| one.number == number))
    }

    /// 送出去成功了：清掉送出的那份草稿，重讀正在看的那一個
    fn settle(&mut self, top: &Path, done: Done) -> String {
        if let Some(problem) = done.problem {
            return problem;
        }
        if done.directory != top {
            return String::new();
        }
        match done.sent {
            Some(Change::Comment { .. }) => {
                self.comment.clear();
                self.clear = true;
                self.open_reading = true;
            }
            Some(Change::Close { .. } | Change::Reopen { .. }) => self.open_reading = true,
            Some(Change::Edit { number, .. }) => {
                self.editing.take_if(|one| one.ticket.number == number);
                self.open_reading = true;
            }
            Some(Change::Open { .. }) => self.draft = None,
            _ => {}
        }
        String::new()
    }

    /// 要送的先寫進確認框
    fn confirm(&mut self, (top, forge): (&Path, Forge), action: &str, response: &mut Response) {
        if action == "create" {
            let Some(draft) = self.draft.clone() else {
                return;
            };
            if draft.title.trim().is_empty() || draft.body.trim().is_empty() {
                tr("An issue needs a title and a description").clone_into(&mut response.message);
                return;
            }
            let split = draft.labels.split(',').map(str::trim).filter(|one| !one.is_empty());
            let labels: Vec<String> = split.map(str::to_owned).collect();
            let mut lines = vec![draft.title.clone()];
            lines.extend((!labels.is_empty()).then(|| trf!("labels: {labels}", labels = labels.join(tr(", ")))));
            let milestone = draft.milestone.trim().to_owned();
            lines.extend((!milestone.is_empty()).then(|| trf!("milestone: {name}", name = milestone)));
            lines.extend([String::new(), draft.body.clone()]);
            let change = Change::Open { title: draft.title, body: draft.body, labels, milestone };
            let title = trf!("Open an issue on {name}?", name = forge.name());
            response.confirm = Some(self.sender.ask((top, forge), change, (title, lines.join("\n"), tr("Open issue"))));
            return;
        }
        let Some(number) = self.reading else {
            return;
        };
        let Some(one) = self.ticket(top, forge, number) else {
            return;
        };
        let about = format!("{} {}\n{}", one.reference, one.title, one.url);
        let comment = self.comment.trim().to_owned();
        let with = |text: &str| if text.is_empty() { about.clone() } else { format!("{about}\n\n{text}") };
        let (change, title, label) = match action {
            "comment" if comment.is_empty() => {
                tr("Write the comment first").clone_into(&mut response.message);
                return;
            }
            "comment" => {
                let title = trf!("Comment on {reference}?", reference = one.reference);
                (Change::Comment { number, body: comment.clone() }, title, tr("Comment"))
            }
            // 寫了字再按關閉：一起留下
            "close" => {
                let title = trf!("Close {reference}?", reference = one.reference);
                (Change::Close { number, comment: comment.clone() }, title, tr("Close issue"))
            }
            _ => {
                let title = trf!("Reopen {reference}?", reference = one.reference);
                (Change::Reopen { number }, title, tr("Reopen issue"))
            }
        };
        let text = if action == "reopen" { about.clone() } else { with(&comment) };
        response.confirm = Some(self.sender.ask((top, forge), change, (title, text, label)));
    }

    fn set(&mut self, field: &str, text: String) {
        // 欄位的代號帶著號碼，換了一個之後才到的字不會寫到別的 issue 上
        if let Some(number) = field.strip_prefix("comment:") {
            if number.parse().ok() == self.reading {
                self.comment = text;
            }
            return;
        }
        match (field, &mut self.editing, &mut self.draft) {
            ("filter", _, _) => self.shown.text = text,
            (FILTER, Some(editing), _) => editing.picking.filter = text,
            ("title", _, Some(draft)) => draft.title = text,
            ("body", _, Some(draft)) => draft.body = text,
            ("labels", _, Some(draft)) => draft.labels = text,
            ("milestone", _, Some(draft)) => draft.milestone = text,
            _ => {}
        }
    }

    /// 點一個看它，再點一次收起來
    fn click(&mut self, (top, forge): (&Path, Forge), number: Option<u64>) {
        let Some(number) = number else {
            return;
        };
        if self.reading == Some(number) {
            self.reading = None;
        } else {
            self.read(number);
            self.look_up(top, forge, number, true);
        }
    }

    /// 使用者同意了確認框：送出，成了就把舊的查詢結果丟掉
    fn send(&mut self, (top, forge): (&Path, Forge), token: &str) {
        let (lists, details) = (self.lists.clone(), self.details.clone());
        let keys = [false, true].map(|closed| listing_key(top, forge, closed));
        let detail = self.reading.map(|reading| Self::detail_key(top, forge, reading));
        self.sender.agree(&self.context, token, move |_| {
            for key in &keys {
                lists.outdated(key);
            }
            if let Some(key) = &detail {
                details.outdated(key);
            }
        });
    }

    /// 正在看的那一個：讀好了就在中間欄打開。回傳還在不在讀，與它是不是開啟中
    fn opened(&mut self, (top, forge): (&Path, Forge), again: bool, response: &mut Response) -> (bool, Option<bool>) {
        let Some(number) = self.reading else {
            return (false, None);
        };
        self.look_up(top, forge, number, again);
        let (loading, detail) = self.details.known(&Self::detail_key(top, forge, number));
        match detail {
            // 只在讀好的那一次打開：之後的重讀再打開，中間欄會一直跳回來
            Some(Ok(one)) if !loading && self.open_reading => {
                response.thread = Some(thread(&one));
                self.open_reading = false;
            }
            Some(Err(problem)) if !loading => response.lines.push(problem),
            _ => {}
        }
        (loading, self.ticket(top, forge, number).map(|one| one.open))
    }

    fn act(&mut self, (top, forge): (&Path, Forge), query: &Query, response: &mut Response) {
        let item = query.item.as_deref().unwrap_or_default();
        let number: Option<u64> = item.strip_prefix(ISSUE).and_then(|one| one.parse().ok());
        let input = query.input.clone().unwrap_or_default();
        match query.action.as_deref() {
            None | Some("toggle") if self.editing.is_some() => {
                if let Some(editing) = &mut self.editing {
                    editing.picking.toggle(item);
                }
            }
            None => self.click((top, forge), number),
            Some("web") => {
                if let Some(one) = number.and_then(|number| self.ticket(top, forge, number))
                    && let Err(problem) = inspect::open_url(&one.url)
                {
                    response.message = problem.to_string();
                }
            }
            Some("hand") => {
                if let Some(one) = number.or(self.reading).and_then(|number| self.ticket(top, forge, number)) {
                    self.sender.hand_over(&self.context, top, one.url, query.session.clone());
                }
            }
            Some("filter:open") => self.shown.closed = false,
            Some("filter:closed") => self.shown.closed = true,
            Some("filter:mine") => self.shown.mine = !self.shown.mine,
            Some("new") => {
                self.draft = Some(Draft::default());
                self.reading = None;
                self.editing = None;
            }
            Some("edit") => {
                if let Some(number) = number.or(self.reading) {
                    edit::open(self, (top, forge), number);
                }
            }
            Some("save") => edit::save(self, (top, forge), response),
            Some("cancel") => {
                self.draft = None;
                self.editing = None;
            }
            Some(action @ ("comment" | "close" | "reopen" | "create")) => self.confirm((top, forge), action, response),
            Some("send") => self.send((top, forge), item),
            Some(other) => {
                if let Some(wanted) = other.strip_prefix(SHOW).and_then(|one| one.parse().ok()) {
                    self.read(wanted);
                    self.look_up(top, forge, wanted, true);
                } else if let Some(field) = other.strip_prefix("set:") {
                    self.set(field, input);
                } else if let Some(field) = other.strip_prefix("submit:") {
                    self.set(field, input);
                    if matches!(field, "title" | "labels" | "milestone") {
                        self.confirm((top, forge), "create", response);
                    }
                }
            }
        }
    }
}

impl Plugin for Issues {
    fn call(&mut self, _method: Method, query: &Query) -> Result<Response, String> {
        self.context.refresh();
        let (top, forge) = place(&self.context, query)?;
        self.arrive(&top, forge);
        self.sender.follow(&top, query);
        self.clear = false;
        let mut response = Response::default();
        self.act((&top, forge), query, &mut response);
        if let Some(problem) = self.sender.take().map(|done| self.settle(&top, done)).filter(|one| !one.is_empty()) {
            response.message = problem;
        }
        let refresh = query.action.as_deref() == Some("refresh");
        let key = listing_key(&top, forge, self.shown.closed);
        let (place, open) = (top.clone(), !self.shown.closed);
        self.lists.refresh(&key, refresh, move || issue::list(&place, forge, open, false));
        let (mut pending, found) = self.lists.known(&key);
        match found {
            Some(Ok(all)) => {
                response.rows = view::rows(self, &all);
                if response.rows.is_empty() && self.editing.is_none() {
                    response.lines.push(tr("No issues").to_owned());
                }
            }
            Some(Err(problem)) => response.lines.push(problem),
            None => {}
        }
        let (loading, state) = self.opened((&top, forge), refresh, &mut response);
        pending |= loading;
        // 改到一半時整頁是那份表單；清單照樣查著，存好或取消馬上看得到
        let editing = self.editing.is_some();
        if editing {
            pending |= edit::form(self, (&top, forge), refresh, &mut response);
        } else {
            view::form(self, state, &mut response);
            response.filters = view::filters(self);
            response.toggles = sites(&self.context, &top, forge);
            response.more = vec![Action::new("new", tr("New issue"))];
        }
        let busy = self.sender.busy();
        response.lines.extend(busy.map(str::to_owned));
        response.lines.extend(self.sender.said(&top));
        if pending {
            response.lines.push(tr("Loading…").to_owned());
        }
        response.pending = pending || busy.is_some();
        let change = (state.is_some() && !editing).then(|| view::edit().icon("note"));
        response.corner = change.into_iter().chain([Action::new("refresh", tr("Refresh")).icon("refresh")]).collect();
        Ok(response)
    }
}

#[cfg(test)]
mod tests;
