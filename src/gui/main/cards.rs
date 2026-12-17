//! 側欄的卡片：把攤平的列變成畫面上的資料（導引線、底色層數、分支、MR、agent 概況）。

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use slint::{Model as _, SharedString};

use super::forge::{Forge, Lookup};
use super::view::Frame;
use crate::gui::ui::{AppWindow, Row};
use crate::model::panel::Display;
use crate::model::session::{PROVIDER, State};
use crate::model::workspace::arrange;
use crate::model::workspace::tree::{Item, Line};
use crate::system::forge::MrState;

/// 卡片第二行的資訊用的設定與資料
pub struct Chips<'data> {
    pub display: Display,
    pub forge: &'data Forge,
}

fn merge_request(line: &Line, chips: &Chips<'_>) -> (String, i32) {
    let (Item::Repository { path } | Item::Worktree { path, .. }) = &line.item else {
        return (String::new(), 0);
    };
    if !chips.display.mr || line.branch.is_empty() {
        return (String::new(), 0);
    }
    let Lookup::Fetched(Some(found)) = chips.forge.get(path, &line.branch) else {
        return (String::new(), 0);
    };
    let state = match found.state {
        MrState::Open => 1,
        MrState::Draft => 2,
        MrState::Merged => 3,
        MrState::Closed => 4,
    };
    (format!("#{} {}", found.number, found.state.label()), state)
}

/// repo 與 worktree 底下 session 的概況：執行中的、需要你處理的
fn agent_summary(line: &Line) -> String {
    match (line.running, line.attention) {
        (0, 0) => String::new(),
        (running, 0) => format!("{running} 個執行中"),
        (0, attention) => format!("{attention} 個要處理"),
        (running, attention) => format!("{running} 個執行中、{attention} 個要處理"),
    }
}

/// 要查 MR 的 repo 與 worktree：目錄與分支
pub fn merge_request_targets(frame: &Frame) -> Vec<(PathBuf, String)> {
    frame
        .lines
        .iter()
        .filter_map(|line| match &line.item {
            Item::Repository { path } | Item::Worktree { path, .. } if !line.branch.is_empty() => {
                Some((path.clone(), line.branch.clone()))
            }
            Item::Folder { .. }
            | Item::Repository { .. }
            | Item::Worktree { .. }
            | Item::Session { .. }
            | Item::Others => None,
        })
        .collect()
}

/// 一列的導引線與底色層數
pub struct Guide {
    mask: u32,
    last: bool,
    shade: usize,
}

fn row(line: &Line, roots: &BTreeSet<PathBuf>, chips: &Chips<'_>, guide: &Guide) -> Row {
    let (kind, state) = match &line.item {
        Item::Folder { .. } | Item::Others => ("folder", None),
        Item::Repository { .. } => ("repository", None),
        Item::Worktree { .. } => ("worktree", None),
        Item::Session { state, .. } => ("session", Some(*state)),
    };
    let display = chips.display;
    let (mr, mr_state) = merge_request(line, chips);
    let is_session = matches!(line.item, Item::Session { .. });
    // worktree 的名稱本來就是分支；不顯示分支時換成資料夾名稱
    let label = match &line.item {
        Item::Worktree { path, .. } if !display.branch => {
            path.file_name().map_or_else(|| line.label.clone(), |name| name.to_string_lossy().into_owned())
        }
        Item::Folder { .. } | Item::Repository { .. } | Item::Worktree { .. } | Item::Session { .. } | Item::Others => {
            line.label.clone()
        }
    };
    Row {
        key: line.item.key().into(),
        is_root: line.item.key().strip_prefix("dir:").is_some_and(|path| roots.contains(Path::new(path))),
        branch: if display.branch && matches!(line.item, Item::Repository { .. }) {
            line.branch.as_str().into()
        } else {
            SharedString::new()
        },
        mr: mr.into(),
        mr_state,
        guides: i32::try_from(guide.mask).unwrap_or_default(),
        last: guide.last,
        shade: i32::try_from(guide.shade).unwrap_or_default(),
        provider: if is_session { PROVIDER.into() } else { SharedString::new() },
        agent: if display.agent && !is_session { agent_summary(line).into() } else { SharedString::new() },
        label: label.into(),
        tag: line.tag.as_str().into(),
        kind: kind.into(),
        state: state.filter(|_| display.agent).map_or_default(State::label).into(),
        tone: match state.filter(|_| display.agent) {
            Some(State::Running | State::InTerminal) => 1,
            Some(State::NeedsInput | State::NeedsApproval | State::Blocked | State::Failed) => 2,
            Some(State::Done) => 3,
            Some(State::NoReport | State::Interrupted | State::Idle) | None => 0,
        },
        depth: i32::try_from(line.depth).unwrap_or(i32::MAX),
        expandable: line.expandable,
        expanded: line.expanded,
        attention: display.agent
            && (matches!(state, Some(State::NeedsInput | State::NeedsApproval | State::Blocked | State::Failed))
                || line.attention > 0),
    }
}

/// 全部的列：導引線與底色層數由攤平的順序算出
pub fn build(lines: &[Line], roots: &BTreeSet<PathBuf>, selected: &str, chips: &Chips<'_>) -> Vec<Row> {
    let depths: Vec<usize> = lines.iter().map(|line| line.depth).collect();
    let chosen = lines.iter().position(|line| line.item.key() == selected);
    let guides = arrange::rails(&depths).into_iter().zip(arrange::shades(&depths, chosen));
    lines
        .iter()
        .zip(guides)
        .map(|(line, ((mask, last), shade))| row(line, roots, chips, &Guide { mask, last, shade }))
        .collect()
}

/// 選到的列換了：馬上重算每一列的底色，不等整份資料算完
pub fn highlight(window: &AppWindow, selected: &str) {
    window.set_selected(selected.into());
    let rows = window.get_rows();
    let depths: Vec<usize> = (0..rows.row_count())
        .filter_map(|index| rows.row_data(index))
        .map(|row| usize::try_from(row.depth).unwrap_or_default())
        .collect();
    let chosen =
        (0..rows.row_count()).position(|index| rows.row_data(index).is_some_and(|row| row.key.as_str() == selected));
    for (index, shade) in arrange::shades(&depths, chosen).into_iter().enumerate() {
        let Some(mut row) = rows.row_data(index) else {
            continue;
        };
        let shade = i32::try_from(shade).unwrap_or_default();
        if row.shade != shade {
            row.shade = shade;
            rows.set_row_data(index, row);
        }
    }
}
