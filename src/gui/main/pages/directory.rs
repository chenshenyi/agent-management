//! 資料夾、repo、worktree 頁的區塊：正在跑的 session、worktree、底下的 repo、等使用者處理的。
//! 在背景跟著每一次重讀一起算，只用已經讀好的東西，不重新掃描，也不看側欄收合或篩選成什麼樣子。

use std::path::{Path, PathBuf};
use std::rc::Rc;

use slint::{ComponentHandle as _, SharedString};

use super::super::super::Gui;
use super::super::super::inspector;
use super::super::super::ui::{AppWindow, Inspector, ListItem, Overview, Place};
use super::super::events::{self, DIRECTORY_PREFIX};
use super::super::view::{list, short, sync};
use super::label;
use super::waiting::{icon, tone};
use crate::actions::Context;
use crate::actions::config as actions;
use crate::actions::session::attention::{Entry, Open};
use crate::model::session::{Session, State};
use crate::model::workspace::Workspace;
use crate::model::workspace::tree::Snapshot;
use crate::system::clock::clock;
use am_core::locale::tr;
use am_core::problem::Outcome;

/// 一個資料夾的頁面要列的
#[derive(Debug, Default)]
pub struct Page {
    /// 側欄的代號
    pub key: String,
    pub has_sessions: bool,
    pub sessions: Vec<ListItem>,
    pub worktrees: Vec<ListItem>,
    pub repositories: Vec<ListItem>,
    pub yours: Vec<ListItem>,
}

fn key(path: &Path) -> SharedString {
    format!("{DIRECTORY_PREFIX}{}", path.display()).into()
}

const fn state_tone(state: State) -> &'static str {
    match state {
        State::Running | State::WaitingLimit | State::InTerminal => "running",
        State::Asking | State::Planned | State::NeedsApproval | State::Failed => "urgent",
        State::Done => "done",
        State::Interrupted | State::Idle => "",
    }
}

/// 值得列出來的：正在跑，或在等使用者
fn active(session: &Session, state: State, waiting: &[Entry]) -> bool {
    state.working()
        || state == State::InTerminal
        || waiting.iter().any(|one| one.open == Open::Session && one.id == session.id)
}

/// 這一頁管到哪些資料夾：repo 連它的 worktree（放在別的位置），一般資料夾連底下 repo 的 worktree
fn scope(snapshot: &Snapshot, path: &Path) -> Vec<PathBuf> {
    let mut found = vec![path.to_path_buf()];
    for (repository, all) in &snapshot.worktrees {
        if repository.starts_with(path) {
            // 放在別處的才要另外比；本來就在裡面的不加，大的資料夾每個 session 少比很多次
            found.extend(all.iter().filter(|one| !one.path.starts_with(path)).map(|one| one.path.clone()));
        }
    }
    found
}

/// `selected` 是資料夾時算出它的頁面
pub fn collect(
    snapshot: &Snapshot,
    workspace: &Workspace,
    sessions: &[(Session, State)],
    waiting: &[Entry],
    selected: &str,
) -> Option<Page> {
    let path = Path::new(selected.strip_prefix(DIRECTORY_PREFIX)?);
    let scope = scope(snapshot, path);
    let inside = |directory: &Path| scope.iter().any(|one| directory.starts_with(one));
    let elsewhere = |directory: &Path| if directory == path { String::new() } else { label(snapshot, directory) };
    let here: Vec<_> = sessions.iter().filter(|(one, _)| inside(&one.directory)).collect();
    let mut listed: Vec<_> = here.iter().filter(|(one, state)| active(one, *state, waiting)).collect();
    // 急的在前
    listed.sort_by_key(|(one, state)| (state_tone(*state) != "urgent", state_tone(*state) != "running", &one.title));
    let rows = listed.into_iter().map(|(one, state)| ListItem {
        id: events::session_key(&one.id).into(),
        icon: "claude".into(),
        title: one.title.as_str().into(),
        detail: elsewhere(&one.directory).into(),
        status: state.label().into(),
        tone: state_tone(*state).into(),
        ..ListItem::default()
    });
    let yours = waiting.iter().filter(|one| one.open != Open::Session && one.place().is_some_and(&inside));
    let yours = yours.map(|one| ListItem {
        id: one.event.as_str().into(),
        icon: icon(one.kind).into(),
        title: one.title.as_str().into(),
        detail: elsewhere(&one.directory).into(),
        status: one.kind.label().into(),
        tone: tone(one.kind).into(),
        time: one.at.map_or_default(clock).into(),
        ..ListItem::default()
    });
    Some(Page {
        key: selected.to_owned(),
        has_sessions: !here.is_empty(),
        sessions: rows.collect(),
        worktrees: worktrees(snapshot, workspace, sessions, path),
        repositories: repositories(snapshot, path),
        yours: yours.collect(),
    })
}

