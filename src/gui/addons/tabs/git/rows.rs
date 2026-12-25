//! Git 分頁的列：改動三區、分支、收起來的改動與歷史。

use std::iter;
use std::path::Path;

use super::manage::{BRANCH, COMMIT, STASH};
use super::{Git, SEPARATOR};
use crate::actions::inspect::{self, Target};
use crate::gui::addons::tabs::changes::listing::{Shape, list};
use crate::gui::addons::tabs::status_tone;
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::trf;
use am_explorer::git::changes::Status;
use am_explorer::git::staging::{Area, Row};
use am_git::{Track, branches, stash};
use am_plugin::{Action, TabRow};

fn depth(value: usize) -> u32 {
    u32::try_from(value).unwrap_or_default()
}

pub(super) fn changes(git: &Git, rows: &[Row]) -> Vec<TabRow> {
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
                    buttons: vec![stage_button(staged)],
                    menu: discard(*area),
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
                    selected: git.selected == id,
                    menu: discard(*area),
                    buttons: vec![stage_button(*area == Area::Staged)],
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
                    leaf: git.saved.tree,
                    tone: status_tone(*status).to_owned(),
                    selected: git.selected == id,
                    menu: iter::once(Action::new("copy", tr("Copy path"))).chain(discard(*area)).collect(),
                    buttons: vec![stage_button(*area == Area::Staged)],
                    id,
                    ..TabRow::default()
                }
            }
        })
        .collect()
}

fn stage_button(staged: bool) -> Action {
    if staged {
        Action::new("unstage", tr("Unstage")).icon("minus")
    } else {
        Action::new("stage", tr("Stage")).icon("plus")
    }
}

/// 只有還沒暫存的能捨棄
fn discard(area: Area) -> Vec<Action> {
    if area == Area::Unstaged { vec![Action::new("discard", tr("Discard changes…"))] } else { Vec::new() }
}

fn header(id: &str, text: &str, open: bool) -> TabRow {
    TabRow { id: format!("h:{id}"), text: text.to_owned(), expanded: Some(open), strong: true, ..TabRow::default() }
}

/// 下面那一串：分支與收起來的改動平常收著，收著時不讀
pub(super) fn lower(git: &Git, target: &Target) -> Result<Vec<TabRow>, String> {
    let text = |problem: Problem| problem.to_string();
    let top = target.repository().map_err(text)?;
    let mut rows = branch_rows(git, top).map_err(text)?;
    if stash::any(top) {
        rows.extend(stash_rows(git, top).map_err(text)?);
    }
    rows.extend(history(git, target)?);
    Ok(rows)
}

fn branch_rows(git: &Git, top: &Path) -> Outcome<Vec<TabRow>> {
    let open = git.saved.opened.contains("branches");
    let add = Action::new("new-branch", tr("New branch…")).icon("plus");
    let mut rows = vec![TabRow { buttons: vec![add], ..header("branches", tr("Branches"), open) }];
    if !open {
        return Ok(rows);
    }
    let all = branches::list(top)?;
    let current = all.iter().find(|one| one.worktree.as_deref() == Some(top)).map(|one| one.name.clone());
    rows.extend(all.into_iter().map(|one| {
        let elsewhere = one.elsewhere(top);
        let here = current.as_ref() == Some(&one.name);
        let mut menu = Vec::new();
        if !here && !elsewhere {
            menu.push(Action::new("switch", tr("Switch to this branch")));
        }
        if let Some(into) = current.as_ref().filter(|_| !here) {
            menu.push(Action::new("merge", trf!("Merge into {branch}", branch = into)));
        }
        menu.push(Action::new("copy", tr("Copy name")));
        if !here && !elsewhere {
            menu.push(Action::new("delete-branch", tr("Delete branch…")));
        }
        let place = one.worktree.as_deref().filter(|_| elsewhere).and_then(Path::file_name);
        let about = [
            if here { tr("current").to_owned() } else { String::new() },
            place.map_or_default(|name| trf!("in {folder}", folder = name.to_string_lossy())),
            one.track.map_or_default(Track::label),
            one.when,
        ];
        let id = format!("{BRANCH}{}", one.name);
        TabRow {
            text: one.name,
            detail: about.into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join(" · "),
            depth: 1,
            tone: if here { "accent" } else { "" }.to_owned(),
            selected: git.selected == id,
            menu,
            id,
            ..TabRow::default()
        }
    }));
    Ok(rows)
}

fn stash_rows(git: &Git, top: &Path) -> Outcome<Vec<TabRow>> {
    let open = git.saved.opened.contains("stashes");
    let mut rows = vec![header("stashes", tr("Stashed changes"), open)];
    if open {
        rows.extend(stash::list(top)?.into_iter().map(|one| {
            let id = format!("{STASH}{}", one.hash);
            TabRow {
                text: one.message,
                detail: one.when,
                depth: 1,
                selected: git.selected == id,
                buttons: vec![Action::new("pop", tr("Put back and remove from the list")).icon("undo")],
                menu: vec![
                    Action::new("apply", tr("Put back and keep in the list")),
                    Action::new("drop", tr("Drop stash…")),
                ],
                id,
                ..TabRow::default()
            }
        }));
    }
    Ok(rows)
}

fn history(git: &Git, target: &Target) -> Result<Vec<TabRow>, String> {
    let open = !git.saved.closed.contains("history");
    let mut rows = vec![header("history", tr("History"), open)];
    if !open {
        return Ok(rows);
    }
    let commits = inspect::log(target, git.limit).map_err(|problem| problem.to_string())?;
    let more = commits.len() >= git.limit;
    for commit in commits {
        let shown = git.open_commit.as_deref() == Some(commit.hash.as_str());
        let meta: Vec<&str> = [commit.short.as_str(), commit.author.as_str(), commit.when.as_str()]
            .into_iter()
            .filter(|part| !part.is_empty())
            .collect();
        let id = format!("{COMMIT}{}", commit.hash);
        rows.push(TabRow {
            text: commit.subject.clone(),
            detail: meta.join(" · "),
            expanded: Some(shown),
            selected: git.selected == id,
            menu: vec![
                Action::new("copy", tr("Copy hash")),
                Action::new("new-branch", tr("New branch from here…")),
                Action::new("revert", tr("Revert this commit")),
            ],
            id,
            ..TabRow::default()
        });
        if shown {
            let files = inspect::commit_files(target, &commit.hash).map_err(|problem| problem.to_string())?;
            let files: Vec<_> = files.into_iter().map(|file| (file.path, file.status)).collect();
            let shape = Shape { tree: git.saved.tree, closed: &git.folders, depth: 1 };
            let file = |path: &str, status: &Status| TabRow {
                id: format!("cf:{}{SEPARATOR}{path}", commit.hash),
                tone: status_tone(*status).to_owned(),
                ..TabRow::default()
            };
            rows.extend(list(shape, &commit.hash, &files, file, |_| TabRow::default()));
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
