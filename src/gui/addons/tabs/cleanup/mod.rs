//! 內建的清理分頁：分析在背景執行緒跑（回答帶 `pending`，主程式稍後再問），看完的一處一處列出來；
//! 動作呼叫 `actions::cleanup`（命令列同一組）。分析過的留著，換資料夾再換回來不必重跑，要重跑按「再分析一次」。

#[cfg(test)]
mod tests;
mod view;

use std::collections::{BTreeMap, BTreeSet};
use std::mem;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::SystemTime;

use crate::actions::cleanup::{self, Group, Scope};
use crate::actions::session::open;
use crate::actions::{Context, fileops, inspect, main_folder};
use crate::gui::addons::tabs::directory;
use crate::model::plugins::size_text;
use am_clean::Item;
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::{trf, trn};
use am_plugin::{Confirm, Method, Plugin, Query, Response};

/// 確認時最多列幾個
const LISTED: usize = 12;

/// 分析的三個範圍
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Place {
    #[default]
    Folder,
    All,
    Home,
}

/// 一個範圍的分析結果；跑著的執行緒把看到的放進來，分頁每次被問就看一眼
#[derive(Debug, Default)]
struct Run {
    groups: Arc<Mutex<Vec<Group>>>,
    /// 正在移走（不是分析）
    moving: Arc<AtomicBool>,
    /// 做不到的原因，或移走了多少
    said: Arc<Mutex<Vec<String>>>,
    done: Arc<AtomicBool>,
    cancel: Arc<AtomicBool>,
}

impl Run {
    fn busy(&self) -> bool {
        !self.done.load(Ordering::Relaxed)
    }
}

