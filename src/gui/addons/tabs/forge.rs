//! 內建的 GitHub 與 GitLab plugin，各一份、互不相干：側欄卡片的 MR，加上右側欄自己的分頁
//! （目前分支的 MR 狀況、開啟中的 MR 與 issue，點一列用瀏覽器打開）。
//! 失敗的檢查與留言可以交給 agent 處理；還沒有 MR 的分支可以請 AI 起草一個，放進「等待核可」。
//! 查詢要連網，所以在背景抓、記著，分頁先畫手上有的。

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use crate::actions::inspect::{self, Target};
use crate::actions::remote::feedback::{self, About};
use crate::actions::{Context, remote};
use crate::gui::addons::tabs::progress::Shared;
use am_core::locale::tr;
use am_core::trf;
use am_forge::Forge;
use am_forge::board::{self, Board, Current, Entry};
use am_forge::cards::Cards;
use am_git::changes;
use am_plugin::{Action, Method, Plugin, Query, Response, TabRow};

const INTERVAL: Duration = Duration::from_secs(30);
/// 查到的結果多久後重查
const FRESH: Duration = Duration::from_secs(60);
/// 留言預覽最多幾個字
const PREVIEW: usize = 400;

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
}

fn heading(text: &str) -> TabRow {
    TabRow { text: text.to_owned(), strong: true, ..TabRow::default() }
}

fn muted(text: &str) -> TabRow {
    TabRow { text: text.to_owned(), depth: 1, tone: "muted".to_owned(), ..TabRow::default() }
}

/// 列的代號是網址：點了就打開它
fn entry(one: &Entry, depth: u32) -> TabRow {
    TabRow {
        id: one.url.clone(),
        text: format!("{} {}", one.reference, one.title),
        detail: one.note.clone(),
        tone: one.tone.to_owned(),
        depth,
        ..TabRow::default()
    }
}

fn button(id: &str, title: &str, icon: &str) -> Action {
    Action { id: id.to_owned(), title: title.to_owned(), icon: icon.to_owned(), ..Action::default() }
}

/// 失敗的檢查與還沒處理的留言：每一個都能單獨交給 agent，標題那一列是全部
fn to_handle(current: &Current) -> Vec<TabRow> {
    let mut found = Vec::new();
    let send = |title: String, id: &str| TabRow {
        text: title,
        depth: 1,
        buttons: vec![button(id, tr("Send all of them to the agent (uses quota)"), "sparkles")],
        ..TabRow::default()
    };
    if !current.failed.is_empty() {
        found.push(send(trf!("Failed checks ({count})", count = current.failed.len()), "checks"));
        found.extend(current.failed.iter().map(|one| TabRow {
            id: one.url.clone(),
            text: one.name.clone(),
            tone: "danger".to_owned(),
            depth: 2,
            buttons: vec![button("checks", tr("Send the log to the agent (uses quota)"), "sparkles")],
            ..TabRow::default()
        }));
    }
    if !current.comments.is_empty() {
        found.push(send(trf!("Comments to handle ({count})", count = current.comments.len()), "comments"));
        found.extend(current.comments.iter().map(|one| {
            let place = one.place();
            let cut = one.body.chars().count() > PREVIEW;
            let preview: String = one.body.chars().take(PREVIEW).collect();
            TabRow {
                id: one.url.clone(),
                card: true,
                label: if place.is_empty() { tr("Comment").to_owned() } else { place },
                detail: one.author.clone(),
                body: if cut { format!("{preview}…") } else { preview },
                more: tr("Open on the web").to_owned(),
                depth: 1,
                buttons: vec![button("comments", tr("Send to the agent"), "")],
                ..TabRow::default()
            }
        }));
    }
    found
}

fn rows(board: &Board) -> Vec<TabRow> {
    let mut found = vec![heading(&trf!("Current branch: {branch}", branch = board.branch))];
    if let Some(current) = &board.current {
        found.push(entry(&current.request, 1));
        found.extend(current.facts.iter().map(|one| TabRow {
            id: current.request.url.clone(),
            text: one.text.clone(),
            tone: one.tone.to_owned(),
            depth: 2,
            ..TabRow::default()
        }));
        if !current.closes.is_empty() {
            found.push(TabRow { depth: 2, ..muted(tr("Closed by merging")) });
            found.extend(current.closes.iter().map(|one| entry(one, 2)));
        }
        found.extend(to_handle(current));
    } else {
        found.push(muted(tr("This branch has no MR")));
    }
    for (title, list) in [(tr("Open MRs"), &board.requests), (tr("Open issues"), &board.issues)] {
        found.push(heading(&trf!("{title} ({list})", title, list = list.len())));
        found.extend(list.iter().map(|one| entry(one, 1)));
    }
    found
}

impl Host {
    pub fn new(context: Context, forge: Forge) -> Self {
        Self { context, forge, cards: Cards::new(forge), slots: Slots::default(), working: Shared::default() }
    }