/// repo 的 worktree（不含主要的那一份）
fn worktrees(snapshot: &Snapshot, workspace: &Workspace, sessions: &[(Session, State)], path: &Path) -> Vec<ListItem> {
    let all = snapshot.worktrees.get(path).map_or_default(Vec::as_slice);
    all.iter()
        .filter(|one| one.path != path)
        .map(|one| {
            let name = one.path.file_name().unwrap_or_default().to_string_lossy();
            let note = workspace.notes.get(&one.path).map(|note| note.text.as_str());
            let branch = (one.branch != name).then_some(one.branch.as_str());
            let detail: Vec<&str> = branch.into_iter().chain(note).filter(|text| !text.is_empty()).collect();
            // 自訂的狀態優先；沒有的話寫裡面的 session 最需要注意的那個
            let running = sessions
                .iter()
                .filter(|(session, _)| session.directory.starts_with(&one.path))
                .map(|(_, state)| *state)
                .filter(|state| !matches!(state_tone(*state), "" | "done"))
                .min_by_key(|state| state_tone(*state) != "urgent");
            let session = || running.map_or(("", ""), |state| (state.label(), state_tone(state)));
            let (status, tone) = workspace.statuses.get(&one.path).map_or_else(session, |status| (status.as_str(), ""));
            ListItem {
                id: key(&one.path),
                icon: "worktree".into(),
                title: name.as_ref().into(),
                detail: detail.join(" · ").into(),
                status: status.into(),
                tone: tone.into(),
                hint: one.path.to_string_lossy().as_ref().into(),
                ..ListItem::default()
            }
        })
        .collect()
}

/// 一般資料夾底下的 repo
fn repositories(snapshot: &Snapshot, path: &Path) -> Vec<ListItem> {
    if snapshot.worktrees.contains_key(path) {
        return Vec::new();
    }
    snapshot
        .worktrees
        .iter()
        .filter(|(repository, _)| repository.starts_with(path))
        .map(|(repository, all)| {
            let main = all.iter().find(|one| &one.path == repository);
            ListItem {
                id: key(repository),
                icon: "repository".into(),
                title: repository.strip_prefix(path).unwrap_or(repository).to_string_lossy().as_ref().into(),
                detail: main.map_or_default(|one| one.branch.as_str().into()),
                hint: repository.to_string_lossy().as_ref().into(),
                ..ListItem::default()
            }
        })
        // 本身是 worktree 的資料夾沒有這一區
        .filter(|row| !row.title.is_empty())
        .collect()
}

/// 選取或重新掃描後填一次資料夾頁；回傳「掛在」各選項代表的父節點
pub fn place(window: &AppWindow, gui: &Gui) -> Outcome<Vec<Option<PathBuf>>> {
    let context = gui.context.borrow();
    let snapshot = gui.snapshot.borrow();
    // 按鈕上只寫 App 名稱，設定裡可以是完整的路徑
    let shown = gui.selected.borrow().strip_prefix(DIRECTORY_PREFIX).map(PathBuf::from);
    let opened_with =
        shown.map_or_else(|| context.config.clone(), |path| actions::config_for(&context, &path)).open.folder;
    let folder_app = Path::new(&opened_with).file_stem().unwrap_or_default().to_string_lossy();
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
    let branch = snapshot.worktrees.values().flatten().find(|one| one.path == path);
    window.set_place(Place {
        kind: kind.into(),
        name: path.file_name().unwrap_or(path.as_os_str()).to_string_lossy().as_ref().into(),
        path: short(&context, path),
        branch: branch.map_or_default(|one| one.branch.as_str().into()),
    });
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
    let mut labels = vec![SharedString::from(tr("Under its own repo"))];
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

/// 放上視窗
pub fn apply(window: &AppWindow, page: Option<Page>) {
    let shown = window.global::<Overview<'_>>();
    let page = page.unwrap_or_default();
    sync(&shown.get_sessions(), page.sessions, PartialEq::eq, |new| shown.set_sessions(new));
    sync(&shown.get_worktrees(), page.worktrees, PartialEq::eq, |new| shown.set_worktrees(new));
    sync(&shown.get_repositories(), page.repositories, PartialEq::eq, |new| shown.set_repositories(new));
    sync(&shown.get_yours(), page.yours, PartialEq::eq, |new| shown.set_yours(new));
    shown.set_has_sessions(page.has_sessions);
    shown.set_key(page.key.into());
}

/// 選到 repo 或 worktree 時在背景讀它跟上游的差距（要跑 `git`，不跟著每秒的重讀）
pub fn load_upstream(gui: &Gui, window: &AppWindow) {
    let place = window.get_place();
    let branch = place.branch.to_string();
    let Ok(path) = events::selected_directory(gui) else {
        return;
    };
    if branch.is_empty() {
        return window.global::<Overview<'_>>().set_upstream(SharedString::new());
    }
    let selected = gui.selected.borrow().clone();
    gui.background(
        move |_: &Context| am_git::tracking(&path).map(|all| all.get(&branch).copied()),
        move |done, outcome| {
            // 等的時候選到別的就不要了
            if let Some(shown) = done.window.upgrade().filter(|_| *done.selected.borrow() == selected) {
                let found = outcome.ok().flatten().map_or_default(am_git::Track::label);
                let overview = shown.global::<Overview<'_>>();
                overview.set_upstream(found.into());
                overview.set_upstream_of(selected.into());
            }
        },
    );
}

pub fn bind(window: &AppWindow, gui: &Rc<Gui>) {
    let shown = window.global::<Overview<'_>>();
    let revealing = Rc::clone(gui);
    shown.on_reveal(move |key| events::reveal(&revealing, &key));
    on!(gui, shown, on_copy_path, |target, _shown| inspector::copy_folder_path(&target));
}
