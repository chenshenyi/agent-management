//! 視窗版面：左右側欄、分頁、搜尋選項、改動與歷史的分區。改了就存起來，下次開啟照舊。

use std::rc::Rc;

use slint::ComponentHandle as _;

use super::{refresh, viewer, with_window};
use crate::gui::addons::tabs::git;
use crate::gui::ui::{AppWindow, Inspector, QueuePick};
use crate::gui::{Gui, addons};
use crate::model::panel::{
    Display, DisplayItem, GitSection, HistoryScope, LEFT_WIDTH, Layout, ListStyle, RIGHT_WIDTH, Side, Tab,
};

/// 版面改了：存起來、補讀剛打開的分頁
pub fn layout_changed(gui: &Gui) {
    with_window(gui, |window, inspector| {
        let layout = Layout {
            left_open: inspector.get_left_open(),
            right_open: inspector.get_right_open(),
            left_width: pixels(inspector.get_left_width(), LEFT_WIDTH),
            right_width: pixels(inspector.get_right_width(), RIGHT_WIDTH),
            // 存使用者選的，不是這個資料夾沒有它時暫時顯示的
            external_tab: Some(gui.addons.tab.wanted.borrow().clone()).filter(|name| !name.is_empty()),
            tabs: gui.addons.tab.choices.borrow().clone(),
            tab_order: Vec::new(),
            groups: gui.addons.tab.groups.borrow().clone(),
            open: gui.addons.tab.open.borrow().clone(),
            weights: gui.addons.tab.weights.borrow().clone(),
            wrap_lines: inspector.get_wrap_lines(),
            queue_collapsed: window.global::<QueuePick<'_>>().get_collapsed(),
            display: Display {
                branch: inspector.get_show_branch(),
                agent: inspector.get_show_agent(),
                mr: inspector.get_show_mr(),
            },
        };
        if let Err(problem) = gui.panel.save_layout(&layout) {
            gui.say(&problem.to_string());
        }
        inspector.set_arranged(inspector.get_arranged().wrapping_add(1));
    });
    viewer::render(gui);
    // 側欄卡片要顯示的資訊可能變了
    gui.refresh();
    refresh(gui);
}

/// 畫面上的長度（可能有小數）變成存檔用的整數像素，限制在範圍內
fn pixels(length: f32, (low, high): (u16, u16)) -> u16 {
    let rounded = format!("{:.0}", length.clamp(f32::from(low), f32::from(high)));
    rounded.parse().unwrap_or(low)
}

pub fn set_sidebar(gui: &Gui, side: Side, open: bool) {
    with_window(gui, |_, inspector| match side {
        Side::Left => inspector.set_left_open(open),
        Side::Right => inspector.set_right_open(open),
    });
    layout_changed(gui);
}

/// 設側欄寬度（超出範圍的夾回來），收合中的順便展開
pub fn set_width(gui: &Gui, side: Side, width: u16) {
    with_window(gui, |_, inspector| match side {
        Side::Left => {
            inspector.set_left_open(true);
            inspector.set_left_width(f32::from(width.clamp(LEFT_WIDTH.0, LEFT_WIDTH.1)));
        }
        Side::Right => {
            inspector.set_right_open(true);
            inspector.set_right_width(f32::from(width.clamp(RIGHT_WIDTH.0, RIGHT_WIDTH.1)));
        }
    });
    layout_changed(gui);
}

pub fn set_tab(gui: &Gui, tab: Tab) {
    addons::tab::choose(gui, tab.feature());
    layout_changed(gui);
}

/// 平行或樹狀記在各個分頁 plugin 那裡
fn set_view(gui: &Gui, tab: &str, view: ListStyle) {
    addons::tab::act_builtin(gui, tab, if view == ListStyle::Tree { "view:tree" } else { "view:list" });
}

pub fn set_search_view(gui: &Gui, view: ListStyle) {
    set_view(gui, "search", view);
}

/// Git 分頁的改動清單
pub fn set_changes_view(gui: &Gui, view: ListStyle) {
    set_view(gui, "git", view);
}

/// 「改動」分頁的檔案
pub fn set_files_view(gui: &Gui, view: ListStyle) {
    set_view(gui, "snapshots", view);
}

/// 歷史列哪些 commit：記在 Git 的 plugin 那裡
pub fn set_history_scope(gui: &Gui, scope: HistoryScope) {
    let scope = match scope {
        HistoryScope::Current => "history:current",
        HistoryScope::All => "history:all",
    };
    addons::tab::act_builtin(gui, "history", scope);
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

/// Git 分頁的區塊展開、收合：記在 Git 分頁 plugin 那裡
pub fn set_section(gui: &Gui, section: GitSection, open: bool) {
    let name = match section {
        GitSection::Conflicts => "conflicts",
        GitSection::Staged => "staged",
        GitSection::Unstaged => "unstaged",
    };
    addons::tab::act_builtin(gui, "git", &format!("{}:{name}", if open { "open" } else { "close" }));
}

/// 開視窗時把上次的版面放回畫面
pub fn restore(window: &AppWindow, gui: &Rc<Gui>) {
    let inspector = window.global::<Inspector<'_>>();
    let layout = gui.panel.layout();
    inspector.set_left_open(layout.left_open);
    inspector.set_right_open(layout.right_open);
    inspector.set_left_width(f32::from(layout.left_width.clamp(LEFT_WIDTH.0, LEFT_WIDTH.1)));
    inspector.set_right_width(f32::from(layout.right_width.clamp(RIGHT_WIDTH.0, RIGHT_WIDTH.1)));
    // 畫面上的分頁等選到資料夾時照它決定（`tab::settle`）
    gui.addons.tab.wanted.replace(layout.external_tab.unwrap_or_else(|| "files".to_owned()));
    gui.addons.tab.choices.replace(layout.tabs);
    let untouched = layout.open.is_empty() && layout.weights.is_empty() && layout.groups.is_empty();
    // 以前 Git 的收合與比例記在它自己那裡
    let (open, weights) =
        if untouched { git::arrangement(&gui.context.borrow().local.state()) } else { (layout.open, layout.weights) };
    gui.addons.tab.groups.replace(layout.groups);
    gui.addons.tab.open.replace(open);
    gui.addons.tab.weights.replace(weights);
    inspector.set_wrap_lines(layout.wrap_lines);
    window.global::<QueuePick<'_>>().set_collapsed(layout.queue_collapsed);
    inspector.set_show_branch(layout.display.branch);
    inspector.set_show_agent(layout.display.agent);
    inspector.set_show_mr(layout.display.mr);
}
