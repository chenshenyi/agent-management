//! 功能怎麼疊成分頁：換位置、展開收合、各佔多高。拖曳、右鍵選單與命令列都從這裡改，改了就存起來。

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;

use slint::ComponentHandle as _;

use super::super::super::ui::{AppWindow, Inspector};
use super::super::super::{Gui, inspector};
use super::bar::{self, Offer};
use super::heights::{self, Part};
use super::panes::{self, Shape};
use super::place::{every_external, known, offered, settle};
use super::{refresh, with_page};
use crate::model::panel::groups::{self, Groups, PaneSpot, TabSpot, USUAL};
use am_core::trf;

/// 拖曳功能之間的線時記著的
#[derive(Debug, Default)]
pub(super) struct Pulling {
    /// 每個功能畫出來的高度，與最少要多高（內容變了就跟著變）
    drawn: RefCell<BTreeMap<String, (f32, f32)>>,
    /// 第幾個功能上面的線、按下時指標的高度
    line: Cell<Option<(usize, f32)>>,
    /// 按下時每個功能的樣子
    parts: RefCell<Vec<(String, Part)>>,
}

/// 現在全部功能的排法，停用的也在裡面
pub(super) fn current(gui: &Gui) -> Groups {
    groups::arranged(&gui.addons.tab.groups.borrow(), &USUAL, &every_external(gui))
}

/// 換了排法：跟預設一樣就不記。每個分頁照原本的露著或收著
fn keep(gui: &Gui, groups: Groups) {
    let tab = &gui.addons.tab;
    let before = tab.offers.borrow().clone();
    let usual = groups::arranged(&[], &USUAL, &every_external(gui));
    tab.groups.replace(if groups == usual { Groups::new() } else { groups });
    let choices = bar::carried(&before, &offered(gui), &tab.choices.borrow());
    tab.choices.replace(choices);
    settle(gui);
    inspector::layout_changed(gui);
}

/// 沒有啟用的說一聲，回傳 `true`
fn missing(gui: &Gui, names: &[&str]) -> bool {
    let known = known(gui);
    let unknown = names.iter().find(|name| known.iter().all(|one| one.id != **name));
    if let Some(name) = unknown {
        gui.warn(trf!("There is no “{name}” tab", name));
    }
    unknown.is_some()
}

/// 移動一個功能所在的分頁
pub(super) fn relocate(gui: &Gui, name: &str, spot: &TabSpot) {
    let (TabSpot::Before(other) | TabSpot::After(other)) = spot;
    if !missing(gui, &[name, other]) {
        keep(gui, groups::relocated(current(gui), name, spot));
    }
}

/// 一個功能（或它那個分頁整個）放到別的地方
pub(super) fn place(gui: &Gui, name: &str, spot: &PaneSpot, whole: bool) {
    let mut names = vec![name];
    if let PaneSpot::Above(other) | PaneSpot::Below(other) | PaneSpot::With(other) = spot {
        names.push(other);
    }
    if missing(gui, &names) {
        return;
    }
    let all = current(gui);
    let together = all.iter().find(|tab| whole && tab.iter().any(|one| one == name)).cloned();
    let moved = together.unwrap_or_else(|| vec![name.to_owned()]);
    // 拿走的是正在看的那個功能：留在原本的分頁看剩下的
    let mut left = None;
    with_page(gui, |page| {
        let here = panes::ids(page);
        if here.contains(&gui.addons.tab.wanted.borrow()) {
            left = here.into_iter().find(|one| !moved.contains(one));
        }
    });
    if let Some(left) = left {
        gui.addons.tab.wanted.replace(left);
    }
    keep(gui, groups::stacked(all, &moved, spot));
}

/// 全部恢復成預設的排法：疊法、展開收合、高度與先後
pub(super) fn reset(gui: &Gui) {
    gui.addons.tab.open.borrow_mut().clear();
    gui.addons.tab.weights.borrow_mut().clear();
    keep(gui, Groups::new());
}

/// 沒有記著的時候展開嗎：自己一個分頁的一定展開，不然打開只看到一條標題
fn opens(gui: &Gui, name: &str) -> bool {
    groups::open_by_default(name) || offered(gui).iter().any(|one| one.0.len() == 1 && one.has(name))
}

fn is_open(gui: &Gui, name: &str) -> bool {
    gui.addons.tab.open.borrow().get(name).copied().unwrap_or_else(|| opens(gui, name))
}

/// 一個功能展開，或只露出標題
pub(super) fn set_open(gui: &Gui, name: &str, open: bool) {
    if missing(gui, &[name]) {
        return;
    }
    {
        let usual = opens(gui, name);
        let mut kept = gui.addons.tab.open.borrow_mut();
        if open == usual {
            kept.remove(name);
        } else {
            kept.insert(name.to_owned(), open);
        }
    }
    settle(gui);
    if open {
        refresh(gui, name, None, None);
    }
    inspector::layout_changed(gui);
}

