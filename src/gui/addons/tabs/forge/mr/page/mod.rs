//! 中間欄的 MR 頁：一個 MR 的全部與能對它做的事，不必開網頁。它是一個放在中間的功能，
//! 還沒有的 MR 也在這裡寫（`new`）。
//! 內容跟側欄的分頁一樣由這裡交、由主程式畫（`ui/pages/viewer/page/`）：`rows` 是左邊的內文與對話，`lower` 是右邊的資料。

mod new;
mod side;
mod talks;

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use super::super::Pushes;
use super::super::cards::age;
use super::super::place as repository;
use super::super::send::Done;
use super::desk::{self, ASK_CLOSE, Desk, Hand, Shelf};
use super::facts::{CHECK, main_actions, other_actions};
use super::links::{same_repo, shown_issue};
use super::{CHANGES, SHOW};
use crate::actions::Context;
use crate::actions::inspect::{self, Target};
use crate::actions::remote::review as reviews;
use crate::actions::remote::tracker::{Act, Change};
use crate::gui::addons::tabs::directory;
use crate::model::approval::edit::Edit;
use am_core::locale::tr;
use am_core::trf;
use am_forge::Forge;
use am_forge::address::Address;
use am_forge::board::Entry;
use am_forge::pull::detail::Detail;
use am_plugin::{Action, JobLog, Jump, Method, Plugin, Prompt, Query, Response};
use desk::panel::reference;
pub(super) use new::NEW;
use new::Opener;
use talks::{Writing, act as write};

/// 這個功能的代號；不在側欄的任何分頁裡
pub const PAGE: &str = "mr-page";

const RENAME: &str = "rename";
const RENAMED: &str = "renamed";
/// 顯示、藏起解決了的對話
const RESOLVED: &str = "show-resolved";

/// 一個 MR 在這一頁上打到一半的東西：看別的 MR 再回來還在
#[derive(Debug, Default)]
struct Sheet {
    hand: Hand,
    comment: String,
    writing: Option<Writing>,
    resolved: bool,
    /// 送成幾次了：寫在留言框的代號裡，換了代號框就清空
    sent: u32,
}

#[derive(Debug)]
pub struct Page {
    desk: Desk,
    reading: Option<Address>,
    sheets: HashMap<Address, Sheet>,
    pushes: Pushes,
    opener: Opener,
}

impl Page {
    pub(super) fn new(context: Context, shelf: Shelf) -> Self {
        Self {
            desk: Desk::new(context, shelf),
            reading: None,
            sheets: HashMap::new(),
            pushes: Pushes::default(),
            opener: Opener::default(),
        }
    }

    /// 送出去的那件事做完了：清掉送出的那份草稿
    fn settle(&mut self) -> String {
        let Some(done) = self.desk.sender.take() else {
            return String::new();
        };
        if matches!(done.sent, Some(Change::OpenRequest { .. })) {
            if let Some(made) = self.opener.opened(&done) {
                self.desk.shelf.look(&done.directory, &made, true);
                self.reading = Some(made);
            }
            return done.problem.unwrap_or_default();
        }
        let Done { sent: Some(Change::Request { address, act, .. }), problem, .. } = &done else {
            return done.problem.unwrap_or_default();
        };
        let sheet = self.sheets.entry(address.clone()).or_default();
        if problem.is_none() {
            match act {
                Act::Comment { body } | Act::Close { comment: body } if *body == sheet.comment.trim() => {
                    sheet.comment.clear();
                    sheet.sent = sheet.sent.wrapping_add(1);
                }
                Act::Reply { .. } | Act::Revise { .. } => sheet.writing = None,
                Act::Edit { edit, .. } if edit.describe => sheet.writing = None,
                Act::Comment { .. }
                | Act::Resolve { .. }
                | Act::Edit { .. }
                | Act::Review { .. }
                | Act::Merge { .. }
                | Act::AutoMerge { .. }
                | Act::CancelAutoMerge
                | Act::Update { .. }
                | Act::Close { .. }
                | Act::Reopen => {}
            }
        }
        Desk::settle(&mut sheet.hand, &done)
    }