    /// 開 MR 的按鈕：分支還沒有開啟中的 MR 才有；起草的已經在等核可時改成說一聲
    fn opening(&self, directory: &Path, board: &Board) -> (Vec<Action>, Option<String>) {
        let enabled = ["approval", "ai-commit"].iter().all(|id| self.context.config.enabled(id));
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

    /// 該查的丟到背景查
    fn refresh(&self, directory: &Path, force: bool) {
        let host = self.forge;
        let branch = changes::branch(directory);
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
                .and_then(|top| board::fetch(&top, &changes::branch(&top), host));
            let done = Slot { loading: false, at: Some(Instant::now()), found: Some(found) };
            shared.lock().unwrap_or_else(PoisonError::into_inner).insert(directory, done);
        }));
    }

    /// 交給選到的 session；沒選就給資料夾最上面的
    fn send(&self, directory: &Path, about: About, query: &Query) {
        let slots = self.slots.lock().unwrap_or_else(PoisonError::into_inner);
        let board = slots.get(directory).and_then(|slot| slot.found.as_ref()?.as_ref().ok());
        let Some(current) = board.and_then(|board| board.current.clone()) else {
            return;
        };
        drop(slots);
        let only: Vec<String> = query.item.iter().filter(|url| !url.is_empty()).cloned().collect();
        let (context, forge, session) = (self.context.clone(), self.forge, query.session.clone());
        let place = directory.to_path_buf();
        self.working.start(tr("Sending to the agent…"), move || {
            feedback::send(&context, &place, forge, &current, (about, &only), session.as_deref())
        });
    }

    fn show(&self, directory: &Path) -> Response {
        let working = self.working.busy();
        let (told, problem) = match self.working.take() {
            Some(Ok(told)) => (told, String::new()),
            Some(Err(problem)) => (String::new(), problem),
            None => Default::default(),
        };
        let (pending, found) = self
            .slots
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(directory)
            .map_or((false, None), |slot| (slot.loading, slot.found.clone()));
        let (rows, mut lines, commands) = match found {
            Some(Ok(board)) => {
                let (commands, waiting) = self.opening(directory, &board);
                (rows(&board), waiting.into_iter().chain(board.problems).collect(), commands)
            }
            Some(Err(reason)) => (Vec::new(), vec![reason], Vec::new()),
            None => (Vec::new(), Vec::new(), Vec::new()),
        };
        lines.extend(working.map(str::to_owned));
        if !told.is_empty() {
            lines.push(told);
        }
        if pending {
            lines.push(tr("Loading…").to_owned());
        }
        let toggles =
            vec![button("web", tr("Open repo on the web"), "external"), button("refresh", tr("Refresh"), "refresh")];
        Response {
            rows,
            lines,
            toggles,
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
        let directory = query.directory.clone().ok_or_else(|| tr("No folder is selected").to_owned())?;
        self.context.refresh();
        let action = query.action.as_deref();
        let opened = match (action, query.item.as_deref()) {
            (Some("web"), _) => Target::open(&directory)
                .and_then(|target| inspect::remote(&target))
                .and_then(|url| inspect::open_url(&url)),
            (None, Some(url)) if url.starts_with("https://") || url.starts_with("http://") => inspect::open_url(url),
            _ => Ok(()),
        };
        match action {
            Some("draft") => {
                let (context, forge, place) = (self.context.clone(), self.forge, directory.clone());
                self.working.start(tr("Writing the MR…"), move || {
                    remote::draft(&context, &Target::open(&place)?, forge).map(|_| String::new())
                });
            }
            Some("checks") => self.send(&directory, About::Checks, query),
            Some("comments") => self.send(&directory, About::Comments, query),
            _ => {}
        }
        self.refresh(&directory, action == Some("refresh"));
        let mut response = self.show(&directory);
        if let Err(problem) = opened {
            response.message = problem.to_string();
        }
        Ok(response)
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use am_forge::board::feedback::{Check, Comment};
    use am_forge::board::{Board, Current, Entry, Fact};

    use super::{FRESH, Slot, rows};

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

    #[test]
    fn lays_out_the_current_branch_then_the_open_lists() {
        let entry = |reference: &str| Entry {
            reference: reference.to_owned(),
            title: "t".to_owned(),
            url: format!("https://x/{reference}"),
            ..Entry::default()
        };
        let board = Board {
            branch: "b".to_owned(),
            current: Some(Current {
                request: entry("#1"),
                open: true,
                facts: vec![Fact { text: "Checks: 1 passed".to_owned(), tone: "success" }],
                closes: vec![entry("#2")],
                failed: vec![Check { name: "test".to_owned(), url: "https://x/c".to_owned(), job: "1".to_owned() }],
                comments: vec![Comment { body: "漏".repeat(500), ..Comment::default() }],
            }),
            issues: vec![entry("#2")],
            ..Board::default()
        };
        let shown: Vec<(u32, String)> = rows(&board).into_iter().map(|row| (row.depth, row.text)).collect();
        let expected = [
            (0, "Current branch: b"),
            (1, "#1 t"),
            (2, "Checks: 1 passed"),
            (2, "Closed by merging"),
            (2, "#2 t"),
            (1, "Failed checks (1)"),
            (2, "test"),
            (1, "Comments to handle (1)"),
            (1, ""),
            (0, "Open MRs (0)"),
            (0, "Open issues (1)"),
            (1, "#2 t"),
        ];
        let card = rows(&board).into_iter().find(|row| row.card).unwrap();
        assert_eq!((card.label.as_str(), card.body.chars().count()), ("Comment", 401));
        assert_eq!(shown, expected.map(|(depth, text)| (depth, text.to_owned())));
        assert!(rows(&Board::default()).iter().any(|row| row.text == "This branch has no MR"));
    }
}
