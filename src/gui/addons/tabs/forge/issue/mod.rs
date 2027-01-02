//! issue 分頁：清單、在中間欄看內文與留言，留言、關閉、重開、開新的，與交給 agent。改網站的先問使用者。

mod edit;
pub mod page;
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
use am_forge::tracker::choices::{Choices, choices};
use am_forge::tracker::issue::{self, Detail, Ticket};
use am_plugin::{Action, Jump, Method, Plugin, Query, Response, several};
use edit::Editing;
use page::{PAGE, Page};

/// 列的代號開頭，後面是號碼
const ISSUE: &str = "issue:";
/// 在中間欄看某一個：後面是號碼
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

/// 查到的東西：側欄的分頁與中間欄的頁是同一份
#[derive(Debug, Clone, Default)]
struct Shelf {
    lists: Lookup<Vec<Ticket>>,
    details: Lookup<Detail>,
    choices: Lookup<Choices>,
}

impl Shelf {
    fn detail_key(top: &Path, forge: Forge, number: u64) -> (PathBuf, Forge, String) {
        (top.to_path_buf(), forge, number.to_string())
    }

    fn look(&self, top: &Path, forge: Forge, number: u64, again: bool) {
        let place = top.to_path_buf();
        let key = Self::detail_key(top, forge, number);
        self.details.refresh(&key, again, move || issue::detail(&place, forge, number));
    }

    /// 網站上可以選的標籤、人與里程碑；回傳還在不在讀
    fn offered(&self, top: &Path, forge: Forge, again: bool, problems: &mut Vec<String>) -> (bool, Choices) {
        let (key, place) = (listing_key(top, forge, false), top.to_path_buf());
        self.choices.refresh(&key, again, move || choices(&place, forge));
        let (loading, found) = self.choices.known(&key);
        let found = found.and_then(|one| one.map_err(|problem| problems.push(problem)).ok());
        (loading, found.unwrap_or_default())
    }

    /// 網站上的這個 issue：清單上有就用清單的，不然用打開來看的
    fn ticket(&self, top: &Path, forge: Forge, number: u64) -> Option<Ticket> {
        let listed = [false, true].into_iter().filter_map(|closed| self.lists.found(&listing_key(top, forge, closed)));
        let found = self.details.found(&Self::detail_key(top, forge, number)).map(|one| one.ticket);
        found.or_else(|| listed.flatten().find(|one| one.number == number))
    }

    /// 改過了：清單與 `number` 的內容下一次都重查
    fn changed(&self, top: &Path, forge: Forge, number: Option<u64>) {
        for closed in [false, true] {
            self.lists.outdated(&listing_key(top, forge, closed));
        }
        if let Some(number) = number {
            self.details.outdated(&Self::detail_key(top, forge, number));
        }
    }
}

/// 側欄的分頁與中間欄的頁
pub fn pair(context: &Context) -> (Issues, Page) {
    let shelf = Shelf::default();
    (Issues::new(context.clone(), shelf.clone()), Page::new(context.clone(), shelf))
}

/// 打開中間欄的頁
pub fn opens(number: u64) -> Jump {
    Jump { tab: PAGE.to_owned(), action: format!("{SHOW}{number}") }
}