    /// 這個資料夾的 repo 就是這個 MR 的：工作的 log 才拿得到
    fn here(&self, place: &Path, address: &Address) -> bool {
        let remote = Target::open(place).and_then(|one| inspect::remote(&one));
        let same = remote.is_ok_and(|url| url.eq_ignore_ascii_case(&address.web()));
        // 從 fork 的 checkout 看上游的 MR
        let from_it =
            |one: &Entry| Address::parse(&one.url).is_some_and(|one| one.repository() == address.repository());
        let known = &self.desk.shelf;
        same || known.lists.every().iter().any(|((of, ..), found)| of == place && found.iter().any(from_it))
            || known.boards.every().iter().any(|((of, ..), board)| {
                let current = board.current.iter().map(|one| &one.request);
                of == place && current.chain(board.rest()).chain(&board.pending).any(from_it)
            })
    }

    /// 點了一列：檢查看 log，其他的網址開網頁
    fn open(&self, place: &Path, detail: &Detail, query: &Query, response: &mut Response) {
        let item = query.item.as_deref().unwrap_or_default();
        let web = query.action.as_deref() == Some("web");
        let url = item.strip_prefix(CHECK).unwrap_or(item);
        let job = detail.checks.iter().find(|one| item.starts_with(CHECK) && one.url == url && one.id > 0);
        if let Some(job) =
            job.filter(|_| !web && self.desk.context.enabled("pipeline") && self.here(place, &detail.address))
        {
            let gitlab = detail.address.forge == Forge::GitLab;
            response.log = Some(JobLog { repository: place.to_path_buf(), gitlab, job: job.id });
            return;
        }
        let closed = detail.closes.iter().find(|one| one.url == item && same_repo(&detail.url, item));
        response.page = closed.filter(|_| !web).and_then(|one| shown_issue(&self.desk.context, one));
        if response.page.is_some() {
            return;
        }
        let url = if item.is_empty() && web { &detail.url } else { url };
        let web_page = url.starts_with("https://") || url.starts_with("http://");
        if web_page && let Err(problem) = inspect::open_url(url) {
            response.message = problem.to_string();
        }
    }

    fn act(&mut self, place: &Path, address: &Address, query: &Query, response: &mut Response) {
        let mut sheet = self.sheets.remove(address).unwrap_or_default();
        let detail = self.desk.shelf.details.found(address);
        if query.action.as_deref() == Some(ASK_CLOSE) {
            // 寫了字再按關閉：一起留下
            let question = desk::close_question(address, sheet.comment.trim());
            response.confirm = Some(self.desk.ask(place, address, question));
        } else if query.action.is_none() && query.item.as_deref() == Some(RESOLVED) {
            sheet.resolved = !sheet.resolved;
        } else if !self.desk.act(&mut sheet.hand, (place, Some(address.clone())), query, response) {
            match query.action.as_deref() {
                Some("refresh") => self.desk.shelf.look(place, address, true),
                Some("changes") => {
                    let action = format!("{CHANGES}{}", detail.as_ref().map_or("", |one| one.url.as_str()));
                    response.jump = Some(Jump { tab: "mr".to_owned(), action });
                }
                Some(RENAME) => {
                    response.prompt = Some(Prompt {
                        title: trf!("New title for {reference}", reference = reference(address)),
                        value: detail.map_or_default(|one| one.title),
                        action: RENAMED.to_owned(),
                        item: String::new(),
                    });
                }
                Some(RENAMED) => {
                    let title = query.input.as_deref().unwrap_or_default().trim().to_owned();
                    if !title.is_empty() && detail.is_none_or(|one| one.title != title) {
                        let edit = Edit { title: Some(title), ..Edit::default() };
                        response.confirm = Some(self.desk.ask(place, address, desk::edit_question(address, edit)));
                    }
                }
                _ => {
                    if let Some(detail) = detail {
                        match write(&mut sheet, &detail, query) {
                            Ok(Some(question)) => response.confirm = Some(self.desk.ask(place, address, question)),
                            Ok(None) => self.open(place, &detail, query, response),
                            Err(said) => said.clone_into(&mut response.message),
                        }
                    }
                }
            }
        }
        self.sheets.insert(address.clone(), sheet);
    }

