//! 把樹與 session 狀態轉成視窗要顯示的資料。

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use slint::{ComponentHandle as _, Model as _, ModelRc, SharedString, VecModel};

use super::super::Gui;
use super::super::ui::{AppWindow, Detail, Inspector, Place};
use super::cards::{self, Chips};
use super::events::DIRECTORY_PREFIX;
use crate::actions::Context;
use crate::model::session::report::Delivery;
use crate::model::session::{Session, State};
use crate::model::session::{claude, transcripts};
use crate::model::workspace::tree::{self, Item, Line, Snapshot};
use crate::model::workspace::{Workspace, arrange};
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

fn bullets(items: &[String]) -> SharedString {
    items.iter().map(|item| format!("• {item}")).collect::<Vec<_>>().join("\n").into()
}

fn detail(shown: Shown) -> Detail {
    let Shown { session, state, delivery, previous, log, last_reply, model, effort } = shown;
    let mut detail = Detail {
        id: session.id.as_str().into(),
        title: session.title.as_str().into(),
        last_reply: last_reply.chars().take(REPLY_CHARS).collect::<String>().into(),
        state: state.label().into(),
        model: if model.is_empty() { "預設".into() } else { model.into() },
        effort: if effort.is_empty() { "預設".into() } else { effort.into() },
        running: state == State::Running,
        in_terminal: state == State::InTerminal,
        ..Detail::default()
    };
    // 這一次沒有合格回報就說明原因，下面接上一次的
    let report = match delivery {
        Some(Delivery { report: Some(report), .. }) => Some(report),
        other => {
            let problem = other.map(|one| [one.problem, one.raw].into_iter().flatten().collect::<Vec<_>>());
            detail.notice = problem.map_or_else(|| log.clone(), |parts| parts.join("\n\n")).into();
            let earlier = previous.and_then(|one| one.report);
            detail.previous = earlier.is_some();
            earlier
        }
    };
    if state == State::NeedsApproval {
        detail.notice = log.into();
    }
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
    pub(super) lines: Vec<Line>,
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
    /// 下一次啟動會用的模型與 effort（session 自己選的，沒有就照設定）；空的是照 Claude Code 自己的
    model: String,
    effort: String,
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
        let log = match state {
            State::Failed => context.store.log_tail(&session.id),
            State::NeedsApproval => context.store.approval_notice(&session.id),
            State::Running
            | State::InTerminal
            | State::Done
            | State::NeedsInput
            | State::Blocked
            | State::NoReport
            | State::Interrupted
            | State::Idle => String::new(),
        };
        let config = claude::config_directory(&context.local.home);
        let last_reply = transcripts::last_reply_of(&config, &session.id).unwrap_or_default();
        let chosen = claude::for_session(&context.config.claude, &session);
        let model = chosen.model.unwrap_or_default();
        Some(Shown { session, state, delivery, previous, log, last_reply, model, effort: chosen.effort })
    } else {
        None
    };
    Ok(Frame { lines, roots: workspace.roots, selected, detail })
}

/// 把算好的結果放上視窗。不碰表單，輸入到一半不會被重設
pub fn apply(window: &AppWindow, frame: Frame, chips: &Chips<'_>) {
    let rows = cards::build(&frame.lines, &frame.roots, &frame.selected, chips);
    // 內容沒變就不換掉清單，捲動位置才不會每秒跳回去
    let current = window.get_rows();
    if current.row_count() != rows.len() || current.iter().zip(&rows).any(|(old, new)| !cards::same(&old, new)) {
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
    let inspector = window.global::<Inspector<'_>>();
    inspector.set_folder_app(folder_app.as_ref().into());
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
