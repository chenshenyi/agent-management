//! 新增 worktree 與 repo 的 worktree 位置。

use std::path::{Path, PathBuf};
use std::rc::Rc;

use slint::{ComponentHandle as _, Model as _, SharedString};

use super::super::Gui;
use super::super::events::{DIRECTORY_PREFIX, selected_directory};
use super::super::ui::{AppWindow, DialogKind, Dialogs};
use super::super::view::{list, short};
use super::{check, close, open};
use crate::actions::worktree::{self, NewWorktree};
use crate::system::git;
use crate::system::problem::{Outcome, Problem};

const HEAD: &str = "HEAD";

fn chosen(gui: &Gui, window: &AppWindow) -> Outcome<PathBuf> {
    let index = usize::try_from(window.global::<Dialogs<'_>>().get_repository_index()).ok();
    let found = index.and_then(|index| gui.dialog.borrow().repositories.get(index).cloned());
    found.ok_or_else(|| Problem::Refused("先選 repo".to_owned()))
}

/// 依選到的 repo 列出起點與預設位置
fn fill_repository(gui: &Gui, window: &AppWindow) -> Outcome {
    let repository = chosen(gui, window)?;
    let context = gui.context.borrow();
    let dialogs = window.global::<Dialogs<'_>>();
    let mut bases = vec![HEAD.to_owned()];
    bases.extend(git::branches(&repository)?);
    let parent = gui.dialog.borrow().parent.clone();
    let inherited = gui
        .snapshot
        .borrow()
        .worktrees
        .get(&repository)
        .and_then(|all| worktree::inherited_base(all, parent.as_deref()).map(str::to_owned));
    let index = inherited.and_then(|branch| bases.iter().position(|one| *one == branch)).unwrap_or_default();
    dialogs.set_bases(list(bases.iter().map(SharedString::from).collect()));
    dialogs.set_base_index(i32::try_from(index).unwrap_or_default());
    dialogs.set_default_location(short(&context, &worktree::location(&context, &repository)?));
    check_branch(window);
    Ok(())
}

fn check_branch(window: &AppWindow) {
    let dialogs = window.global::<Dialogs<'_>>();
    let branch = dialogs.get_branch();
    // 第一項是 HEAD，不是分支
    dialogs.set_branch_exists(dialogs.get_bases().iter().skip(1).any(|one| one == branch.trim()));
}

fn open_create(gui: &Gui, window: &AppWindow) -> Outcome {
    let selected = selected_directory(gui)?;
    let repository = worktree::main_checkout(&selected)?;
    // 在 worktree 上新增的是它的 child
    let parent = (repository != selected).then_some(selected);
    let repositories: Vec<PathBuf> = gui.snapshot.borrow().worktrees.keys().cloned().collect();
    let index = repositories.iter().position(|one| *one == repository).unwrap_or_default();
    let dialogs = window.global::<Dialogs<'_>>();
    {
        let context = gui.context.borrow();
        let labels = repositories.iter().map(|one| short(&context, one)).collect();
        dialogs.set_repositories(list(labels));
        dialogs.set_parent_label(parent.as_deref().map_or_default(|path| short(&context, path)));
    }
    dialogs.set_repository_index(i32::try_from(index).unwrap_or_default());
    dialogs.set_branch(SharedString::new());
    dialogs.set_location(SharedString::new());
    {
        let mut state = gui.dialog.borrow_mut();
        state.repositories = repositories;
        state.parent = parent;
    }
    fill_repository(gui, window)?;
    open(window, DialogKind::Worktree);
    Ok(())
}

fn create(gui: &Gui, window: &AppWindow) {
    let dialogs = window.global::<Dialogs<'_>>();
    let outcome = chosen(gui, window).and_then(|repository| {
        let branch = dialogs.get_branch();
        let location = dialogs.get_location();
        let index = usize::try_from(dialogs.get_base_index()).ok();
        let base = index.and_then(|index| dialogs.get_bases().row_data(index)).unwrap_or_default();
        // 已經存在的分支直接取出，不帶起點
        let base = if dialogs.get_branch_exists() { "" } else { base.as_str() };
        let parent = gui.dialog.borrow().parent.clone();
        let new = NewWorktree { branch: &branch, base, location: &location, parent: parent.as_deref() };
        worktree::add(&gui.context.borrow(), &repository, new)
    });
    if let Some(path) = check(window, outcome) {
        close(window);
        gui.collapsed.borrow_mut().remove(gui.selected.borrow().as_str());
        gui.rescan();
        gui.select(&format!("{DIRECTORY_PREFIX}{}", path.display()));
    }
}

fn open_location(gui: &Gui, window: &AppWindow) -> Outcome {
    let repository = selected_directory(gui)?;
    let context = gui.context.borrow();
    let dialogs = window.global::<Dialogs<'_>>();
    let current = context.workspace.load()?.worktree_directories.get(&repository).cloned();
    dialogs.set_location(current.map_or_default(|path| path.display().to_string()).into());
    dialogs.set_default_location(short(&context, &context.local.worktree_directory(&repository)));
    gui.dialog.borrow_mut().repository = repository;
    open(window, DialogKind::Location);
    Ok(())
}

fn save_location(gui: &Gui, window: &AppWindow) {
    let text = window.global::<Dialogs<'_>>().get_location();
    let directory = (!text.trim().is_empty()).then(|| Path::new(text.trim()));
    let repository = gui.dialog.borrow().repository.clone();
    let outcome = worktree::set_location(&gui.context.borrow(), &repository, directory);
    if check(window, outcome).is_some() {
        close(window);
    }
}

pub fn bind(window: &AppWindow, gui: &Rc<Gui>) {
    macro_rules! on {
        ($owner:expr, $event:ident, |$target:ident, $shown:ident| $body:expr) => {{
            let $target = Rc::clone(gui);
            $owner.$event(move || {
                if let Some($shown) = $target.window.upgrade() {
                    $body;
                }
            });
        }};
    }
    let dialogs = window.global::<Dialogs<'_>>();
    on!(window, on_new_worktree, |target, shown| {
        if let Err(problem) = open_create(&target, &shown) {
            target.say(&problem.to_string());
        }
    });
    on!(window, on_location_settings, |target, shown| {
        if let Err(problem) = open_location(&target, &shown) {
            target.say(&problem.to_string());
        }
    });
    on!(dialogs, on_repository_changed, |target, shown| check(&shown, fill_repository(&target, &shown)));
    on!(dialogs, on_branch_edited, |target, shown| check_branch(&shown));
    on!(dialogs, on_create_worktree, |target, shown| create(&target, &shown));
    on!(dialogs, on_save_location, |target, shown| save_location(&target, &shown));
    on!(dialogs, on_pick_location, |target, shown| {
        if let Some(path) = rfd::FileDialog::new().pick_folder() {
            shown.global::<Dialogs<'_>>().set_location(path.display().to_string().into());
        }
    });
}
