//! MR 分頁：目前分支的 MR 狀況、要處理的與其他開啟中的，GitHub 與 GitLab 共用（點一列在 App 裡看，或用瀏覽器打開）。
//! 失敗的檢查與留言可以交給 agent 處理；還沒有 MR 的分支可以自己寫一個，或請 AI 起草、放進「等待核可」。
//! 查詢要連網，所以在背景抓、記著，分頁先畫手上有的。

mod acting;
mod desk;
mod facts;
pub mod page;
mod rows;
mod watching;

use crate::actions::worktree::jj;
use std::collections::HashMap;
use std::iter;
use std::mem;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use super::{issue, place, sites};
use crate::actions::inspect::{self, Target};
use crate::actions::remote::feedback::{self, About};
use crate::actions::remote::{review as reviews, watch};
use crate::actions::{Context, remote};
use crate::gui::addons::tabs::changes::OPEN;
use crate::gui::addons::tabs::progress::{Shared, Told};
use crate::gui::addons::tabs::review::{Next, Reviewer, button};
use crate::gui::addons::tabs::{THREAD, thread};
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::trf;
use am_forge::Forge;
use am_forge::address::Address;
use am_forge::board::{self, Board, Current, Entry};
use am_forge::pull::detail::Detail;
use am_plugin::{Action, JobLog, Jump, Method, Plugin, Query, Response};
use desk::{Desk, Hand, OPEN_MERGE, Shelf};
use facts::{CHECK, main_actions};
use page::{NEW, PAGE, Page};
use rows::{CHECKS, FOLLOW, READ, RECENT, REVIEW, Shown, rows, target};
use watching::Watching;

/// 這麼久沒問就是沒在看這個分頁
const WATCHING: Duration = Duration::from_secs(3);

/// 從別的地方來看某一個 MR（打開中間欄的頁）：後面是網址
pub(super) const SHOW: &str = "show:";
/// 自己寫一個 MR
const WRITE: &str = "write";
/// 把它的改動抓下來看：後面是網址；沒有的話看點的那一列
const CHANGES: &str = "changes:";

/// 側欄的分頁與中間欄的頁：查到的東西是同一份
pub fn pair(context: &Context) -> (Requests, Page) {
    let shelf = Shelf::default();
    (Requests::new(context.clone(), shelf.clone()), Page::new(context.clone(), shelf))
}

#[derive(Debug)]
pub struct Requests {
    context: Context,
    /// 這次問的是哪一家
    forge: Forge,
    desk: Desk,
    /// 每個資料夾打開著的卡片與表單
    hands: HashMap<PathBuf, Hand>,
    /// 請 AI 起草 MR，或把 log、留言交給 agent
    working: Shared,
    told: Told,
    /// 把一個 MR 抓下來看，與是在哪個資料夾點的
    fetching: Shared,
    fetching_for: PathBuf,
    /// 上次問這個分頁的時間：抓好時已經在看別的分頁，就不把人拉過去
    asked: Option<Instant>,
    reviewer: Reviewer,
    /// 正在做的事會改到工作目錄
    touched: bool,
    /// 展開了哪些
    shown: Shown,
    watching: Watching,
}

impl Requests {
    fn new(context: Context, shelf: Shelf) -> Self {
        Self {
            reviewer: Reviewer::new(true),
            desk: Desk::new(context.clone(), shelf),
            hands: HashMap::new(),
            context,
            forge: Forge::GitHub,
            working: Shared::default(),
            told: Told::default(),
            fetching: Shared::default(),
            fetching_for: PathBuf::new(),
            asked: None,
            touched: false,
            shown: Shown::default(),
            watching: Watching::default(),
        }
    }

