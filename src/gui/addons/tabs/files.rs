//! 內建的文件分頁：檔案樹（展開、依名稱找、只看改動）、右鍵新增／改名／移到垃圾桶、拖曳搬移。
//! 都用 [`Plugin`] 介面交出；動作呼叫 `actions::fileops` 與 `actions::inspect`（命令列同一組）。

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use super::history::History;
use super::status_tone;
use crate::actions::inspect::{self, Target, View};
use crate::actions::session::open;
use crate::actions::worktree::blame;
use crate::actions::{Context, config, fileops};
use crate::gui::addons::tabs::directory;
use crate::gui::inspector::changes_running;
use am_core::locale::tr;
use am_core::problem::Problem;
use am_core::trf;
use am_explorer::files;
use am_explorer::git::changes::Status;
use am_explorer::kind;
use am_explorer::relative::{join, name_of, parent_of};
use am_plugin::{Action, Confirm, Field, Method, Moved, Open, Plugin, Prompt, Query, Response, Show, TabRow};

pub struct Files {
    context: Context,
    directory: Option<PathBuf>,
    expanded: BTreeSet<String>,
    changed_only: bool,
    filter: String,
    selected: String,
    /// 有值就用這個檔案的歷史代替檔案樹
    history: Option<History>,
}

/// 一次動作的結果
#[derive(Default)]
struct Outcome {
    prompt: Option<Prompt>,
    confirm: Option<Confirm>,
    open: Option<Open>,
    show: Option<Show>,
    moved: Vec<Moved>,
}

/// 列的代號：`d:` 資料夾、`f:` 檔案，後面是相對路徑
fn path_of(item: &str) -> &str {
    item.split_once(':').map_or(item, |(_, path)| path)
}

fn is_folder(item: &str) -> bool {
    item.starts_with("d:")
}

/// 一列的右鍵選單；刪掉了的檔案沒有東西能打開。`history` 是能看檔案歷史
fn menu(folder: bool, gone: bool, history: bool) -> Vec<Action> {
    let mut found = Vec::new();
    if !folder && !gone {
        found.push(Action::new("open-editor", tr("Open in the editor")));
    }
    if !gone {
        found.push(Action::new("reveal", tr("Show in Finder")));
    }
    if !folder && history {
        found.push(Action::new("history", tr("File history")));
    }
    found.extend([
        Action::new("new-file", tr("New file…")),
        Action::new("new-folder", tr("New folder…")),
        Action::new("rename", tr("Rename…")),
        Action::new("trash", tr("Move to Trash…")),
    ]);
    found
}

impl Files {
    pub const fn new(context: Context) -> Self {
        Self {
            context,
            directory: None,
            expanded: BTreeSet::new(),
            changed_only: false,
            filter: String::new(),
            selected: String::new(),
            history: None,
        }
    }

    /// 檔案樹裡展開的資料夾路徑跟著改名
    fn rename_expanded(&mut self, old: &str, new: &str) {
        let moved: Vec<String> = self
            .expanded
            .iter()
            .filter(|one| *one == old || one.strip_prefix(old).is_some_and(|rest| rest.starts_with('/')))
            .cloned()
            .collect();
        for one in moved {
            self.expanded.remove(&one);
            self.expanded.insert(format!("{new}{}", one.strip_prefix(old).unwrap_or_default()));
        }
    }

    /// 在資料夾上新增就放進那個資料夾，在檔案上新增就放在它旁邊
    fn folder_for(item: &str) -> String {
        let path = path_of(item);
        if item.is_empty() || is_folder(item) { path.to_owned() } else { parent_of(path).to_owned() }
    }

    fn pick(&mut self, item: &str, directory: &Path) -> Outcome {
        let mut out = Outcome::default();
        if item.is_empty() {
            return out;
        }
        item.clone_into(&mut self.selected);
        let path = path_of(item);
        if is_folder(item) {
            if !self.expanded.remove(path) {
                files::unfold(directory, path, &mut self.expanded);
            }
        } else if directory.join(path).exists() {
            out.open = Some(Open { path: path.to_owned(), line: 0 });
        } else {
            // 已經刪掉的檔案沒有內容可讀，看它刪掉了什麼
            let top = Target::open(directory).ok().and_then(|target| target.top);
            let relative = top.and_then(|top| {
                directory.join(path).strip_prefix(top).ok().map(|one| one.to_string_lossy().into_owned())
            });
            out.show = relative.map(|name| Show { path: name, diff: true, ..Show::default() });
        }
        out
    }

