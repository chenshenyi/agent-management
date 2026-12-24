//! Git 分頁的列：改動三區與歷史。

use super::{Git, SEPARATOR};
use crate::actions::inspect::{self, Target};
use crate::gui::addons::tabs::status_tone;
use am_core::locale::tr;
use am_core::trf;
use am_explorer::git::staging::{Area, Row};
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
                    tone: status_tone(*status).to_owned(),
                    selected: git.selected == id,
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

pub(super) fn history(git: &Git, target: &Target) -> Result<Vec<TabRow>, String> {
    let open = !git.saved.closed.contains("history");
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
    let commits = inspect::log(target, git.limit).map_err(|problem| problem.to_string())?;
    let more = commits.len() >= git.limit;
    for commit in commits {
        let shown = git.open_commit.as_deref() == Some(commit.hash.as_str());
        let meta: Vec<&str> = [commit.short.as_str(), commit.author.as_str(), commit.when.as_str()]
            .into_iter()
            .filter(|part| !part.is_empty())
            .collect();
        let id = format!("c:{}", commit.hash);
        rows.push(TabRow {
            text: commit.subject.clone(),
            detail: meta.join(" · "),
            expanded: Some(shown),
            selected: git.selected == id,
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