    /// 開 MR 的按鈕：分支還沒有開啟中的 MR 才有；起草的已經在等核可時改成說一聲
    fn opening(&self, directory: &Path, board: &Board) -> (Vec<Action>, Option<String>) {
        let wanted = !board.current.as_ref().is_some_and(|one| one.open || nothing_new(directory, one));
        if !wanted || remote::base(directory, &board.branch).is_none() {
            return (Vec::new(), None);
        }
        if remote::drafted(&self.context, directory, self.forge, &board.branch) {
            return (Vec::new(), Some(tr("An MR for this branch is waiting for you in Approvals").to_owned()));
        }
        let disabled = self.working.busy().is_some();
        let mut commands = vec![Action::new(WRITE, tr("Open an MR…"))];
        if remote::DRAFTING.iter().all(|id| self.context.enabled(id)) {
            let title = tr("Open an MR (AI writes it, you approve it)");
            commands.push(Action::new("draft", title).disabled(disabled));
        }
        (commands, None)
    }

    /// 查的是這個 repo 的目前分支
    fn key(&self, directory: &Path) -> (PathBuf, Forge, String) {
        (directory.to_path_buf(), self.forge, jj::forge_branch(&self.context, directory))
    }

    /// 目前分支開啟中的 MR 要合併進哪個分支；沒有 MR 或還沒查到時是 `None`
    fn target_branch(&self, directory: &Path) -> Option<String> {
        self.current(directory).filter(|one| one.open && !one.base.is_empty()).map(|one| one.base)
    }

    /// AI review 的按鈕與列；有 MR 才有按鈕
    fn review(&mut self, directory: &Path, query: &Query, response: &mut Response) {
        let Ok(target) = Target::open(directory) else {
            return;
        };
        let origin = target.into();
        let base = self.target_branch(directory);
        match self.reviewer.act(&self.context, &origin, query, base.as_deref()) {
            Some(Ok(Next { choose, open })) => {
                response.choose = choose;
                response.open = open;
            }
            Some(Err(problem)) => response.message = problem.to_string(),
            None => {}
        }
        response.rows.splice(0..0, self.reviewer.rows(&self.context, &origin));
        response.corner.extend(base.and_then(|_| button(&self.context, &origin)));
    }

    /// 改動可以抓下來在 App 裡看
    fn reviews(&self) -> bool {
        self.context.enabled(reviews::PLUGIN)
    }

    /// 看一個 MR 的改動：抓下來，抓好就換到「改動」分頁
    fn fetch(&mut self, directory: &Path, url: &str) {
        if self.fetching.busy().is_some() {
            return;
        }
        directory.clone_into(&mut self.fetching_for);
        let (context, place, url) = (self.context.clone(), directory.to_path_buf(), url.to_owned());
        self.fetching.start(tr("Fetching the MR…"), move || reviews::open(&context, &Target::open(&place)?, &url));
    }

    fn fetched(&mut self, directory: &Path, response: &mut Response) {
        let watching = self.asked.replace(Instant::now()).is_some_and(|at| at.elapsed() < WATCHING);
        match self.fetching.take() {
            Some(Ok(key)) if watching && self.fetching_for == directory => {
                response.jump = Some(Jump { tab: "snapshots".to_owned(), action: format!("{OPEN}{key}") });
            }
            Some(Err(problem)) => response.message = problem,
            _ => {}
        }
        if let Some(busy) = self.fetching.busy() {
            response.lines.push(busy.to_owned());
            response.pending = true;
        }
    }

    /// 目前分支的 MR，上次查到的樣子
    fn current(&self, directory: &Path) -> Option<Current> {
        self.desk.shelf.boards.found(&self.key(directory))?.current
    }

    fn address(&self, directory: &Path) -> Option<Address> {
        Address::parse(&self.current(directory)?.request.url)
    }

    /// 目前分支的 MR 的全部；還沒查到是 `None`
    fn detail(&self, directory: &Path) -> Option<Detail> {
        self.desk.shelf.details.found(&self.address(directory)?)
    }

    /// 點了檢查或合併後會關掉的 issue：管它的 extension 開著就在 App 裡看。回傳接走了沒有
    fn inside(&self, directory: &Path, url: &str, response: &mut Response) -> bool {
        let Some(current) = self.current(directory) else {
            return false;
        };
        let failed = current.failed.iter().find(|one| one.url == url).and_then(|one| one.job.parse().ok());
        let listed = self.detail(directory).and_then(|one| one.checks.into_iter().find(|one| one.url == url));
        let job = failed.or_else(|| listed.map(|one| one.id).filter(|id| *id > 0));
        if let Some(job) = job.filter(|_| self.context.enabled("pipeline")) {
            let gitlab = self.forge == Forge::GitLab;
            response.log = Some(JobLog { repository: directory.to_path_buf(), gitlab, job });
            return true;
        }
        let closed = current.closes.iter().find(|one| one.url == url && same_repo(&current.request.url, url));
        response.page = closed.and_then(|one| shown_issue(&self.context, one));
        response.page.is_some()
    }

