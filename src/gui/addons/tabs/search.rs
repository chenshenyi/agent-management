//! 內建的搜尋分頁：條件（欄位與開關）、結果（資料夾、檔案、命中的行）與取代預覽都用 [`Plugin`] 介面交出，
//! 畫面由通用的分頁畫。一次只跑一個搜尋，找到的邊找邊累積（回答帶 `pending`，主程式稍後再問）；
//! 新的條件進來就取消舊的。條件存在 `state/search.json`。

use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::actions::Context;
use crate::actions::inspect::{self, Target};
use crate::gui::inspector::changes_running;
use am_explorer::replace::Replacement;
use am_explorer::results::{self, Row};
use am_explorer::search::{self, FileMatches, Match, Query};
use am_plugin::{Action, Confirm, Field, Method, Open, Plugin, Query as Request, Response, Segment, TabRow};

const INTERVAL: Duration = Duration::from_secs(60);
/// 預覽最多列幾個檔案
const LISTED: usize = 30;
const FILE: &str = "search.json";

/// 存起來的條件
#[expect(clippy::struct_excessive_bools, reason = "一個開關一個欄位，存成檔案的格式")]
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Options {
    pub(super) query: String,
    pub(super) regex: bool,
    pub(super) case_sensitive: bool,
    pub(super) replacing: bool,
    pub(super) replacement: String,
    pub(super) advanced: bool,
    pub(super) include: String,
    pub(super) exclude: String,
    /// 結果照資料夾排成樹
    pub(super) tree: bool,
}

/// 跑著的（或跑完的）一次搜尋；執行緒把結果放進來，分頁每次被問就看一眼
#[derive(Debug, Default)]
struct Run {
    files: Arc<Mutex<Vec<FileMatches>>>,
    status: Arc<Mutex<String>>,
    done: Arc<AtomicBool>,
    cancel: Arc<AtomicBool>,
}

pub struct Search {
    context: Context,
    pub(super) options: Options,
    directory: Option<PathBuf>,
    run: Run,
    collapsed: BTreeSet<String>,
    selected: String,
    /// 等確認的取代：條件、只改哪個檔案、預覽的總數
    pending: Option<(Query, Option<String>, usize)>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn patterns(text: &str) -> Vec<String> {
    text.split(',').map(str::trim).filter(|one| !one.is_empty()).map(str::to_owned).collect()
}

impl Search {
    pub fn new(context: Context) -> Self {
        let saved = fs::read_to_string(context.local.state().join(FILE)).ok();
        let options = saved.and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default();
        Self {
            context,
            options,
            directory: None,
            run: Run::default(),
            collapsed: BTreeSet::new(),
            selected: String::new(),
            pending: None,
        }
    }

    fn save(&self) {
        let directory = self.context.local.state();
        if let Ok(text) = serde_json::to_string(&self.options)
            && fs::create_dir_all(&directory).is_ok()
        {
            drop(fs::write(directory.join(FILE), text));
        }
    }

    fn query(&self) -> Query {
        let own = &self.options;
        Query {
            pattern: own.query.clone(),
            regex: own.regex,
            case_sensitive: own.case_sensitive,
            include: patterns(&own.include),
            exclude: patterns(&own.exclude),
            replacement: own.replacing.then(|| own.replacement.clone()),
        }
    }

    /// 取消舊的，開始新的
    fn start(&mut self) {
        self.run.cancel.store(true, Ordering::Relaxed);
        self.run = Run::default();
        self.pending = None;
        let (Some(directory), false) = (self.directory.clone(), self.options.query.is_empty()) else {
            self.run.done.store(true, Ordering::Relaxed);
            return;
        };
        let wanted = self.query();
        let files = Arc::clone(&self.run.files);
        let status = Arc::clone(&self.run.status);
        let done = Arc::clone(&self.run.done);
        let cancel = Arc::clone(&self.run.cancel);
        "搜尋中…".clone_into(&mut lock(&status));
        drop(thread::spawn(move || {
            let outcome = search::search(&directory, &wanted, &cancel, |file| lock(&files).push(file));
            let text = match outcome {
                Ok(summary) if summary.matches == 0 => "沒有符合的".to_owned(),
                Ok(summary) => {
                    let more = if summary.truncated { "（太多，只列前面的）" } else { "" };
                    format!("{} 個檔案、{} 處{more}", summary.files, summary.matches)
                }
                Err(reason) => reason,
            };
            if !cancel.load(Ordering::Relaxed) {
                *lock(&status) = text;
            }
            done.store(true, Ordering::Relaxed);
        }));
    }

    fn describe(found: &Replacement, with: &str) -> String {
        let mut lines = vec![format!("{} 個檔案、{} 處會換成「{with}」", found.files.len(), found.total())];
        lines.extend(found.files.iter().take(LISTED).map(|file| format!("  {}  {} 處", file.path, file.count)));
        if found.files.len() > LISTED {
            lines.push(format!("  …共 {} 個檔案", found.files.len()));
        }
        lines.extend(found.skipped.iter().map(|path| format!("略過（不是 UTF-8）：{path}")));
        lines.join("\n")
    }

