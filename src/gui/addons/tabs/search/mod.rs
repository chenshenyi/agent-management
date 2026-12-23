//! 內建的搜尋分頁：條件（欄位與開關）、結果（資料夾、檔案、命中的行）與取代預覽都用 [`Plugin`] 介面交出，
//! 畫面由通用的分頁畫。一次只跑一個搜尋，找到的邊找邊累積（回答帶 `pending`，主程式稍後再問）；
//! 新的條件進來就取消舊的。條件存在 `state/search.json`。

#[cfg(test)]
mod tests;
mod view;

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
use am_core::locale::tr;
use am_core::{trf, trn};
use am_explorer::replace::{self, Replacement, Scope};
use am_explorer::results::{self, Row};
use am_explorer::search::{self, FileMatches, Query};
use am_explorer::template;
use am_plugin::{Confirm, Method, Open, Plugin, Query as Request, Response};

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
    pub(super) replacement: String,
    pub(super) advanced: bool,
    pub(super) include: String,
    pub(super) exclude: String,
    /// 結果照資料夾排成樹
    pub(super) tree: bool,
}

impl Options {
    /// 搜尋字以外的欄位有內容，會影響結果
    fn filled(&self) -> bool {
        [&self.replacement, &self.include, &self.exclude].iter().any(|text| !text.is_empty())
    }

    /// 搜尋字以外的欄位露在外面
    fn expanded(&self) -> bool {
        self.advanced || self.filled()
    }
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
    /// 等確認的取代：條件、只改哪個檔案、是不是只改第一處、預覽的總數
    pending: Option<(Query, Option<String>, bool, usize)>,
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
            replacement: Some(own.replacement.clone()),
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
        tr("Searching…").clone_into(&mut lock(&status));
        drop(thread::spawn(move || {
            let outcome = search::search(&directory, &wanted, &cancel, |file| lock(&files).push(file));
            let text = match outcome {
                Ok(summary) if summary.matches == 0 => tr("No matches").to_owned(),
                Ok(summary) => {
                    let more = if summary.truncated { tr(" (too many, only the first ones are listed)") } else { "" };
                    trf!(
                        "Matches: {matches} · files: {files}{more}",
                        files = summary.files,
                        matches = summary.matches,
                        more
                    )
                }
                Err(reason) => reason,
            };
            if !cancel.load(Ordering::Relaxed) {
                *lock(&status) = text;
            }
            done.store(true, Ordering::Relaxed);
        }));
    }

    fn describe(found: &Replacement, wanted: &Query) -> String {
        let with = wanted.replacement.as_deref().unwrap_or_default();
        let change = if with.is_empty() {
            tr(" · to be deleted").to_owned()
        } else if wanted.regex && template::has_reference(with) {
            trf!(" · to be replaced using “{with}” (see the search results for each one)", with)
        } else {
            trf!(" · to be replaced with “{with}”", with)
        };
        let mut lines = vec![trf!(
            "Matches: {total} · files: {files}{change}",
            files = found.files.len(),
            total = found.total(),
            change
        )];
        lines.extend(found.files.iter().take(LISTED).map(|file| {
            trn!(count = file.count, "  {path}  {count} match" | "  {path}  {count} matches", path = file.path)
        }));
        if found.files.len() > LISTED {
            lines.push(trf!("  …{files} files in total", files = found.files.len()));
        }
        lines.extend(found.skipped.iter().map(|path| trf!("Skipped (not UTF-8): {path}", path)));
        lines.join("\n")
    }

    /// 列出的檔案，由上到下；收合起來的也算，照全部展開的順序
    fn listed(&self) -> Vec<String> {
        let files = lock(&self.run.files);
        let folders = if self.options.tree { results::folders(&files) } else { Vec::new() };
        let path = |row| match row {
            Row::File { path, .. } => Some(str::to_owned(path)),
            Row::Folder { .. } | Row::Match { .. } => None,
        };
        results::rows(&files, &folders, &BTreeSet::new()).into_iter().filter_map(path).collect()
    }

    /// 列在最上面、而且可以改寫的檔案
    fn first_file(&self) -> Result<String, String> {
        let directory = self.directory.as_deref().ok_or_else(|| tr("No folder is selected"))?;
        let listed = self.listed();
        if listed.is_empty() {
            return Err(tr("No matches").to_owned());
        }
        let first = listed.into_iter().find(|path| replace::rewritable(&directory.join(path)));
        first.ok_or_else(|| tr("None of the matching files are UTF-8, so they cannot be rewritten").to_owned())
    }

    /// 先算會改哪些，回一個要使用者確認的請求；只換一個檔案時 `only` 是它的路徑
    fn preview(&mut self, only: Option<String>, first: bool) -> Result<Option<Confirm>, String> {
        let directory = self.directory.clone().ok_or_else(|| tr("No folder is selected"))?;
        let target = Target::open(&directory).map_err(|problem| problem.to_string())?;
        let wanted = self.query();
        let scope = Scope { only: only.as_deref(), first };
        let found = inspect::replace(&target, &wanted, scope, None, false).map_err(|problem| problem.to_string())?;
        if found.total() == 0 {
            return Err(tr("No matches").to_owned());
        }
        let mut text = Self::describe(&found, &wanted);
        if changes_running(&self.context, &target) {
            text = trf!("Note: an agent is working in this repo and may be changing these files too.\n\n{text}", text);
        }
        let item = only.clone().unwrap_or_default();
        self.pending = Some((wanted, only, first, found.total()));
        Ok(Some(Confirm {
            title: tr("Replace").to_owned(),
            text,
            warning: tr("Files are rewritten directly and this cannot be undone; with git you can check the diff.")
                .to_owned(),
            action: "confirm-replace".to_owned(),
            item,
            ..Confirm::default()
        }))
    }

    /// 確認過的取代；成功後重新搜尋，磁碟上的檔案變了
    fn confirmed(&mut self) -> Result<(), String> {
        let directory = self.directory.clone().ok_or_else(|| tr("No folder is selected"))?;
        let (wanted, only, first, total) =
            self.pending.take().ok_or_else(|| tr("No replacement is waiting for confirmation"))?;
        let target = Target::open(&directory).map_err(|problem| problem.to_string())?;
        inspect::replace(&target, &wanted, Scope { only: only.as_deref(), first }, Some(total), true)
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
                    return Err(trf!("No such field: {field}", field));
                }
                if submitted == "submit" || field == "replacement" {
                    self.start();
                }
            }
            "case" | "regex" => {
                self.toggle(action);
                self.start();
            }
            "advanced" | "tree" => self.toggle(action),
            "view:tree" => self.options.tree = true,
            "view:list" => self.options.tree = false,
            "replace-first" => {
                let file = self.first_file()?;
                confirm = self.preview(Some(file), true)?;
            }
            "replace-all" => confirm = self.preview(None, false)?,
            "replace-file" => confirm = self.preview(Some(item.to_owned()), false)?,
            "confirm-replace" => {
                self.confirmed()?;
                reload = true;
            }
            other => return Err(trf!("Unknown search action: {other}", other)),
        }
        self.save();
        Ok((confirm, open, reload))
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
        let directory = query.directory.clone().ok_or_else(|| tr("No folder is selected"))?;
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
        Ok(Response {
            rows: view::rows(self),
            toggles: view::toggles(self),
            corner: view::corner(self),
            fields: view::fields(self),
            lines: view::lines(self),
            pending: !self.run.done.load(Ordering::Relaxed),
            message,
            confirm,
            open,
            reload,
            ..Response::default()
        })
    }
}