    /// 把一個 MR 在網站上的未讀標成已讀，再重查一次
    fn mark_read(&mut self, directory: &Path, url: &str) {
        let key = self.key(directory);
        let board = self.desk.shelf.boards.found(&key);
        let Some(entry) = board.and_then(|board| board.pending.into_iter().find(|one| one.url == url)) else {
            return;
        };
        let (forge, place, boards) = (self.forge, directory.to_path_buf(), self.desk.shelf.boards.clone());
        self.work(directory, tr("Marking as read…"), move || {
            board::pending::read(&place, forge, &entry).map_err(Problem::Fatal)?;
            boards.outdated(&key);
            Ok(String::new())
        });
    }

    /// 選到的 session 有沒有在盯目前分支的 MR
    fn following(&self, session: Option<&str>, board: &Board) -> Option<bool> {
        let address = board.current.as_ref().and_then(|one| Address::parse(&one.request.url));
        let request = address.map(|one| one.to_string());
        session.map(|id| watch::following(&self.context, id).map(|one| one.request) == request && request.is_some())
    }

    /// 開始或不再告訴選到的 session 這個 MR 的新消息
    fn follow(&mut self, directory: &Path, query: &Query) {
        let (Some(current), Some(session)) = (self.current(directory), query.session.clone()) else {
            return;
        };
        let (context, place, url) = (self.context.clone(), directory.to_path_buf(), current.request.url);
        let request = Address::parse(&url).map(|one| one.to_string());
        let on = watch::following(&context, &session).is_some_and(|one| Some(one.request) == request);
        self.work(directory, tr("Reading the MR…"), move || {
            if on { watch::stop(&context, &session) } else { watch::start(&context, &place, &url, &session) }
        });
    }

    /// 交給選到的 session；沒選就給資料夾最上面的
    fn send(&mut self, directory: &Path, about: About, query: &Query) {
        let Some(current) = self.current(directory) else {
            return;
        };
        let picked = query.item.iter().map(|item| target(item).1);
        let only: Vec<String> = picked.filter(|url| !url.is_empty()).map(str::to_owned).collect();
        let (context, forge, session) = (self.context.clone(), self.forge, query.session.clone());
        let place = directory.to_path_buf();
        self.work(directory, tr("Sending to the agent…"), move || {
            feedback::send(&context, &place, forge, &current, (about, &only), session.as_deref())
        });
    }

    fn work(&mut self, directory: &Path, what: &'static str, work: impl FnOnce() -> Outcome<String> + Send + 'static) {
        if self.working.busy().is_none() {
            self.told.start(directory);
            self.working.start(what, work);
        }
    }

    /// 點一列，或在網頁上開：MR 開中間欄的頁，檢查與 issue 在 App 裡看得到就在裡面看，其他用瀏覽器
    fn open(&self, directory: &Path, query: &Query, acted: &mut Response) -> Outcome<()> {
        match (query.action.as_deref(), query.item.as_deref().map(target)) {
            (None, Some((REVIEW, url))) => {
                acted.page = Some(opens(url));
                Ok(())
            }
            (None, Some((THREAD, _))) => Ok(()),
            (None, Some((CHECK | "", url))) if self.inside(directory, url, acted) => Ok(()),
            (Some("web"), Some((_, url))) if !url.is_empty() => inspect::open_url(url),
            (Some("web"), _) => Target::open(directory)
                .and_then(|place| inspect::remote(&place))
                .and_then(|url| inspect::open_url(&url)),
            (None, Some((_, url))) if url.starts_with("https://") || url.starts_with("http://") => {
                inspect::open_url(url)
            }
            _ => Ok(()),
        }
    }

