//! 中間欄的檔案畫面：檔案內容或 diff。

mod blame;
mod code;
pub mod comments;
mod draw;
pub mod edit;
mod find;
mod hunks;
pub mod picture;
mod preview;
mod source;
pub mod table;
pub mod task;
pub mod thread;

use std::collections::BTreeSet;
use std::mem;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use slint::{ComponentHandle as _, SharedString, Timer, TimerMode};

pub use self::blame::{follow as follow_blame, set as set_blame, update as update_blame};
pub use self::draw::render;
pub use self::source::Source;
use self::source::{Loaded, read};
use super::super::Gui;
use super::super::highlight::{Languages, Spans};
use super::super::main::view::{list, short};
use super::super::ui::{AppWindow, Inspector, Thread as ThreadPage};
use super::{Load, PAGE_VIEWER, load, with_window};
use crate::actions::inspect;
use crate::actions::session::open;
use am_core::locale::tr;
use am_core::problem::Outcome;
use am_core::{trf, trn};
use am_diff::{Kind, Line};
use am_explorer::git::history::Info;

/// 視窗寬度停多久才重排
const RESIZE_SETTLE: Duration = Duration::from_millis(80);

/// 中間欄現在顯示的內容與怎麼排：重排（折行、收合）不必重讀
#[derive(Debug)]
pub struct Content {
    lines: Vec<Line>,
    /// 跟 `lines` 一一對應的上色片段
    colors: Vec<Spans>,
    /// 收合中的檔案（commit 裡每個檔案有標頭）
    collapsed: BTreeSet<String>,
    /// 一行放得下幾欄（由視窗寬度算出）
    columns: usize,
    /// 要標出並捲到的檔案行號（0 是沒有）
    target: i32,
    /// 看的是還在跑的背景任務，要定時重讀
    live: bool,
    /// 讀好過了；還沒讀好時重讀等於重新打開
    loaded: bool,
    /// 排版好的 markdown；不是 markdown 檔就沒有
    preview: Option<preview::Preview>,
    /// CSV 或資料庫的表格；別的檔案沒有
    table: Option<table::State>,
    /// 表格要看哪一頁
    request: table::Request,
    sheet: table::Editing,
    /// 讀之前表格檔案的樣子；不是表格就沒有
    stamp: Option<table::Stamp>,
    blame: blame::Found,
    /// 工作目錄的 diff 每一段的原文：按「暫存這一段」時拿來確認檔案沒有再改過
    hunks: Vec<Vec<u8>>,
}

impl Default for Content {
    fn default() -> Self {
        Self {
            lines: Vec::new(),
            colors: Vec::new(),
            collapsed: BTreeSet::new(),
            columns: 100,
            target: 0,
            live: false,
            loaded: false,
            preview: None,
            table: None,
            request: table::Request::default(),
            sheet: table::Editing::default(),
            stamp: None,
            blame: blame::Found::default(),
            hunks: Vec::new(),
        }
    }
}

/// 「一次只看一個檔案」：只展開 `keep`（沒指定就第一個），其他都收合
fn collapse_to(gui: &Gui, keep: Option<&str>) {
    let mut state = gui.inspector.borrow_mut();
    let files: Vec<String> =
        state.view.lines.iter().filter(|one| one.kind == Kind::File).map(|one| one.text.clone()).collect();
    let keep = keep.map(str::to_owned).or_else(|| files.first().cloned());
    state.view.collapsed = files.into_iter().filter(|file| Some(file) != keep.as_ref()).collect();
}

fn single(gui: &Gui) -> bool {
    let mut on = false;
    with_window(gui, |_, inspector| on = inspector.get_view_single());
    on
}

/// 一次只看一個檔案（收起其他的），或全部接著排
pub fn set_single(gui: &Gui, on: bool) {
    with_window(gui, |_, inspector| inspector.set_view_single(on));
    if on {
        collapse_to(gui, None);
    } else {
        gui.inspector.borrow_mut().view.collapsed.clear();
    }
    render(gui);
}

/// 兩端比較改了多少
fn summary((count, added, removed): (usize, u32, u32)) -> SharedString {
    trn!(count = count, "{count} file, +{added} −{removed}" | "{count} files, +{added} −{removed}", added, removed)
        .into()
}

