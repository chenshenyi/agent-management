//! 內建的 Git：五個功能（改動、跟父分支比、分支、收起來的改動、歷史）共用一份狀態，預設疊在同一個分頁（[`GitPart`]）。
//! 改動分衝突、已暫存、改動三組（可收合、平行或樹狀），每個檔案、資料夾與整組都能暫存或取消；
//! commit 訊息框（可以請 AI 寫）、提交、推送與拉取；分支、收起來的改動（`manage`）；歷史（點 commit 展開動到的檔案、載入更多）。
//! 都用 [`Plugin`] 介面交出，動作呼叫 `actions::inspect` 與 `actions::remote`（命令列同一組）。收合與樹狀存在 `state/git-tab.json`。

mod buttons;
mod compare;
mod former;
mod history;
mod manage;
mod rows;
#[cfg(test)]
mod test;

use crate::actions::worktree::{jj, trace};
use crate::model::panel::{Command, Panel};
use std::collections::BTreeSet;
use std::iter;
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};

use crate::actions::Context;
use crate::actions::inspect::{self, Target};
use crate::actions::remote;
use crate::gui::addons::tabs::changes::listing::fold;
use crate::gui::addons::tabs::directory;
use crate::gui::addons::tabs::progress::{Shared, Told};
use crate::gui::addons::tabs::review::{Next, Reviewer};
use crate::gui::addons::tabs::stored::Stored;
use crate::gui::inspector::changes_running;
use am_core::locale::tr;
use am_core::problem::Outcome;
use am_core::trf;
use am_explorer::git::changes::Change;
use am_explorer::git::staging::{self, Area};
use am_plugin::{Confirm, Field, Jump, Method, Plugin, Prompt, Query, Response, Show};

pub use former::arrangement;

/// 歷史一次多讀幾筆
const PAGE: usize = 200;
const FILE: &str = "git-tab.json";
/// commit 與檔案路徑中間隔一個不會出現在兩者裡的字元
const SEPARATOR: char = '\u{1f}';

/// 存起來的：改動平行或樹狀、收合的區段
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Saved {
    pub(super) tree: bool,
    pub(super) closed: BTreeSet<String>,
    /// 歷史列所有分支與線圖，不只目前分支
    pub(super) all_branches: bool,
}

/// 哪一個功能
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Part {
    #[default]
    Changes,
    Compare,
    Branches,
    Stashes,
    History,
}

/// Git 的一個功能：各自只讀自己那一部分，狀態共用
pub struct GitPart {
    git: Arc<Mutex<Git>>,
    part: Part,
}

impl GitPart {
    /// 由上到下：改動、跟父分支比、分支、收起來的改動、歷史
    pub fn all(context: Context) -> [Self; 5] {
        let git = Arc::new(Mutex::new(Git::new(context)));
        [Part::Changes, Part::Compare, Part::Branches, Part::Stashes, Part::History]
            .map(|part| Self { git: Arc::clone(&git), part })
    }
}

impl Plugin for GitPart {
    fn call(&mut self, method: Method, query: &Query) -> Result<Response, String> {
        if method != Method::Tab {
            return Ok(Response::default());
        }
        let mut git = self
            .git
            .lock()
            .map_err(|_poisoned| tr("This extension crashed earlier; reopen the window and try again").to_owned())?;
        git.answer(self.part, query)
    }
}

/// 做完一個動作之後畫面要跟著做的事
#[derive(Default)]
struct Done {
    show: Option<Show>,
    /// 中間欄正在看的檔案要重讀
    reload: bool,
    /// 訊息框要清空
    committed: bool,
    /// 訊息框要換成 `Git::message`
    rewritten: bool,
    prompt: Option<Prompt>,
    confirm: Option<Confirm>,
    /// 換到別的分頁繼續做
    jump: Option<Jump>,
    review: Next,
}

