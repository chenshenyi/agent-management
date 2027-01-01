//! Git 的列：改動三組、分支與收起來的改動。

use std::iter;
use std::path::Path;

use super::Git;
use super::manage::{BRANCH, STASH};
use crate::actions::inspect::Target;
use crate::gui::addons::tabs::status_tone;
use am_core::locale::tr;
use am_core::problem::Outcome;
use am_core::time::ago;
use am_core::trf;
use am_explorer::git::staging::{Area, Row};
use am_git::branches::list;
use am_git::{Track, stash};
use am_plugin::{Action, Response, TabRow};

fn depth(value: usize) -> u32 {
    u32::try_from(value).unwrap_or_default()
}

pub(super) fn changes(git: &Git, rows: &[Row], top: Option<&Path>) -> Vec<TabRow> {
    if rows.is_empty() {
        // 沒有上層標題，跟檔案列一樣從最左邊開始
        return vec![TabRow { depth: 0, ..TabRow::note(tr("No changes to commit.")) }];
    }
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
                    text: heading.to_owned(),
                    detail: count.to_string(),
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
                let refer = top.map_or_default(|top| format!("change:{}:{}", area.key(), top.join(path).display()));
                TabRow {
                    refer,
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

/// 分支：目前的那一個標出來，別的 worktree 在用的不能切換
pub(super) fn branches(git: &Git, target: &Target) -> Outcome<Response> {
    let top = target.repository()?;
    let all = list(top)?;
    let summary = all.len().to_string();
    let current = all.iter().find(|one| one.worktree.as_deref() == Some(top)).map(|one| one.name.clone());
    let rows = all.into_iter().map(|one| {
        let elsewhere = one.elsewhere(top);
        let here = current.as_ref() == Some(&one.name);
        let mut menu = Vec::new();
        if !here && !elsewhere {
            menu.push(Action::new("switch", tr("Switch to this branch")));
        }
        if let Some(into) = current.as_ref().filter(|_| !here) {
            menu.push(Action::new("merge", trf!("Merge into {branch}", branch = into)));
        }
        if !here {
            menu.push(Action::new("compare-with", tr("Compare with this branch")));
        }
        menu.push(Action::new("rename-branch", tr("Rename…")));
        menu.push(Action::new("copy", tr("Copy name")));
        if !here && !elsewhere {
            menu.push(Action::new("delete-branch", tr("Delete branch…")));
        }
        let place = one.worktree.as_deref().filter(|_| elsewhere).and_then(Path::file_name);
        let about = [
            if here { tr("current").to_owned() } else { String::new() },
            place.map_or_default(|name| trf!("in {folder}", folder = name.to_string_lossy())),
            one.track.map_or_default(Track::label),
            ago(one.at),
        ];
        let id = format!("{BRANCH}{}", one.name);
        TabRow {
            text: one.name,
            detail: about.into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join(" · "),
            tone: if here { "accent" } else { "" }.to_owned(),
            selected: git.selected == id,
            menu,
            id,
            ..TabRow::default()
        }
    });
    let add = Action::new("new-branch", tr("New branch…")).icon("plus");
    Ok(Response { rows: rows.collect(), summary, corner: vec![add], ..Response::default() })
}

/// 收起來的改動：點一份看它的內容，列尾放回來
pub(super) fn stashes(git: &Git, target: &Target) -> Outcome<Response> {
    let top = target.repository()?;
    let all = if stash::any(top) { stash::list(top)? } else { Vec::new() };
    let summary = if all.is_empty() { String::new() } else { all.len().to_string() };
    let empty = all.is_empty().then(|| tr("No stashed changes").to_owned());
    let rows = all.into_iter().map(|one| {
        let id = format!("{STASH}{}", one.hash);
        TabRow {
            text: one.message,
            detail: ago(one.at),
            selected: git.selected == id,
            buttons: vec![Action::new("pop", tr("Put back and remove from the list")).icon("undo")],
            menu: vec![
                Action::new("apply", tr("Put back and keep in the list")),
                Action::new("drop", tr("Drop stash…")),
            ],
            id,
            ..TabRow::default()
        }
    });
    let add = Action::new("ask-stash", tr("Stash changes…")).icon("plus");
    Ok(Response {
        rows: rows.collect(),
        lines: empty.into_iter().collect(),
        summary,
        corner: vec![add],
        ..Response::default()
    })
}
