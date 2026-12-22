//! 內建的 Git 分頁：改動分衝突、已暫存、改動三區（可收合、平行或樹狀），每個檔案、資料夾與整區都能暫存或取消；
//! commit 訊息框（可以請 AI 寫）與提交按鈕；歷史（點 commit 展開動到的檔案、載入更多）。都用 [`Plugin`] 介面交出，
//! 動作呼叫 `actions::inspect`（命令列同一組）。收合與樹狀存在 `state/git-tab.json`。

use std::collections::BTreeSet;
use std::fs;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use super::status_tone;
use crate::actions::Context;
use crate::actions::inspect::{self, Target};
use crate::gui::inspector::changes_running;
use am_core::locale::tr;
use am_core::problem::Outcome;
use am_core::trf;
use am_explorer::git::staging::{self, Area, Row};
use am_plugin::{Action, Field, Method, Plugin, Query, Response, Show, TabRow};

const INTERVAL: Duration = Duration::from_secs(5);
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
    /// 改動區佔的百分比（0 是還沒調過，用預設）
    pub(super) split: u8,
}

/// 背景產生 commit 訊息的進度
#[derive(Debug, Default)]
struct Writing {
    busy: bool,
    /// 做完的結果，分頁下次被問時取走
    done: Option<Result<String, String>>,
}

pub struct Git {
    context: Context,
    pub(super) saved: Saved,
    /// 收合的資料夾列（不存）
    folders: BTreeSet<String>,
    selected: String,
    open_commit: Option<String>,
    limit: usize,
    message: String,
    writing: Arc<Mutex<Writing>>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn button(id: &str, title: &str, icon: &str) -> Action {
    Action { id: id.to_owned(), title: title.to_owned(), icon: icon.to_owned(), ..Action::default() }
}

fn depth(value: usize) -> u32 {
    u32::try_from(value).unwrap_or_default()
}

impl Git {
    pub fn new(context: Context) -> Self {
        let saved = fs::read_to_string(context.local.state().join(FILE)).ok();
        Self {
            saved: saved.and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default(),
            context,
            folders: BTreeSet::new(),
            selected: String::new(),
            open_commit: None,
            limit: PAGE,
            message: String::new(),
            writing: Arc::default(),
        }
    }