pub struct Git {
    context: Context,
    pub(super) saved: Stored<Saved>,
    /// 收合的資料夾列（不存）
    folders: BTreeSet<String>,
    selected: String,
    open_commits: BTreeSet<String>,
    limit: usize,
    message: String,
    writing: Shared,
    /// 推送、拉取、切換分支…：要連網或可能慢的，一次一件
    network: Shared,
    /// 上面那件事是從哪個功能開始的：進行中與結果寫在那裡
    started: Part,
    /// 正在回答哪個功能
    asked: Part,
    /// 等使用者確認要捨棄的
    discarding: Vec<Change>,
    told: Told,
    reviewer: Reviewer,
    comparing: compare::Comparing,
}

fn abort_question() -> Confirm {
    Confirm {
        title: tr("Abort").to_owned(),
        text: tr("Go back to where it was before it started?").to_owned(),
        warning: tr("Conflicts you already resolved are lost").to_owned(),
        label: tr("Abort").to_owned(),
        action: "abort".to_owned(),
        ..Confirm::default()
    }
}

impl Git {
    pub fn new(context: Context) -> Self {
        Self {
            saved: Stored::open(context.local.state().join(FILE)),
            reviewer: Reviewer::new(false),
            context,
            folders: BTreeSet::new(),
            selected: String::new(),
            open_commits: BTreeSet::new(),
            limit: PAGE,
            message: String::new(),
            writing: Shared::default(),
            network: Shared::default(),
            started: Part::default(),
            asked: Part::default(),
            discarding: Vec::new(),
            told: Told::default(),
            comparing: compare::Comparing::default(),
        }
    }

    fn flip(set: &mut BTreeSet<String>, key: &str) {
        if !set.remove(key) {
            set.insert(key.to_owned());
        }
    }

    /// 暫存或取消暫存：列的代號是整區、資料夾或檔案
    fn stage(target: &Target, item: &str, staged: bool) -> Outcome {
        let paths = match item.splitn(3, ':').collect::<Vec<_>>().as_slice() {
            ["h", _] => Vec::new(),
            ["d" | "f", _, path] => vec![(*path).to_owned()],
            _ => return Ok(()),
        };
        if staged { inspect::unstage(target, &paths) } else { inspect::stage(target, &paths) }
    }

    /// 點了一列：回傳要請主程式看的東西（中間欄的 diff 或 commit）
    fn pick(&mut self, target: &Target, item: &str) -> Option<Show> {
        if item.is_empty() {
            return None;
        }
        if fold(&mut self.folders, item) {
            return None;
        }
        item.clone_into(&mut self.selected);
        let parts: Vec<&str> = item.splitn(3, ':').collect();
        match parts.as_slice() {
            ["h", area] => {
                Self::flip(&mut self.saved.closed, area);
                None
            }
            ["d", area, path] => {
                Self::flip(&mut self.folders, &format!("{area}:{path}"));
                None
            }
            ["f", area, path] => Some(Show {
                path: (*path).to_owned(),
                diff: true,
                staged: *area == Area::Staged.key(),
                ..Show::default()
            }),
            ["b" | "s", ..] => manage::commit_of(target, item).map(|commit| Show { commit, ..Show::default() }),
            _ if item.starts_with(history::TRACE) => {
                self.open_turn(target, item.trim_start_matches(history::TRACE));
                None
            }
            _ => self.pick_commit(item),
        }
    }

    /// 請視窗打開做這個 commit 時的那段對話
    fn open_turn(&self, target: &Target, hash: &str) {
        let made = target.top.as_deref().and_then(|top| trace::lookup(&self.context, top, hash));
        if let Some(made) = made {
            let panel = Panel::new(&self.context.local.state());
            drop(panel.send(&Command::Chat { session: made.session, turn: made.turn }));
        }
    }

    fn pick_commit(&mut self, item: &str) -> Option<Show> {
        if item == "more" {
            self.limit = self.limit.saturating_add(PAGE);
            return None;
        }
        if let Some((hash, path)) = item.strip_prefix("cf:").and_then(|rest| rest.split_once(SEPARATOR)) {
            return Some(Show { commit: hash.to_owned(), path: path.to_owned(), ..Show::default() });
        }
        let hash = item.strip_prefix("c:")?;
        if !self.open_commits.remove(hash) {
            self.open_commits.insert(hash.to_owned());
        }
        Some(Show { commit: hash.to_owned(), ..Show::default() })
    }

