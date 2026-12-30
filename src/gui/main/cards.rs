//! 側欄的卡片：把攤平的列變成畫面上的資料（導引線、底色層數、分支、MR、agent 概況）。

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use slint::{Model as _, ModelRc, SharedString, VecModel};

use super::view::Frame;
use super::view::{list, sync};
use crate::gui::addons::ChipText;
use crate::gui::ui::{AgentRow, AppWindow, CardChip, Row, RowKind};
use crate::model::panel::Display;
use crate::model::session::State;
use crate::model::workspace::arrange;
use crate::model::workspace::tree::{Item, Kin, Line};
use crate::model::workspace::{Note, Workspace};
use am_core::trf;
use am_plugin::Target;

/// 卡片第二行的資訊用的設定與資料
pub struct Chips<'data> {
    pub display: Display,
    /// plugin 放在卡片上的小字：資料夾 → 一段段字
    pub extra: &'data BTreeMap<PathBuf, Vec<ChipText>>,
    /// 關掉通知的 session（id）
    pub quiet: &'data BTreeSet<String>,
    /// 每個 session（id）在背景跑幾個任務
    pub background: &'data BTreeMap<String, usize>,
}

/// repo 或 worktree 的位置
const fn checkout(line: &Line) -> Option<&PathBuf> {
    match &line.item {
        Item::Repository { path } | Item::Worktree { path, .. } => Some(path),
        Item::Folder { .. } | Item::Session { .. } | Item::Opened { .. } | Item::Others => None,
    }
}

/// 卡片第二行的小字：自訂的狀態，再來是 plugin 放的
fn card_chips(line: &Line, workspace: &Workspace, chips: &Chips<'_>) -> ModelRc<CardChip> {
    let path = checkout(line);
    let status = path.and_then(|path| workspace.statuses.get(path));
    let status = status.map(|name| CardChip { text: name.as_str().into(), tone: "accent".into() });
    let found = path.and_then(|path| chips.extra.get(path)).into_iter().flatten();
    let extra = found.map(|one| CardChip { text: one.text.as_str().into(), tone: one.tone.as_str().into() });
    list(status.into_iter().chain(extra).collect())
}

/// 卡片第二行的分支：只有 repo 顯示，worktree 的名稱已經是分支
fn branch(line: &Line, chips: &Chips<'_>) -> SharedString {
    match &line.item {
        Item::Repository { .. } if chips.display.branch => {
            let parts = [line.branch.as_str(), &line.jj];
            parts.into_iter().filter(|one| !one.is_empty()).collect::<Vec<_>>().join(" · ").into()
        }
        Item::Repository { .. }
        | Item::Worktree { .. }
        | Item::Folder { .. }
        | Item::Session { .. }
        | Item::Opened { .. }
        | Item::Others => SharedString::new(),
    }
}

/// 側欄上的 repo 與 worktree
pub fn places(frame: &Frame) -> Vec<PathBuf> {
    frame.lines.iter().filter_map(checkout).cloned().collect()
}

/// 給外部 plugin 的卡片目標
pub fn external_targets(frame: &Frame) -> Vec<Target> {
    merge_request_targets(frame)
        .into_iter()
        .map(|(path, branch)| Target { path: path.display().to_string(), branch })
        .collect()
}

/// repo 與 worktree 底下 session 的概況：執行中的、需要你處理的
fn agent_summary(line: &Line) -> String {
    match (line.running, line.attention) {
        (0, 0) => String::new(),
        (running, 0) => trf!("{running} running", running),
        (0, attention) => trf!("{attention} need attention", attention),
        (running, attention) => trf!("{running} running, {attention} need attention", running, attention),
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
            | Item::Opened { .. }
            | Item::Others => None,
        })
        .collect()
}

/// 一張卡片：資料夾、repo、worktree，或「其他」，加上開在它裡面的 agent
struct Card<'line> {
    line: &'line Line,
    agents: Vec<&'line Line>,
}

