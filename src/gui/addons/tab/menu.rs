//! 分頁與它裡面每個功能的右鍵選單：不用拖也能換位置、疊起來或拆開。

use std::iter;
use std::rc::Rc;

use slint::ComponentHandle as _;

use super::bar::{Feature, Offer};
use super::{order, panes, rearrange};
use crate::gui::Gui;
use crate::gui::main::view::list;
use crate::gui::ui::{AppWindow, Inspector, MenuEntry};
use crate::model::panel::{PaneSpot, TabRow, TabSpot};
use am_core::locale::tr;

/// 子選單的代號；裡面的項目是它加 `:` 加功能
const ADD: &str = "add";
const INTO: &str = "into";

fn entry(id: impl Into<String>, title: &str) -> MenuEntry {
    MenuEntry { id: id.into().into(), title: title.into(), ..MenuEntry::default() }
}

fn hidden(one: MenuEntry, when: bool) -> MenuEntry {
    MenuEntry { hidden: when, ..one }
}

fn separator() -> MenuEntry {
    MenuEntry { separator: true, ..MenuEntry::default() }
}

/// 一個子選單：每個功能一項，沒有可選的整個不列
fn submenu<'feature>(
    id: &str,
    title: &str,
    features: impl Iterator<Item = &'feature Feature>,
) -> impl Iterator<Item = MenuEntry> {
    let inside = features.map(|one| MenuEntry { under: id.into(), ..entry(format!("{id}:{}", one.id), &one.title) });
    let inside: Vec<MenuEntry> = inside.collect();
    let top = MenuEntry { submenu: true, ..hidden(entry(id, title), inside.is_empty()) };
    iter::once(top).chain(inside)
}

/// 別的分頁裡的每一個功能
fn others<'offer>(offers: &'offer [Offer], name: &str) -> impl Iterator<Item = &'offer Feature> {
    offers.iter().filter(move |one| !one.has(name)).flat_map(|one| &one.0)
}

/// 別的分頁，用它第一個功能代表
fn tabs<'offer>(offers: &'offer [Offer], name: &str) -> impl Iterator<Item = &'offer Feature> {
    offers.iter().filter(move |one| !one.has(name)).filter_map(|one| one.0.first())
}

fn of_tab(offers: &[Offer], front: &[String], name: &str, changed: bool) -> Vec<MenuEntry> {
    let shown = front.iter().any(|one| one == name);
    let cannot = |left: bool| order::step(front, name, left).is_none();
    let mut all = vec![
        hidden(entry("left", tr("Move left")), cannot(true)),
        hidden(entry("right", tr("Move right")), cannot(false)),
        hidden(entry("tuck", tr("Move to More tabs")), !shown),
        hidden(entry("front", tr("Keep in the row")), shown),
        separator(),
    ];
    all.extend(submenu(ADD, tr("Add to this tab"), others(offers, name)));
    all.extend(submenu(INTO, tr("Combine with"), tabs(offers, name)));
    all.extend([separator(), hidden(entry("reset", tr("Restore the default layout")), !changed)]);
    all
}

fn of_pane(offers: &[Offer], name: &str, open: bool, changed: bool) -> Vec<MenuEntry> {
    let here = offers.iter().find(|one| one.has(name)).map_or(&[][..], |one| &one.0);
    let first = here.first().is_some_and(|one| one.id == name);
    let last = here.last().is_some_and(|one| one.id == name);
    let mut all = vec![
        entry("fold", tr(if open { "Collapse" } else { "Expand" })),
        separator(),
        hidden(entry("up", tr("Move up")), first),
        hidden(entry("down", tr("Move down")), last),
        entry("alone", tr("Move to its own tab")),
    ];
    all.extend(submenu(INTO, tr("Move to another tab"), tabs(offers, name)));
    all.push(separator());
    all.extend(submenu(ADD, tr("Add to this tab"), others(offers, name)));
    all.extend([separator(), hidden(entry("reset", tr("Restore the default layout")), !changed)]);
    all
}

/// 選了一項變成什麼改動；`whole` 是從分頁列按的
fn change(offers: &[Offer], front: &[String], name: &str, item: &str, whole: bool, open: bool) -> Option<TabRow> {
    let owned = || name.to_owned();
    let here = offers.iter().find(|one| one.has(name)).map_or(&[][..], |one| &one.0);
    let at = here.iter().position(|one| one.id == name);
    let stacked = |spot| Some(TabRow::Stack { name: owned(), spot, whole });
    let moved = |spot: Option<TabSpot>| spot.map(|spot| TabRow::Move { name: owned(), spot });
    match item {
        "left" => moved(order::step(front, name, true)),
        "right" => moved(order::step(front, name, false)),
        "front" => Some(TabRow::Front { name: owned(), front: true }),
        "tuck" => Some(TabRow::Front { name: owned(), front: false }),
        "reset" => Some(TabRow::Reset),
        "fold" => Some(TabRow::Open { name: owned(), open: !open }),
        "alone" => stacked(PaneSpot::Alone),
        "up" => stacked(PaneSpot::Above(here.get(at?.checked_sub(1)?)?.id.clone())),
        "down" => stacked(PaneSpot::Below(here.get(at?.saturating_add(1))?.id.clone())),
        _ => match item.split_once(':')? {
            (ADD, other) => Some(TabRow::Stack { name: other.to_owned(), spot: PaneSpot::With(owned()), whole: false }),
            (INTO, other) => stacked(PaneSpot::With(other.to_owned())),
            _ => None,
        },
    }
}

