//! 右側欄與中間欄的檔案畫面。讀資料都在背景，只套用最新一次要求的結果。

pub mod folder;
mod layout;
mod past;
pub use past::History;
pub use past::reload as reload_past;
mod viewer;

use crate::actions::web::{pages, terminals};
use crate::actions::worktree::device;
use crate::model::workspace::tree::{PAGE_PREFIX, TERMINAL_PREFIX};
use std::fs;
use std::mem;
use std::path::{Path, PathBuf};
use std::rc::{Rc, Weak};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::{Duration, Instant};

use slint::{ComponentHandle as _, Timer, TimerMode};

use super::main::events;

use super::Gui;
use super::addons;
use super::ui::{AppWindow, Inspector};
use crate::actions::Context;
use crate::actions::inspect::Target;
use crate::model::review::Version;
use am_forge::Forge;
use am_plugin::JobLog;
pub use folder::{copy_folder_path, open_folder, open_terminal};
pub use layout::{
    layout_changed, set_changes_view, set_display, set_files_view, set_history_scope, set_search_view, set_section,
    set_sidebar, set_split, set_tab, set_width, set_wrap,
};
pub use viewer::comments::{fold as fold_comments, show_in as show_comment};
pub use viewer::copy as copy_text;
pub use viewer::edit::{act as edit_file, open as open_to_edit};
#[cfg(test)]
pub use viewer::example_log;
pub use viewer::picture::show_source;
pub use viewer::render as render_view;
pub use viewer::set_blame;
pub use viewer::set_single;
pub use viewer::table::{Removal, remove as remove_from_sheet, request as show_table, settle_plugins as settle_tables};
pub use viewer::task::{follow as follow_task, show as show_task};
pub use viewer::thread::show as show_thread;

/// 看得到的分頁多久重讀一次（讀得慢時拉長）
const REFRESH: Duration = Duration::from_secs(3);
/// 右側欄開著時多久重查一次 remote 在哪一家
const HOSTS: Duration = Duration::from_secs(10);
const PAGE_VIEWER: i32 = 2;
/// 等背景看資料夾時多久收一次結果
const DELIVERY: Duration = Duration::from_millis(5);

/// 同一類只套用最新一次要求的結果
#[derive(Debug, Clone, Copy)]
enum Load {
    View,
    Past,
    Hosts,
    Devices,
    /// 選到的資料夾在哪個 repo
    Target,
    /// 開著的檔案每一行是誰改的
    Blame,
    /// 開著的 commit 是在哪一問做的
    Trace,
    /// 要改的檔案的全文
    Edit,
}

type Apply = Box<dyn FnOnce(&Gui) + Send>;
type Loaded = (Load, u64, Apply);

pub struct State {
    target: Option<Target>,
    viewing: Option<viewer::Source>,
    view: viewer::Content,
    comments: viewer::comments::State,
    edits: viewer::edit::State,
    /// 目前選的 session
    session: Option<String>,
    generations: [u64; 8],
    /// 剛選到，還在背景看它在哪個 repo（`target.top` 還不能用）
    resolving: bool,
    /// 等上面那件事時收結果：等定時工作的話，每次換選取都會慢上一拍
    delivery: Timer,
    /// 檔案樹或 git 狀態正在讀
    started: Instant,
    /// 上次查 remote
    looked: Instant,
    channel: (Sender<Loaded>, Receiver<Loaded>),
}

impl State {
    pub const fn resolving(&self) -> bool {
        self.resolving
    }

    /// 右側欄目前看的資料夾
    pub fn directory(&self) -> Option<PathBuf> {
        self.target.as_ref().map(|one| one.directory.clone())
    }

    /// 它所在的 repo 的根目錄；不在 git repo 裡是 `None`
    pub fn top(&self) -> Option<PathBuf> {
        self.target.as_ref().and_then(|one| one.top.clone())
    }
}

