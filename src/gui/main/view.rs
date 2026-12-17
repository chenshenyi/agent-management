//! 把樹與 session 狀態轉成視窗要顯示的資料。

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use slint::{ComponentHandle as _, Model as _, ModelRc, SharedString, VecModel};

use super::super::Gui;
use super::super::ui::{AppWindow, Detail, Inspector, Place, Row};
use super::events::DIRECTORY_PREFIX;
use super::forge::{Forge, Lookup};
use crate::actions::Context;
use crate::model::panel::Display;
use crate::model::session::report::Delivery;
use crate::model::session::{PROVIDER, claude, transcripts};
use crate::model::session::{Session, State};
use crate::model::workspace::tree::{self, Item, Line, Snapshot};
use crate::model::workspace::{Workspace, arrange};
use crate::system::forge::MrState;
use crate::system::problem::Outcome;

/// session 頁最多顯示最後回覆的幾個字
const REPLY_CHARS: usize = 2000;

fn text(path: &Path) -> SharedString {
    path.to_string_lossy().as_ref().into()
}

/// 顯示用：家目錄縮寫成 `~`
pub fn short(context: &Context, path: &Path) -> SharedString {
    path.strip_prefix(&context.local.home).map_or_else(|_| text(path), |rest| format!("~/{}", rest.display()).into())
}

pub fn list<T: Clone + 'static>(items: Vec<T>) -> ModelRc<T> {
    ModelRc::from(Rc::new(VecModel::from(items)))
}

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
        depth: i32::try_from(line.depth).unwrap_or(i32::MAX),
        expandable: line.expandable,
        expanded: line.expanded,
        attention: display.agent
            && (matches!(state, Some(State::NeedsInput | State::Blocked | State::Failed)) || line.attention > 0),
    }
}

fn bullets(items: &[String]) -> SharedString {
    items.iter().map(|item| format!("• {item}")).collect::<Vec<_>>().join("\n").into()
}

fn detail(shown: Shown) -> Detail {
    let Shown { session, state, delivery, previous, log, last_reply } = shown;
    let mut detail = Detail {
        id: session.id.as_str().into(),
        title: session.title.as_str().into(),
        last_reply: last_reply.chars().take(REPLY_CHARS).collect::<String>().into(),
        state: state.label().into(),
        running: state == State::Running,
        in_terminal: state == State::InTerminal,
        ..Detail::default()
    };
    // 這一次沒有合格回報就說明原因，下面接上一次的
    let report = match delivery {
        Some(Delivery { report: Some(report), .. }) => Some(report),
        other => {
            let problem = other.map(|one| [one.problem, one.raw].into_iter().flatten().collect::<Vec<_>>());
            detail.notice = problem.map_or(log, |parts| parts.join("\n\n")).into();
            let earlier = previous.and_then(|one| one.report);
            detail.previous = earlier.is_some();
            earlier
        }
    };
    if let Some(report) = report {
        detail.summary = report.summary.into();
        detail.changes = bullets(&report.changes);
        detail.verification = report.verification.into();
        detail.questions = bullets(&report.questions);
        detail.next_steps = bullets(&report.next_steps);
    }
    detail
}

/// 一次更新要顯示的東西；在背景執行緒算好
pub struct Frame {
    lines: Vec<Line>,
    /// 匯入的根資料夾
    roots: BTreeSet<PathBuf>,
    selected: String,
    detail: Option<Shown>,
}

struct Shown {
    session: Session,
    state: State,
    delivery: Option<Delivery>,
    previous: Option<Delivery>,
    log: String,
    /// 對話裡最後一則 AI 回覆（可能是空的）
    last_reply: String,
}