/// 看 commit 時的代號、作者、時間、訊息。`compared` 是兩端比較的合成 commit：這幾樣都不是真的，只寫兩端的名稱
fn show_info(inspector: &Inspector<'_>, info: Option<&Info>, compared: bool, viewing: Option<&Source>) {
    inspector.set_view_commit(info.is_some() && !compared);
    let Some(info) = info else {
        return;
    };
    let subject = info.message.lines().next().unwrap_or("commit");
    if compared {
        inspector.set_view_title(subject.into());
        inspector.set_view_path(SharedString::new());
        return;
    }
    // MR 的那個 commit 是本機合成的：寫 MR 的號碼與它真正的 head，不寫只有這台電腦有的 hash
    let version = viewing.and_then(Source::version);
    let hash = version.map_or(&info.hash, |one| &one.head);
    let short = hash.get(..8).unwrap_or(hash);
    inspector
        .set_view_short(version.map_or_else(|| short.to_owned(), |one| format!("{} {short}", one.reference())).into());
    inspector.set_view_hash(hash.as_str().into());
    inspector.set_view_author(if version.is_some() {
        info.author.as_str().into()
    } else {
        format!("{} <{}>", info.author, info.email).into()
    });
    inspector.set_view_date(info.date.as_str().into());
    inspector.set_view_message(info.message.as_str().into());
    if matches!(viewing, Some(Source::Commit { .. })) {
        inspector.set_view_title(subject.into());
    }
}

/// 內容讀好了：放上畫面；看 commit 時一併填作者、時間、訊息。`fresh` 是剛打開，要捲到指定的行；
/// 重讀時捲動位置與收合的檔案照舊
fn show_loaded(
    gui: &Gui,
    Loaded { lines, colors, info, picture, task, preview, table, stamp, problem, hunks, compared }: Loaded,
    fresh: bool,
) {
    if let Some(shown) = task {
        return task::put(gui, lines, shown);
    }
    edit::loaded(gui, picture.as_ref(), table.as_ref());
    let empty = lines.is_empty() && picture.is_none() && table.is_none();
    let tabled = table.is_some();
    let (previewed, long) = (preview.is_some() && !empty, preview.as_ref().is_some_and(|one| one.long));
    let viewing = gui.inspector.borrow().viewing.clone();
    {
        let mut state = gui.inspector.borrow_mut();
        // 內容沒變的重讀留著原本的追溯，欄位才不會閃一下
        if state.view.lines != lines {
            state.view.blame = blame::Found::default();
        }
        state.view.lines = lines;
        state.view.colors = colors;
        state.view.loaded = true;
        state.view.preview = preview;
        state.view.table = table;
        state.view.stamp = stamp;
        state.view.hunks = hunks;
    }
    if fresh && single(gui) {
        collapse_to(gui, None);
    }
    with_window(gui, |_, inspector| {
        show_info(inspector, info.as_ref(), compared.is_some(), viewing.as_ref());
        if picture.is_none() {
            picture::clear(inspector);
        }
        inspector.set_view_preview(previewed);
        if fresh && previewed && long {
            inspector.set_view_source(true);
        }
        let note = picture
            .map(|one| picture::show(inspector, one))
            .or_else(|| problem.map(Into::into))
            .or_else(|| compared.map(summary));
        inspector
            .set_view_note(note.unwrap_or_else(|| if empty { tr("No content").into() } else { SharedString::new() }));
    });
    render(gui);
    table::show(gui, tabled, fresh);
    blame::loaded(gui);
    with_window(gui, |_, page| page.set_view_loaded(page.get_view_loaded().wrapping_add(i32::from(fresh))));
}

/// 在背景讀 `source`
fn fetch(gui: &Gui, source: Source, then: impl FnOnce(&Gui, Outcome<Loaded>) + Send + 'static) {
    let target = gui.inspector.borrow().target.clone();
    let request = gui.inspector.borrow().view.request.clone();
    let (languages, context) = (current_languages(gui), gui.context.borrow().clone());
    load(gui, Load::View, move || read(&source, target.as_ref(), &languages, &context, &request), then);
}

/// 啟用中的語言與現在的顏色（視窗不在了就是空的）
fn current_languages(gui: &Gui) -> Arc<Languages> {
    gui.window.upgrade().map_or_default(|window| gui.languages.current(&gui.context.borrow(), &window))
}

