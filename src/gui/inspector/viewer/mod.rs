//! 中間欄的檔案畫面：檔案內容或 diff。

pub mod comments;
pub mod picture;

use std::collections::BTreeSet;
use std::fs;
use std::io::Write as _;
use std::mem;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::ptr;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use slint::{ComponentHandle as _, SharedString, StyledText, Timer, TimerMode};

use self::picture::Picture;
use super::super::Gui;
use super::super::highlight::{self, Languages, Palette, Spans};
use super::super::main::view::{list, short, splice};
use super::super::ui::{AppWindow, Inspector, ViewRow};
use super::{Load, PAGE_VIEWER, load, with_window};
use crate::actions::inspect::{self, Target};
use am_core::locale::tr;
use am_core::paths;
use am_core::problem::{Outcome, Problem};
use am_core::trf;
use am_diff::{Kind, Line};
use am_explorer::git::history::Info;

/// 視窗寬度停多久才重排
const RESIZE_SETTLE: Duration = Duration::from_millis(80);

/// 比這大的檔案不在畫面上讀
const SIZE_LIMIT: u64 = 2 * 1024 * 1024;

#[derive(Debug, Clone)]
pub enum Source {
    File(PathBuf),
    /// 路徑相對 repo 根目錄
    Diff {
        path: String,
        staged: bool,
    },
    Commit(String),
    /// 某個 commit 裡單一檔案的改動
    CommitFile {
        hash: String,
        path: String,
    },
}

/// 背景讀好的內容
#[derive(Default)]
struct Loaded {
    lines: Vec<Line>,
    /// 每一行的上色片段
    colors: Vec<Spans>,
    /// 看 commit 時的作者、時間、訊息
    info: Option<Info>,
    picture: Option<Picture>,
}

fn read(source: &Source, target: Option<&Target>, languages: &Languages, scratch: &Path) -> Outcome<Loaded> {
    let picture = if let Source::File(file) = source { picture::read(file, scratch)? } else { None };
    if matches!(picture, Some(Picture::Pixels { .. })) {
        return Ok(Loaded { picture, ..Loaded::default() });
    }
    let (lines, info) = content(source, target)?;
    let path = match source {
        Source::File(file) => file.to_string_lossy().into_owned(),
        Source::Diff { path, .. } | Source::CommitFile { path, .. } => path.clone(),
        Source::Commit(_) => String::new(),
    };
    let colors = languages.lines(&lines, &path);
    Ok(Loaded { lines, colors, info, picture })
}

fn content(source: &Source, target: Option<&Target>) -> Outcome<(Vec<Line>, Option<Info>)> {
    match source {
        Source::File(file) => {
            let size = fs::metadata(file).map_err(|error| Problem::io(tr("read"), file, &error))?.len();
            if size > SIZE_LIMIT {
                return Err(Problem::Refused(tr("The file is too large; open it in an app").to_owned()));
            }
            let bytes = fs::read(file).map_err(|error| Problem::io(tr("read"), file, &error))?;
            Ok((am_diff::contents(&bytes), None))
        }
        Source::Diff { path, staged } => {
            let target = target.ok_or_else(|| Problem::Refused(tr("No folder selected").to_owned()))?;
            Ok((inspect::diff(target, path, *staged)?, None))
        }
        Source::Commit(hash) => {
            let target = target.ok_or_else(|| Problem::Refused(tr("No folder selected").to_owned()))?;
            Ok((inspect::commit_patch(target, hash)?, Some(inspect::commit_info(target, hash)?)))
        }
        Source::CommitFile { hash, path } => {
            let target = target.ok_or_else(|| Problem::Refused(tr("No folder selected").to_owned()))?;
            Ok((inspect::show_file(target, hash, path)?, Some(inspect::commit_info(target, hash)?)))
        }
    }
}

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
}

impl Default for Content {
    fn default() -> Self {
        Self { lines: Vec::new(), colors: Vec::new(), collapsed: BTreeSet::new(), columns: 100, target: 0 }
    }
}

/// 檔案之間的空隙（畫面上是一小段空白，不屬於任何檔案卡片）
fn gap() -> ViewRow {
    ViewRow { kind: 5, ..ViewRow::default() }
}

