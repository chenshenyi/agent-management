//! 檔案畫面裡的表格：CSV 檔與 `SQLite` 資料庫。讀檔都在背景，一次一頁。

mod draw;
mod edit;
#[cfg(test)]
mod tests;

use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::SystemTime;

use slint::{ComponentHandle as _, SharedString};

use super::super::super::Gui;
use super::super::super::ui::{AppWindow, Sheet};
use super::super::{Load, PAGE_VIEWER, load};
use super::Source;
use crate::actions::Context;
use am_core::locale::tr;
use am_core::problem::Outcome;
use am_table::{Grid, Kind, PAGE, View, csv, database, kind};

pub use edit::{Editing, Removal, leave, remove};

/// 使用者要看什麼；重讀時照舊
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Request {
    /// 資料庫的哪一張表；沒有就是第一張
    pub table: Option<String>,
    pub view: View,
}

/// 讀好的一頁
#[derive(Debug)]
pub struct State {
    file: PathBuf,
    kind: Kind,
    /// 這一頁是照它讀的
    request: Request,
    /// 資料庫有哪些表與檢視表
    tables: Vec<String>,
    grid: Grid,
}

/// 檔案的修改時間與大小；資料庫剛寫的東西可能還在旁邊的 `-wal`
pub type Stamp = [Option<(SystemTime, u64)>; 2];

pub fn stamp(file: &Path) -> Stamp {
    let mut beside = file.as_os_str().to_owned();
    beside.push("-wal");
    [file, Path::new(&beside)].map(|one| {
        let found = fs::metadata(one).ok()?;
        Some((found.modified().ok()?, found.len()))
    })
}

const fn plugin(kind: Kind) -> &'static str {
    match kind {
        Kind::Csv => "csv",
        Kind::Database => "database",
    }
}

fn page(file: &Path, kind: Kind, table: Option<&str>, view: &View) -> Outcome<Grid> {
    let read = |wanted: &View| match (kind, table) {
        (Kind::Csv, _) => csv::read(file, wanted),
        (Kind::Database, Some(table)) => database::read(file, table, wanted),
        // 一張表都沒有
        (Kind::Database, None) => Ok(Grid::default()),
    };
    let found = read(view)?;
    if found.rows.is_empty() && found.total > 0 {
        // 這一頁的列都被刪掉了：退到最後一頁
        let offset = found.total.saturating_sub(1).div_euclid(PAGE).saturating_mul(PAGE);
        return read(&View { offset, ..view.clone() });
    }
    Ok(found)
}

fn look(file: &Path, kind: Kind, mut request: Request) -> Outcome<State> {
    request.view.limit = PAGE;
    let tables: Vec<String> = match kind {
        Kind::Csv => Vec::new(),
        Kind::Database => database::tables(file)?.into_iter().map(|one| one.name).collect(),
    };
    if kind == Kind::Database && request.table.is_none() {
        request.table = tables.first().cloned();
    }
    let grid = page(file, kind, request.table.as_deref(), &request.view)?;
    request.view.offset = grid.offset;
    Ok(State { file: file.to_path_buf(), kind, request, tables, grid })
}

/// 不是表格，或移除了那個 plugin，是 `None`。要看的表或排序的欄位不在了就改看預設的
pub fn read(context: &Context, file: &Path, request: &Request) -> Option<(Kind, Outcome<State>)> {
    let kind = kind(file).filter(|kind| context.enabled(plugin(*kind)))?;
    let found = look(file, kind, request.clone());
    let found =
        if found.is_err() && *request != Request::default() { look(file, kind, Request::default()) } else { found };
    Some((kind, found))
}