    fn save(&self) {
        let directory = self.context.local.state();
        if let Ok(text) = serde_json::to_string(&self.saved)
            && fs::create_dir_all(&directory).is_ok()
        {
            drop(fs::write(directory.join(FILE), text));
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

    /// 背景請 AI 寫訊息；做完放在 `writing.done`，分頁下次被問時換進訊息框
    fn generate(&self, target: Target) {
        let context = self.context.clone();
        let writing = Arc::clone(&self.writing);
        {
            let mut state = lock(&writing);
            if state.busy {
                return;
            }
            state.busy = true;
        }
        drop(thread::spawn(move || {
            let outcome = inspect::message(&context, &target).map_err(|problem| problem.to_string());
            let mut state = lock(&writing);
            state.busy = false;
            state.done = Some(outcome);
        }));
    }

    /// 點了一列：回傳要請主程式看的東西（中間欄的 diff 或 commit）
    fn pick(&mut self, item: &str) -> Option<Show> {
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
            _ => self.pick_commit(item),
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
        self.open_commit = if self.open_commit.as_deref() == Some(hash) { None } else { Some(hash.to_owned()) };
        Some(Show { commit: hash.to_owned(), ..Show::default() })
    }

    /// 做一個動作；回傳 commit 成功後要不要重讀中間欄與要換掉的訊息
    fn act(&mut self, query: &Query, target: &Target) -> Result<(Option<Show>, bool), String> {
        let action = query.action.as_deref().unwrap_or_default();
        let item = query.item.as_deref().unwrap_or_default();
        let mut show = None;
        let mut reload = false;
        match action {
            "" => show = self.pick(item),
            "stage" | "unstage" => {
                Self::stage(target, item, action == "unstage").map_err(|problem| problem.to_string())?;
                reload = true;
            }
            "set:message" => self.message = query.input.clone().unwrap_or_default(),
            "commit" => {
                inspect::commit(target, &self.message).map_err(|problem| problem.to_string())?;
                self.message.clear();
                reload = true;
            }
            "generate" => self.generate(target.clone()),
            "tree" => self.saved.tree = !self.saved.tree,
            other if other.starts_with("split:") => {
                let percent = other
                    .trim_start_matches("split:")
                    .parse::<u8>()
                    .map_err(|error| trf!("The percentage has to be a number: {error}", error))?;
                self.saved.split = percent.clamp(20, 80);
            }
            "view:tree" => self.saved.tree = true,
            "view:list" => self.saved.tree = false,
            "remote" => {
                let url = inspect::remote(target).map_err(|problem| problem.to_string())?;
                inspect::open_url(&url).map_err(|problem| problem.to_string())?;
            }
            "refresh" => {}
            other => {
                if let Some(name) = other.strip_prefix("open:") {
                    self.saved.closed.remove(name);
                } else if let Some(name) = other.strip_prefix("close:") {
                    self.saved.closed.insert(name.to_owned());
                } else {
                    return Err(trf!("Unknown Git action: {other}", other));
                }
            }
        }
        self.save();
        Ok((show, reload))
    }

    fn change_rows(&self, rows: &[Row]) -> Vec<TabRow> {
        rows.iter()
            .map(|one| match one {
                Row::Header { area, count, open } => {
                    let heading = match area {
                        Area::Conflicts => tr("Conflicts"),
                        Area::Staged => tr("Staged"),
                        Area::Unstaged => tr("Changes"),
                    };
                    let staged = *area == Area::Staged;
                    let id = format!("h:{}", area.key());
                    TabRow {
                        text: trf!("{heading} ({count})", heading, count),
                        expanded: Some(*open),
                        strong: true,
                        buttons: vec![Self::stage_button(staged)],
                        id,
                        ..TabRow::default()
                    }
                }
                Row::Folder { area, path, name, depth: level, open, .. } => {
                    let id = format!("d:{}:{path}", area.key());
                    TabRow {
                        text: name.clone(),
                        depth: depth(*level),
                        expanded: Some(*open),
                        selected: self.selected == id,
                        buttons: vec![Self::stage_button(*area == Area::Staged)],
                        id,
                        ..TabRow::default()
                    }
                }
                Row::File { area, path, name, depth: level, status } => {
                    let id = format!("f:{}:{path}", area.key());
                    TabRow {
                        text: name.clone(),
                        detail: status.letter().to_owned(),
                        depth: depth(*level),
                        tone: status_tone(*status).to_owned(),
                        selected: self.selected == id,
                        buttons: vec![Self::stage_button(*area == Area::Staged)],
                        id,
                        ..TabRow::default()
                    }
                }
            })
            .collect()
    }

    fn stage_button(staged: bool) -> Action {
        if staged { button("unstage", tr("Unstage"), "minus") } else { button("stage", tr("Stage"), "plus") }
    }

    /// 目前整個分頁的內容
    fn respond(
        &mut self,
        target: &Target,
        message: String,
        show: Option<Show>,
        reload: bool,
    ) -> Result<Response, String> {
        let overview = inspect::status(target).map_err(|problem| problem.to_string())?;
        let mut closed: BTreeSet<String> = self.saved.closed.clone();
        closed.extend(self.folders.iter().cloned());
        let rows = self.change_rows(&staging::rows(&overview.changes, self.saved.tree, &closed));
        let lower = self.history_rows(target)?;
        // AI 寫好的訊息換進訊息框
        let written = lock(&self.writing).done.take();
        let (replace, mut notice) = match written {
            Some(Ok(text)) => {
                self.message.clone_from(&text);
                (Some(text), String::new())
            }
            Some(Err(problem)) => (None, problem),
            None => (reload.then(String::new), String::new()),
        };
        if reload {
            self.message.clear();
        }
        let busy = lock(&self.writing).busy;
        let mut lines = vec![trf!("Branch {branch}", branch = overview.branch)];
        if busy {
            lines.push(tr("Writing the message…").to_owned());
        }
        if changes_running(&self.context, target) {
            lines.push(tr("An agent is working in this repo; make sure it is done before you commit").to_owned());
        }
        if notice.is_empty() {
            notice = message;
        }
        let field = Field {
            id: "message".to_owned(),
            placeholder: tr("Commit message").to_owned(),
            value: replace.clone().unwrap_or_else(|| self.message.clone()),
            multiline: true,
            replace: replace.is_some(),
            ..Field::default()
        };
        let can_commit = overview.changes.iter().any(|one| one.staged.is_some()) && !self.message.trim().is_empty();
        let commands = vec![Action { disabled: !can_commit, ..button("commit", tr("Commit staged changes"), "") }];
        let split = if self.saved.split == 0 { 55 } else { self.saved.split };
        Ok(Response {
            rows,
            lower,
            split,
            lines,
            message: notice,
            toggles: self.toggles(),
            fields: vec![field],
            commands,
            show,
            reload,
            pending: busy,
            ..Response::default()
        })
    }

    fn history_rows(&self, target: &Target) -> Result<Vec<TabRow>, String> {
        let open = !self.saved.closed.contains("history");
        let mut rows = vec![TabRow {
            id: "h:history".to_owned(),
            text: tr("History").to_owned(),
            expanded: Some(open),
            strong: true,
            ..TabRow::default()
        }];
        if !open {
            return Ok(rows);
        }
        let commits = inspect::log(target, self.limit).map_err(|problem| problem.to_string())?;
        let more = commits.len() >= self.limit;
        for commit in commits {
            let shown = self.open_commit.as_deref() == Some(commit.hash.as_str());
            let meta: Vec<&str> = [commit.short.as_str(), commit.author.as_str(), commit.when.as_str()]
                .into_iter()
                .filter(|part| !part.is_empty())
                .collect();
            let id = format!("c:{}", commit.hash);
            rows.push(TabRow {
                text: commit.subject.clone(),
                detail: meta.join(" · "),
                expanded: Some(shown),
                selected: self.selected == id,
                id,
                ..TabRow::default()
            });
            if shown {
                let files = inspect::commit_files(target, &commit.hash).map_err(|problem| problem.to_string())?;
                rows.extend(files.into_iter().map(|file| TabRow {
                    id: format!("cf:{}{SEPARATOR}{}", commit.hash, file.path),
                    text: file.path,
                    depth: 1,
                    tone: status_tone(file.status).to_owned(),
                    ..TabRow::default()
                }));
            }
        }
        if more {
            rows.push(TabRow {
                id: "more".to_owned(),
                text: tr("Load more…").to_owned(),
                tone: "muted".to_owned(),
                ..TabRow::default()
            });
        }
        Ok(rows)
    }

    fn toggles(&self) -> Vec<Action> {
        let mut found = vec![
            Action {
                checked: false,
                ..button(
                    "tree",
                    if self.saved.tree { tr("Show as list") } else { tr("Show as tree") },
                    if self.saved.tree { "list" } else { "tree" },
                )
            },
            button("remote", tr("Open remote on the web"), "external"),
            button("refresh", tr("Refresh"), "refresh"),
        ];
        if self.context.config.enabled("ai-commit") {
            let busy = lock(&self.writing).busy;
            found.push(Action {
                checked: busy,
                disabled: busy,
                ..button("generate", tr("Write a commit message with AI"), "sparkles")
            });
        }
        found
    }
}

impl Plugin for Git {
    fn interval(&self) -> Duration {
        INTERVAL
    }

    fn call(&mut self, method: Method, query: &Query) -> Result<Response, String> {
        if method != Method::Tab {
            return Ok(Response::default());
        }
        let directory = query.directory.clone().ok_or_else(|| tr("No folder is selected"))?;
        let target = Target::open(&directory).map_err(|problem| problem.to_string())?;
        if target.top.is_none() {
            return Ok(Response { lines: vec![tr("This is not a git repo.").to_owned()], ..Response::default() });
        }
        let (message, show, reload) = match self.act(query, &target) {
            Ok((show, reload)) => (String::new(), show, reload),
            Err(problem) => (problem, None, false),
        };
        self.respond(&target, message, show, reload)
    }
}
