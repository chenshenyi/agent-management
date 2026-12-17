//! 右側欄與中間欄的檔案畫面。讀資料都在背景，只套用最新一次要求的結果。

mod changes;
mod files;
mod history;
pub mod ops;
mod past;
mod search;
pub mod selection;
mod todo;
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

use super::Gui;
use super::ui::{AppWindow, Inspector};
use crate::actions::inspect::Target;
use crate::model::inspect::git::changes::Change;
use crate::model::inspect::git::history::{Commit, FileChange};
use crate::model::panel::{Display, DisplayItem, GitSection, Layout, ListStyle, SPLIT, SearchOptions, Side, Tab};
pub use files::open_folder;
pub use past::forget as forget_past;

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
    Todo,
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
    found: search::Found,
    selected: selection::Selected,
    /// 最後一次讀到的改動
    changes: Vec<Change>,
    /// 樹狀顯示時收合中的資料夾
    closed_folders: BTreeSet<String>,
    /// 歷史列幾筆
    history_limit: usize,
    generations: [u64; 8],
    /// 檔案樹或 git 狀態正在讀
    reading: bool,
    started: Instant,
    spent: Duration,
    cancel: Arc<AtomicBool>,
    channel: (Sender<Loaded>, Receiver<Loaded>),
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
            found: search::Found::default(),
            selected: selection::Selected::default(),
            changes: Vec::new(),
            closed_folders: BTreeSet::new(),
            history_limit: history::PAGE,
            generations: [0; 8],
            reading: false,
            started: Instant::now(),
            spent: Duration::ZERO,
            cancel: Arc::default(),
            channel: mpsc::channel(),
        }
    }
}