    /// 先算會改哪些，回一個要使用者確認的請求；只換一個檔案時 `only` 是它的路徑
    fn preview(&mut self, only: Option<String>) -> Result<Option<Confirm>, String> {
        let directory = self.directory.clone().ok_or("沒有選到資料夾")?;
        let target = Target::open(&directory).map_err(|problem| problem.to_string())?;
        let wanted = self.query();
        let found =
            inspect::replace(&target, &wanted, only.as_deref(), None, false).map_err(|problem| problem.to_string())?;
        if found.total() == 0 {
            return Err("沒有符合的".to_owned());
        }
        let mut text = Self::describe(&found, wanted.replacement.as_deref().unwrap_or_default());
        if changes_running(&self.context, &target) {
            text = format!("注意：有 agent 正在這個 repo 執行，可能同時在改這些檔案。\n\n{text}");
        }
        let item = only.clone().unwrap_or_default();
        self.pending = Some((wanted, only, found.total()));
        Ok(Some(Confirm {
            title: "取代".to_owned(),
            text,
            warning: "直接改寫檔案，沒有復原；有 git 的話可以用 diff 檢查。".to_owned(),
            action: "confirm-replace".to_owned(),
            item,
            ..Confirm::default()
        }))
    }

    /// 確認過的取代；成功後重新搜尋，磁碟上的檔案變了
    fn confirmed(&mut self) -> Result<(), String> {
        let directory = self.directory.clone().ok_or("沒有選到資料夾")?;
        let (wanted, only, total) = self.pending.take().ok_or("沒有等確認的取代")?;
        let target = Target::open(&directory).map_err(|problem| problem.to_string())?;
        inspect::replace(&target, &wanted, only.as_deref(), Some(total), true)
            .map_err(|problem| problem.to_string())?;
        self.start();
        Ok(())
    }

    /// 欄位的內容；不認得的欄位回傳 `false`
    fn set_field(&mut self, field: &str, value: String) -> bool {
        let own = &mut self.options;
        match field {
            "query" => own.query = value,
            "include" => own.include = value,
            "exclude" => own.exclude = value,
            "replacement" => own.replacement = value,
            _ => return false,
        }
        true
    }

    fn toggle(&mut self, name: &str) {
        let own = &mut self.options;
        match name {
            "case" => own.case_sensitive = !own.case_sensitive,
            "regex" => own.regex = !own.regex,
            "replacing" => own.replacing = !own.replacing,
            "advanced" => own.advanced = !own.advanced,
            "tree" => own.tree = !own.tree,
            _ => {}
        }
    }

    /// 做一個動作；回傳要請主程式問使用者的事或錯誤
    fn act(&mut self, request: &Request) -> Result<(Option<Confirm>, Option<Open>, bool), String> {
        let action = request.action.as_deref().unwrap_or_default();
        let item = request.item.as_deref().unwrap_or_default();
        let input = request.input.clone().unwrap_or_default();
        let (mut confirm, mut open, mut reload) = (None, None, false);
        match action {
            "" => {
                if let Some(path) = item.strip_prefix("m:") {
                    path.clone_into(&mut self.selected);
                    let (file, line) = path.rsplit_once(':').unwrap_or((path, "0"));
                    open = Some(Open { path: file.to_owned(), line: line.parse().unwrap_or_default() });
                } else if let Some(path) = item.strip_prefix("f:").or_else(|| item.strip_prefix("d:")) {
                    path.clone_into(&mut self.selected);
                    if !self.collapsed.remove(path) {
                        self.collapsed.insert(path.to_owned());
                    }
                }
            }
            "run" => self.start(),
            _ if action.starts_with("submit:") || action.starts_with("set:") => {
                // Enter 時輸入框的字是最新的，先採用再搜
                let (submitted, field) = action.split_once(':').unwrap_or_default();
                if !self.set_field(field, input) {
                    return Err(format!("沒有這個欄位：{field}"));
                }
                if submitted == "submit" || field == "replacement" {
                    self.start();
                }
            }
            "case" | "regex" | "replacing" => {
                self.toggle(action);
                self.start();
            }
            "advanced" | "tree" => self.toggle(action),
            "view:tree" => self.options.tree = true,
            "view:list" => self.options.tree = false,
            "replace-all" => confirm = self.preview(None)?,
            "replace-file" => confirm = self.preview(Some(item.to_owned()))?,
            "confirm-replace" => {
                self.confirmed()?;
                reload = true;
            }
            other => return Err(format!("不認得的搜尋動作：{other}")),
        }
        self.save();
        Ok((confirm, open, reload))
    }