/// 把攤平的列折成卡片：緊接在卡片後面、深一層的 session、網頁與終端機是那張卡片裡的（`tree::lines` 把它們排在最前面）
fn fold(lines: &[Line]) -> Vec<Card<'_>> {
    let mut cards: Vec<Card<'_>> = Vec::new();
    for line in lines {
        match (&line.item, cards.last_mut()) {
            (Item::Session { .. } | Item::Opened { .. }, Some(card)) => card.agents.push(line),
            (Item::Session { .. } | Item::Opened { .. }, None)
            | (Item::Folder { .. } | Item::Repository { .. } | Item::Worktree { .. } | Item::Others, _) => {
                cards.push(Card { line, agents: Vec::new() });
            }
        }
    }
    cards
}

const fn tone(state: State) -> i32 {
    match state {
        State::Running | State::InTerminal => 1,
        State::NeedsApproval | State::Failed | State::WaitingLimit | State::Asking | State::Planned => 2,
        State::Done => 3,
        State::Interrupted | State::Idle => 0,
    }
}

fn agent(line: &Line, chips: &Chips<'_>) -> AgentRow {
    let state = match &line.item {
        Item::Session { state, .. } if chips.display.agent => Some(*state),
        Item::Session { .. }
        | Item::Folder { .. }
        | Item::Repository { .. }
        | Item::Worktree { .. }
        | Item::Opened { .. }
        | Item::Others => None,
    };
    let background = match &line.item {
        Item::Session { id, .. } => chips.background.get(id).copied().unwrap_or_default(),
        Item::Folder { .. } | Item::Repository { .. } | Item::Worktree { .. } | Item::Opened { .. } | Item::Others => 0,
    };
    AgentRow {
        key: line.item.key().into(),
        label: line.label.as_str().into(),
        state: state.map_or_default(State::label).into(),
        tone: state.map_or(0, tone),
        tag: line.tag.as_str().into(),
        quiet: matches!(&line.item, Item::Session { id, .. } if chips.quiet.contains(id)),
        kind: match &line.item {
            Item::Opened { kin: Kin::Page, .. } => RowKind::Page,
            Item::Opened { kin: Kin::Terminal, .. } => RowKind::Terminal,
            Item::Session { .. }
            | Item::Folder { .. }
            | Item::Repository { .. }
            | Item::Worktree { .. }
            | Item::Others => RowKind::Session,
        },
        background: i32::try_from(background).unwrap_or(i32::MAX),
    }
}

/// 一列的導引線與底色層數
pub struct Guide {
    mask: u32,
    last: bool,
    shade: usize,
    shade_end: usize,
    branching: bool,
}

fn row(card: &Card<'_>, workspace: &Workspace, chips: &Chips<'_>, guide: &Guide) -> Row {
    let line = card.line;
    let kind = match &line.item {
        Item::Folder { .. } | Item::Others | Item::Session { .. } | Item::Opened { .. } => "folder",
        Item::Repository { .. } => "repository",
        Item::Worktree { .. } => "worktree",
    };
    let display = chips.display;
    // worktree 的名稱本來就是分支；不顯示分支時換成資料夾名稱
    let label = match &line.item {
        Item::Worktree { path, .. } if !display.branch => {
            path.file_name().map_or_else(|| line.label.clone(), |name| name.to_string_lossy().into_owned())
        }
        Item::Folder { .. }
        | Item::Repository { .. }
        | Item::Worktree { .. }
        | Item::Session { .. }
        | Item::Opened { .. }
        | Item::Others => line.label.clone(),
    };
    // agent 就在卡片裡面看得到；收合時才用一句話概況
    let collapsed = line.expandable && !line.expanded;
    let blank = Note::default();
    let note = checkout(line).and_then(|path| workspace.notes.get(path)).unwrap_or(&blank);
    let agents: Vec<AgentRow> = card.agents.iter().map(|one| agent(one, chips)).collect();
    Row {
        key: line.item.key().into(),
        is_root: line.item.key().strip_prefix("dir:").is_some_and(|path| workspace.roots.contains(Path::new(path))),
        branch: branch(line, chips),
        chips: card_chips(line, workspace, chips),
        note: note.text.as_str().into(),
        unread: note.unread,
        guides: i32::try_from(guide.mask).unwrap_or_default(),
        last: guide.last,
        shade: i32::try_from(guide.shade).unwrap_or_default(),
        shade_end: end_code(guide.shade_end),
        agent: if display.agent && collapsed { agent_summary(line).into() } else { SharedString::new() },
        label: label.into(),
        tag: line.tag.as_str().into(),
        kind: kind.into(),
        depth: i32::try_from(line.depth).unwrap_or(i32::MAX),
        expandable: line.expandable,
        expanded: line.expanded,
        attention: display.agent && collapsed && line.attention > 0,
        branching: guide.branching,
        agents: list(agents),
    }
}