    fn trash_confirm(&self, item: &str, directory: &Path) -> Confirm {
        let path = path_of(item);
        let busy = Target::open(directory).is_ok_and(|target| changes_running(&self.context, &target));
        Confirm {
            title: tr("Move to Trash").to_owned(),
            text: trf!("Move “{path}” to the Trash? You can get it back from there.", path),
            warning: if busy {
                tr("An agent is working in this repo and may still be using this file").to_owned()
            } else {
                String::new()
            },
            label: tr("Move to Trash").to_owned(),
            action: "do-trash".to_owned(),
            item: item.to_owned(),
            safe: false,
        }
    }

    /// 把 `from` 搬進資料夾 `folder`（空字串是根目錄），名稱不變
    fn move_into(&mut self, directory: &Path, from: &str, folder: &str) -> Result<Vec<Moved>, String> {
        let to = join(folder, name_of(from));
        if to == from.trim_end_matches('/') {
            return Ok(Vec::new());
        }
        let moved = fileops::move_entry(directory, from, &to).map_err(|problem| problem.to_string())?;
        self.rename_expanded(from, &moved);
        if !folder.is_empty() {
            self.expanded.insert(folder.to_owned());
        }
        Ok(vec![Moved { from: from.to_owned(), to: moved }])
    }

    /// 列出一個檔案的歷史；`file` 是絕對路徑，或相對 repo 根目錄
    fn open_history(&mut self, directory: &Path, file: &Path) -> Result<(), String> {
        let fail = |problem: Problem| problem.to_string();
        let target = Target::open(directory).map_err(fail)?;
        let file = blame::locate_entry(target.repository().map_err(fail)?, file).map_err(fail)?;
        self.history = Some(History::new(file));
        Ok(())
    }

    /// 會動到檔案的動作
    fn edit(&mut self, action: &str, query: &Query, directory: &Path, out: &mut Outcome) -> Result<(), String> {
        let item = query.item.as_deref().unwrap_or_default();
        let input = query.input.clone().unwrap_or_default();
        let fail = |problem: Problem| problem.to_string();
        match action {
            "create-file" | "create-folder" => {
                let created = if action == "create-file" {
                    fileops::create_file(directory, item, &input)
                } else {
                    fileops::create_folder(directory, item, &input)
                }
                .map_err(fail)?;
                // 新東西要看得到：上層展開；新檔案直接打開
                if !item.is_empty() {
                    // 這裡的 `item` 是資料夾的路徑
                    files::unfold(directory, item, &mut self.expanded);
                }
                if action == "create-file" {
                    out.open = Some(Open { path: created, line: 0 });
                }
            }
            "do-rename" => {
                let old = path_of(item).to_owned();
                let renamed = fileops::rename(directory, &old, &input).map_err(fail)?;
                self.rename_expanded(&old, &renamed);
                out.moved.push(Moved { from: old, to: renamed });
            }
            "do-trash" => {
                let old = path_of(item).to_owned();
                fileops::trash(directory, &old).map_err(fail)?;
                self.expanded.retain(|one| !(*one == old || one.starts_with(&format!("{old}/"))));
                out.moved.push(Moved { from: old, to: String::new() });
            }
            "move" => {
                // 落在資料夾上就放進去，落在檔案上放在它旁邊，沒有落在列上是根目錄
                let target = query.target.as_deref().unwrap_or_default();
                let folder = if target.is_empty() || is_folder(target) {
                    path_of(target).to_owned()
                } else {
                    parent_of(path_of(target)).to_owned()
                };
                out.moved = self.move_into(directory, path_of(item), &folder)?;
            }
            _ => {}
        }
        Ok(())
    }

    fn act(&mut self, query: &Query, directory: &Path) -> Result<Outcome, String> {
        let action = query.action.as_deref().unwrap_or_default();
        let item = query.item.as_deref().unwrap_or_default();
        let input = query.input.clone().unwrap_or_default();
        let fail = |problem: Problem| problem.to_string();
        let mut out = Outcome::default();
        // 點列與重讀之外都是對檔案樹做的
        if !matches!(action, "" | "refresh" | "open-folder") {
            self.history = None;
        }
        match action {
            "" => match &mut self.history {
                Some(history) => out.show = history.pick(item, Target::open(directory).ok().as_ref()),
                None => out = self.pick(item, directory),
            },
            "history" => self.open_history(directory, &directory.join(path_of(item)))?,
            "set:filter" => self.filter = input,
            "changed-only" => self.changed_only = !self.changed_only,
            "refresh" | "close-history" => {}
            "open-editor" => inspect::open_file(&self.context, &directory.join(path_of(item))).map_err(fail)?,
            "reveal" => inspect::reveal(&directory.join(path_of(item))).map_err(fail)?,
            "open-folder" => open::folder(&self.context, directory).map_err(fail)?,
            "new-file" | "new-folder" => {
                let (title, next) = if action == "new-file" {
                    (tr("New file"), "create-file")
                } else {
                    (tr("New folder"), "create-folder")
                };
                out.prompt = Some(Prompt {
                    title: title.to_owned(),
                    value: String::new(),
                    action: next.to_owned(),
                    item: Self::folder_for(item),
                });
            }
            "rename" => {
                out.prompt = Some(Prompt {
                    title: tr("Rename").to_owned(),
                    value: name_of(path_of(item)).to_owned(),
                    action: "do-rename".to_owned(),
                    item: item.to_owned(),
                });
            }
            "trash" => out.confirm = Some(self.trash_confirm(item, directory)),
            "create-file" | "create-folder" | "do-rename" | "do-trash" | "move" => {
                self.edit(action, query, directory, &mut out)?;
            }
            other => match other.strip_prefix("history:") {
                // 命令列給的路徑相對 repo 根目錄
                Some(path) => self.open_history(directory, Path::new(path))?,
                None => return Err(trf!("Unknown file action: {other}", other)),
            },
        }
        Ok(out)
    }