fn row(line: &Line, spans: &Spans, palette: &Palette, collapsed: &BTreeSet<String>, edge: i32) -> ViewRow {
    let number = |one: Option<usize>| one.map_or_else(SharedString::new, |value| value.to_string().into());
    let colored = highlight::colored(spans);
    let text = line.text.replace('\t', "    ");
    ViewRow {
        colored,
        styled: if colored {
            highlight::styled(&highlight::markup(spans, palette), &text)
        } else {
            StyledText::default()
        },
        edge,
        old: number(line.old),
        // 只看內容時行號放在左欄那一側就好
        new: number(line.new),
        text: text.into(),
        path: if line.kind == Kind::File { line.text.as_str().into() } else { SharedString::new() },
        open: line.kind == Kind::File && !collapsed.contains(&line.text),
        kind: match line.kind {
            Kind::Context => 0,
            Kind::Added => 1,
            Kind::Removed => 2,
            Kind::Note => 3,
            Kind::File => 4,
        },
    }
}

/// 把行排成畫面上的列；`at` 是要標出的行，回傳它變成第幾列
fn cards(
    lines: &[Line],
    colors: &[Spans],
    palette: &Palette,
    collapsed: &BTreeSet<String>,
    boxed: bool,
    at: Option<usize>,
) -> (Vec<ViewRow>, Option<usize>) {
    let mut rows = Vec::with_capacity(lines.len());
    let mut highlight = None;
    for (index, line) in lines.iter().enumerate() {
        let top = boxed && line.kind == Kind::File;
        let bottom = boxed && lines.get(index.saturating_add(1)).is_none_or(|next| next.kind == Kind::File);
        if top && index > 0 {
            rows.push(gap());
        }
        if at == Some(index) {
            highlight = Some(rows.len());
        }
        let spans = colors.get(index).cloned().unwrap_or_default();
        rows.push(row(line, &spans, palette, collapsed, i32::from(top) + 2 * i32::from(bottom)));
    }
    (rows, highlight)
}

/// 顯示中的每一列（收合、折行之後）的上色片段
fn row_colors(content: &Content, shown: &[&Line], wrapped: &[Line]) -> Vec<Spans> {
    let mut all = content.lines.iter().zip(&content.colors);
    let originals: Vec<(&[(String, am_highlight::Kind)], usize)> = shown
        .iter()
        .map(|&line| {
            let spans = all.find(|(one, _)| ptr::eq(*one, line)).map_or(&[][..], |(_, spans)| spans);
            (spans, line.text.replace('\t', "    ").chars().count())
        })
        .collect();
    let widths: Vec<usize> = wrapped.iter().map(|one| one.text.replace('\t', "    ").chars().count()).collect();
    highlight::split(&originals, &widths)
}