impl Default for State {
    fn default() -> Self {
        Self {
            target: None,
            viewing: None,
            view: viewer::Content::default(),
            comments: viewer::comments::State::default(),
            edits: viewer::edit::State::default(),
            session: None,
            generations: [0; 8],
            resolving: false,
            delivery: Timer::default(),
            started: Instant::now(),
            looked: Instant::now(),
            channel: mpsc::channel(),
        }
    }
}

const fn slot(generations: &mut [u64; 8], load: Load) -> &mut u64 {
    let [view, past, hosts, devices, target, blame, edit, trace] = generations;
    match load {
        Load::View => view,
        Load::Past => past,
        Load::Hosts => hosts,
        Load::Devices => devices,
        Load::Target => target,
        Load::Blame => blame,
        Load::Edit => edit,
        Load::Trace => trace,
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

/// 選到的資料夾在不在 git repo 裡；還在背景看的話等它看完
pub fn in_repository(gui: &Gui) -> bool {
    if gui.inspector.borrow().resolving() {
        follow_selection(gui, true);
    }
    gui.inspector.borrow().top().is_some()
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
    let external = inspector.get_external_tab();
    // 內建的分頁跟著定時重讀（agent 隨時會改檔案、加待辦；太慢的會自己拉長間隔）；搜尋分頁自己邊找邊更新；
    // 外部的分頁在切換資料夾、點擊與打字時才更新
    if external != "search" && gui.addons.is_builtin(external.as_str()) {
        addons::tab::poll(gui);
    }
}

/// 在背景查這個 repo 的 remote 在哪幾家，查好更新分頁
pub fn load_hosts(gui: &Gui, top: PathBuf) {
    gui.inspector.borrow_mut().looked = Instant::now();
    load(
        gui,
        Load::Hosts,
        move || (am_forge::hosts(&top), top),
        |done, (hosts, top)| addons::tab::found_hosts(done, &top, hosts),
    );
}

/// 這個資料夾是不是手機 App 的專案、電腦有沒有工具
pub fn load_devices(gui: &Gui, directory: PathBuf) {
    let context = gui.context.borrow().clone();
    load(
        gui,
        Load::Devices,
        move || (device::usable(&context, &directory), directory),
        |done, (platforms, directory)| addons::tab::found_devices(done, &directory, platforms),
    );
}

/// 語言換了：中間欄與過去的對話重填（右側欄的分頁由 `addons` 重問）
pub fn relabel(gui: &Gui) {
    render_view(gui);
    if gui.enabled("past") {
        past::reload(gui);
    }
}

/// 套用背景的結果，過期的丟掉
pub fn receive(gui: &Gui) {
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
}

/// 定時：套用背景結果，需要時重讀
pub fn tick(gui: &Gui) {
    receive(gui);
    let due = gui.inspector.borrow().started.elapsed() >= REFRESH;
    if due {
        gui.inspector.borrow_mut().started = Instant::now();
        refresh(gui);
        // 命令列也會加、標成解決
        viewer::comments::reload(gui);
        viewer::table::follow(gui);
        viewer::follow_blame(gui);
        viewer::follow_log(gui);
        addons::tab::follow_reviews(gui);
        let open = gui.window.upgrade().is_some_and(|window| window.global::<Inspector<'_>>().get_right_open());
        if open && gui.inspector.borrow().looked.elapsed() >= HOSTS {
            addons::tab::look_up(gui, true);
        }
    }
}

/// 選到的東西代表哪個資料夾
pub fn selected_directory(gui: &Gui) -> Option<PathBuf> {
    let selected = gui.selected.borrow();
    if let Some(path) = selected.strip_prefix("dir:") {
        return Some(PathBuf::from(path));
    }
    if let Some(id) = selected.strip_prefix(PAGE_PREFIX) {
        return pages::get(&gui.context.borrow(), id).ok().map(|page| page.directory);
    }
    if let Some(id) = selected.strip_prefix(TERMINAL_PREFIX) {
        return terminals::get(&gui.context.borrow(), id).ok().map(|one| one.directory);
    }
    let id = selected.strip_prefix("session:")?;
    gui.context.borrow().store.get(id).ok().flatten().map(|session| session.directory)
}

/// 選到的 session；回傳有沒有換
fn follow_session(gui: &Gui) -> bool {
    let id = events::selected_session(gui).map(|one| one.id);
    let mut state = gui.inspector.borrow_mut();
    let changed = state.session != id;
    state.session = id;
    changed
}

/// 照選到的地方換分頁，再重讀開著的那一個
fn follow_tab(gui: &Gui) {
    if !addons::tab::settle(gui) {
        addons::tab::refresh(gui, None, None);
    }
}

/// 選取換了：換了資料夾就整個重來。在哪個 repo 要跑 git，在背景看；`now` 是後面馬上要用，等它看完
pub fn follow_selection(gui: &Gui, now: bool) {
    let switched = follow_session(gui);
    let directory = selected_directory(gui).and_then(|path| fs::canonicalize(path).ok());
    if gui.inspector.borrow().directory() != directory {
        leave(gui, directory.as_deref());
    } else if switched {
        follow_tab(gui);
    }
    let resolve = move || directory.and_then(|path| Target::open(&path).ok());
    if now {
        // 還在背景看的那一個不算了
        next(gui, Load::Target);
        return resolved(gui, resolve());
    }
    load(gui, Load::Target, resolve, resolved);
    let me = Weak::clone(&gui.me);
    gui.inspector.borrow().delivery.start(TimerMode::Repeated, DELIVERY, move || {
        if let Some(strong) = me.upgrade() {
            receive(&strong);
        }
    });
}

/// 離開上一個資料夾：它的內容與還沒回來的結果都不要了
fn leave(gui: &Gui, directory: Option<&Path>) {
    {
        let mut state = gui.inspector.borrow_mut();
        for generation in &mut state.generations {
            *generation = generation.wrapping_add(1);
        }
        state.target = directory.map(|one| Target { directory: one.to_path_buf(), top: None });
        state.resolving = true;
    }
    let root = directory.map(|one| super::main::view::short(&gui.context.borrow(), one));
    with_window(gui, |_, inspector| inspector.set_root(root.unwrap_or_default()));
    past::clear(gui);
    addons::tab::leave(gui);
}

/// 知道選到的資料夾在哪個 repo 了；跟原本的一樣就不動
fn resolved(gui: &Gui, target: Option<Target>) {
    {
        let mut state = gui.inspector.borrow_mut();
        state.delivery.stop();
        if !mem::take(&mut state.resolving) && state.target == target {
            return;
        }
        state.target = target;
    }
    if gui.enabled("past") {
        past::reload(gui);
    }
    viewer::update_blame(gui);
    addons::tab::look_up(gui, false);
    follow_tab(gui);
    refresh(gui);
}

/// 在中間欄看一個 CI 工作的 log
pub fn show_log(gui: &Gui, log: JobLog) {
    let forge = if log.gitlab { Forge::GitLab } else { Forge::GitHub };
    viewer::open(gui, viewer::Source::Log { repository: log.repository, forge, job: log.job }, 0);
}

pub fn show_commit(gui: &Gui, hash: String) {
    viewer::open(gui, viewer::Source::Commit { hash, version: None }, 0);
}

pub fn show_file(gui: &Gui, path: &Path, line: u32) {
    let line = i32::try_from(line).unwrap_or_default();
    viewer::open(gui, viewer::Source::File(path.to_path_buf()), line);
}

/// 在中間欄看一個 commit（`path` 不空是其中一個檔案的改動）；`version` 是它代表的 MR
pub fn show_commit_at(gui: &Gui, hash: String, path: String, version: Option<Version>) {
    let source = if path.is_empty() {
        viewer::Source::Commit { hash, version }
    } else {
        viewer::Source::CommitFile { hash, path, version }
    };
    viewer::open(gui, source, 0);
}

/// 這個 repo 裡有沒有 agent 正在背景執行（取代前提醒用）
pub fn changes_running(context: &Context, target: &Target) -> bool {
    target.top.as_ref().is_some_and(|top| context.working(top, None))
}

/// 開著的檔案畫面指到被動過的路徑時：改名就跟過去，刪掉就關掉
pub fn follow_moved(gui: &Gui, base: &Path, old: &str, new: Option<&str>) {
    viewer::edit::moved(gui, &base.join(old), new.map(|one| base.join(one)).as_deref());
    let viewing = gui.inspector.borrow().viewing.clone();
    let Some(viewer::Source::File(file)) = viewing else {
        return;
    };
    let Ok(rest) = file.strip_prefix(base.join(old)) else {
        return;
    };
    match new {
        // 空的 rest 不能接上去，否則路徑尾巴會多一個 `/`
        Some(new) => {
            let moved = if rest.as_os_str().is_empty() { base.join(new) } else { base.join(new).join(rest) };
            viewer::open(gui, viewer::Source::File(moved), 0);
        }
        None => with_window(gui, |window, _| window.set_page(0)),
    }
}

/// 檔案在磁碟上被改了：中間欄正在看的檔案重讀
pub fn reload_view(gui: &Gui) {
    viewer::reload(gui);
}

/// 在中間欄看工作目錄裡一個檔案的改動
pub fn show_diff(gui: &Gui, path: String, staged: bool) {
    viewer::open(gui, viewer::Source::Diff { path, staged }, 0);
}

pub fn bind(window: &AppWindow, gui: &Rc<Gui>) {
    let inspector = window.global::<Inspector<'_>>();
    layout::restore(window, gui);

    let arranging = Rc::clone(gui);
    inspector.on_layout_changed(move || layout_changed(&arranging));
    past::bind(window, gui);
    viewer::bind(window, gui);
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::sync::mpsc;

    use super::{Load, Target, follow_selection, load, resolved};
    use crate::gui::flow_tests::Stage;

    /// 換選取換得比 git 快：先選的晚回來，不能蓋掉後選的
    #[test]
    fn a_late_answer_does_not_replace_the_newer_selection() {
        let stage = Stage::new();
        let (first, second) = (stage.repository("first"), stage.repository("second"));
        let (release, wait) = mpsc::channel::<()>();
        let work = move || {
            wait.recv().unwrap();
            Target::open(&first).ok()
        };
        load(&stage.gui, Load::Target, work, resolved);
        stage.gui.selected.replace(format!("dir:{}", second.display()));
        follow_selection(&stage.gui, false);
        // 資料夾馬上就換，只有「在哪個 repo」晚一點
        assert_eq!(stage.gui.inspector.borrow().directory().as_deref(), Some(&*second));
        assert!(stage.gui.inspector.borrow().resolving());
        stage.wait("the newer one", |stage| !stage.gui.inspector.borrow().resolving());
        release.send(()).unwrap();
        stage.pump_for_a_moment();
        assert_eq!(stage.gui.inspector.borrow().top().as_deref(), Some(&*second));
    }

    #[test]
    fn the_same_folder_is_looked_at_again_when_it_becomes_a_repository() {
        let stage = Stage::new();
        let folder = stage.folder("plain");
        stage.gui.select_now(&format!("dir:{}", folder.display()));
        assert_eq!(stage.gui.inspector.borrow().top(), None);
        assert!(!stage.gui.inspector.borrow().resolving());
        fs::rename(stage.repository("other").join(".git"), folder.join(".git")).unwrap();
        follow_selection(&stage.gui, false);
        stage.wait("the repository", |stage| stage.gui.inspector.borrow().top().is_some());
    }
}