/// 要使用者同意的一件事：送什麼，與確認框的標題、內容、按鈕
type Asked = (Change, (String, String, &'static str));

/// 對一個 issue 留言、關閉（`comment` 一起留下）或重新開啟：要送什麼，與確認框的標題、內容、按鈕
fn question(one: &Ticket, action: &str, comment: &str) -> Result<Asked, String> {
    let (number, comment) = (one.number, comment.trim().to_owned());
    let about = format!("{} {}\n{}", one.reference, one.title, one.url);
    let with = if comment.is_empty() { about.clone() } else { format!("{about}\n\n{comment}") };
    Ok(match action {
        "comment" if comment.is_empty() => return Err(tr("Write the comment first").to_owned()),
        "comment" => {
            let title = trf!("Comment on {reference}?", reference = one.reference);
            (Change::Comment { number, body: comment }, (title, with, tr("Comment")))
        }
        "close" => {
            let title = trf!("Close {reference}?", reference = one.reference);
            (Change::Close { number, comment }, (title, with, tr("Close issue")))
        }
        _ => {
            let title = trf!("Reopen {reference}?", reference = one.reference);
            (Change::Reopen { number }, (title, about, tr("Reopen issue")))
        }
    })
}

#[derive(Debug)]
pub struct Issues {
    context: Context,
    shelf: Shelf,
    sender: Sender,
    /// 下面這些是在看哪個資料夾時的
    directory: PathBuf,
    shown: Shown,
    /// 正在看哪一個
    reading: Option<u64>,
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
    fn new(context: Context, shelf: Shelf) -> Self {
        Self {
            context,
            shelf,
            sender: Sender::default(),
            directory: PathBuf::new(),
            shown: Shown::default(),
            reading: None,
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
        self.draft = None;
        self.editing = None;
    }

    /// 送出去成功了：清掉送出的那份草稿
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
            }
            Some(Change::Edit { number, .. }) => {
                self.editing.take_if(|one| one.ticket.number == number);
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
            let labels: Vec<String> = several(&draft.labels).map(str::to_owned).collect();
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
        let Some(one) = self.shelf.ticket(top, forge, number) else {
            return;
        };
        // 寫了字再按關閉：一起留下
        match question(&one, action, &self.comment) {
            Ok((change, texts)) => response.confirm = Some(self.sender.ask((top, forge), change, texts)),
            Err(said) => response.message = said,
        }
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

    /// 點一個在中間欄看它，再點一次收起側欄的留言框
    fn click(&mut self, number: Option<u64>, response: &mut Response) {
        if number.is_none() || self.reading == number {
            self.reading = None;
        } else if let Some(number) = number {
            self.read(number);
            response.page = Some(opens(number));
        }
    }

    /// 使用者同意了確認框：送出，成了就把舊的查詢結果丟掉
    fn send(&mut self, (top, forge): (&Path, Forge), token: &str) {
        let (answers, place, reading) = (self.shelf.clone(), top.to_path_buf(), self.reading);
        self.sender.agree(&self.context, token, move |_| answers.changed(&place, forge, reading));
    }

    /// 正在看的那一個還在不在讀，與它是不是開啟中
    fn state(&self, (top, forge): (&Path, Forge), again: bool, response: &mut Response) -> (bool, Option<bool>) {
        let Some(number) = self.reading else {
            return (false, None);
        };
        self.shelf.look(top, forge, number, again);
        let (loading, detail) = self.shelf.details.known(&Shelf::detail_key(top, forge, number));
        response.lines.extend(detail.filter(|_| !loading).and_then(Result::err));
        (loading, self.shelf.ticket(top, forge, number).map(|one| one.open))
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
            None => self.click(number, response),
            Some("web") => {
                if let Some(one) = number.and_then(|number| self.shelf.ticket(top, forge, number))
                    && let Err(problem) = inspect::open_url(&one.url)
                {
                    response.message = problem.to_string();
                }
            }
            Some("hand") => {
                if let Some(one) = number.or(self.reading).and_then(|number| self.shelf.ticket(top, forge, number)) {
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
                if let Some(field) = other.strip_prefix("set:") {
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
        self.shelf.lists.refresh(&key, refresh, move || issue::list(&place, forge, open, false));
        let (mut pending, found) = self.shelf.lists.known(&key);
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
        self.shelf.lists.tell(&key, &mut response);
        let (loading, state) = self.state((&top, forge), refresh, &mut response);
        pending |= loading;
        // 改到一半時整頁是那份表單；清單照樣查著，存好或取消馬上看得到
        let editing = self.editing.is_some();
        if editing {
            pending |= edit::form(self, (&top, forge), refresh, &mut response);
        } else {
            let (asking, offered) = if self.draft.is_some() {
                self.shelf.offered(&top, forge, refresh, &mut response.lines)
            } else {
                (false, Choices::default())
            };
            pending |= asking;
            view::form(self, state, &offered, &mut response);
            response.filters = view::filters(self);
            response.toggles = sites(&self.context, &top, forge);
        }
        let busy = self.sender.busy();
        response.lines.extend(busy.map(str::to_owned));
        response.lines.extend(self.sender.said(&top));
        if pending {
            response.lines.push(tr("Loading…").to_owned());
        }
        response.pending = pending || busy.is_some();
        let change = (state.is_some() && !editing).then(|| view::edit().icon("note"));
        let new = (self.draft.is_none() && !editing).then(|| Action::new("new", tr("New issue")).icon("plus"));
        let refresh_button = Action::new("refresh", tr("Refresh")).icon("refresh");
        response.corner = new.into_iter().chain(change).chain([refresh_button]).collect();
        Ok(response)
    }
}

#[cfg(test)]
mod tests;