pub struct Cleanup {
    context: Context,
    /// 移到垃圾桶；測試換成假的
    trash: fn(&Path) -> Outcome,
    place: Place,
    /// 分頁的資料夾，與它的主要 checkout（worktree 共用一份分析）
    folder: Option<(PathBuf, PathBuf)>,
    runs: BTreeMap<Scope, Run>,
    /// 使用者改過勾選的；沒有的照建議
    chosen: BTreeMap<PathBuf, bool>,
    /// 收起來的一處，與展開看說明的一個
    folded: BTreeSet<String>,
    opened: BTreeSet<String>,
    /// 等確認的那些：確認之後只移這些，不管清單又多了什麼
    asked: Vec<PathBuf>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Cleanup {
    pub const fn new(context: Context) -> Self {
        Self {
            context,
            trash: fileops::move_to_trash,
            place: Place::Folder,
            folder: None,
            runs: BTreeMap::new(),
            chosen: BTreeMap::new(),
            folded: BTreeSet::new(),
            opened: BTreeSet::new(),
            asked: Vec::new(),
        }
    }

    fn scope(&self) -> Scope {
        match self.place {
            Place::Folder => Scope::Folder(self.folder.as_ref().map_or_else(PathBuf::new, |(_, main)| main.clone())),
            Place::All => Scope::All,
            Place::Home => Scope::Home,
        }
    }

    /// 在背景先移走 `remove`（可以是空的）再分析；還在跑的先取消
    fn start(&mut self, remove: Vec<PathBuf>) {
        let scope = self.scope();
        let run = Run { moving: Arc::new(AtomicBool::new(!remove.is_empty())), ..Run::default() };
        if let Some(old) = self.runs.remove(&scope) {
            old.cancel.store(true, Ordering::Relaxed);
            // 新的還沒看完之前先留著舊的，清單才不會閃一下空白
            lock(&run.groups).clone_from(&lock(&old.groups));
        }
        let [moving, done, cancel] = [&run.moving, &run.done, &run.cancel].map(Arc::clone);
        let (groups, said) = (Arc::clone(&run.groups), Arc::clone(&run.said));
        let (context, trash, wanted) = (self.context.clone(), self.trash, scope.clone());
        drop(thread::spawn(move || {
            if !remove.is_empty() {
                let removed = cleanup::remove(&context, &remove, trash);
                let lines = [vec![removed.summary()], removed.problems].concat();
                *lock(&said) = lines;
                moving.store(false, Ordering::Relaxed);
            }
            let first = lock(&groups).is_empty();
            let found = cleanup::scan(&context, &wanted, &cancel, |found| {
                if first {
                    *lock(&groups) = found.to_vec();
                }
            });
            match found {
                Ok(found) => *lock(&groups) = found,
                Err(problem) => lock(&said).push(problem.to_string()),
            }
            done.store(true, Ordering::Relaxed);
        }));
        self.runs.insert(scope, run);
    }

    /// 現在這個範圍看到的，與在跑嗎、在移走嗎、要說的話
    fn seen(&self) -> (Vec<Group>, bool, bool, Vec<String>) {
        self.runs.get(&self.scope()).map_or_else(Default::default, |run| {
            let moving = run.moving.load(Ordering::Relaxed);
            // 先看做完了沒再讀結果，反過來會漏掉最後一次
            let busy = run.busy();
            (lock(&run.groups).clone(), busy, moving, lock(&run.said).clone())
        })
    }

    fn checked(&self, group: &Group, item: &Item, now: SystemTime) -> bool {
        group.offered(item) && self.chosen.get(&item.path).copied().unwrap_or_else(|| group.suggested(item, now))
    }

    fn selected<'group>(&self, groups: &'group [Group], now: SystemTime) -> Vec<&'group Item> {
        let own = |group: &'group Group| {
            group.items.iter().filter(move |item| self.checked(group, item, now)).collect::<Vec<_>>()
        };
        groups.iter().flat_map(own).collect()
    }

    /// 問要不要移走；不認得的、最近用過的另外說
    fn ask(&mut self, groups: &[Group]) -> Outcome<Confirm> {
        let now = SystemTime::now();
        let items = self.selected(groups, now);
        if items.is_empty() {
            return Err(Problem::Refused(tr("Nothing is selected").to_owned()));
        }
        let size = size_text(items.iter().map(|one| one.bytes).sum());
        let name = |item: &Item| view::short(&self.context, &item.path);
        let mut lines = vec![trn!(
            count = items.len(),
            "Move {count} item ({size}) to the Trash? The space is free once you empty it."
                | "Move {count} items ({size}) to the Trash? The space is free once you empty it.",
            size
        )];
        lines.extend(items.iter().take(LISTED).map(|item| format!("  {}  {}", name(item), size_text(item.bytes))));
        if items.len() > LISTED {
            lines.push(trf!("  …{count} in total", count = items.len()));
        }
        let mut warnings = Vec::new();
        let mut warn = |odd: Vec<&&Item>, about: &str| {
            if !odd.is_empty() {
                let names: Vec<_> = odd.iter().take(LISTED).map(|item| name(item)).collect();
                warnings.push(format!("{about} {}", names.join(", ")));
            }
        };
        warn(
            items.iter().filter(|item| !item.origin.safe()).collect(),
            tr("May hold things that cannot be made again:"),
        );
        warn(items.iter().filter(|item| item.shared > 0).collect(), tr("Used by other worktrees too:"));
        warn(items.iter().filter(|item| item.recent(now)).collect(), tr("Changed in the last 7 days:"));
        let confirm = Confirm {
            title: tr("Move to Trash").to_owned(),
            text: lines.join("\n"),
            warning: warnings.join("\n"),
            label: tr("Move to Trash").to_owned(),
            action: "confirm-clean".to_owned(),
            ..Confirm::default()
        };
        self.asked = items.iter().map(|item| item.path.clone()).collect();
        Ok(confirm)
    }

    /// 一處裡面全部選或全部不選；全部選只選認得的
    fn mark(&mut self, groups: &[Group], key: &str, on: bool) {
        for group in groups.iter().filter(|group| view::key(group) == key) {
            let wanted = group.items.iter().filter(|item| group.offered(item));
            self.chosen.extend(wanted.map(|item| (item.path.clone(), on && item.origin.safe())));
        }
    }

    fn act(&mut self, query: &Query, groups: &[Group]) -> Outcome<Option<Confirm>> {
        let item = query.item.as_deref().unwrap_or_default();
        let path = || Path::new(item.strip_prefix(view::ITEM).unwrap_or(item));
        match query.action.as_deref() {
            None if item.is_empty() => {}
            None => {
                let kept = if item.starts_with(view::ITEM) { &mut self.opened } else { &mut self.folded };
                if !kept.remove(item) {
                    kept.insert(item.to_owned());
                }
            }
            Some("folder") => self.place = Place::Folder,
            Some("everything") => self.place = Place::All,
            Some("home") => self.place = Place::Home,
            Some("again") => self.start(Vec::new()),
            Some("toggle") if let Some(group) = groups.iter().find(|group| view::key(group) == item) => {
                let now = SystemTime::now();
                let mut known = group.items.iter().filter(|own| group.offered(own) && own.origin.safe());
                let on = known.all(|own| self.checked(group, own, now));
                self.mark(groups, item, !on);
            }
            Some("toggle") => {
                let now = SystemTime::now();
                let found = groups.iter().find_map(|one| Some((one, one.items.iter().find(|own| own.path == path())?)));
                let on = found.is_some_and(|(group, own)| self.checked(group, own, now));
                self.chosen.insert(path().to_path_buf(), !on);
            }
            Some("all") => self.mark(groups, item, true),
            Some("none") => self.mark(groups, item, false),
            Some("reveal") => inspect::reveal(path())?,
            Some("copy") => open::copy(&path().to_string_lossy())?,
            Some("clean") => return self.ask(groups).map(Some),
            Some("confirm-clean") => {
                let asked = mem::take(&mut self.asked);
                if !asked.is_empty() {
                    // 之後又產生的是新的東西，照建議重新決定；別的範圍也可能列著它，下次看時重新分析
                    self.chosen.retain(|one, _| !asked.contains(one));
                    let own = self.scope();
                    for (_, run) in self.runs.extract_if(.., |scope, _| *scope != own) {
                        run.cancel.store(true, Ordering::Relaxed);
                    }
                    self.start(asked);
                }
            }
            Some(action) => return Err(Problem::Refused(trf!("Unknown action: {action}", action))),
        }
        Ok(None)
    }
}

impl Plugin for Cleanup {
    fn call(&mut self, method: Method, query: &Query) -> Result<Response, String> {
        if method != Method::Tab {
            return Ok(Response::default());
        }
        let directory = directory(query)?;
        if self.folder.as_ref().is_none_or(|(seen, _)| *seen != directory) {
            let main = main_folder(&directory);
            self.folder = Some((directory, main));
        }
        let (groups, busy, ..) = self.seen();
        let answer = if busy && matches!(query.action.as_deref(), Some("clean" | "confirm-clean" | "again")) {
            Err(Problem::Refused(tr("Wait until the analysis is done").to_owned()))
        } else {
            self.act(query, &groups)
        };
        let (message, confirm) =
            answer.map_or_else(|problem| (problem.to_string(), None), |asked| (String::new(), asked));
        // 第一次看這個範圍時自己開始
        if !self.runs.contains_key(&self.scope()) {
            self.start(Vec::new());
        }
        Ok(Response { message, confirm, ..view::show(self) })
    }
}
