//! 右側欄與中間欄的檔案畫面。讀資料都在背景，只套用最新一次要求的結果。

mod layout;
mod past;
pub mod selection;
mod tabs;
mod viewer;

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::{Duration, Instant};

use slint::{ComponentHandle as _, SharedString};

use super::main::events;

use super::Gui;
use super::addons;
use super::main::features;
use super::ui::{AppWindow, Inspector};
use crate::actions::inspect::Target;
use am_explorer::git::changes::Change;
use am_explorer::git::history::{Commit, FileChange};
pub use layout::{
    layout_changed, set_changes_view, set_display, set_search_view, set_section, set_sidebar, set_split, set_tab,
    set_width, set_wrap,
};
pub use past::forget as forget_past;
pub use tabs::files::{copy_folder_path, open_folder, open_terminal};
pub use tabs::ops;
use tabs::{changes, files, history, search};
pub use viewer::render as render_view;

/// 看得到的分頁多久重讀一次（讀得慢時拉長）
const REFRESH: Duration = Duration::from_secs(3);
const IDLE_FACTOR: u32 = 4;
const PAGE_VIEWER: i32 = 2;

/// 同一類只套用最新一次要求的結果
#[derive(Debug, Clone, Copy)]
enum Load {
    Files,
    Search,
    Git,
    View,
    Message,
    Past,
    CommitFiles,
}

type Apply = Box<dyn FnOnce(&Gui) + Send>;
type Loaded = (Load, u64, Apply);

pub struct State {
    target: Option<Target>,
    expanded: BTreeSet<String>,
    viewing: Option<viewer::Source>,
    view: viewer::Content,
    /// 最後一次讀到的 commit 歷史與展開的那一個（動到的檔案）
    commits: Vec<Commit>,
    open_commit: Option<String>,
    commit_files: Vec<FileChange>,
    /// 選到的 session 每一回合的改動（新的在前）

    /// 目前選的 session
    session: Option<String>,
    found: search::Found,
    selected: selection::Selected,
    /// 最後一次讀到的改動
    changes: Vec<Change>,
    /// 樹狀顯示時收合中的資料夾
    closed_folders: BTreeSet<String>,
    /// 歷史列幾筆
    history_limit: usize,
    generations: [u64; 7],
    /// 檔案樹或 git 狀態正在讀
    reading: bool,
    started: Instant,
    spent: Duration,
    cancel: Arc<AtomicBool>,
    channel: (Sender<Loaded>, Receiver<Loaded>),
}

impl State {
    /// 右側欄目前看的資料夾
    pub fn directory(&self) -> Option<PathBuf> {
        self.target.as_ref().map(|one| one.directory.clone())
    }
}

impl Default for State {
    fn default() -> Self {
        Self {
            target: None,
            expanded: BTreeSet::new(),
            viewing: None,
            view: viewer::Content::default(),
            commits: Vec::new(),
            open_commit: None,
            commit_files: Vec::new(),
            session: None,
            found: search::Found::default(),
            selected: selection::Selected::default(),
            changes: Vec::new(),
            closed_folders: BTreeSet::new(),
            history_limit: history::PAGE,
            generations: [0; 7],
            reading: false,
            started: Instant::now(),
            spent: Duration::ZERO,
            cancel: Arc::default(),
            channel: mpsc::channel(),
        }
    }
}

const fn slot(generations: &mut [u64; 7], load: Load) -> &mut u64 {
    let [files, search, git, view, message, past, commit_files] = generations;
    match load {
        Load::Files => files,
        Load::Search => search,
        Load::Git => git,
        Load::View => view,
        Load::Message => message,
        Load::Past => past,
        Load::CommitFiles => commit_files,
    }
}

/// 開一個新的世代，舊的結果回來時丟掉
fn next(gui: &Gui, load: Load) -> (u64, Sender<Loaded>) {
    let mut state = gui.inspector.borrow_mut();
    let generation = slot(&mut state.generations, load);
    *generation = generation.wrapping_add(1);
    let generation = *generation;
    (generation, state.channel.0.clone())
}

fn load<T: Send + 'static>(
    gui: &Gui,
    kind: Load,
    work: impl FnOnce() -> T + Send + 'static,
    apply: impl FnOnce(&Gui, T) + Send + 'static,
) {
    let (generation, sender) = next(gui, kind);
    drop(thread::spawn(move || {
        let outcome = work();
        // 接收端關閉代表視窗已經關了
        drop(sender.send((kind, generation, Box::new(move |done: &Gui| apply(done, outcome)))));
    }));
}

