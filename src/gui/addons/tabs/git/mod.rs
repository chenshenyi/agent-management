//! 內建的 Git 分頁：改動分衝突、已暫存、改動三區（可收合、平行或樹狀），每個檔案、資料夾與整區都能暫存或取消；
//! commit 訊息框（可以請 AI 寫）、提交、推送與拉取；歷史（點 commit 展開動到的檔案、載入更多）。都用 [`Plugin`] 介面交出，
//! 動作呼叫 `actions::inspect` 與 `actions::remote`（命令列同一組）。收合與樹狀存在 `state/git-tab.json`。

mod rows;
#[cfg(test)]
mod test;

use std::collections::BTreeSet;
use std::fs;

use serde::{Deserialize, Serialize};

use crate::actions::Context;
use crate::actions::inspect::{self, Target};
use crate::actions::remote;
use crate::gui::addons::tabs::progress::{Shared, Told};
use crate::gui::addons::tabs::review::{Next, Reviewer};
use crate::gui::inspector::changes_running;
use am_core::locale::tr;
use am_core::problem::Outcome;
use am_core::trf;
use am_explorer::git::staging::{self, Area};
use am_git::sync::{self, Halted};
use am_plugin::{Action, Confirm, Field, Method, Plugin, Query, Response, Show};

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

/// 做完一個動作之後畫面要跟著做的事
#[derive(Default)]
struct Done {
    show: Option<Show>,
    /// 中間欄正在看的檔案要重讀
    reload: bool,
    /// 訊息框要清空
    committed: bool,
    confirm: Option<Confirm>,
    review: Next,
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
    writing: Shared,
    /// 推送、拉取
    network: Shared,
    told: Told,
    reviewer: Reviewer,
}

fn button(id: &str, title: &str, icon: &str) -> Action {
    Action { id: id.to_owned(), title: title.to_owned(), icon: icon.to_owned(), ..Action::default() }
}

fn abort_question() -> Confirm {
    Confirm {
        title: tr("Abort").to_owned(),
        text: tr("Go back to where it was before the merge?").to_owned(),
        warning: tr("Conflicts you already resolved are lost").to_owned(),
        label: tr("Abort").to_owned(),
        action: "abort".to_owned(),
        item: String::new(),
    }
}