/// 使用者改過排法
fn changed(gui: &Gui) -> bool {
    let tab = &gui.addons.tab;
    !(tab.groups.borrow().is_empty() && tab.open.borrow().is_empty() && tab.weights.borrow().is_empty())
}

pub(super) fn bind(window: &AppWindow, gui: &Rc<Gui>) {
    let page = window.global::<Inspector<'_>>();
    let (of_tabs, shown) = (Rc::clone(gui), window.as_weak());
    page.on_tab_menu(move |name, _arranged| {
        let front = shown.upgrade().map_or_default(|now| order::front(&now.global()));
        list(of_tab(&of_tabs.addons.tab.offers.borrow(), &front, &name, changed(&of_tabs)))
    });
    let (of_panes, seen) = (Rc::clone(gui), window.as_weak());
    page.on_pane_menu(move |name, _arranged| {
        let open = seen.upgrade().and_then(|now| panes::get(&now.global(), &name)).is_some_and(|one| one.open);
        list(of_pane(&of_panes.addons.tab.offers.borrow(), &name, open, changed(&of_panes)))
    });
    on!(gui, page, on_arrange, |target, shown, name, item, whole| {
        let state = shown.global::<Inspector<'_>>();
        let open = panes::get(&state, &name).is_some_and(|one| one.open);
        let front = order::front(&state);
        let found = change(&target.addons.tab.offers.borrow(), &front, &name, &item, whole, open);
        if let Some(found) = found {
            rearrange(&target, found);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::{Feature, MenuEntry, Offer, change, of_pane, of_tab};
    use crate::gui::addons::tab::order::spelled;
    use crate::gui::menus::tidy;

    fn offers() -> Vec<Offer> {
        let tabs = ["files", "git branches history", "todo", "heavy"];
        tabs.map(|tab| Offer(tab.split(' ').map(Feature::builtin).collect())).to_vec()
    }

    /// 畫面上列出來的（分隔線是 `-`），子選單的項目接在後面
    fn shown(all: &[MenuEntry]) -> String {
        let of = |under: &str| -> Vec<String> {
            let name = |one: MenuEntry| if one.separator { "-".to_owned() } else { one.id.to_string() };
            tidy(all, under).into_iter().map(name).collect()
        };
        [of(""), of("add"), of("into")].concat().join(" ")
    }

    #[test]
    fn a_menu_lists_only_what_can_be_done() {
        let (offers, front) = (offers(), ["files", "git", "todo"].map(str::to_owned));
        for (name, changed, expected) in [
            (
                "files",
                false,
                "right tuck - add into add:git add:branches add:history add:todo add:heavy into:git into:todo into:heavy",
            ),
            (
                "git",
                true,
                "left right tuck - add into - reset add:files add:todo add:heavy into:files into:todo into:heavy",
            ),
            (
                "heavy",
                false,
                "front - add into add:files add:git add:branches add:history add:todo into:files into:git into:todo",
            ),
        ] {
            assert_eq!(shown(&of_tab(&offers, &front, name, changed)), expected, "{name}");
        }
        let inside = "add:files add:todo add:heavy into:files into:todo into:heavy";
        for (name, expected) in [
            ("git", "fold - down alone into - add"),
            ("branches", "fold - up down alone into - add"),
            ("history", "fold - up alone into - add"),
        ] {
            assert_eq!(shown(&of_pane(&offers, name, true, false)), format!("{expected} {inside}"), "{name}");
        }
    }

    #[test]
    fn an_item_becomes_one_change() {
        let (offers, front) = (offers(), ["files", "git", "todo"].map(str::to_owned));
        for (name, item, whole, expected) in [
            ("git", "left", true, "git < files"),
            ("git", "into:todo", true, "git whole + todo"),
            ("git", "add:heavy", true, "heavy + git"),
            ("history", "up", false, "history above branches"),
            ("git", "down", false, "git below branches"),
            ("git", "up", false, ""),
            ("branches", "alone", false, "branches alone"),
            ("branches", "fold", false, "branches open false"),
            ("heavy", "front", true, "heavy front true"),
            ("git", "other", true, ""),
        ] {
            let found = change(&offers, &front, name, item, whole, true);
            assert_eq!(found.as_ref().map_or_default(spelled), expected, "{name} {item}");
        }
    }
}