/// 全部的卡片：導引線與底色層數由攤平的順序算出
pub fn build(lines: &[Line], workspace: &Workspace, selected: &str, chips: &Chips<'_>) -> Vec<Row> {
    let cards = fold(lines);
    let depths: Vec<usize> = cards.iter().map(|card| card.line.depth).collect();
    let chosen = shade_source(
        &depths,
        cards.iter().position(|card| card.line.item.key() == selected),
        cards.iter().position(|card| card.agents.iter().any(|one| one.item.key() == selected)),
    );
    let guides = arrange::rails(&depths)
        .into_iter()
        .zip(arrange::shades(&depths, chosen).into_iter().zip(arrange::shade_ends(&depths, chosen)));
    cards
        .iter()
        .enumerate()
        .zip(guides)
        .map(|((index, card), ((mask, last), (shade, shade_end)))| {
            let branching = depths.get(index.saturating_add(1)).is_some_and(|&next| next > card.line.depth);
            row(card, workspace, chips, &Guide { mask, last, shade, shade_end, branching })
        })
        .collect()
}

/// 底色從哪一張卡片往上算：選到卡片裡的 agent 時是那張卡片（它的底色包著 agent）；
/// 選到卡片自己時是它的上一層，自己那張的底色不畫（不必把它的子節點也包起來）
fn shade_source(depths: &[usize], card: Option<usize>, host_of_agent: Option<usize>) -> Option<usize> {
    host_of_agent.or_else(|| card.and_then(|index| arrange::parent_of(depths, index)))
}

/// Slint 裡「沒有」用 99
fn end_code(end: usize) -> i32 {
    if end == arrange::NO_END { 99 } else { i32::try_from(end).unwrap_or(99) }
}

/// 兩列內容一樣嗎：卡片裡的 agent 與標籤是另外的 model，不能直接用 `==`（只比指標）
pub fn same(old: &Row, new: &Row) -> bool {
    let bare = |row: &Row| Row { agents: ModelRc::default(), chips: ModelRc::default(), ..row.clone() };
    let nested = old.agents.iter().eq(new.agents.iter()) && old.chips.iter().eq(new.chips.iter());
    nested && bare(old) == bare(new)
}

/// 同一張卡片沿用畫面上的 agent 清單，內容改在原本的上面：整份換掉的話裡面的元件會重建，
/// 按著拖到一半的那一行就收不到放開
pub fn keep_agents(shown: &ModelRc<Row>, rows: &mut [Row]) {
    for (old, new) in shown.iter().zip(rows) {
        if old.key != new.key || old.agents.as_any().downcast_ref::<VecModel<AgentRow>>().is_none() {
            continue;
        }
        let agents = new.agents.iter().collect();
        sync(&old.agents, agents, |one, other| one == other, |_| {});
        new.agents = old.agents;
    }
}

/// 選到的卡片（或它裡面的 agent）換了：馬上重算每張卡片的底色，不等整份資料算完
pub fn highlight(window: &AppWindow, selected: &str) {
    window.set_selected(selected.into());
    let rows = window.get_rows();
    let all: Vec<Row> = (0..rows.row_count()).filter_map(|index| rows.row_data(index)).collect();
    let depths: Vec<usize> = all.iter().map(|row| usize::try_from(row.depth).unwrap_or_default()).collect();
    let chosen = shade_source(
        &depths,
        all.iter().position(|row| row.key.as_str() == selected),
        all.iter().position(|row| row.agents.iter().any(|one| one.key.as_str() == selected)),
    );
    let ends = arrange::shade_ends(&depths, chosen);
    for (index, (shade, end)) in arrange::shades(&depths, chosen).into_iter().zip(ends).enumerate() {
        let Some(mut row) = all.get(index).cloned() else {
            continue;
        };
        let (shade, end) = (i32::try_from(shade).unwrap_or_default(), end_code(end));
        if row.shade != shade || row.shade_end != end {
            row.shade = shade;
            row.shade_end = end;
            rows.set_row_data(index, row);
        }
    }
}