impl Git {
    pub fn new(context: Context) -> Self {
        let saved = fs::read_to_string(context.local.state().join(FILE)).ok();
        Self {
            saved: saved.and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default(),
            reviewer: Reviewer::new(context.clone(), false),
            context,
            folders: BTreeSet::new(),
            selected: String::new(),
            open_commit: None,
            limit: PAGE,
            message: String::new(),
            writing: Shared::default(),
            network: Shared::default(),
            told: Told::default(),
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

    /// 點了一列：回傳要請主程式看的東西（中間欄的 diff 或 commit）
    fn pick(&mut self, item: &str) -> Option<Show> {
        if item.is_empty() {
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

    /// 做一個動作
    fn act(&mut self, query: &Query, target: &Target) -> Result<Done, String> {
        let action = query.action.as_deref().unwrap_or_default();
        let item = query.item.as_deref().unwrap_or_default();
        let mut done = Done::default();
        if let Some(review) = self.reviewer.act(target, query, None) {
            done.review = review.map_err(|problem| problem.to_string())?;
            return Ok(done);
        }
        match action {
            "" => done.show = self.pick(item),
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
        self.save();
        Ok(done)
    }

    /// 收合與分隔線
    fn arrange(&mut self, action: &str) -> Result<(), String> {
        if let Some(percent) = action.strip_prefix("split:") {
            let percent =
                percent.parse::<u8>().map_err(|error| trf!("The percentage has to be a number: {error}", error))?;
            self.saved.split = percent.clamp(20, 80);
        } else if let Some(name) = action.strip_prefix("open:") {
            self.saved.closed.remove(name);
        } else if let Some(name) = action.strip_prefix("close:") {
            self.saved.closed.insert(name.to_owned());
        } else {
            return Err(trf!("Unknown Git action: {other}", other = action));
        }
        Ok(())
    }

    /// 連網的在背景做，分頁先畫進行中
    fn sync(&mut self, action: &str, target: Target) {
        if self.network.busy().is_none() {
            self.told.start(&target.directory);
        }
        match action {
            "push" => self.network.start(tr("Pushing…"), move || remote::push(&target)),
            "pull" => self.network.start(tr("Pulling…"), move || remote::pull(&target)),
            "continue" => self.network.start(tr("Continuing the rebase…"), move || remote::resume(&target)),
            _ => self.network.start(tr("Aborting…"), move || remote::abort(&target)),
        }
    }

    /// 訊息框下面的按鈕：平常是 commit，有東西要推送、拉取時才多那兩顆；停在一半的合併時換成繼續與放棄。
    /// 第二個是收進「⋯」的，包括現在沒事做的推送與拉取
    fn commands(&self, target: &Target, can_commit: bool) -> (Vec<Action>, Vec<Action>, String) {
        let top = target.top.as_deref().unwrap_or(&target.directory);
        let busy = self.network.busy().is_some();
        let found = sync::upstream(top);
        let commit = Action { disabled: !can_commit || busy, ..button("commit", tr("Commit"), "") };
        let (first, label) = match sync::halted(top) {
            Some(Halted::Merge) => (commit, tr("Abort merge…")),
            Some(Halted::Rebase) => {
                (Action { disabled: busy, ..button("continue", tr("Continue rebase"), "") }, tr("Abort rebase…"))
            }
            None => {
                // 沒有上游的分支還沒推送過
                let unpushed = found.track.is_none();
                let track = found.track.unwrap_or_default();
                let titled = |name: &str, arrow: char, count: u32| {
                    if count == 0 { name.to_owned() } else { format!("{name} {arrow}{count}") }
                };
                let disabled = busy || found.branch.is_empty();
                let push = Action { disabled, ..button("push", &titled(tr("Push"), '↑', track.ahead), "") };
                let pull = Action { disabled, ..button("pull", &titled(tr("Pull"), '↓', track.behind), "") };
                let mut commands = vec![commit];
                let mut idle = self.more();
                for (needed, one) in [(unpushed || track.ahead > 0, push), (track.behind > 0, pull)] {
                    if needed { commands.push(one) } else { idle.push(one) }
                }
                return (commands, idle, found.branch);
            }
        };
        (vec![first, Action { disabled: busy, ..button("ask-abort", label, "") }], self.more(), found.branch)
    }

    /// 目前整個分頁的內容
    fn respond(&mut self, target: &Target, message: String, done: Done) -> Result<Response, String> {
        // 先看背景的事做完沒有再讀狀態：反過來的話，中間剛好做完就會畫出做完之前的樣子
        let busy = [self.writing.busy(), self.network.busy()];
        let synced = self.network.take();
        let overview = inspect::status(target).map_err(|problem| problem.to_string())?;
        let closed: BTreeSet<String> = self.saved.closed.union(&self.folders).cloned().collect();
        let mut rows = self.reviewer.rows(target);
        rows.extend(rows::changes(self, &staging::rows(&overview.changes, self.saved.tree, &closed)));
        let lower = rows::history(self, target)?;
        let mut notices = vec![message];
        // AI 寫好的訊息換進訊息框
        let written = self.writing.take();
        let replace = match written {
            Some(Ok(text)) => {
                self.message.clone_from(&text);
                Some(text)
            }
            Some(Err(problem)) => {
                notices.push(problem);
                None
            }
            None => done.committed.then(String::new),
        };
        let reload = done.reload || synced.is_some();
        let mut lines = Vec::new();
        match synced {
            Some(Err(problem)) if self.told.here(&target.directory) => notices.push(problem),
            Some(Ok(text) | Err(text)) => self.told.put(text),
            None => {}
        }
        lines.extend(self.told.line(&target.directory));
        lines.extend(busy.into_iter().flatten().map(str::to_owned));
        if changes_running(&self.context, target) {
            lines.push(tr("An agent is working in this repo; make sure it is done before you commit").to_owned());
        }
        let can_commit = overview.changes.iter().any(|one| one.staged.is_some()) && !self.message.trim().is_empty();
        let (commands, more, branch) = self.commands(target, can_commit);
        lines.insert(0, trf!("Branch {branch}", branch));
        let field = Field {
            id: "message".to_owned(),
            placeholder: tr("Commit message").to_owned(),
            value: replace.clone().unwrap_or_else(|| self.message.clone()),
            multiline: true,
            replace: replace.is_some(),
            ..Field::default()
        };
        Ok(Response {
            rows,
            lower,
            split: if self.saved.split == 0 { 55 } else { self.saved.split },
            lines,
            message: notices.into_iter().filter(|one| !one.is_empty()).collect::<Vec<_>>().join("\n"),
            corner: self.assistants(target),
            more,
            fields: vec![field],
            commands,
            show: done.show,
            choose: done.review.choose,
            open: done.review.open,
            confirm: done.confirm,
            reload,
            pending: busy.iter().any(Option::is_some),
            ..Response::default()
        })
    }

    fn more(&self) -> Vec<Action> {
        vec![
            button("tree", if self.saved.tree { tr("Show as list") } else { tr("Show as tree") }, ""),
            button("remote", tr("Open remote on the web"), ""),
            button("refresh", tr("Refresh"), ""),
        ]
    }

    /// 請 AI 寫訊息、看改動
    fn assistants(&self, target: &Target) -> Vec<Action> {
        let mut found = Vec::new();
        if self.context.enabled("ai-commit") {
            let busy = self.writing.busy().is_some();
            found.push(Action {
                checked: busy,
                disabled: busy,
                ..button("generate", tr("Write a commit message with AI"), "sparkles")
            });
        }
        found.extend(self.reviewer.toggle(target));
        found
    }
}

impl Plugin for Git {
    fn call(&mut self, method: Method, query: &Query) -> Result<Response, String> {
        if method != Method::Tab {
            return Ok(Response::default());
        }
        let directory = query.directory.clone().ok_or_else(|| tr("No folder is selected"))?;
        let target = Target::open(&directory).map_err(|problem| problem.to_string())?;
        if target.top.is_none() {
            return Ok(Response { lines: vec![tr("This is not a git repo.").to_owned()], ..Response::default() });
        }
        self.told.follow(&target.directory, query);
        let (message, done) = match self.act(query, &target) {
            Ok(done) => (String::new(), done),
            Err(problem) => (problem, Done::default()),
        };
        self.respond(&target, message, done)
    }
}
