//! 內建的 GitHub 與 GitLab plugin，各一份、互不相干：側欄卡片的 MR，加上右側欄自己的分頁
//! （目前分支的 MR 狀況、開啟中的 MR 與 issue，點一列用瀏覽器打開）。
//! 查詢要連網，所以在背景抓、記著，分頁先畫手上有的。

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use crate::actions::inspect::{self, Target};
use am_core::locale::tr;
use am_core::trf;
use am_forge::Forge;
use am_forge::board::{self, Board, Entry};
use am_forge::cards::Cards;
use am_git::changes;
use am_plugin::{Action, Method, Plugin, Query, Response, TabRow};

const INTERVAL: Duration = Duration::from_secs(30);
/// 查到的結果多久後重查
const FRESH: Duration = Duration::from_secs(60);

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
    forge: Forge,
    cards: Cards,
    slots: Slots,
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
    pub fn new(forge: Forge) -> Self {
        Self { forge, cards: Cards::new(forge), slots: Slots::default() }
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

    fn show(&self, directory: &Path) -> Response {
        let (pending, found) = self
            .slots
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(directory)
            .map_or((false, None), |slot| (slot.loading, slot.found.clone()));
        let (rows, mut lines) = match found {
            Some(Ok(board)) => (rows(&board), board.problems),
            Some(Err(problem)) => (Vec::new(), vec![problem]),
            None => (Vec::new(), Vec::new()),
        };
        if pending {
            lines.push(tr("Loading…").to_owned());
        }
        let button = |id: &str, title: &str, icon: &str| Action {
            id: id.to_owned(),
            title: title.to_owned(),
            icon: icon.to_owned(),
            ..Action::default()
        };
        let toggles =
            vec![button("web", tr("Open repo on the web"), "external"), button("refresh", tr("Refresh"), "refresh")];
        Response { rows, lines, toggles, pending, ..Response::default() }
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
        let action = query.action.as_deref();
        let opened = match (action, query.item.as_deref()) {
            (Some("web"), _) => Target::open(&directory)
                .and_then(|target| inspect::remote(&target))
                .and_then(|url| inspect::open_url(&url)),
            (None, Some(url)) if url.starts_with("https://") || url.starts_with("http://") => inspect::open_url(url),
            _ => Ok(()),
        };
        self.refresh(&directory, action == Some("refresh"));
        let mut response = self.show(&directory);
        response.message = opened.err().map_or_else(String::new, |problem| problem.to_string());
        Ok(response)
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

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
                facts: vec![Fact { text: "Checks: 1 passed".to_owned(), tone: "success" }],
                closes: vec![entry("#2")],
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
            (0, "Open MRs (0)"),
            (0, "Open issues (1)"),
            (1, "#2 t"),
        ];
        assert_eq!(shown, expected.map(|(depth, text)| (depth, text.to_owned())));
        assert!(rows(&Board::default()).iter().any(|row| row.text == "This branch has no MR"));
    }
}