fn weight(gui: &Gui, name: &str) -> u16 {
    gui.addons.tab.weights.borrow().get(name).copied().unwrap_or_else(|| groups::usual_weight(name))
}

fn set_weight(gui: &Gui, name: &str, weight: f32) {
    let rounded = format!("{:.0}", weight.clamp(1.0, f32::from(u16::MAX))).parse().unwrap_or(u16::MAX);
    gui.addons.tab.weights.borrow_mut().insert(name.to_owned(), rounded);
}

/// 一個功能在它那個分頁裡展開的幾個之中佔多少（百分比）
pub(super) fn share(gui: &Gui, name: &str, percent: u8) {
    if missing(gui, &[name]) {
        return;
    }
    let tab = offered(gui).into_iter().find(|one| one.has(name)).map_or_default(|one| one.0);
    let others = tab.iter().filter(|one| one.id != name && is_open(gui, &one.id));
    let rest: f32 = others.map(|one| f32::from(weight(gui, &one.id))).sum();
    let percent = f32::from(percent.clamp(1, 99));
    set_weight(gui, name, rest * percent / (100.0 - percent));
    settle(gui);
    inspector::layout_changed(gui);
}

/// 目前分頁的功能放上畫面；回傳新出現的
pub(super) fn show(gui: &Gui, page: &Inspector<'_>, offer: Option<&Offer>) -> Vec<String> {
    let features = offer.map_or(&[][..], |one| &one.0);
    let open: Vec<bool> = features.iter().map(|one| is_open(gui, &one.id)).collect();
    let shapes = features.iter().zip(&open).enumerate().map(|(line, (one, open_now))| Shape {
        id: one.id.clone(),
        title: one.title.clone(),
        open: *open_now,
        weight: f32::from(weight(gui, &one.id)),
        drags: heights::drags(&open, line),
    });
    let shapes: Vec<Shape> = shapes.collect();
    let before = panes::ids(page);
    let added = panes::arrange(page, &shapes);
    for gone in before.iter().filter(|name| features.iter().all(|one| one.id != **name)) {
        // 打到一半的與還沒回來的都不要了：回來時從 plugin 記的開始
        let live = gui.addons.tab.lives.of(gone);
        live.reset(None);
        live.fits.set(None);
        super::abandon(&gui.addons.tab, gone);
    }
    added
}

/// 按住一條線：記下現在的樣子
fn grab(gui: &Gui, page: &Inspector<'_>, line: i32, at: f32) {
    let pulling = &gui.addons.tab.pulling;
    let drawn = pulling.drawn.borrow();
    let parts = panes::shapes(page).into_iter().map(|one| {
        let (height, least) = drawn.get(&one.id).copied().unwrap_or_default();
        (one.id, Part { open: one.open, height, least, weight: one.weight })
    });
    pulling.parts.replace(parts.collect());
    pulling.line.set(usize::try_from(line).ok().map(|line| (line, at)));
}

fn pull(gui: &Gui, page: &Inspector<'_>, at: f32) {
    let pulling = &gui.addons.tab.pulling;
    let Some((line, from)) = pulling.line.get() else {
        return;
    };
    let parts = pulling.parts.borrow();
    let all: Vec<Part> = parts.iter().map(|(_, part)| *part).collect();
    for ((name, _), weight) in parts.iter().zip(heights::pulled(&all, line, at - from)) {
        panes::edit(page, name, |pane| pane.weight = weight);
    }
}

/// 放開：存起來。只是點一下的不存
fn drop_line(gui: &Gui, page: &Inspector<'_>) {
    let pulling = &gui.addons.tab.pulling;
    if pulling.line.take().is_none() {
        return;
    }
    let before = pulling.parts.take();
    let now = panes::shapes(page);
    let moved = before.iter().zip(&now).any(|((_, old), new)| (old.weight - new.weight).abs() > 0.5);
    if moved {
        for one in now.iter().filter(|one| one.open) {
            set_weight(gui, &one.id, one.weight);
        }
        inspector::layout_changed(gui);
    }
}

pub(super) fn bind(window: &AppWindow, gui: &Rc<Gui>) {
    let page = window.global::<Inspector<'_>>();
    on!(gui, page, on_pane_measured, |target, _shown, name, height, least| {
        target.addons.tab.pulling.drawn.borrow_mut().insert(name.to_string(), (height, least));
    });
    on!(gui, page, on_pane_grab, |target, shown, line, at| grab(&target, &shown.global(), line, at));
    on!(gui, page, on_pane_pull, |target, shown, at| pull(&target, &shown.global(), at));
    on!(gui, page, on_pane_released, |target, shown| drop_line(&target, &shown.global()));
    on!(gui, page, on_pane_fold, |target, _shown, name, open| set_open(&target, &name, open));
}