/// 畫面上面的標題
fn title(gui: &Gui, source: &Source) -> SharedString {
    let directory = gui.inspector.borrow().target.as_ref().map(|one| one.directory.clone());
    match source {
        // 目前資料夾裡的檔案只寫相對路徑；完整路徑用旁邊的圖示拷貝
        Source::File(file) => directory.as_deref().and_then(|top| file.strip_prefix(top).ok()).map_or_else(
            || short(&gui.context.borrow(), file),
            |relative| SharedString::from(relative.to_string_lossy().as_ref()),
        ),
        Source::Diff { path, staged } => trf!(
            "{path} ({staged})",
            path,
            staged = if *staged { tr("staged changes") } else { tr("unstaged changes") }
        )
        .into(),
        // commit 的 hash 在上面的標籤裡，標題不重複；commit 讀好後標題換成訊息的第一行
        Source::Commit { .. } => SharedString::from("commit"),
        Source::CommitFile { path, .. } => SharedString::from(path.as_str()),
        // 讀好後換成它的說明
        Source::Task { .. } => SharedString::new(),
        Source::Thread(thread) => {
            let place = thread.comment.place();
            if place.is_empty() { tr("Comment").into() } else { place.into() }
        }
    }
}

/// 在中間欄打開；`line` 是要捲到的行（0 是不捲）
pub fn open(gui: &Gui, source: Source, line: i32) {
    let title = title(gui, &source);
    let top = gui.inspector.borrow().target.as_ref().and_then(|one| one.top.clone());
    let whole = match &source {
        Source::File(file) => file.to_string_lossy().as_ref().into(),
        Source::Diff { path, .. } => {
            top.map_or_else(|| path.clone(), |top| top.join(path).to_string_lossy().into_owned()).into()
        }
        Source::Commit { hash, .. } => SharedString::from(hash.as_str()),
        Source::CommitFile { path, .. } => SharedString::from(path.as_str()),
        Source::Task { .. } => SharedString::new(),
        Source::Thread(thread) => SharedString::from(thread.comment.url.as_str()),
    };
    let is_thread = matches!(source, Source::Thread(_));
    let is_task = matches!(source, Source::Task { .. });
    table::leave(gui);
    edit::leave(gui);
    let openable = matches!(source, Source::File(_) | Source::Diff { .. });
    let is_diff = !is_task && !is_thread && !matches!(source, Source::File(_));
    {
        let mut state = gui.inspector.borrow_mut();
        state.viewing = Some(source.clone());
        state.view.lines.clear();
        state.view.collapsed.clear();
        state.view.target = line;
        state.view.live = false;
        state.view.preview = None;
        state.view.loaded = false;
        state.view.table = None;
        state.view.request = table::Request::default();
        state.view.sheet = table::Editing::default();
        state.view.stamp = None;
        state.view.hunks.clear();
    }
    hunks::opened(gui, &source);
    table::show(gui, false, true);
    blame::forget(gui);
    with_window(gui, |window, inspector| {
        inspector.set_view_title(title);
        inspector.set_view_path(whole);
        inspector.set_view_note(if is_thread { "" } else { tr("Loading…") }.into());
        window.global::<ThreadPage<'_>>().set_shown(is_thread);
        inspector.set_view_lines(list(Vec::new()));
        inspector.set_view_highlight(0);
        inspector.set_view_openable(openable);
        inspector.set_view_commit(false);
        inspector.set_view_diff(is_diff);
        inspector.set_view_tail(is_task);
        inspector.set_view_pinned(true);
        inspector.set_view_preview(false);
        // 指定了行就是要看那一行的原始碼
        inspector.set_view_source(line > 0);
        picture::clear(inspector);
        window.set_page(PAGE_VIEWER);
    });
    comments::reload(gui);
    edit::opened(gui);
    // 留言的內容已經在手上
    if !is_thread {
        start(gui, source);
    }
}

/// 第一次讀剛打開的內容
fn start(gui: &Gui, source: Source) {
    fetch(gui, source, |done, outcome| match outcome {
        Ok(loaded) => show_loaded(done, loaded, true),
        Err(problem) => {
            // 開不起來：上一個檔案的追溯欄與開關收掉
            blame::update(done);
            with_window(done, |_, inspector| inspector.set_view_note(problem.to_string().into()));
        }
    });
}

/// 放進剪貼簿
pub fn copy(gui: &Gui, text: &str) {
    if let Err(problem) = open::copy(text) {
        gui.say(&problem.to_string());
    }
}

