//! 外部 plugin 的右側欄分頁：內容由 plugin 交（輸入框與一串列），主程式畫。點一列、改輸入框就再問一次；
//! plugin 可以請主程式在中間欄打開分頁那個資料夾裡的檔案。

use std::cell::{Cell, RefCell};
use std::fmt::{self, Debug, Formatter};
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use slint::{ComponentHandle as _, ModelRc, SharedString, Timer};

use super::super::main::view::list;
use super::super::ui::{AppWindow, ExternalAction, ExternalRow, ExternalTab, FilterOption, Inspector};
use super::super::{Gui, inspector};
use super::{Done, host, installed, market};
use am_market::external::Extension;
use am_plugin::{Method, Query, Response};

/// 打字停多久才問
const TYPING: Duration = Duration::from_millis(250);

#[derive(Default)]
pub struct State {
    /// 目前畫面上是哪個 plugin、哪個資料夾的內容
    shown: RefCell<Option<(String, PathBuf)>>,
    input: RefCell<String>,
    /// 最後一次送出的請求編號
    generation: Cell<u64>,
    /// 最後一次套用的回答編號：比它舊的回答丟掉，新的都套用（動作的回答不能因為定時重讀又送了一次就被丟掉）
    applied: Cell<u64>,
    typing: Timer,
}

impl Debug for State {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.write_str("State")
    }
}

/// 右側欄上的分頁按鈕：啟用中、貢獻分頁的 plugin
pub fn buttons(gui: &Gui) {
    let Some(window) = gui.window.upgrade() else {
        return;
    };
    let context = gui.context.borrow().clone();
    let config = &context.config;
    let all = installed(gui);
    let found: Vec<ExternalTab> = all
        .iter()
        .filter(|one| one.manifest.contributes.contains(&Extension::Tab) && market::active(&context, &all, one))
        .map(|one| ExternalTab { id: one.manifest.name.as_str().into(), title: one.manifest.title.as_str().into() })
        .collect();
    let page = window.global::<Inspector<'_>>();
    let current = page.get_external_tab();
    // 內建的分頁 plugin（待辦）不在市集裝的清單裡，看有沒有啟用
    let builtin = gui.addons.builtins.get(current.as_str()).is_some();
    // 改動分頁只有選到 session 時才有
    let needs_session = current == "snapshots" && super::super::main::events::selected_session(gui).is_none();
    let alive = if builtin {
        config.enabled(current.as_str()) && !needs_session
    } else {
        found.iter().any(|one| one.id == current)
    };
    let gone = !current.is_empty() && !alive;
    // 取代了目前開著的內建分頁：換成它
    let index = usize::try_from(page.get_tab()).unwrap_or_default();
    let builtin_tab = super::super::main::features::TABS.get(index).copied().unwrap_or_default();
    let replacement = installed(gui)
        .into_iter()
        .find(|one| one.manifest.replaces.as_deref() == Some(builtin_tab) && !config.enabled(builtin_tab))
        .map(|one| one.manifest.name)
        .filter(|name| found.iter().any(|one| one.id == name.as_str()));
    page.set_external_tabs(list(found));
    if gone {
        page.set_external_tab(SharedString::default());
    }
    if current.is_empty()
        && let Some(name) = replacement
    {
        select(gui, &name);
    }
}

/// 切到某個外部分頁
pub fn select(gui: &Gui, name: &str) {
    let Some(window) = gui.window.upgrade() else {
        return;
    };
    let page = window.global::<Inspector<'_>>();
    page.set_right_open(true);
    page.set_external_tab(name.into());
    refresh(gui, None, None);
}

/// 分頁開著時照目前的資料夾重問；`item` 是剛點的那一列，`action` 是列上或底部的動作（`submit` 是 Enter）
pub fn refresh(gui: &Gui, item: Option<String>, action: Option<String>) {
    let Some(window) = gui.window.upgrade() else {
        return;
    };
    let page = window.global::<Inspector<'_>>();
    let name = page.get_external_tab().to_string();
    let directory = gui.inspector.borrow().directory();
    let Some(directory) = directory.filter(|_| !name.is_empty()) else {
        gui.addons.tab.shown.replace(None);
        page.set_external_rows(ModelRc::default());
        return;
    };
    let key = (name.clone(), directory.clone());
    if gui.addons.tab.shown.borrow().as_ref() != Some(&key) {
        // 換了 plugin 或資料夾：舊的內容與輸入先清掉
        gui.addons.tab.shown.replace(Some(key));
        gui.addons.tab.input.borrow_mut().clear();
        page.set_external_input(SharedString::default());
        page.set_external_rows(ModelRc::default());
    }
    let pool = Arc::clone(&gui.addons.pool);
    let context = gui.context.borrow().clone();
    // 內建的（待辦）直接用；其他是市集裝的
    let plugin = if let Some(builtin) = gui.addons.builtins.get(&name) {
        builtin
    } else {
        let Some(found) = installed(gui).into_iter().find(|one| one.manifest.name == name) else {
            return;
        };
        host::external(context, found, Arc::clone(&pool))
    };
    let generation = gui.addons.tab.generation.get().wrapping_add(1);
    gui.addons.tab.generation.set(generation);
    let query = Query {
        directory: Some(directory),
        input: Some(gui.addons.tab.input.borrow().clone()),
        item,
        action,
        session: super::super::main::events::selected_session(gui).map(|one| one.id),
        ..Query::default()
    };
    let sender = gui.addons.results.0.clone();
    drop(thread::spawn(move || {
        let answer = host::call(&plugin, Method::Tab, &query);
        // 接收端關閉代表視窗已經關了
        drop(sender.send(Done::Tab(generation, Box::new(answer))));
        pool.finish(&name);
    }));
}

