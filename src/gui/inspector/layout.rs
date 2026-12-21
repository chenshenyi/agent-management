//! 視窗版面：左右側欄、分頁、搜尋選項、改動與歷史的分區。改了就存起來，下次開啟照舊。

use std::rc::Rc;

use slint::{ComponentHandle as _, SharedString};

use super::{refresh, viewer, with_window};
use crate::gui::ui::{AppWindow, Inspector};
use crate::gui::{Gui, addons};
use crate::model::panel::{Display, DisplayItem, GitSection, LEFT_WIDTH, Layout, ListStyle, RIGHT_WIDTH, Side, Tab};

/// 版面改了：存起來、補讀剛打開的分頁
pub fn layout_changed(gui: &Gui) {
    with_window(gui, |_, inspector| {
        let layout = Layout {
            left_open: inspector.get_left_open(),
            right_open: inspector.get_right_open(),
            left_width: pixels(inspector.get_left_width(), LEFT_WIDTH),
            right_width: pixels(inspector.get_right_width(), RIGHT_WIDTH),
            tab: Tab::Files,
            external_tab: Some(inspector.get_external_tab().to_string()).filter(|name| !name.is_empty()),
            wrap_lines: inspector.get_wrap_lines(),
            display: Display {
                branch: inspector.get_show_branch(),
                agent: inspector.get_show_agent(),
                mr: inspector.get_show_mr(),
            },
        };
        if let Err(problem) = gui.panel.save_layout(&layout) {
            gui.say(&problem.to_string());
        }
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

const fn tab_index(tab: Tab) -> i32 {
    match tab {
        Tab::Files => 0,
        Tab::Search => 1,
        Tab::Git => 2,
        Tab::Todo => 3,
        Tab::Snapshots => 4,
    }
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

/// 走通用分頁的內建分頁 plugin
const fn plugin_tab(tab: Tab) -> Option<&'static str> {
    match tab {
        Tab::Todo => Some("todo"),
        Tab::Search => Some("search"),
        Tab::Git => Some("git"),
        Tab::Snapshots => Some("snapshots"),
        Tab::Files => None,
    }
}

pub fn set_tab(gui: &Gui, tab: Tab) {
    // 待辦是內建的分頁 plugin，走通用的分頁
    if let Some(name) = plugin_tab(tab) {
        addons::tab::select(gui, name);
        layout_changed(gui);
        return;
    }
    with_window(gui, |_, inspector| {
        inspector.set_right_open(true);
        inspector.set_external_tab(SharedString::new());
        inspector.set_tab(tab_index(tab));
    });
    layout_changed(gui);
}

/// 搜尋結果平行或樹狀：搜尋是分頁 plugin，條件記在它那裡
pub fn set_search_view(gui: &Gui, view: ListStyle) {
    let name = if view == ListStyle::Tree { "view:tree" } else { "view:list" };
    addons::tab::act_builtin(gui, "search", name);
}

/// 改動清單平行或樹狀：Git 是分頁 plugin，條件記在它那裡
pub fn set_changes_view(gui: &Gui, view: ListStyle) {
    let name = if view == ListStyle::Tree { "view:tree" } else { "view:list" };
    addons::tab::act_builtin(gui, "git", name);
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

/// Git 分頁的區塊展開、收合：記在 Git 分頁 plugin 那裡（上半部整區是衝突、已暫存、改動三個）
pub fn set_section(gui: &Gui, section: GitSection, open: bool) {
    let names: &[&str] = match section {
        GitSection::Changes => &["conflicts", "staged", "unstaged"],
        GitSection::History => &["history"],
        GitSection::Conflicts => &["conflicts"],
        GitSection::Staged => &["staged"],
        GitSection::Unstaged => &["unstaged"],
    };
    for name in names {
        addons::tab::act_builtin(gui, "git", &format!("{}:{name}", if open { "open" } else { "close" }));
    }
}

/// 開視窗時把上次的版面放回畫面
pub fn restore(window: &AppWindow, gui: &Rc<Gui>) {
    let inspector = window.global::<Inspector<'_>>();
    let layout = gui.panel.layout();
    inspector.set_left_open(layout.left_open);
    inspector.set_right_open(layout.right_open);
    inspector.set_left_width(f32::from(layout.left_width.clamp(LEFT_WIDTH.0, LEFT_WIDTH.1)));
    inspector.set_right_width(f32::from(layout.right_width.clamp(RIGHT_WIDTH.0, RIGHT_WIDTH.1)));
    inspector.set_tab(tab_index(layout.tab));
    let external = layout.external_tab.or_else(|| plugin_tab(layout.tab).map(str::to_owned));
    inspector.set_external_tab(external.unwrap_or_default().into());
    inspector.set_wrap_lines(layout.wrap_lines);
    inspector.set_show_branch(layout.display.branch);
    inspector.set_show_agent(layout.display.agent);
    inspector.set_show_mr(layout.display.mr);
}
