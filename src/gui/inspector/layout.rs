//! 視窗版面：左右側欄、分頁、搜尋選項、改動與歷史的分區。改了就存起來，下次開啟照舊。

use std::rc::Rc;

use slint::{ComponentHandle as _, SharedString};

use super::{
    refresh,
    tabs::{changes, history, search},
    viewer, with_window,
};
use crate::gui::ui::{AppWindow, Inspector};
use crate::gui::{Gui, addons};
use crate::model::panel::{
    Display, DisplayItem, GitSection, LEFT_WIDTH, Layout, ListStyle, RIGHT_WIDTH, SPLIT, SearchOptions, Side, Tab,
};

/// 版面改了：存起來、補讀剛打開的分頁
pub fn layout_changed(gui: &Gui) {
    with_window(gui, |_, inspector| {
        let tab = match inspector.get_tab() {
            1 => Tab::Search,
            2 => Tab::Git,
            _ => Tab::Files,
        };
        let layout = Layout {
            left_open: inspector.get_left_open(),
            right_open: inspector.get_right_open(),
            left_width: pixels(inspector.get_left_width(), LEFT_WIDTH),
            right_width: pixels(inspector.get_right_width(), RIGHT_WIDTH),
            tab,
            external_tab: Some(inspector.get_external_tab().to_string()).filter(|name| !name.is_empty()),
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
        Tab::Snapshots => Some("snapshots"),
        Tab::Files | Tab::Search | Tab::Git => None,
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
}