    fn act(&mut self, directory: &Path, query: &Query, acted: &mut Response) {
        let forge = self.forge;
        let item = query.item.as_deref();
        let picked = item.map_or("", |one| target(one).1);
        match query.action.as_deref() {
            Some("toggle") if item == Some(FOLLOW) => self.follow(directory, query),
            Some(WRITE) => {
                let branch = jj::forge_branch(&self.context, directory);
                acted.page = Some(Jump { tab: PAGE.to_owned(), action: format!("{NEW}{branch}") });
            }
            Some("draft") => {
                let (context, top) = (self.context.clone(), directory.to_path_buf());
                self.work(directory, tr("Writing the MR…"), move || {
                    remote::draft(&context, &Target::open(&top)?, forge).map(|_| String::new())
                });
            }
            Some("checks") => self.send(directory, About::Checks, query),
            Some("comments") => self.send(directory, About::Comments, query),
            Some(READ) => self.mark_read(directory, picked),
            Some("toggle") | None if item == Some(RECENT) => self.shown.recent = !self.shown.recent,
            Some("toggle") | None if item == Some(CHECKS) => self.shown.checks = !self.shown.checks,
            Some(other) if other.starts_with(CHANGES) => {
                let given = other.strip_prefix(CHANGES).filter(|url| !url.is_empty()).unwrap_or(picked);
                if !given.is_empty() {
                    self.fetch(directory, given);
                }
            }
            _ => {}
        }
        acting::acting(self, directory, query, acted);
    }

    /// 該重查的在背景查
    fn look(&mut self, directory: &Path, again: bool) {
        let (key, address) = (self.key(directory), self.address(directory));
        self.watching.look(&self.desk.shelf, &key, address, again);
    }

    fn show(&mut self, directory: &Path, session: Option<&str>) -> Response {
        let working = self.working.busy();
        let mut problem = String::new();
        let done = self.working.take();
        let reload = done.is_some() && mem::take(&mut self.touched);
        match done {
            Some(Err(reason)) if self.told.here(directory) => problem = reason,
            Some(Ok(text) | Err(text)) => self.told.put(text),
            None => {}
        }
        let key = self.key(directory);
        let (pending, found) = self.desk.shelf.boards.known(&key);
        let detail = self.detail(directory);
        let (rows, mut lines, commands) = match found {
            Some(Ok(board)) => {
                let (mut commands, waiting) = self.opening(directory, &board);
                if board.current.as_ref().is_some_and(|one| one.open) {
                    let busy = self.desk.sender.busy().is_some();
                    let merge = || vec![Action::new(OPEN_MERGE, tr("Merge…"))];
                    commands.extend(detail.as_ref().map_or_else(merge, |one| main_actions(one, busy)));
                }
                let follow = self.following(session, &board);
                let branch = trf!("Branch {branch}", branch = board.branch);
                let shown = Shown { changes: self.reviews(), ..self.shown };
                let rows = rows(&board, detail.as_ref(), follow, shown);
                (rows, iter::once(branch).chain(waiting).chain(board.problems).collect(), commands)
            }
            Some(Err(reason)) => (Vec::new(), vec![reason], Vec::new()),
            None => (Vec::new(), Vec::new(), Vec::new()),
        };
        lines.extend(working.map(str::to_owned));
        lines.extend(self.told.line(directory));
        lines.extend(self.desk.sender.busy().map(str::to_owned));
        lines.extend(self.desk.sender.said(directory));
        if pending {
            lines.push(tr("Loading…").to_owned());
        }
        let mut response = Response {
            rows,
            lines,
            toggles: sites(&self.context, directory, self.forge),
            corner: vec![Action::new("refresh", tr("Refresh")).icon("refresh")],
            more: vec![Action::new("web", tr("Open repo on the web"))],
            commands,
            pending: pending || working.is_some() || self.desk.sender.busy().is_some(),
            message: problem,
            reload,
            ..Response::default()
        };
        self.desk.shelf.boards.tell(&key, &mut response);
        response
    }
}

/// 打開中間欄的頁
pub fn opens(url: &str) -> Jump {
    Jump { tab: PAGE.to_owned(), action: format!("{SHOW}{url}") }
}

