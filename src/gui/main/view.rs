//! 把樹與 session 狀態轉成視窗要顯示的資料。

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use slint::{ComponentHandle as _, Model as _, ModelRc, SharedString, VecModel};

use super::super::Gui;
use super::super::ui::{AppWindow, Detail, Inspector, Place, Row};
use crate::actions::Context;
use crate::model::session::report::Delivery;
use crate::model::session::{Session, State};
use crate::model::workspace::Workspace;
use crate::model::workspace::tree::{self, Item, Line, Snapshot};
use crate::system::problem::Outcome;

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

fn row(line: &Line, roots: &BTreeSet<PathBuf>) -> Row {
    let (kind, state) = match &line.item {
        Item::Folder { .. } | Item::Others => ("folder", None),
        Item::Repository { .. } => ("repository", None),
        Item::Worktree { .. } => ("worktree", None),
        Item::Session { state, .. } => ("session", Some(*state)),
    };
    Row {
        key: line.item.key().into(),
        is_root: line.item.key().strip_prefix("dir:").is_some_and(|path| roots.contains(Path::new(path))),
        label: line.label.as_str().into(),
        tag: line.tag.as_str().into(),
        kind: kind.into(),
        state: state.map_or_default(State::label).into(),
        depth: i32::try_from(line.depth).unwrap_or(i32::MAX),
        expandable: line.expandable,
        expanded: line.expanded,
        attention: matches!(state, Some(State::NeedsInput | State::Blocked | State::Failed)),
    }
}

fn bullets(items: &[String]) -> SharedString {
    items.iter().map(|item| format!("• {item}")).collect::<Vec<_>>().join("\n").into()
}

fn detail(
    context: &Context,
    session: &Session,
    state: State,
    delivery: Option<Delivery>,
    previous: Option<Delivery>,
    log: String,
) -> Detail {
    let mut detail = Detail {
        id: session.id.as_str().into(),
        title: session.title.as_str().into(),
        state: state.label().into(),
        directory: short(context, &session.directory),
        full_directory: session.directory.to_string_lossy().as_ref().into(),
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
    let lines = tree::filter(lines, filter);
    let detail = if let Some((session, state)) = sessions.into_iter().find(|(one, _)| selected == session_key(&one.id))
    {
        let delivery = context.store.delivery(&session.id)?;
        let previous = context.store.previous(&session.id)?;
        let log = if state == State::Failed { context.store.log_tail(&session.id) } else { String::new() };
        Some(Shown { session, state, delivery, previous, log })
    } else {
        None
    };
    Ok(Frame { lines, roots: workspace.roots, selected, detail })
}

/// 把算好的結果放上視窗。不碰表單，輸入到一半不會被重設
pub fn apply(window: &AppWindow, context: &Context, frame: Frame) {
    let rows: Vec<Row> = frame.lines.iter().map(|line| row(line, &frame.roots)).collect();
    // 內容沒變就不換掉清單，捲動位置才不會每秒跳回去
    let current = window.get_rows();
    if current.row_count() != rows.len() || current.iter().zip(&rows).any(|(old, new)| old != *new) {
        window.set_rows(list(rows));
    }
    window.set_selected(frame.selected.as_str().into());
    let shown = frame.detail.map_or_default(|shown| {
        detail(context, &shown.session, shown.state, shown.delivery, shown.previous, shown.log)
    });
    window.set_detail(shown);
}

fn session_key(id: &str) -> String {
    Item::Session { id: id.to_owned(), state: State::Idle }.key()
}

/// 選取或重新掃描後填一次資料夾頁；回傳「掛在」各選項代表的父節點
pub fn place(window: &AppWindow, gui: &Gui) -> Outcome<Vec<Option<PathBuf>>> {
    let context = gui.context.borrow();
    let snapshot = gui.snapshot.borrow();
    let workspace = context.workspace.load()?;
    let selected = gui.selected.borrow();
    // 按鈕上只寫 App 名稱，設定裡可以是完整路徑
    let folder_app = Path::new(&context.config.open.folder).file_stem().unwrap_or_default().to_string_lossy();
    window.global::<Inspector<'_>>().set_folder_app(folder_app.as_ref().into());
    // 要找的節點可能收合在樹裡
    let lines = tree::lines(&snapshot, &workspace, &[], &BTreeSet::new());
    let Some(line) = lines.iter().find(|line| line.item.key() == *selected) else {
        window.set_place(Place::default());
        return Ok(Vec::new());
    };
    let mut place = Place { title: line.label.as_str().into(), ..Place::default() };
    let path = match &line.item {
        Item::Folder { path, root } => {
            place.kind = "folder".into();
            place.is_root = *root;
            path
        }
        Item::Repository { path } => {
            place.kind = "repository".into();
            place.is_root = workspace.roots.contains(path);
            path
        }
        Item::Worktree { path, .. } => {
            place.kind = "worktree".into();
            path
        }
        Item::Session { .. } | Item::Others => {
            window.set_place(Place::default());
            return Ok(Vec::new());
        }
    };
    place.path = short(&context, path);
    place.full_path = path.to_string_lossy().as_ref().into();
    window.set_place(place);
    Ok(match line.item {
        Item::Worktree { .. } => fill_parents(window, &snapshot, &workspace, path),
        Item::Folder { .. } | Item::Repository { .. } | Item::Session { .. } | Item::Others => Vec::new(),
    })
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