const fn slot(generations: &mut [u64; 8], load: Load) -> &mut u64 {
    let [files, search, git, view, message, past, todo, commit_files] = generations;
    match load {
        Load::Files => files,
        Load::Search => search,
        Load::Git => git,
        Load::View => view,
        Load::Message => message,
        Load::Past => past,
        Load::Todo => todo,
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
    let tab = inspector.get_tab();
    if tab == 0 {
        files::load_tree(gui);
    } else if tab == 2 {
        changes::load_status(gui);
    } else if tab == 3 {
        todo::reload(gui);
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

/// 選取換了資料夾就整個重來
pub fn follow_selection(gui: &Gui) {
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
    todo::clear(gui);
    past::reload(gui);
    refresh(gui);
}

/// 版面改了：存起來、補讀剛打開的分頁
fn layout_changed(gui: &Gui) {
    with_window(gui, |_, inspector| {
        let tab = match inspector.get_tab() {
            1 => Tab::Search,
            2 => Tab::Git,
            3 => Tab::Todo,
            _ => Tab::Files,
        };
        let layout = Layout {
            left_open: inspector.get_left_open(),
            right_open: inspector.get_right_open(),
            tab,
            search: SearchOptions {
                regex: inspector.get_regex(),
                case_sensitive: inspector.get_case_sensitive(),
                include: inspector.get_include().into(),
                exclude: inspector.get_exclude().into(),
            },
            search_view: if inspector.get_tree_results() { ListStyle::Tree } else { ListStyle::List },
            wrap_lines: inspector.get_wrap_lines(),
            display: Display {
                branch: inspector.get_show_branch(),
                agent: inspector.get_show_agent(),
                mr: inspector.get_show_mr(),
            },
            changes_view: if inspector.get_tree_changes() { ListStyle::Tree } else { ListStyle::List },
            git_split: u8::try_from(inspector.get_git_split()).unwrap_or(SPLIT.0),
            git_collapsed: [
                (GitSection::Changes, inspector.get_changes_open()),
                (GitSection::History, inspector.get_history_open()),
                (GitSection::Conflicts, inspector.get_conflicts_open()),
                (GitSection::Staged, inspector.get_staged_open()),
                (GitSection::Unstaged, inspector.get_unstaged_open()),
            ]
            .into_iter()
            .filter_map(|(section, open)| (!open).then_some(section))
            .collect(),
        };
        if let Err(problem) = gui.panel.save_layout(&layout) {
            gui.say(&problem.to_string());
        }
    });
    search::show(gui);
    changes::show_rows(gui);
    history::redraw(gui);
    viewer::render(gui);
    // 側欄卡片要顯示的資訊可能變了
    gui.refresh();
    refresh(gui);
}

const fn tab_index(tab: Tab) -> i32 {
    match tab {
        Tab::Files => 0,
        Tab::Search => 1,
        Tab::Git => 2,
        Tab::Todo => 3,
    }
}

pub fn set_sidebar(gui: &Gui, side: Side, open: bool) {
    with_window(gui, |_, inspector| match side {
        Side::Left => inspector.set_left_open(open),
        Side::Right => inspector.set_right_open(open),
    });
    layout_changed(gui);
}

pub fn set_tab(gui: &Gui, tab: Tab) {
    with_window(gui, |_, inspector| {
        inspector.set_right_open(true);
        inspector.set_tab(tab_index(tab));
    });
    layout_changed(gui);
}

pub fn set_search_view(gui: &Gui, view: ListStyle) {
    with_window(gui, |_, inspector| inspector.set_tree_results(view == ListStyle::Tree));
    layout_changed(gui);
}

pub fn set_changes_view(gui: &Gui, view: ListStyle) {
    with_window(gui, |_, inspector| inspector.set_tree_changes(view == ListStyle::Tree));
    layout_changed(gui);
}

pub fn set_wrap(gui: &Gui, on: bool) {
    with_window(gui, |_, inspector| inspector.set_wrap_lines(on));
    layout_changed(gui);
}

pub fn set_display(gui: &Gui, item: DisplayItem, show: bool) {
    with_window(gui, |_, inspector| match item {
        DisplayItem::Branch => inspector.set_show_branch(show),
        DisplayItem::Agent => inspector.set_show_agent(show),
        DisplayItem::Mr => inspector.set_show_mr(show),
    });
    layout_changed(gui);
}

pub fn set_section(gui: &Gui, section: GitSection, open: bool) {
    with_window(gui, |_, inspector| match section {
        GitSection::Changes => inspector.set_changes_open(open),
        GitSection::History => inspector.set_history_open(open),
        GitSection::Conflicts => inspector.set_conflicts_open(open),
        GitSection::Staged => inspector.set_staged_open(open),
        GitSection::Unstaged => inspector.set_unstaged_open(open),
    });
    layout_changed(gui);
}

pub fn set_split(gui: &Gui, percent: u8) {
    with_window(gui, |_, inspector| inspector.set_git_split(i32::from(percent.clamp(SPLIT.0, SPLIT.1))));
    layout_changed(gui);
}

pub fn show_commit(gui: &Gui, hash: String) {
    viewer::open(gui, viewer::Source::Commit(hash), 0);
}

pub fn show_file(gui: &Gui, path: &Path, line: u32) {
    let line = i32::try_from(line).unwrap_or_default();
    viewer::open(gui, viewer::Source::File(path.to_path_buf()), line);
}

pub fn show_diff(gui: &Gui, path: String, staged: bool) {
    viewer::open(gui, viewer::Source::Diff { path, staged }, 0);
}

pub fn bind(window: &AppWindow, gui: &Rc<Gui>) {
    let inspector = window.global::<Inspector<'_>>();
    let layout = gui.panel.layout();
    inspector.set_left_open(layout.left_open);
    inspector.set_right_open(layout.right_open);
    inspector.set_tab(tab_index(layout.tab));
    let search = layout.search;
    inspector.set_regex(search.regex);
    inspector.set_case_sensitive(search.case_sensitive);
    inspector.set_advanced(!search.include.is_empty() || !search.exclude.is_empty());
    inspector.set_include(SharedString::from(search.include));
    inspector.set_exclude(SharedString::from(search.exclude));
    inspector.set_tree_results(layout.search_view == ListStyle::Tree);
    inspector.set_tree_changes(layout.changes_view == ListStyle::Tree);
    inspector.set_wrap_lines(layout.wrap_lines);
    inspector.set_show_branch(layout.display.branch);
    inspector.set_show_agent(layout.display.agent);
    inspector.set_show_mr(layout.display.mr);
    inspector.set_git_split(i32::from(layout.git_split.clamp(SPLIT.0, SPLIT.1)));
    inspector.set_changes_open(!layout.git_collapsed.contains(&GitSection::Changes));
    inspector.set_history_open(!layout.git_collapsed.contains(&GitSection::History));
    inspector.set_conflicts_open(!layout.git_collapsed.contains(&GitSection::Conflicts));
    inspector.set_staged_open(!layout.git_collapsed.contains(&GitSection::Staged));
    inspector.set_unstaged_open(!layout.git_collapsed.contains(&GitSection::Unstaged));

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
    todo::bind(window, gui);
    viewer::bind(window, gui);
}