/// 請求打開的檔案一定要在分頁的資料夾裡
fn inside(directory: &Path, relative: &str) -> Option<PathBuf> {
    let file = fs::canonicalize(directory.join(relative)).ok()?;
    let top = fs::canonicalize(directory).ok()?;
    (file.starts_with(top) && file.is_file()).then_some(file)
}

/// 列的右鍵選單項目：有分組標題的是可以勾的（目前選中的有勾）
fn action(one: am_plugin::Action, grouped: bool) -> ExternalAction {
    let heading = if grouped { one.section } else { String::new() };
    ExternalAction { id: one.id.into(), title: one.title.into(), checked: one.checked, heading: heading.into() }
}

pub fn answered(gui: &Gui, generation: u64, answer: Result<Response, String>) {
    if generation <= gui.addons.tab.applied.get() {
        return;
    }
    gui.addons.tab.applied.set(generation);
    let Some(window) = gui.window.upgrade() else {
        return;
    };
    let page = window.global::<Inspector<'_>>();
    let found = match answer {
        Ok(found) => found,
        Err(problem) => {
            page.set_external_note(problem.into());
            return;
        }
    };
    page.set_external_note(found.message.into());
    page.set_external_placeholder(found.placeholder.into());
    page.set_external_empty(found.lines.join("\n").into());
    let count = found.filters.iter().filter(|one| one.checked).count();
    page.set_external_filter_count(i32::try_from(count).unwrap_or(i32::MAX));
    let mut last = String::new();
    let filters = found.filters.into_iter().map(|one| {
        let heading = if one.section == last { String::new() } else { one.section.clone() };
        last.clone_from(&one.section);
        FilterOption { key: one.id.into(), label: one.title.into(), heading: heading.into(), on: one.checked }
    });
    page.set_external_filters(list(filters.collect()));
    let footer = found.footer.into_iter().map(|one| action(one, false));
    page.set_external_footer(list(footer.collect()));
    let rows = found.rows.into_iter().map(|one| ExternalRow {
        id: one.id.into(),
        text: one.text.into(),
        detail: one.detail.into(),
        depth: i32::try_from(one.depth.min(20)).unwrap_or_default(),
        check: one.checked.map_or(-1, i32::from),
        icon: one.icon.into(),
        spin: one.spin,
        tone: one.tone.into(),
        menu: list(one.menu.into_iter().map(|item| action(item, true)).collect()),
    });
    page.set_external_rows(list(rows.collect()));
    let directory = gui.addons.tab.shown.borrow().as_ref().map(|(_, directory)| directory.clone());
    if let Some(show) = found.show {
        inspector::show_commit_at(gui, show.commit, show.path);
    }
    if let Some(open) = found.open
        && let Some(file) = directory.and_then(|top| inside(&top, &open.path))
    {
        inspector::show_file(gui, &file, open.line);
    }
}

pub fn bind(window: &AppWindow, gui: &Rc<Gui>) {
    let page = window.global::<Inspector<'_>>();
    let picking = Rc::clone(gui);
    page.on_external_pick(move |id| refresh(&picking, Some(id.to_string()), None));
    let acting = Rc::clone(gui);
    page.on_external_act(move |row, action| {
        let row = Some(row.to_string()).filter(|id| !id.is_empty());
        refresh(&acting, row, Some(action.to_string()));
    });
    let submitting = Rc::clone(gui);
    page.on_external_submit(move |text| {
        submitting.addons.tab.typing.stop();
        submitting.addons.tab.input.replace(text.to_string());
        refresh(&submitting, None, Some("submit".to_owned()));
        submitting.addons.tab.input.borrow_mut().clear();
    });
    let choosing = Rc::clone(gui);
    page.on_external_select(move |name| select(&choosing, &name));
    let typing = Rc::clone(gui);
    page.on_external_typed(move |text| {
        typing.addons.tab.input.replace(text.to_string());
        let later = Rc::clone(&typing);
        typing.addons.tab.typing.start(slint::TimerMode::SingleShot, TYPING, move || refresh(&later, None, None));
    });
}
