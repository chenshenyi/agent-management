//! 內建的 GitHub 與 GitLab plugin，各一份、互不相干：側欄卡片的 MR，加上右側欄自己的分頁
//! （目前分支的 MR 狀況、開啟中的 MR 與 issue，點一列用瀏覽器打開）。
//! 失敗的檢查與留言可以交給 agent 處理；還沒有 MR 的分支可以請 AI 起草一個，放進「等待核可」。
//! 查詢要連網，所以在背景抓、記著，分頁先畫手上有的。

mod rows;

use crate::actions::worktree::jj;
use std::collections::HashMap;
use std::iter;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use crate::actions::inspect::{self, Target};
use crate::actions::remote::feedback::{self, About};
use crate::actions::remote::{review as reviews, watch};
use crate::actions::{Context, remote};
use crate::gui::addons::tabs::changes::OPEN;
use crate::gui::addons::tabs::progress::{Shared, Told};
use crate::gui::addons::tabs::review::{Next, Reviewer, button};
use crate::gui::addons::tabs::{THREAD, directory, thread};
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::trf;
use am_forge::Forge;
use am_forge::address::Address;
use am_forge::board::{self, Board, Current};
use am_forge::cards::Cards;
use am_plugin::{Action, Jump, Method, Plugin, Query, Response};
use rows::{FOLLOW, READ, REVIEW, rows, target};

const INTERVAL: Duration = Duration::from_secs(30);
/// 查到的結果多久後重查
const FRESH: Duration = Duration::from_secs(60);
/// 這麼久沒問就是沒在看這個分頁
const WATCHING: Duration = Duration::from_secs(3);

#[derive(Debug, Default)]
struct Slot {
    loading: bool,
    /// 什麼時候查到的
    at: Option<Instant>,
    found: Option<Result<Board, String>>,
}

impl Slot {
    /// 要不要（再）查：沒查過、放太久，或查到的是切換之前的分支
    fn wants(&self, branch: &str, force: bool) -> bool {
        let switched = matches!(&self.found, Some(Ok(board)) if board.branch != branch);
        !self.loading && (force || switched || self.at.is_none_or(|at| at.elapsed() >= FRESH))
    }
}

type Slots = Arc<Mutex<HashMap<PathBuf, Slot>>>;

#[derive(Debug)]
pub struct Host {
    context: Context,
    forge: Forge,
    cards: Cards,
    slots: Slots,
    /// 請 AI 起草 MR，或把 log、留言交給 agent
    working: Shared,
    told: Told,
    /// 把一個 MR 抓下來看，與是在哪個資料夾點的
    fetching: Shared,
    fetching_for: PathBuf,
    /// 上次問這個分頁的時間：抓好時已經在看別的分頁，就不把人拉過去
    asked: Option<Instant>,
    reviewer: Reviewer,
}

impl Host {
    pub fn new(context: Context, forge: Forge) -> Self {
        Self {
            reviewer: Reviewer::new(true),
            context,
            forge,
            cards: Cards::new(forge),
            slots: Slots::default(),
            working: Shared::default(),
            told: Told::default(),
            fetching: Shared::default(),
            fetching_for: PathBuf::new(),
            asked: None,
        }
    }

    /// 開 MR 的按鈕：分支還沒有開啟中的 MR 才有；起草的已經在等核可時改成說一聲
    fn opening(&self, directory: &Path, board: &Board) -> (Vec<Action>, Option<String>) {
        let enabled = remote::DRAFTING.iter().all(|id| self.context.enabled(id));
        let wanted = enabled && !board.current.as_ref().is_some_and(|one| one.open);
        if !wanted || remote::base(directory, &board.branch).is_none() {
            return (Vec::new(), None);
        }
        if remote::drafted(&self.context, directory, self.forge, &board.branch) {
            return (Vec::new(), Some(tr("An MR for this branch is waiting for you in Approvals").to_owned()));
        }
        let disabled = self.working.busy().is_some();
        let title = tr("Open an MR (AI writes it, you approve it)").to_owned();
        (vec![Action { id: "draft".to_owned(), title, disabled, ..Action::default() }], None)
    }