/// 讀全部的狀態檔。session 很多時要花時間，不在 UI 執行緒做
pub fn compute(
    context: &Context,
    snapshot: &Snapshot,
    collapsed: &BTreeSet<String>,
    filter: &str,
    selected: String,
) -> Outcome<Frame> {
    let mut sessions = Vec::new();
    for session in context.store.list()? {
        let state = context.store.state(&session.id)?;
        sessions.push((session, state));
    }
    let workspace = context.workspace.load()?;
    // 搜尋時全部展開，符合的藏在收合的資料夾裡也找得到
    let searching = !filter.trim().is_empty();
    let nothing_collapsed = BTreeSet::new();
    let lines = tree::lines(snapshot, &workspace, &sessions, if searching { &nothing_collapsed } else { collapsed });
    let lines = arrange::filter(lines, filter);
    let detail = if let Some((session, state)) = sessions.into_iter().find(|(one, _)| selected == session_key(&one.id))
    {
        let delivery = context.store.delivery(&session.id)?;
        let previous = context.store.previous(&session.id)?;
        let log = if state == State::Failed { context.store.log_tail(&session.id) } else { String::new() };
        let config = claude::config_directory(&context.local.home);
        let last_reply = transcripts::last_reply_of(&config, &session.id).unwrap_or_default();
        Some(Shown { session, state, delivery, previous, log, last_reply })
    } else {
        None
    };
    Ok(Frame { lines, roots: workspace.roots, selected, detail })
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

/// 把算好的結果放上視窗。不碰表單，輸入到一半不會被重設
pub fn apply(window: &AppWindow, frame: Frame, chips: &Chips<'_>) {
    let depths: Vec<usize> = frame.lines.iter().map(|line| line.depth).collect();
    let selected = frame.lines.iter().position(|line| line.item.key() == frame.selected);
    let guides = arrange::rails(&depths).into_iter().zip(arrange::shades(&depths, selected));
    let rows: Vec<Row> = frame
        .lines
        .iter()
        .zip(guides)
        .map(|(line, ((mask, last), shade))| row(line, &frame.roots, chips, &Guide { mask, last, shade }))
        .collect();
    // 內容沒變就不換掉清單，捲動位置才不會每秒跳回去
    let current = window.get_rows();
    if current.row_count() != rows.len() || current.iter().zip(&rows).any(|(old, new)| old != *new) {
        window.set_rows(list(rows));
    }
    window.set_selected(frame.selected.as_str().into());
    window.set_detail(frame.detail.map_or_default(detail));
}

fn session_key(id: &str) -> String {
    Item::Session { id: id.to_owned(), state: State::Idle }.key()
}

/// 選取或重新掃描後填一次資料夾頁；回傳「掛在」各選項代表的父節點
pub fn place(window: &AppWindow, gui: &Gui) -> Outcome<Vec<Option<PathBuf>>> {
    let context = gui.context.borrow();
    let snapshot = gui.snapshot.borrow();
    // 按鈕上只寫 App 名稱，設定裡可以是完整的路徑
    let folder_app = Path::new(&context.config.open.folder).file_stem().unwrap_or_default().to_string_lossy();
    window.global::<Inspector<'_>>().set_folder_app(folder_app.as_ref().into());
    let selected = gui.selected.borrow().clone();
    // 只看資料夾、repo、worktree；種類直接從掃描結果查，不必把整棵樹攤平
    let Some(path) = selected.strip_prefix(DIRECTORY_PREFIX).map(Path::new).filter(|path| path.is_dir()) else {
        window.set_place(Place::default());
        return Ok(Vec::new());
    };
    let is_worktree = snapshot.worktrees.values().flatten().any(|one| one.path == path);
    let kind = if snapshot.worktrees.contains_key(path) {
        "repository"
    } else if is_worktree {
        "worktree"
    } else {
        "folder"
    };
    window.set_place(Place { kind: kind.into() });
    if kind == "worktree" {
        // 只有 worktree 頁需要「掛在」的選項，才讀 workspace.json
        let workspace = context.workspace.load()?;
        return Ok(fill_parents(window, &snapshot, &workspace, path));
    }
    Ok(Vec::new())
}

/// `child` 可以改掛的位置：第一項是自己的 repo，不含自己與自己的子 worktree
fn fill_parents(window: &AppWindow, snapshot: &Snapshot, workspace: &Workspace, child: &Path) -> Vec<Option<PathBuf>> {
    let mut parents = vec![None];
    let mut labels = vec![SharedString::from("自己的 repo 底下")];
    let mut current = 0;
    for (owner, worktrees) in &snapshot.worktrees {
        for one in worktrees.iter().filter(|one| !workspace.descends_from(&one.path, child)) {
            if workspace.parent_of(child) == Some(one.path.as_path()) {
                current = labels.len();
            }
            let name = owner.file_name().unwrap_or_default().to_string_lossy();
            labels.push(format!("{name} · {}", one.branch).into());
            parents.push(Some(one.path.clone()));
        }
    }
    window.set_parent_labels(list(labels));
    window.set_parent_index(i32::try_from(current).unwrap_or_default());
    parents
}