    fn rows(&self, target: &Target) -> Result<(Vec<TabRow>, bool), String> {
        let view = View {
            expanded: self.expanded.clone(),
            changed_only: self.changed_only,
            filter: self.filter.clone(),
            compact: true,
        };
        let (entries, truncated) = inspect::files(target, &view).map_err(|problem| problem.to_string())?;
        let history = target.top.is_some() && self.context.enabled(blame::PLUGIN);
        let rows = entries
            .into_iter()
            .map(|entry| {
                let id = format!("{}:{}", if entry.directory { "d" } else { "f" }, entry.path);
                let detail = if entry.directory {
                    if entry.status.is_some_and(|one| one != Status::Ignored) {
                        "•".to_owned()
                    } else {
                        String::new()
                    }
                } else {
                    entry.status.map_or("", Status::letter).to_owned()
                };
                // 刪掉的檔案只有改動可以引用
                let kind = match (entry.directory, entry.status) {
                    (_, Some(Status::Deleted)) => "change",
                    (true, _) => "folder",
                    (false, _) => "file",
                };
                TabRow {
                    refer: format!("{kind}:{}", entry.path),
                    icon: if entry.directory { "folder" } else { kind::of(&entry.name) }.to_owned(),
                    text: entry.name,
                    detail,
                    depth: u32::try_from(entry.depth).unwrap_or_default(),
                    expanded: entry.directory.then_some(entry.expanded),
                    leaf: !entry.directory,
                    tone: entry.status.map_or("", status_tone).to_owned(),
                    selected: self.selected == id,
                    menu: menu(entry.directory, entry.status == Some(Status::Deleted), history),
                    drag: true,
                    id,
                    ..TabRow::default()
                }
            })
            .collect();
        Ok((rows, truncated))
    }
}

impl Plugin for Files {
    fn call(&mut self, method: Method, query: &Query) -> Result<Response, String> {
        if method != Method::Tab {
            return Ok(Response::default());
        }
        let directory = directory(query)?;
        if self.directory.as_ref() != Some(&directory) {
            // 換了資料夾：展開的與選到的是上一個的
            self.expanded.clear();
            self.selected.clear();
            self.history = None;
            self.directory = Some(directory.clone());
        }
        self.context.refresh();
        if !self.context.enabled(blame::PLUGIN) {
            self.history = None;
        }
        let (mut message, out) = match self.act(query, &directory) {
            Ok(out) => (String::new(), out),
            Err(problem) => (problem, Outcome::default()),
        };
        let target = Target::open(&directory).map_err(|problem| problem.to_string())?;
        let listed = self.history.as_mut().map(|history| history.rows(&target)).transpose().unwrap_or_else(|problem| {
            // 歷史讀不到就回到檔案樹，說明原因，不卡在錯誤上
            message = problem;
            None
        });
        let (rows, truncated) = if let Some(rows) = listed {
            (rows, false)
        } else {
            self.history = None;
            self.rows(&target)?
        };
        let app = config::config_for(&self.context, &directory).open.folder;
        let toggles = vec![Action::new("changed-only", tr("Changed only")).icon("filter").checked(self.changed_only)];
        let more =
            vec![Action::new("open-folder", trf!("Open folder in {app}", app)), Action::new("refresh", tr("Refresh"))];
        Ok(Response {
            rows,
            toggles,
            more,
            fields: vec![Field {
                id: "filter".to_owned(),
                placeholder: tr("Find files by name").to_owned(),
                value: self.filter.clone(),
                ..Field::default()
            }],
            lines: if truncated { vec![tr("Too many, only the first ones are listed").to_owned()] } else { Vec::new() },
            menu: vec![Action::new("new-file", tr("New file…")), Action::new("new-folder", tr("New folder…"))],
            message,
            prompt: out.prompt,
            confirm: out.confirm,
            open: out.open,
            show: out.show,
            moved: out.moved,
            ..Response::default()
        })
    }
}