/// 在中間欄看一個 issue；管它的 extension 沒開是 `None`
fn shown_issue(context: &Context, one: &Entry) -> Option<Jump> {
    let number = one.reference.trim_start_matches('#').parse().ok()?;
    context.enabled("issue").then(|| issue::opens(number))
}

/// 合併過，之後沒有新的 commit：沒有東西可以再開一個 MR
fn nothing_new(directory: &Path, current: &Current) -> bool {
    !current.merged.is_empty() && am_git::commit_of(directory, "HEAD").is_some_and(|head| head == current.head)
}

/// issue 跟 MR 在同一個 repo：別的 repo 的號碼在 issue 分頁裡是另一個 issue
fn same_repo(request: &str, issue: &str) -> bool {
    let repository = ["/-/merge_requests/", "/pull/"].iter().find_map(|mark| Some(request.split_once(mark)?.0));
    repository.is_some_and(|one| issue.strip_prefix(one).is_some_and(|rest| rest.starts_with('/')))
}

impl Plugin for Requests {
    fn call(&mut self, _method: Method, query: &Query) -> Result<Response, String> {
        self.context.refresh();
        self.desk.context.refresh();
        let (directory, forge) = place(&self.context, query)?;
        self.forge = forge;
        self.told.follow(&directory, query);
        self.desk.sender.follow(&directory, query);
        let mut acted = Response::default();
        let opened = self.open(&directory, query, &mut acted);
        self.act(&directory, query, &mut acted);
        let unsent = acting::settle(self);
        self.look(&directory, query.action.as_deref() == Some("refresh"));
        let mut response = self.show(&directory, query.session.as_deref());
        response.thread = self.current(&directory).and_then(|current| {
            let request = Address::parse(&current.request.url)?.to_string();
            thread(&request, &current.comments, query)
        });
        self.review(&directory, query, &mut response);
        acting::top_rows(self, &directory, &mut response);
        response.confirm = acted.confirm;
        response.log = acted.log;
        response.jump = acted.jump;
        response.page = acted.page;
        for said in [unsent, acted.message].into_iter().filter(|said| !said.is_empty()) {
            response.message = said;
        }
        self.fetched(&directory, &mut response);
        if let Err(problem) = opened {
            response.message = problem.to_string();
        }
        Ok(response)
    }
}

#[cfg(test)]
mod tests {
    use std::process::Command;

    use am_forge::board::Current;

    use super::{nothing_new, same_repo};

    #[test]
    fn a_merged_branch_can_open_another_mr_only_after_a_new_commit() {
        let root = tempfile::tempdir().unwrap();
        let git = |args: &[&str]| {
            let who = ["-c", "user.name=t", "-c", "user.email=t@example.com"];
            assert!(Command::new("git").arg("-C").arg(root.path()).args(who).args(args).status().unwrap().success());
        };
        git(&["init", "-q"]);
        git(&["commit", "-q", "--allow-empty", "-m", "one"]);
        let head = am_git::commit_of(root.path(), "HEAD").unwrap();
        let merged = Current { merged: "abc".to_owned(), head: head.clone(), ..Current::default() };
        assert!(nothing_new(root.path(), &merged));
        assert!(!nothing_new(root.path(), &Current { head, ..Current::default() }), "closed without merging");
        git(&["commit", "-q", "--allow-empty", "-m", "two"]);
        assert!(!nothing_new(root.path(), &merged));
    }

    #[test]
    fn an_issue_of_another_repo_is_not_looked_up_here() {
        let github = "https://github.com/o/r/pull/4";
        assert!(same_repo(github, "https://github.com/o/r/issues/2"));
        assert!(!same_repo(github, "https://github.com/o/r2/issues/2"));
        let gitlab = "https://gitlab.com/g/s/r/-/merge_requests/4";
        assert!(same_repo(gitlab, "https://gitlab.com/g/s/r/-/work_items/2"));
        assert!(!same_repo(gitlab, "https://gitlab.com/g/s/-/issues/2"));
        assert!(!same_repo("", "https://github.com/o/r/issues/2"));
    }
}