    /// 目前分支開啟中的 MR 要合併進哪個分支；沒有 MR、還沒查到，或查到的是切換之前的分支時是 `None`
    fn target_branch(&self, directory: &Path) -> Option<String> {
        let branch = jj::forge_branch(&self.context, directory);
        let slots = self.slots.lock().unwrap_or_else(PoisonError::into_inner);
        let board = slots.get(directory).and_then(|slot| slot.found.as_ref()?.as_ref().ok());
        let current = board.filter(|board| board.branch == branch).and_then(|board| board.current.as_ref());
        let base = current.filter(|one| one.open && !one.base.is_empty()).map(|one| one.base.clone());
        drop(slots);
        base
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

    /// 點 MR 是在 App 裡看
    fn reviews(&self) -> bool {
        self.context.enabled(reviews::PLUGIN)
    }

    /// 點了一個 MR：抓下來，抓好就換到「改動」分頁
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

    /// 該查的丟到背景查
    fn refresh(&self, directory: &Path, force: bool) {
        let host = self.forge;
        let branch = jj::forge_branch(&self.context, directory);
        let mut slots = self.slots.lock().unwrap_or_else(PoisonError::into_inner);
        let slot = slots.entry(directory.to_path_buf()).or_default();
        if !slot.wants(&branch, force) {
            return;
        }
        slot.loading = true;
        drop(slots);
        let shared = Arc::clone(&self.slots);
        let directory = directory.to_path_buf();
        drop(thread::spawn(move || {
            let found = Target::open(&directory)
                .map_err(|problem| problem.to_string())
                .and_then(|target| target.top.ok_or_else(|| tr("This is not a git repo").to_owned()))
                .and_then(|top| board::fetch(&top, &branch, host));
            let done = Slot { loading: false, at: Some(Instant::now()), found: Some(found) };
            shared.lock().unwrap_or_else(PoisonError::into_inner).insert(directory, done);
        }));
    }

    /// 目前分支的 MR，上次查到的樣子
    fn current(&self, directory: &Path) -> Option<Current> {
        let slots = self.slots.lock().unwrap_or_else(PoisonError::into_inner);
        slots.get(directory)?.found.as_ref()?.as_ref().ok()?.current.clone()
    }

    /// 把一個 MR 在網站上的未讀標成已讀，再重查一次
    fn mark_read(&mut self, directory: &Path, url: &str) {
        let slots = self.slots.lock().unwrap_or_else(PoisonError::into_inner);
        let board = slots.get(directory).and_then(|slot| slot.found.as_ref()?.as_ref().ok());
        let Some(entry) = board.and_then(|board| board.pending.iter().find(|one| one.url == url).cloned()) else {
            return;
        };
        drop(slots);
        let (forge, place, shared) = (self.forge, directory.to_path_buf(), Arc::clone(&self.slots));
        self.work(directory, tr("Marking as read…"), move || {
            board::pending::read(&place, forge, &entry).map_err(Problem::Fatal)?;
            // 下一次問就重查
            shared.lock().unwrap_or_else(PoisonError::into_inner).remove(&place);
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

    fn show(&mut self, directory: &Path, session: Option<&str>) -> Response {
        let working = self.working.busy();
        let mut problem = String::new();
        match self.working.take() {
            Some(Err(reason)) if self.told.here(directory) => problem = reason,
            Some(Ok(text) | Err(text)) => self.told.put(text),
            None => {}
        }
        let (pending, found) = self
            .slots
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(directory)
            .map_or((false, None), |slot| (slot.loading, slot.found.clone()));
        let (rows, mut lines, commands) = match found {
            Some(Ok(board)) => {
                let (commands, waiting) = self.opening(directory, &board);
                let follow = self.following(session, &board);
                let branch = trf!("Branch {branch}", branch = board.branch);
                let rows = rows(&board, self.reviews(), follow);
                (rows, iter::once(branch).chain(waiting).chain(board.problems).collect(), commands)
            }
            Some(Err(reason)) => (Vec::new(), vec![reason], Vec::new()),
            None => (Vec::new(), Vec::new(), Vec::new()),
        };
        lines.extend(working.map(str::to_owned));
        lines.extend(self.told.line(directory));
        if pending {
            lines.push(tr("Loading…").to_owned());
        }
        Response {
            rows,
            lines,
            corner: vec![Action::new("refresh", tr("Refresh")).icon("refresh")],
            more: vec![Action::new("web", tr("Open repo on the web"))],
            commands,
            pending: pending || working.is_some(),
            message: problem,
            ..Response::default()
        }
    }
}

impl Plugin for Host {
    fn interval(&self) -> Duration {
        INTERVAL.min(self.cards.interval())
    }

    fn call(&mut self, method: Method, query: &Query) -> Result<Response, String> {
        if method != Method::Tab {
            return self.cards.call(method, query);
        }
        let directory = directory(query)?;
        self.context.refresh();
        self.told.follow(&directory, query);
        let action = query.action.as_deref();
        let picked = query.item.as_deref().map(target);
        let opened = match (action, picked) {
            (None, Some((REVIEW, url))) => {
                self.fetch(&directory, url);
                Ok(())
            }
            (None, Some((THREAD, _))) => Ok(()),
            (Some("web"), Some((_, url))) if !url.is_empty() => inspect::open_url(url),
            (Some("web"), _) => Target::open(&directory)
                .and_then(|place| inspect::remote(&place))
                .and_then(|url| inspect::open_url(&url)),
            (None, Some((_, url))) if url.starts_with("https://") || url.starts_with("http://") => {
                inspect::open_url(url)
            }
            _ => Ok(()),
        };
        match action {
            Some("toggle") if query.item.as_deref() == Some(FOLLOW) => self.follow(&directory, query),
            Some("draft") => {
                let (context, forge, place) = (self.context.clone(), self.forge, directory.clone());
                self.work(&directory, tr("Writing the MR…"), move || {
                    remote::draft(&context, &Target::open(&place)?, forge).map(|_| String::new())
                });
            }
            Some("checks") => self.send(&directory, About::Checks, query),
            Some("comments") => self.send(&directory, About::Comments, query),
            Some(READ) => self.mark_read(&directory, picked.unwrap_or_default().1),
            _ => {}
        }
        self.refresh(&directory, action == Some("refresh"));
        let mut response = self.show(&directory, query.session.as_deref());
        response.thread = self.current(&directory).and_then(|current| {
            let request = Address::parse(&current.request.url)?.to_string();
            thread(&request, &current.comments, query)
        });
        self.review(&directory, query, &mut response);
        self.fetched(&directory, &mut response);
        if let Err(problem) = opened {
            response.message = problem.to_string();
        }
        Ok(response)
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use am_forge::board::Board;

    use super::{FRESH, Slot};

    #[test]
    fn asks_again_after_a_branch_switch_or_when_old() {
        let slot = |age: Duration| Slot {
            loading: false,
            at: Instant::now().checked_sub(age),
            found: Some(Ok(Board { branch: "a".to_owned(), ..Board::default() })),
        };
        assert!(Slot::default().wants("a", false));
        assert!(!slot(Duration::ZERO).wants("a", false));
        assert!(slot(Duration::ZERO).wants("b", false));
        assert!(slot(Duration::ZERO).wants("a", true));
        assert!(slot(FRESH).wants("a", false));
        // 查失敗的不知道是哪個分支，照時間；查到一半不重複查
        let failed = Slot { found: Some(Err("x".to_owned())), ..slot(Duration::ZERO) };
        assert!(!failed.wants("b", false));
        assert!(!Slot { loading: true, ..slot(FRESH) }.wants("b", true));
    }
}