fn with_window(gui: &Gui, body: impl FnOnce(&AppWindow, &Inspector<'_>)) {
    if let Some(window) = gui.window.upgrade() {
        body(&window, &window.global::<Inspector<'_>>());
    }
}

/// 重讀看得到的分頁
pub fn refresh(gui: &Gui) {
    let Some(window) = gui.window.upgrade() else {
        return;
    };
    let inspector = window.global::<Inspector<'_>>();
    if !inspector.get_right_open() || gui.inspector.borrow().target.is_none() {
        return;
    }
    // 外部分頁不跟著定時重讀：內容在切換資料夾、點擊與打字時更新；內建的待辦分頁很便宜，跟著讀（agent 隨時會加）
    let external = inspector.get_external_tab();
    if !external.is_empty() {
        if external == "todo" {
            addons::tab::refresh(gui, None, None);
        }
        return;
    }
    let tab = inspector.get_tab();
    let plugin = usize::try_from(tab).ok().and_then(|index| features::TABS.get(index));
    if plugin.is_some_and(|id| !gui.enabled(id)) {
        return;
    }
    if tab == 0 {
        files::load_tree(gui);
    } else if tab == 2 {
        changes::load_status(gui);
    }
}

/// 定時：套用背景結果，需要時重讀
pub fn tick(gui: &Gui) {
    loop {
        let received = gui.inspector.borrow().channel.1.try_recv();
        let Ok((kind, generation, apply)) = received else {
            break;
        };
        let current = *slot(&mut gui.inspector.borrow_mut().generations, kind);
        if current == generation {
            apply(gui);
        }
    }
    let due = {
        let state = gui.inspector.borrow();
        !state.reading && state.started.elapsed() >= REFRESH.max(state.spent.saturating_mul(IDLE_FACTOR))
    };
    if due {
        refresh(gui);
    }
}

fn started_reading(gui: &Gui) {
    let mut state = gui.inspector.borrow_mut();
    state.reading = true;
    state.started = Instant::now();
}

fn finished_reading(gui: &Gui) {
    let mut state = gui.inspector.borrow_mut();
    state.reading = false;
    state.spent = state.started.elapsed();
}

/// 選到的東西代表哪個資料夾
fn selected_directory(gui: &Gui) -> Option<PathBuf> {
    let selected = gui.selected.borrow();
    if let Some(path) = selected.strip_prefix("dir:") {
        return Some(PathBuf::from(path));
    }
    let id = selected.strip_prefix("session:")?;
    gui.context.borrow().store.get(id).ok().flatten().map(|session| session.directory)
}

/// 選到的是不是 session（「改動」分頁只有 session 有）；換了 session 或選到不是 session 的，改動分頁跟著換
fn follow_session(gui: &Gui) {
    let id = events::selected_session(gui).map(|one| one.id);
    let changed = gui.inspector.borrow().session != id;
    with_window(gui, |_, inspector| {
        inspector.set_session(id.is_some());
        if id.is_none() && inspector.get_external_tab() == "snapshots" {
            inspector.set_external_tab(SharedString::new());
        }
    });
    if changed {
        gui.inspector.borrow_mut().session = id;
        addons::tab::refresh(gui, None, None);
    }
}

/// 選取換了資料夾就整個重來
pub fn follow_selection(gui: &Gui) {
    follow_session(gui);
    let target = selected_directory(gui).and_then(|path| Target::open(&path).ok());
    if gui.inspector.borrow().target == target {
        return;
    }
    {
        let mut state = gui.inspector.borrow_mut();
        state.cancel.store(true, Ordering::Relaxed);
        state.expanded.clear();
        state.closed_folders.clear();
        state.selected = selection::Selected::default();
        state.open_commit = None;
        state.commit_files.clear();
        state.history_limit = history::PAGE;
        state.reading = false;
        for generation in &mut state.generations {
            *generation = generation.wrapping_add(1);
        }
        state.target.clone_from(&target);
    }
    with_window(gui, |_, inspector| {
        let root = target.as_ref().map(|one| super::main::view::short(&gui.context.borrow(), &one.directory));
        inspector.set_root(root.unwrap_or_default());
        let full = target.as_ref().map(|one| one.directory.to_string_lossy().as_ref().into());
        inspector.set_root_full(full.unwrap_or_default());
        inspector.set_repository(target.as_ref().is_some_and(|one| one.top.is_some()));
    });
    files::clear(gui);
    search::clear(gui);
    changes::clear(gui);
    history::clear(gui);
    past::clear(gui);
    if gui.enabled("past") {
        past::reload(gui);
    }
    addons::tab::refresh(gui, None, None);
    refresh(gui);
}

pub fn show_commit(gui: &Gui, hash: String) {
    viewer::open(gui, viewer::Source::Commit(hash), 0);
}

pub fn show_file(gui: &Gui, path: &Path, line: u32) {
    let line = i32::try_from(line).unwrap_or_default();
    viewer::open(gui, viewer::Source::File(path.to_path_buf()), line);
}

/// 在中間欄看一個 commit（`path` 不空是其中一個檔案的改動），選到的列上底色
pub fn show_commit_at(gui: &Gui, hash: String, path: String) {
    selection::select(gui, |selected| {
        selected.commit.clone_from(&hash);
        selected.commit_file.clone_from(&path);
    });
    let source = if path.is_empty() { viewer::Source::Commit(hash) } else { viewer::Source::CommitFile { hash, path } };
    viewer::open(gui, source, 0);
}

pub fn show_diff(gui: &Gui, path: String, staged: bool) {
    viewer::open(gui, viewer::Source::Diff { path, staged }, 0);
}

pub fn bind(window: &AppWindow, gui: &Rc<Gui>) {
    let inspector = window.global::<Inspector<'_>>();
    layout::restore(window, gui);

    let arranging = Rc::clone(gui);
    inspector.on_layout_changed(move || layout_changed(&arranging));
    let reloading = Rc::clone(gui);
    inspector.on_refresh(move || {
        refresh(&reloading);
        past::reload(&reloading);
    });
    files::bind(window, gui);
    let acting = Rc::clone(gui);
    inspector.on_file_action(move |path, directory, action| ops::menu(&acting, &path, directory, &action));
    search::bind(window, gui);
    changes::bind(window, gui);
    history::bind(window, gui);
    past::bind(window, gui);
    viewer::bind(window, gui);
}