    fn show(&mut self, place: &Path, address: &Address, response: &mut Response) {
        let branch = self.desk.shelf.details.found(address).map(|one| one.branch);
        if let Some(key) = branch.map(|branch| (place.to_path_buf(), address.forge, branch))
            && self.pushes.moved(&key)
        {
            self.desk.shelf.details.outdated(address);
        }
        self.desk.shelf.look(place, address, false);
        let (loading, found) = self.desk.shelf.details.known(address);
        let busy = self.desk.sender.busy();
        let mut sheet = self.sheets.remove(address).unwrap_or_default();
        response.pending |= loading || busy.is_some();
        match found {
            Some(Ok(detail)) => {
                response.lines.extend(self.desk.shelf.details.problem(address));
                response.summary = format!("{} {}", detail.reference(), detail.title);
                response.lines.push(headline(&detail));
                response.commands = main_actions(&detail, busy.is_some());
                if self.desk.context.enabled(reviews::PLUGIN) {
                    let title = match detail.files {
                        0 => tr("View changes").to_owned(),
                        files => trf!("View changes ({files})", files),
                    };
                    response.commands.push(Action::new("changes", title));
                }
                response.more = vec![Action::new("web", tr("Open on the web")), Action::new(RENAME, tr("Rename…"))];
                response.more.extend(other_actions(&detail));
                response.rows = self.desk.card(&sheet.hand, place, response).into_iter().collect();
                response.rows.extend(talks::rows(&sheet, &detail));
                response.fields.extend(desk::filter(&sheet.hand));
                let editing = self.desk.form(&mut sheet.hand, place, response);
                if sheet.hand.editing.is_some() {
                    response.footer = desk::save_buttons();
                }
                response.lower = editing.unwrap_or_else(|| side::rows(&detail));
            }
            Some(Err(problem)) => response.lines.push(problem),
            None => {}
        }
        response.lines.extend(busy.map(str::to_owned));
        response.lines.extend(self.desk.sender.said(place));
        if loading && response.rows.is_empty() {
            response.lines.push(tr("Loading…").to_owned());
        }
        self.sheets.insert(address.clone(), sheet);
    }
}

/// 標題下面的一行：狀態、會不會自己合併、作者、從哪裡合併到哪裡、多久前更新
fn headline(one: &Detail) -> String {
    let way = format!("{} → {}", one.branch, one.base);
    let waiting = one.waiting().unwrap_or_default().to_owned();
    let parts = [one.state.label().to_owned(), waiting, one.author.clone(), way, age(&one.updated)];
    parts.into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join(" · ")
}

impl Plugin for Page {
    fn call(&mut self, _method: Method, query: &Query) -> Result<Response, String> {
        self.desk.context.refresh();
        let place: PathBuf = directory(query)?;
        let mut response = Response::default();
        let action = query.action.as_deref().unwrap_or_default();
        if let Some(branch) = action.strip_prefix(NEW) {
            let (top, forge) = repository(&self.desk.context, query)?;
            self.opener.open(&self.desk.context, (top, forge, branch.to_owned()));
        } else if action.starts_with(SHOW) {
            self.opener.leave();
        }
        self.desk.sender.follow(self.opener.place().unwrap_or(&place), query);
        if self.opener.place().is_some() {
            self.opener.act(&mut self.desk, query, &mut response);
        } else if let Some(wanted) =
            query.action.as_deref().and_then(|one| one.strip_prefix(SHOW)).and_then(Address::parse)
        {
            self.desk.shelf.look(&place, &wanted, true);
            self.reading = Some(wanted);
        } else if let Some(address) = self.reading.clone() {
            self.act(&place, &address, query, &mut response);
        }
        let problem = self.settle();
        if !problem.is_empty() {
            response.message = problem;
        }
        if self.opener.place().is_some() {
            self.opener.show(&self.desk, &mut response);
        } else if let Some(address) = self.reading.clone() {
            self.show(&place, &address, &mut response);
        }
        response.corner = vec![Action::new("refresh", tr("Refresh")).icon("refresh")];
        Ok(response)
    }
}

#[cfg(test)]
pub(super) mod tests;