fn open_external(gui: &Gui) {
    let file = match &gui.inspector.borrow().viewing {
        Some(Source::File(file)) => Some(file.clone()),
        Some(Source::Diff { path, .. }) => {
            let state = gui.inspector.borrow();
            state.target.as_ref().and_then(|one| one.top.as_ref()).map(|top| top.join(path))
        }
        // commit 不是單一檔案，開整個資料夾
        Some(Source::Commit { .. } | Source::CommitFile { .. }) => {
            gui.inspector.borrow().target.as_ref().map(|one| one.directory.clone())
        }
        Some(Source::Task { .. } | Source::Thread(_)) | None => None,
    };
    if let Some(file) = file {
        let outcome = inspect::open_file(&gui.context.borrow(), &file);
        with_window(gui, |_, inspector| {
            inspector.set_view_note(outcome.err().map_or_default(|problem| problem.to_string()).into());
        });
    }
}

pub fn bind(window: &AppWindow, gui: &Rc<Gui>) {
    blame::bind(window, gui);
    hunks::bind(window, gui);
    edit::bind(window, gui);
    comments::bind(window, gui);
    task::bind(window, gui);
    thread::bind(window, gui);
    preview::bind(window, gui);
    table::bind(window, gui);
    let inspector = window.global::<Inspector<'_>>();
    let viewing = Rc::clone(gui);
    inspector.on_open_external(move || open_external(&viewing));
    let resized = Rc::clone(gui);
    // 拖視窗邊緣時一路在變寬度：停下來才重排（折行要重算）；不折行時寬度與排版無關
    let settling = Timer::default();
    inspector.on_view_resized(move |columns| {
        let columns = usize::try_from(columns).unwrap_or_default().max(20);
        let changed = {
            let mut state = resized.inspector.borrow_mut();
            mem::replace(&mut state.view.columns, columns) != columns
        };
        let wrapping = resized.window.upgrade().is_some_and(|shown| shown.global::<Inspector<'_>>().get_wrap_lines());
        // diff 的段落標頭照寬度截斷（讓出暫存鈕），不折行時也要重排
        let diff = matches!(resized.inspector.borrow().viewing, Some(Source::Diff { .. }));
        if changed && (wrapping || diff) {
            let later = Rc::clone(&resized);
            settling.start(TimerMode::SingleShot, RESIZE_SETTLE, move || render(&later));
        }
    });
    let copying = Rc::clone(gui);
    inspector.on_copy_text(move |text| copy(&copying, &text));
    let toggling = Rc::clone(gui);
    inspector.on_toggle_view_file(move |path| {
        let opening = toggling.inspector.borrow().view.collapsed.contains(path.as_str());
        if opening && single(&toggling) {
            collapse_to(&toggling, Some(path.as_str()));
        } else {
            let mut state = toggling.inspector.borrow_mut();
            if !state.view.collapsed.remove(path.as_str()) {
                state.view.collapsed.insert(path.to_string());
            }
        }
        render(&toggling);
    });
    let switching = Rc::clone(gui);
    inspector.on_single_changed(move || set_single(&switching, single(&switching)));
    let close_view = Rc::clone(gui);
    inspector.on_close_view(move || {
        table::leave(&close_view);
        edit::leave(&close_view);
        with_window(&close_view, |shown, page| {
            shown.set_page(0);
            picture::clear(page);
        });
    });
}

/// 磁碟上的檔案或暫存的東西變了：開著的檔案或 diff 重讀，停在原本的地方
pub fn reload(gui: &Gui) {
    let (viewing, loaded, line) = {
        let state = gui.inspector.borrow();
        (state.viewing.clone(), state.view.loaded, state.view.target)
    };
    let shown = gui.window.upgrade().is_some_and(|window| window.get_page() == PAGE_VIEWER);
    let Some(source @ (Source::File(_) | Source::Diff { .. })) = viewing.filter(|_| shown) else {
        return;
    };
    if !loaded {
        return open(gui, source, line);
    }
    fetch(gui, source, |done, outcome| match outcome {
        Ok(fresh) => show_loaded(done, fresh, false),
        Err(problem) => {
            // 例如檔案被刪了：不留著已經不在的內容
            {
                let view = &mut done.inspector.borrow_mut().view;
                view.lines.clear();
                view.colors.clear();
                view.preview = None;
                view.table = None;
                view.loaded = false;
            }
            table::show(done, false, false);
            blame::update(done);
            with_window(done, |_, inspector| {
                inspector.set_view_preview(false);
                picture::clear(inspector);
                inspector.set_view_note(problem.to_string().into());
            });
            render(done);
        }
    });
}
