//! 自己畫的右鍵選單（`ui/controls/popup`）要程式算的部分：列哪些、鍵盤移到哪、開在哪裡；
//! 打開時把鍵盤焦點從網頁與終端機拿回來，關掉再還回去。

pub mod bar;
mod model;
mod place;

use crate::gui::{inputs, keys, refer};
use std::cell::Cell;
use std::rc::Rc;

use slint::{ComponentHandle as _, Model as _, ModelRc, SharedString, VecModel};

use super::Gui;
use super::ui::{AppWindow, Detail, ExternalAction, Inspector, MenuChoice, MenuEntry, MenuSpot, Menus, Terminal, Web};
use am_core::locale::tr;
pub use model::tidy;

fn list(items: Vec<MenuEntry>) -> ModelRc<MenuEntry> {
    ModelRc::new(VecModel::from(items))
}

fn all(entries: &ModelRc<MenuEntry>) -> Vec<MenuEntry> {
    entries.iter().collect()
}

fn position(index: i32) -> Option<usize> {
    usize::try_from(index).ok()
}

fn number(index: Option<usize>) -> i32 {
    index.and_then(|index| i32::try_from(index).ok()).unwrap_or(-1)
}

/// 模型標籤的選單：`fixed` 後面接權限模式與輸出風格
fn model_entries(fixed: &ModelRc<MenuEntry>, detail: &Detail) -> ModelRc<MenuEntry> {
    let mut found = all(fixed);
    let option = |under: &str, value: &str, title: SharedString, checked: bool| MenuEntry {
        id: format!("{under}:{value}").into(),
        under: under.into(),
        title,
        checkable: true,
        checked,
        ..MenuEntry::default()
    };
    let modes = detail.modes.iter();
    found.extend(modes.map(|one| option("mode", &one.id, one.title.clone(), detail.mode == one.id)));
    found.push(option("style", "", tr("default").into(), detail.style.is_empty()));
    found.extend(detail.styles.iter().map(|name| option("style", &name, name.clone(), detail.style == name)));
    list(found)
}

fn choices(choices: &ModelRc<MenuChoice>) -> ModelRc<MenuEntry> {
    let entries = choices.iter().map(|one| MenuEntry {
        danger: model::destructive(&one.id),
        id: one.id,
        title: one.title,
        ..MenuEntry::default()
    });
    list(model::danger_last(entries.collect()))
}

/// 分頁交的右鍵選單：有分組標題的可以勾，換組時畫線
fn actions_entries(actions: &ModelRc<ExternalAction>) -> ModelRc<MenuEntry> {
    let mut found = Vec::new();
    let mut group = None;
    for one in actions.iter() {
        if group.replace(one.heading.clone()).is_some_and(|last| last != one.heading) {
            found.push(MenuEntry { separator: true, ..MenuEntry::default() });
        }
        found.push(MenuEntry {
            danger: model::destructive(&one.id),
            checkable: !one.heading.is_empty(),
            checked: one.checked,
            disabled: one.disabled,
            icon: one.icon,
            id: one.id,
            title: one.title,
            ..MenuEntry::default()
        });
    }
    list(model::danger_last(found))
}

/// 只算畫面要的那些，不碰 App 的狀態
pub fn install(window: &AppWindow) {
    refer::install(window);
    keys::install(window);
    inputs::install(window);
    let menus = window.global::<Menus<'_>>();
    menus.on_tidy(|entries, under| list(tidy(&all(&entries), &under)));
    menus.on_leading(|entries| model::leading(&all(&entries)));
    menus.on_step(|entries, current, delta| number(model::step(&all(&entries), position(current), delta < 0)));
    menus.on_seek(|entries, current, text| {
        number(model::seek(&all(&entries), position(current), &text).or_else(|| position(current)))
    });
    menus.on_offset(|entries, index| model::offset(&all(&entries), position(index).unwrap_or_default()));
    menus.on_choices(|found| choices(&found));
    menus.on_key(|id| id.split_once(':').map_or_default(|(key, _)| key.into()));
    menus.on_value(|id| id.split_once(':').map_or_default(|(_, value)| value.into()));
    menus.on_model_entries(|fixed, detail| model_entries(&fixed, &detail));
    window.global::<Inspector<'_>>().on_menu_entries(|actions| actions_entries(&actions));
    placing(window);
}

/// 選單多高、開在哪裡要看視窗與上面的網頁、終端機
fn placing(window: &AppWindow) {
    let menus = window.global::<Menus<'_>>();
    let limited = window.as_weak();
    menus.on_limit(move || limited.upgrade().map_or_default(|shown| place::limit(bounds(&shown).1)));
    let opened = window.as_weak();
    menus.on_place(move |anchor, width, height| {
        opened.upgrade().map_or_else(MenuSpot::default, |shown| {
            place::open(&anchor, (width, height), bounds(&shown), &native_views(&shown))
        })
    });
    let sided = window.as_weak();
    menus.on_beside(move |parent, row, width, height| {
        sided.upgrade().map_or_else(MenuSpot::default, |shown| {
            place::beside(&parent, row, (width, height), bounds(&shown), &native_views(&shown))
        })
    });
}

/// 視窗的寬高（邏輯像素）
fn bounds(window: &AppWindow) -> (f32, f32) {
    let size = window.window().size().to_logical(window.window().scale_factor());
    (size.width, size.height)
}

/// 畫面上的網頁與終端機（系統的元件，蓋在所有東西上面）占的範圍
fn native_views(window: &AppWindow) -> Vec<place::Area> {
    let web = window.global::<Web<'_>>();
    let terminal = window.global::<Terminal<'_>>();
    let mut found = Vec::new();
    if window.get_page() == 0 && web.get_opened() {
        found.push(place::Area::new(web.get_left(), web.get_top(), web.get_width(), web.get_height()));
    }
    if window.get_page() == 0 && !terminal.get_current().is_empty() {
        let terminal =
            place::Area::new(terminal.get_left(), terminal.get_top(), terminal.get_width(), terminal.get_height());
        found.push(terminal);
    }
    found
}

/// 選單打開與關掉時的焦點
pub fn bind(window: &AppWindow, gui: &Rc<Gui>) {
    let menus = window.global::<Menus<'_>>();
    let taken = Rc::new(Cell::new((false, false)));
    let opening = Rc::downgrade(gui);
    let held = Rc::clone(&taken);
    menus.on_opened(move || {
        if let Some(open) = opening.upgrade() {
            held.set((super::web::place::release_focus(&open), super::terminal::release_focus(&open)));
        }
    });
    let closing = Rc::downgrade(gui);
    menus.on_closed(move || {
        if let Some(open) = closing.upgrade() {
            let (web, terminal) = taken.take();
            if web {
                super::web::place::restore_focus(&open);
            }
            if terminal {
                super::terminal::restore_focus(&open);
            }
        }
    });
}