    /// 「目前在哪」那一行；jj 的 repo 多寫 change id
    fn branch_line(&self, target: &Target, branch: String) -> String {
        let shown = target.top.as_deref().and_then(|top| jj::shown(&self.context, top));
        let branch = shown.map_or(branch, |shown| {
            let parts = [shown.branch, shown.note];
            parts.into_iter().filter(|one| !one.is_empty()).collect::<Vec<_>>().join(" · ")
        });
        trf!("Branch {branch}", branch)
    }

    /// 做一個動作
    fn act(&mut self, query: &Query, target: &Target) -> Result<Done, String> {
        let action = query.action.as_deref().unwrap_or_default();
        let item = query.item.as_deref().unwrap_or_default();
        let mut done = Done::default();
        if let Some(review) = self.reviewer.act(&self.context, &target.clone().into(), query, None) {
            done.review = review.map_err(|problem| problem.to_string())?;
            return Ok(done);
        }
        if manage::act(self, query, target, &mut done).map_err(|problem| problem.to_string())? {
            return Ok(done);
        }
        let input = query.input.as_deref().unwrap_or_default();
        if compare::act(self, action, item, input, target, &mut done).map_err(|problem| problem.to_string())? {
            self.saved.save();
            return Ok(done);
        }
        match action {
            "" => done.show = self.pick(target, item),
            "new-tag" => {
                let commit = item.trim_start_matches(manage::COMMIT);
                done.jump = Some(Jump { tab: "tag".to_owned(), action: format!("new:{commit}") });
            }
            "stage" | "unstage" => {
                Self::stage(target, item, action == "unstage").map_err(|problem| problem.to_string())?;
                done.reload = true;
            }
            "set:message" => self.message = query.input.clone().unwrap_or_default(),
            "commit" => {
                inspect::commit(target, &self.message).map_err(|problem| problem.to_string())?;
                self.message.clear();
                done.reload = true;
                done.committed = true;
            }
            "generate" => {
                let (context, target) = (self.context.clone(), target.clone());
                self.writing.start(tr("Writing the message…"), move || inspect::message(&context, &target));
            }
            "push" | "pull" | "continue" | "abort" => self.sync(action, target.clone()),
            "ask-abort" => done.confirm = Some(abort_question()),
            "tree" => self.saved.tree = !self.saved.tree,
            "view:tree" => self.saved.tree = true,
            "view:list" => self.saved.tree = false,
            "remote" => {
                let url = inspect::remote(target).map_err(|problem| problem.to_string())?;
                inspect::open_url(&url).map_err(|problem| problem.to_string())?;
            }
            "refresh" => {}
            other => self.arrange(other)?,
        }
        self.saved.save();
        Ok(done)
    }

    /// 收合與歷史的看法
    fn arrange(&mut self, action: &str) -> Result<(), String> {
        if let Some(all) = history::scope(action) {
            self.saved.all_branches = all;
        } else if let Some(name) = action.strip_prefix("open:") {
            self.saved.closed.remove(name);
        } else if let Some(name) = action.strip_prefix("close:") {
            self.saved.closed.insert(name.to_owned());
        } else {
            return Err(trf!("Unknown Git action: {other}", other = action));
        }
        Ok(())
    }

    /// 背景那件事是現在這個功能開始的。已經有一件在做時不會再開始，也就不換
    fn claim(&mut self, target: &Target) {
        if self.network.busy().is_none() {
            self.told.start(&target.directory);
            self.started = self.asked;
        }
    }

    /// 連網的在背景做，分頁先畫進行中
    fn sync(&mut self, action: &str, target: Target) {
        self.claim(&target);
        match action {
            "push" => self.network.start(tr("Pushing…"), move || remote::push(&target)),
            "pull" => self.network.start(tr("Pulling…"), move || remote::pull(&target)),
            "continue" => self.network.start(tr("Continuing…"), move || remote::resume(&target)),
            _ => self.network.start(tr("Aborting…"), move || remote::abort(&target)),
        }
    }