/// 照目前的寬度與收合狀態重排顯示（折行、收合的檔案），標出要找的那一行
pub fn render(gui: &Gui) {
    // 顏色取現在的（換了主題要跟著換）
    let palette = current_languages(gui).palette.clone();
    with_window(gui, |window, inspector| {
        let state = gui.inspector.borrow();
        let content = &state.view;
        let shown = am_diff::visible(&content.lines, &content.collapsed);
        let wrapped = if inspector.get_wrap_lines() {
            am_diff::wrap(&shown, content.columns)
        } else {
            shown.iter().map(|&line| line.clone()).collect()
        };
        let columns = wrapped.iter().map(|one| one.text.chars().count()).max().unwrap_or_default();
        inspector.set_view_columns(i32::try_from(columns).unwrap_or(i32::MAX));
        let files = content.lines.iter().filter(|one| one.kind == Kind::File).count();
        inspector.set_view_files(i32::try_from(files).unwrap_or_default());
        // 折行之後列數和行號不再一樣：高亮與捲動用「第幾列」
        let wanted = usize::try_from(content.target).ok().filter(|&number| number > 0);
        let at = wanted.and_then(|number| wrapped.iter().position(|one| one.new == Some(number)));
        // 有檔案標頭時每個檔案是一張卡片：標頭是上緣、最後一行是下緣，檔案之間插一段空隙
        let colors = row_colors(content, &shown, &wrapped);
        let (rows, highlight) = cards(&wrapped, &colors, &palette, &content.collapsed, files > 0, at);
        let (viewing, target) = (state.viewing.as_ref(), state.target.as_ref());
        let (rows, highlight) =
            comments::decorate(window, &state.comments, content, viewing, target, (rows, highlight));
        inspector.set_view_highlight(highlight.map_or(0, |index| i32::try_from(index.saturating_add(1)).unwrap_or(0)));
        splice(&inspector.get_view_lines(), rows, |model| inspector.set_view_lines(model));
    });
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

/// 內容讀好了：放上畫面；看 commit 時一併填作者、時間、訊息
fn show_loaded(gui: &Gui, Loaded { lines, colors, info, picture }: Loaded) {
    let empty = lines.is_empty() && picture.is_none();
    let viewing = gui.inspector.borrow().viewing.clone();
    {
        let mut state = gui.inspector.borrow_mut();
        state.view.lines = lines;
        state.view.colors = colors;
    }
    if single(gui) {
        collapse_to(gui, None);
    }
    with_window(gui, |_, inspector| {
        inspector.set_view_commit(info.is_some());
        if let Some(info) = &info {
            inspector.set_view_short(info.hash.get(..8).unwrap_or(&info.hash).into());
            inspector.set_view_hash(info.hash.as_str().into());
            inspector.set_view_author(format!("{} <{}>", info.author, info.email).into());
            inspector.set_view_date(info.date.as_str().into());
            inspector.set_view_message(info.message.as_str().into());
            if matches!(viewing, Some(Source::Commit(_))) {
                inspector.set_view_title(info.message.lines().next().unwrap_or("commit").into());
            }
        }
        let note = picture.map(|one| picture::show(inspector, one));
        inspector
            .set_view_note(note.unwrap_or_else(|| if empty { tr("No content").into() } else { SharedString::new() }));
    });
    render(gui);
    with_window(gui, |_, inspector| inspector.set_view_loaded(inspector.get_view_loaded().wrapping_add(1)));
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
        Source::Commit(_) => SharedString::from("commit"),
        Source::CommitFile { path, .. } => SharedString::from(path.as_str()),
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
        Source::Commit(hash) => SharedString::from(hash.as_str()),
        Source::CommitFile { path, .. } => SharedString::from(path.as_str()),
    };
    let openable = !matches!(source, Source::Commit(_) | Source::CommitFile { .. });
    let is_diff = !matches!(source, Source::File(_));
    let target = gui.inspector.borrow().target.clone();
    {
        let mut state = gui.inspector.borrow_mut();
        state.viewing = Some(source.clone());
        state.view.lines.clear();
        state.view.collapsed.clear();
        state.view.target = line;
    }
    with_window(gui, |window, inspector| {
        inspector.set_view_title(title);
        inspector.set_view_path(whole);
        inspector.set_view_note(tr("Loading…").into());
        inspector.set_view_lines(list(Vec::new()));
        inspector.set_view_highlight(0);
        inspector.set_view_openable(openable);
        inspector.set_view_commit(false);
        inspector.set_view_diff(is_diff);
        picture::clear(inspector);
        window.set_page(PAGE_VIEWER);
    });
    comments::reload(gui);
    let languages = current_languages(gui);
    let scratch = picture::scratch(&gui.context.borrow().local);
    load(
        gui,
        Load::View,
        move || read(&source, target.as_ref(), &languages, &scratch),
        move |done, outcome| match outcome {
            Ok(loaded) => show_loaded(done, loaded),
            Err(problem) => {
                with_window(done, |_, inspector| inspector.set_view_note(problem.to_string().into()));
            }
        },
    );
}

/// 放進剪貼簿（`pbcopy`）
pub fn copy(gui: &Gui, text: &str) {
    let outcome =
        paths::command("pbcopy").env("LANG", "en_US.UTF-8").stdin(Stdio::piped()).spawn().and_then(|mut child| {
            if let Some(mut stdin) = child.stdin.take() {
                stdin.write_all(text.as_bytes())?;
            }
            child.wait()
        });
    if !outcome.is_ok_and(|status| status.success()) {
        gui.say(tr("Could not copy"));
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
        Some(Source::Commit(_) | Source::CommitFile { .. }) => {
            gui.inspector.borrow().target.as_ref().map(|one| one.directory.clone())
        }
        None => None,
    };
    if let Some(file) = file {
        let outcome = inspect::open_file(&gui.context.borrow(), &file);
        with_window(gui, |_, inspector| {
            inspector.set_view_note(outcome.err().map_or_default(|problem| problem.to_string()).into());
        });
    }
}

pub fn bind(window: &AppWindow, gui: &Rc<Gui>) {
    comments::bind(window, gui);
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
        if changed && wrapping {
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
    inspector.on_single_changed(move || {
        if single(&switching) {
            collapse_to(&switching, None);
        } else {
            switching.inspector.borrow_mut().view.collapsed.clear();
        }
        render(&switching);
    });
    let close_view = Rc::clone(gui);
    inspector.on_close_view(move || {
        with_window(&close_view, |shown, page| {
            shown.set_page(0);
            picture::clear(page);
        });
    });
}

/// 暫存或 commit 之後，開著的 diff 重讀
pub fn reload(gui: &Gui) {
    let viewing = gui.inspector.borrow().viewing.clone();
    let shown = gui.window.upgrade().is_some_and(|window| window.get_page() == PAGE_VIEWER);
    if shown && let Some(source @ Source::Diff { .. }) = viewing {
        open(gui, source, 0);
    }
}