fn with_sheet(gui: &Gui, body: impl FnOnce(&Sheet<'_>)) {
    if let Some(window) = gui.window.upgrade() {
        body(&window.global::<Sheet<'_>>());
    }
}

/// 有原始碼可以看的表格（CSV）
pub fn has_source(gui: &Gui) -> bool {
    let state = gui.inspector.borrow();
    state.view.table.is_some() && !state.view.lines.is_empty()
}

/// 內容換了：把表格放上畫面；`tabled` 是有沒有表格，`fresh` 是剛打開
pub fn show(gui: &Gui, tabled: bool, fresh: bool) {
    if fresh {
        with_sheet(gui, |sheet| sheet.set_problem(SharedString::new()));
    }
    if tabled {
        draw::put(gui, fresh);
        edit::find_again(gui);
    } else {
        draw::clear(gui);
    }
}

/// 換一種看法（找、排序、換頁、換表）；看不成就留在原本的樣子並說明
fn turn_to(gui: &Gui, change: impl FnOnce(&mut Request)) {
    if !edit::settle(gui) {
        return;
    }
    let found = {
        let mut state = gui.inspector.borrow_mut();
        let view = &mut state.view;
        change(&mut view.request);
        view.table.as_ref().map(|table| (table.file.clone(), table.kind, view.request.clone()))
    };
    let Some((file, kind, request)) = found else {
        return;
    };
    // 開始時就清：讀好時可能已經有剛才那次存檔失敗的原因
    with_sheet(gui, |sheet| sheet.set_problem(SharedString::new()));
    load(
        gui,
        Load::View,
        move || look(&file, kind, request),
        |done, outcome| match outcome {
            Ok(state) => {
                {
                    let view = &mut done.inspector.borrow_mut().view;
                    view.request = state.request.clone();
                    view.table = Some(state);
                }
                draw::put(done, true);
                edit::find_again(done);
            }
            Err(problem) => {
                {
                    let view = &mut done.inspector.borrow_mut().view;
                    if let Some(table) = &view.table {
                        view.request = table.request.clone();
                    }
                }
                with_sheet(done, |sheet| sheet.set_problem(problem.to_string().into()));
            }
        },
    );
}

fn sort(gui: &Gui, column: usize) {
    let name = gui.inspector.borrow().view.table.as_ref().and_then(|table| table.sort_name(column));
    let Some(name) = name else {
        return;
    };
    turn_to(gui, |request| {
        let view = &mut request.view;
        view.offset = 0;
        if view.sort.as_ref() != Some(&name) {
            view.sort = Some(name);
            view.descending = false;
        } else if view.descending {
            view.sort = None;
            view.descending = false;
        } else {
            view.descending = true;
        }
    });
}

impl State {
    /// 資料庫沒有文字可以改
    pub fn is_database(&self) -> bool {
        self.kind == Kind::Database
    }

    /// 照這一欄排時用的名稱；CSV 有同名的欄位時，後面的用第幾欄
    fn sort_name(&self, column: usize) -> Option<String> {
        let name = &self.grid.columns.get(column)?.name;
        let first = self.grid.columns.iter().position(|one| one.name == *name) == Some(column);
        Some(if first && !name.is_empty() { name.clone() } else { column.saturating_add(1).to_string() })
    }

    /// 這張表的名稱；CSV 沒有
    fn name(&self) -> &str {
        self.request.table.as_deref().unwrap_or_default()
    }
}

/// 命令列指定要看哪一頁；檔案還沒讀好就連同它一起讀
pub fn request(gui: &Gui, table: Option<String>, view: View) {
    let (viewing, loaded, tabled) = {
        let state = gui.inspector.borrow();
        (state.viewing.clone(), state.view.loaded, state.view.table.is_some())
    };
    let Some(source @ Source::File(_)) = viewing.filter(|_| tabled || !loaded) else {
        return gui.warn(tr("Open a CSV file or a database first"));
    };
    with_sheet(gui, |sheet| sheet.set_find(view.find.as_str().into()));
    if table.is_some() {
        edit::deselect(gui);
    }
    let change = move |request: &mut Request| {
        *request = Request { table: table.or_else(|| request.table.take()), view };
    };
    if tabled {
        turn_to(gui, change);
    } else {
        change(&mut gui.inspector.borrow_mut().view.request);
        super::start(gui, source);
    }
}

/// 定時看檔案有沒有被別人改過；正在打字或填新的一列時不動
pub fn follow(gui: &Gui) {
    let file = {
        let state = gui.inspector.borrow();
        let Some(Source::File(file)) = state.viewing.clone() else {
            return;
        };
        file
    };
    let shown = gui.window.upgrade().is_some_and(|window| window.get_page() == PAGE_VIEWER);
    if !shown || edit::busy(gui) || gui.inspector.borrow().view.stamp.is_none() {
        return;
    }
    let now = stamp(&file);
    if gui.inspector.borrow_mut().view.stamp.replace(now) != Some(now) {
        super::reload(gui);
    }
}

/// 移除或加回了 plugin：開著的檔案換成原始碼或表格
pub fn settle_plugins(gui: &Gui) {
    let (viewing, tabled) = {
        let state = gui.inspector.borrow();
        (state.viewing.clone().filter(|_| state.view.loaded), state.view.table.is_some())
    };
    let Some(Source::File(file)) = viewing else {
        return;
    };
    if kind(&file).is_some_and(|kind| gui.enabled(plugin(kind))) != tabled {
        super::reload(gui);
    }
}

pub fn bind(window: &AppWindow, gui: &Rc<Gui>) {
    let sheet = window.global::<Sheet<'_>>();
    let measuring = window.as_weak();
    sheet.on_column_at(move |x| {
        measuring.upgrade().map_or(-1, |shown| draw::column_at(&shown.global::<Sheet<'_>>(), x))
    });
    on!(gui, sheet, on_pick_table, |target, shown, index| {
        let name = usize::try_from(index).ok().and_then(|index| {
            target.inspector.borrow().view.table.as_ref().and_then(|one| one.tables.get(index).cloned())
        });
        shown.global::<Sheet<'_>>().set_find(SharedString::new());
        edit::deselect(&target);
        turn_to(&target, |request| *request = Request { table: name, view: View::default() });
    });
    on!(gui, sheet, on_search, |target, _shown, text| {
        if target.inspector.borrow().view.request.view.find != text.as_str() {
            turn_to(&target, |request| {
                request.view.find = text.to_string();
                request.view.offset = 0;
            });
        }
    });
    on!(gui, sheet, on_sort, |target, _shown, column| sort(&target, usize::try_from(column).unwrap_or_default()));
    on!(gui, sheet, on_turn, |target, _shown, by| {
        turn_to(&target, |request| {
            let offset = &mut request.view.offset;
            *offset = if by < 0 { offset.saturating_sub(PAGE) } else { offset.saturating_add(PAGE) };
        });
    });
    edit::bind(&sheet, gui);
}