    fn match_row(&self, path: &str, depth: usize, found: &Match, replacing: bool) -> TabRow {
        let key = format!("{path}:{}", found.line);
        let style = if replacing { "removed" } else { "match" };
        let mut segments = vec![
            Segment { text: found.before.clone(), style: "muted".to_owned() },
            Segment { text: found.found.clone(), style: style.to_owned() },
        ];
        if let Some(new) = found.replaced.as_ref().filter(|text| replacing && !text.is_empty()) {
            segments.push(Segment { text: new.clone(), style: "added".to_owned() });
        }
        segments.push(Segment { text: found.after.clone(), style: "muted".to_owned() });
        TabRow {
            id: format!("m:{key}"),
            text: format!("{} {}{}{}", found.line, found.before, found.found, found.after),
            depth: u32::try_from(depth).unwrap_or_default(),
            selected: self.selected == key,
            segments,
            ..TabRow::default()
        }
    }

    fn rows(&self) -> Vec<TabRow> {
        let files = lock(&self.run.files);
        let folders = if self.options.tree { results::folders(&files) } else { Vec::new() };
        let replacing = self.options.replacing;
        results::rows(&files, &folders, &self.collapsed)
            .into_iter()
            .map(|row| match row {
                Row::Folder { path, name, depth, open } => TabRow {
                    id: format!("d:{path}"),
                    text: name.to_owned(),
                    depth: u32::try_from(depth).unwrap_or_default(),
                    expanded: Some(open),
                    selected: self.selected == path,
                    strong: true,
                    ..TabRow::default()
                },
                Row::File { path, name, depth, open, count } => TabRow {
                    id: format!("f:{path}"),
                    text: name.to_owned(),
                    detail: count.to_string(),
                    depth: u32::try_from(depth).unwrap_or_default(),
                    expanded: Some(open),
                    selected: self.selected == path,
                    strong: true,
                    buttons: if replacing {
                        vec![Action {
                            id: "replace-file".to_owned(),
                            title: "取代這個檔案".to_owned(),
                            icon: "replace".to_owned(),
                            ..Action::default()
                        }]
                    } else {
                        Vec::new()
                    },
                    ..TabRow::default()
                },
                Row::Match { path, depth, found } => self.match_row(path, depth, found, replacing),
            })
            .collect()
    }

    fn toggles(&self) -> Vec<Action> {
        let own = &self.options;
        let switch = |id: &str, title: &str, icon: &str, checked: bool| Action {
            id: id.to_owned(),
            title: title.to_owned(),
            icon: icon.to_owned(),
            checked,
            ..Action::default()
        };
        let mut found = vec![
            switch("case", "大小寫", "", own.case_sensitive),
            switch("regex", "regex", "", own.regex),
            switch("replacing", "取代", "", own.replacing),
            switch("advanced", "進階", "", own.advanced),
            switch(
                "tree",
                if own.tree { "平行顯示" } else { "樹狀顯示" },
                if own.tree { "list" } else { "tree" },
                false,
            ),
            switch("run", "搜尋", "search", false),
        ];
        if own.replacing && !own.query.is_empty() {
            found.push(switch("replace-all", "全部取代", "replace", false));
        }
        found
    }

    fn fields(&self) -> Vec<Field> {
        let own = &self.options;
        let field = |id: &str, placeholder: &str, value: &str| Field {
            id: id.to_owned(),
            placeholder: placeholder.to_owned(),
            value: value.to_owned(),
            ..Field::default()
        };
        let mut found = vec![field("query", "搜尋內容", &own.query)];
        if own.replacing {
            found.push(field("replacement", "取代成", &own.replacement));
        }
        if own.advanced {
            found.push(field("include", "只找：*.rs, src/**", &own.include));
            found.push(field("exclude", "排除：docs/, *.lock", &own.exclude));
        }
        found
    }
}

impl Plugin for Search {
    fn interval(&self) -> Duration {
        INTERVAL
    }

    fn call(&mut self, method: Method, query: &Request) -> Result<Response, String> {
        if method != Method::Tab {
            return Ok(Response::default());
        }
        let directory = query.directory.clone().ok_or("沒有選到資料夾")?;
        if self.directory.as_ref() != Some(&directory) {
            // 換了資料夾：結果是上一個資料夾的，清掉
            self.run.cancel.store(true, Ordering::Relaxed);
            self.run = Run::default();
            self.run.done.store(true, Ordering::Relaxed);
            self.collapsed.clear();
            self.selected.clear();
            self.directory = Some(directory);
        }
        let (message, confirm, open, reload) = match self.act(query) {
            Ok((confirm, open, reload)) => (String::new(), confirm, open, reload),
            Err(problem) => (problem, None, None, false),
        };
        let status = lock(&self.run.status).clone();
        Ok(Response {
            rows: self.rows(),
            toggles: self.toggles(),
            fields: self.fields(),
            lines: if status.is_empty() { Vec::new() } else { vec![status] },
            pending: !self.run.done.load(Ordering::Relaxed),
            message,
            confirm,
            open,
            reload,
            ..Response::default()
        })
    }
}
