//! 新增與移除 worktree。

use std::path::{Path, PathBuf};
use std::rc::Rc;

use slint::{ComponentHandle as _, Model as _, ModelRc, SharedString};

use super::super::Gui;
use super::super::main::events::{DIRECTORY_PREFIX, report, selected_directory};
use super::super::main::view::{list, short};
use super::super::ui::{AppWindow, DialogKind, Dialogs, Setup};
use super::{Confirm, ask_confirm, check, close, open};
use crate::actions::Context;
use crate::actions::background;
use crate::actions::worktree::{self, NewWorktree, prepare, restack};
use crate::model::background::State;
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};

const HEAD: &str = "HEAD";

fn chosen(gui: &Gui, window: &AppWindow) -> Outcome<PathBuf> {
    let index = usize::try_from(window.global::<Dialogs<'_>>().get_repository_index()).ok();
    let found = index.and_then(|index| gui.dialog.borrow().repositories.get(index).cloned());
    found.ok_or_else(|| Problem::Refused(tr("Select a repo first").to_owned()))
}

/// 換了 repo：在背景讀它有哪些分支。讀好之前沒有起點可選，也還不能建
fn read_bases(gui: &Gui, window: &AppWindow) -> Outcome {
    let repository = chosen(gui, window)?;
    window.global::<Dialogs<'_>>().set_bases(ModelRc::default());
    let wanted = repository.clone();
    gui.background(
        move |_| am_git::branches(&repository),
        move |done, outcome| {
            // 等的時候又換了一個 repo，或對話框關了
            let current = done.window.upgrade().filter(|shown| chosen(done, shown).is_ok_and(|one| one == wanted));
            if let Some(shown) = current
                && let Some(branches) = check(&shown, outcome)
            {
                fill_bases(done, &shown, &wanted, branches);
            }
        },
    );
    Ok(())
}

/// 列出起點，先選好 worktree 會接在哪個分支上
fn fill_bases(gui: &Gui, window: &AppWindow, repository: &Path, branches: Vec<String>) {
    let dialogs = window.global::<Dialogs<'_>>();
    let mut bases = vec![HEAD.to_owned()];
    bases.extend(branches);
    let parent = gui.dialog.borrow().parent.clone();
    let inherited = gui
        .snapshot
        .borrow()
        .worktrees
        .get(repository)
        .and_then(|all| worktree::inherited_base(all, parent.as_deref()).map(str::to_owned));
    let index = inherited.and_then(|branch| bases.iter().position(|one| *one == branch)).unwrap_or_default();
    dialogs.set_bases(list(bases.iter().map(SharedString::from).collect()));
    dialogs.set_base_index(i32::try_from(index).unwrap_or_default());
    check_branch(window);
}

fn check_branch(window: &AppWindow) {
    let dialogs = window.global::<Dialogs<'_>>();
    let branch = dialogs.get_branch();
    // 第一項是 HEAD，不是分支
    dialogs.set_branch_exists(dialogs.get_bases().iter().skip(1).any(|one| one == branch.trim()));
}

/// 先在背景看選到的是哪個 repo、有哪些分支，再開對話框
fn open_create(gui: &Gui) -> Outcome {
    let selected = selected_directory(gui)?;
    let folder = selected.clone();
    let look = move |_: &Context| -> Outcome<(PathBuf, Vec<String>)> {
        let repository = worktree::main_checkout(&folder)?;
        let branches = am_git::branches(&repository)?;
        Ok((repository, branches))
    };
    gui.background(look, move |done, outcome| match (outcome, done.window.upgrade()) {
        (Ok((repository, branches)), Some(shown)) => show_create(done, &shown, selected, &repository, branches),
        (Err(problem), _) => done.say(&problem.to_string()),
        (Ok(_), None) => {}
    });
    Ok(())
}

fn show_create(gui: &Gui, window: &AppWindow, selected: PathBuf, repository: &Path, branches: Vec<String>) {
    // 在 worktree 上新增的是它的 child
    let parent = (repository != selected).then_some(selected);
    let repositories: Vec<PathBuf> = gui.snapshot.borrow().worktrees.keys().cloned().collect();
    let index = repositories.iter().position(|one| one == repository).unwrap_or_default();
    let dialogs = window.global::<Dialogs<'_>>();
    {
        let context = gui.context.borrow();
        let labels = repositories.iter().map(|one| short(&context, one)).collect();
        dialogs.set_repositories(list(labels));
        dialogs.set_parent_label(parent.as_deref().map_or_default(|path| short(&context, path)));
    }
    dialogs.set_repository_index(i32::try_from(index).unwrap_or_default());
    dialogs.set_branch(SharedString::new());
    {
        let mut state = gui.dialog.borrow_mut();
        state.repositories = repositories;
        state.parent = parent;
    }
    fill_bases(gui, window, repository, branches);
    open(window, DialogKind::Worktree);
}

fn create(gui: &Gui, window: &AppWindow) {
    let dialogs = window.global::<Dialogs<'_>>();
    let repository = match chosen(gui, window) {
        Ok(repository) => repository,
        Err(problem) => return dialogs.set_message(problem.to_string().into()),
    };
    // 起點還沒讀好
    let index = usize::try_from(dialogs.get_base_index()).ok();
    let Some(selected_base) = index.and_then(|index| dialogs.get_bases().row_data(index)) else {
        return;
    };
    // 已經存在的分支直接取出，不帶起點
    let base = if dialogs.get_branch_exists() { String::new() } else { selected_base.to_string() };
    let branch = dialogs.get_branch().to_string();
    let parent = gui.dialog.borrow().parent.clone();
    let opened_from = gui.selected.borrow().clone();
    dialogs.set_message(SharedString::new());
    let work = move |context: &Context| {
        let new = NewWorktree { branch: &branch, base: &base, parent: parent.as_deref(), changes: None };
        worktree::add(context, &repository, new)
    };
    gui.spawn(tr("Creating worktree…"), work, move |done, outcome| {
        let Some(shown) = done.window.upgrade() else {
            return;
        };
        if let Some(added) = check(&shown, outcome) {
            close(&shown);
            done.collapsed.borrow_mut().remove(&opened_from);
            done.rescan();
            done.select(&format!("{DIRECTORY_PREFIX}{}", added.path.display()));
            done.say(&added.notes.join("\n"));
        }
    });
}

/// 先在背景算出會刪掉什麼，再開確認對話框
fn open_removal(gui: &Gui) {
    let path = match selected_directory(gui) {
        Ok(path) => path,
        Err(problem) => return gui.say(&problem.to_string()),
    };
    let target = path.clone();
    let work = move |context: &Context| worktree::remove(context, &target, false, false);
    gui.spawn(tr("Checking worktree…"), work, move |done, outcome| {
        let Some(shown) = done.window.upgrade() else {
            return;
        };
        match outcome {
            Ok(removal) => {
                let dialogs = shown.global::<Dialogs<'_>>();
                dialogs.set_removal_preview(removal.lines.join("\n").into());
                dialogs.set_removal_blocked(removal.dirty);
                done.dialog.borrow_mut().removal = path;
                open(&shown, DialogKind::Removal);
            }
            Err(problem) => done.say(&problem.to_string()),
        }
    });
}

fn confirm_removal(gui: &Gui) {
    let path = gui.dialog.borrow().removal.clone();
    let work = move |context: &Context| worktree::remove(context, &path, true, false);
    gui.spawn(tr("Removing worktree…"), work, |done, outcome| {
        let Some(shown) = done.window.upgrade() else {
            return;
        };
        if check(&shown, outcome).is_some() {
            close(&shown);
            done.rescan();
            done.select("");
        }
    });
}

/// 先在背景算出會怎麼接：不能接的說原因，能接的開確認對話框
pub fn restack(gui: &Gui) {
    let path = match selected_directory(gui) {
        Ok(path) => path,
        Err(problem) => return gui.say(&problem.to_string()),
    };
    let target = path.clone();
    let work = move |context: &Context| restack::preview(context, &target);
    gui.spawn(tr("Checking worktree…"), work, move |done, outcome| {
        let Some(shown) = done.window.upgrade() else {
            return;
        };
        match outcome {
            Ok(found) => {
                if let Some(reason) = &found.blocked {
                    return done.say(reason);
                }
                let body = found.lines().join("\n");
                let texts = [tr("Restack"), &body, found.warning().unwrap_or_default(), tr("Restack")];
                ask_confirm(done, &shown, texts, Confirm::Restack(path));
            }
            Err(problem) => done.say(&problem.to_string()),
        }
    });
}

pub fn run_restack(gui: &Gui, path: PathBuf) {
    let work = move |context: &Context| restack::run(context, &path);
    gui.spawn(tr("Restacking…"), work, |done, outcome| {
        done.rescan();
        done.say(&outcome.unwrap_or_else(|problem| problem.to_string()));
    });
}

/// 標題寫輸出的最後幾行
const LOG_LINES: usize = 12;

/// worktree 頁上的準備步驟：選到的 worktree 最近一次跑得怎麼樣
pub fn show_setup(gui: &Gui) {
    let Some(window) = gui.window.upgrade() else {
        return;
    };
    let wanted = window.get_page() == 0 && window.get_place().kind == "worktree";
    let Some(path) = wanted.then(|| selected_directory(gui).ok()).flatten() else {
        return;
    };
    let latest = prepare::latest(&gui.context.borrow(), &path);
    let shown = window.global::<Setup<'_>>();
    shown.set_running(latest.as_ref().is_some_and(|one| one.state == State::Running));
    shown.set_failed(latest.as_ref().is_some_and(|one| matches!(one.state, State::Ended(end) if !end.succeeded())));
    let log = latest.as_ref().map_or_default(|one| background::tail(&one.log, LOG_LINES).join("\n"));
    shown.set_log(log.into());
    shown.set_state(latest.map_or_default(|one| one.state.label()).into());
}

fn repeat_setup(gui: &Gui) {
    let Ok(path) = selected_directory(gui) else {
        return;
    };
    gui.spawn(
        tr("Setting up…"),
        move |context| prepare::run(context, &path),
        |done, outcome| {
            if let Some(notes) = report(done, outcome) {
                done.say(&notes.join("\n"));
            }
            show_setup(done);
        },
    );
}

fn stop_setup(gui: &Gui) {
    let Ok(path) = selected_directory(gui) else {
        return;
    };
    gui.spawn(
        tr("Stopping…"),
        move |context| prepare::stop(context, &path),
        |done, outcome| {
            report(done, outcome);
            show_setup(done);
        },
    );
}

pub fn bind(window: &AppWindow, gui: &Rc<Gui>) {
    let setup = window.global::<Setup<'_>>();
    on!(gui, setup, on_repeat, |target, _shown| repeat_setup(&target));
    on!(gui, setup, on_stop, |target, _shown| stop_setup(&target));
    let dialogs = window.global::<Dialogs<'_>>();
    on!(gui, window, on_new_worktree, |target, _shown| {
        if let Err(problem) = open_create(&target) {
            target.say(&problem.to_string());
        }
    });
    on!(gui, dialogs, on_repository_changed, |target, shown| check(&shown, read_bases(&target, &shown)));
    on!(gui, dialogs, on_branch_edited, |target, shown| check_branch(&shown));
    on!(gui, dialogs, on_create_worktree, |target, shown| create(&target, &shown));
    on!(gui, window, on_remove_worktree, |target, _shown| open_removal(&target));
    on!(gui, dialogs, on_confirm_removal, |target, _shown| confirm_removal(&target));
}