    /// 訊息框要換成的字（`None` 是照使用者打的）：AI 寫好的、commit 完清空、動作改寫的
    fn replaced(&mut self, done: &Done, notices: &mut Vec<String>) -> Option<String> {
        match self.writing.take() {
            Some(Ok(text)) => {
                self.message.clone_from(&text);
                Some(text)
            }
            Some(Err(problem)) => {
                notices.push(problem);
                None
            }
            None => done.committed.then(String::new).or_else(|| done.rewritten.then(|| self.message.clone())),
        }
    }

    /// 改動：清單、訊息框與它的按鈕
    fn changes(&mut self, target: &Target, done: &Done, notices: &mut Vec<String>) -> Result<Response, String> {
        // 先看背景的事做完沒有再讀狀態：反過來的話，中間剛好做完就會畫出做完之前的樣子
        let writing = self.writing.busy();
        let overview = inspect::status(target).map_err(|problem| problem.to_string())?;
        let closed: BTreeSet<String> = self.saved.closed.union(&self.folders).cloned().collect();
        let mut rows = self.reviewer.rows(&self.context, &target.clone().into());
        let listed = staging::rows(&overview.changes, self.saved.tree, &closed);
        rows.extend(rows::changes(self, &listed, target.top.as_deref()));
        let replace = self.replaced(done, notices);
        let (commands, more, branch) = buttons::commands(self, target, &overview);
        let field = Field {
            multiline: true,
            replace: replace.is_some(),
            ..Field::text("message", tr("Commit message"), replace.as_ref().unwrap_or(&self.message))
        };
        let count = overview.changes.len();
        Ok(Response {
            rows,
            lines: iter::once(self.branch_line(target, branch)).chain(writing.map(str::to_owned)).collect(),
            summary: if count == 0 { String::new() } else { count.to_string() },
            corner: buttons::assistants(self, target),
            more,
            fields: vec![field],
            commands,
            pending: writing.is_some(),
            ..Response::default()
        })
    }

    /// 一個功能目前的內容
    fn respond(&mut self, part: Part, target: &Target, message: String, done: Done) -> Result<Response, String> {
        let mine = self.started == part;
        let busy = self.network.busy().filter(|_| mine);
        let synced = if mine { self.network.take() } else { None };
        let mut notices = vec![message];
        let reload = done.reload || synced.is_some();
        match synced {
            Some(Err(problem)) if self.told.here(&target.directory) => notices.push(problem),
            Some(Ok(text) | Err(text)) => self.told.put(text),
            None => {}
        }
        let mut found = match part {
            Part::Changes => self.changes(target, &done, &mut notices)?,
            Part::Compare => compare::respond(self, target),
            Part::Branches => rows::branches(self, target).map_err(|problem| problem.to_string())?,
            Part::Stashes => rows::stashes(self, target).map_err(|problem| problem.to_string())?,
            Part::History => history::respond(self, target),
        };
        if mine {
            found.lines.extend(self.told.line(&target.directory));
            found.lines.extend(busy.map(str::to_owned));
        }
        if part == Part::Changes && changes_running(&self.context, target) {
            found.lines.push(tr("An agent is working in this repo; make sure it is done before you commit").to_owned());
        }
        Ok(Response {
            message: notices.into_iter().filter(|one| !one.is_empty()).collect::<Vec<_>>().join("\n"),
            show: done.show,
            choose: done.review.choose,
            open: done.review.open,
            confirm: done.confirm,
            prompt: done.prompt,
            jump: done.jump,
            reload,
            pending: found.pending || busy.is_some(),
            ..found
        })
    }

    pub(super) fn answer(&mut self, part: Part, query: &Query) -> Result<Response, String> {
        let directory = directory(query)?;
        let target = Target::open(&directory).map_err(|problem| problem.to_string())?;
        if target.top.is_none() {
            return Ok(Response { lines: vec![tr("This is not a git repo.").to_owned()], ..Response::default() });
        }
        self.told.follow(&target.directory, query);
        self.asked = part;
        let (message, done) = match self.act(query, &target) {
            Ok(done) => (String::new(), done),
            Err(problem) => (problem, Done::default()),
        };
        self.respond(part, &target, message, done)
    }
}
