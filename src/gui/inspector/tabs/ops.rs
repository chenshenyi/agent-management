//! 文件分頁的檔案操作：新增、重新命名、移到垃圾桶。做的事跟命令列的 `file` 是同一組函式。

use std::path::{Path, PathBuf};

use super::{changes, files};
use crate::actions::Context;
use crate::actions::fileops;
use crate::gui::Gui;
use crate::gui::dialogs::{self, Confirm, Prompt, check, close};
use crate::gui::inspector::viewer::{self, Source};
use crate::gui::inspector::with_window;
use crate::gui::ui::AppWindow;
use crate::system::problem::Outcome;

/// 上一層（根目錄是空字串）
fn parent_of(path: &str) -> &str {
    path.trim_end_matches('/').rsplit_once('/').map_or("", |(parent, _)| parent)
}

fn join(folder: &str, name: &str) -> String {
    if folder.is_empty() { name.to_owned() } else { format!("{}/{name}", folder.trim_end_matches('/')) }
}

fn name_of(path: &str) -> &str {
    path.trim_end_matches('/').rsplit_once('/').map_or(path, |(_, name)| name)
}

fn root(gui: &Gui) -> Option<PathBuf> {
    gui.inspector.borrow().target.as_ref().map(|target| target.directory.clone())
}

/// 檔案列右鍵選單的動作。`path` 是相對根目錄的路徑，空字串是根目錄本身
pub fn menu(gui: &Gui, path: &str, directory: bool, action: &str) {
    let Some(window) = gui.window.upgrade() else {
        return;
    };
    // 在資料夾上新增就放進那個資料夾，在檔案上新增就放在它旁邊
    let folder = if directory { path } else { parent_of(path) };
    match action {
        "new-file" => dialogs::ask_name(gui, &window, "新增檔案", "", Prompt::NewFile(folder.to_owned())),
        "new-folder" => dialogs::ask_name(gui, &window, "新增資料夾", "", Prompt::NewFolder(folder.to_owned())),
        "rename" => dialogs::ask_name(gui, &window, "重新命名", name_of(path), Prompt::RenameEntry(path.to_owned())),
        "trash" => ask_trash(gui, &window, path),
        _ => {}
    }
}

fn ask_trash(gui: &Gui, window: &AppWindow, path: &str) {
    let busy = {
        let target = gui.inspector.borrow().target.clone();
        target.is_some_and(|target| changes::running(&gui.context.borrow(), &target))
    };
    let warning = if busy { "有 agent 正在這個 repo 執行，它可能還在用這個檔案" } else { "" };
    let body = format!("把「{path}」移到垃圾桶？可以從垃圾桶拿回來。");
    dialogs::ask_confirm(gui, window, ["移到垃圾桶", &body, warning, "移到垃圾桶"], Confirm::Trash(path.to_owned()));
}

/// 開著的檔案畫面指到被動過的路徑時：改名就跟過去，刪掉就關掉
fn follow_viewer(gui: &Gui, base: &Path, old: &str, new: Option<&str>) {
    let viewing = gui.inspector.borrow().viewing.clone();
    let Some(Source::File(file)) = viewing else {
        return;
    };
    let Ok(rest) = file.strip_prefix(base.join(old)) else {
        return;
    };
    match new {
        // 空的 rest 不能接上去，否則路徑尾巴會多一個 `/`
        Some(new) => {
            let moved = if rest.as_os_str().is_empty() { base.join(new) } else { base.join(new).join(rest) };
            viewer::open(gui, Source::File(moved), 0);
        }
        None => with_window(gui, |window, _| window.set_page(0)),
    }
}

/// 檔案樹裡展開的資料夾路徑跟著改名
fn rename_expanded(gui: &Gui, old: &str, new: &str) {
    let mut state = gui.inspector.borrow_mut();
    let moved: Vec<String> = state
        .expanded
        .iter()
        .filter(|one| *one == old || one.strip_prefix(old).is_some_and(|rest| rest.starts_with('/')))
        .cloned()
        .collect();
    for one in moved {
        state.expanded.remove(&one);
        state.expanded.insert(format!("{new}{}", one.strip_prefix(old).unwrap_or_default()));
    }
}

/// 背景做完之後：關對話框、重讀檔案樹
fn run<T: Send + 'static>(
    gui: &Gui,
    label: &str,
    work: impl FnOnce(&Context, &Path) -> Outcome<T> + Send + 'static,
    after: impl FnOnce(&Gui, &Path, T) + Send + 'static,
) {
    let Some(base) = root(gui) else {
        return;
    };
    let from = base.clone();
    gui.spawn(
        label,
        move |context| work(context, &from),
        move |done, outcome| {
            let Some(shown) = done.window.upgrade() else {
                return;
            };
            // 沒有對話框的操作（拖曳）也要看得到失敗的原因
            if let Err(problem) = &outcome {
                done.say(&problem.to_string());
            }
            if let Some(value) = check(&shown, outcome) {
                close(&shown);
                after(done, &base, value);
                files::load_tree(done);
            }
        },
    );
}

pub fn create(gui: &Gui, parent: &str, name: &str, folder: bool) {
    let (parent, name) = (parent.to_owned(), name.to_owned());
    let opened = parent.clone();
    run(
        gui,
        "新增中…",
        move |_, base| {
            if folder {
                fileops::create_folder(base, &parent, &name)
            } else {
                fileops::create_file(base, &parent, &name)
            }
        },
        move |done, base, created| {
            // 新東西要看得到：上層展開；新檔案直接打開
            if !opened.is_empty() {
                done.inspector.borrow_mut().expanded.insert(opened);
            }
            if !folder {
                viewer::open(done, Source::File(base.join(created)), 0);
            }
        },
    );
}

pub fn rename(gui: &Gui, path: &str, new_name: &str) {
    let (path, new_name) = (path.to_owned(), new_name.to_owned());
    let old = path.clone();
    run(
        gui,
        "改名中…",
        move |_, base| fileops::rename(base, &path, &new_name),
        move |done, base, renamed| {
            rename_expanded(done, &old, &renamed);
            follow_viewer(done, base, &old, Some(&renamed));
        },
    );
}

/// 把 `from` 搬進資料夾 `folder`（空字串是根目錄），名稱不變
pub fn move_into(gui: &Gui, from: &str, folder: &str) {
    let name = name_of(from).to_owned();
    let to = join(folder, &name);
    if to == from.trim_end_matches('/') {
        return;
    }
    let (from, folder) = (from.to_owned(), folder.to_owned());
    let old = from.clone();
    run(
        gui,
        "移動中…",
        move |_, base| fileops::move_entry(base, &from, &to),
        move |done, base, moved| {
            rename_expanded(done, &old, &moved);
            follow_viewer(done, base, &old, Some(&moved));
            // 目的地要展開，搬過去的才看得到
            if !folder.is_empty() {
                done.inspector.borrow_mut().expanded.insert(folder);
            }
        },
    );
}

pub fn trash(gui: &Gui, path: &str) {
    let path = path.to_owned();
    let old = path.clone();
    run(
        gui,
        "移到垃圾桶…",
        move |_, base| fileops::trash(base, &path),
        move |done, base, ()| {
            done.inspector.borrow_mut().expanded.retain(|one| !(*one == old || one.starts_with(&format!("{old}/"))));
            follow_viewer(done, base, &old, None);
        },
    );
}
