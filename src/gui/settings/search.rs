//! 右側欄上的搜尋框：找分頁、設定與 plugin（跟 `config search` 同一個函式），點了跳過去。

use std::rc::Rc;

use slint::{ComponentHandle as _, SharedString};

use super::super::Gui;
use super::super::main::view::list;
use super::super::ui::{AppWindow, HitRow, Settings};
use super::{ADVANCED, show};
use crate::actions::config;
use crate::model::lookup::Hit;
use crate::model::settings::SETTINGS;

/// 照搜尋框的字重列；換層級、語言或裝了 plugin 時也要
pub fn fill(gui: &Gui, window: &AppWindow) {
    let settings = window.global::<Settings<'_>>();
    let folder = gui.settings_target.borrow().is_some();
    let hits = config::search(&gui.context.borrow(), &settings.get_query(), folder);
    let row = |hit: Hit| HitRow {
        page: hit.page.into(),
        key: hit.key.into(),
        plugin: hit.plugin.into(),
        title: hit.title.into(),
        place: hit.place.into(),
    };
    settings.set_hits(list(hits.into_iter().map(row).collect()));
}

/// 打開找到的那一項；是設定就標出那一列並捲過去
fn open(gui: &Gui, window: &AppWindow, hit: &HitRow) {
    if hit.plugin.is_empty() {
        show(gui, None, Some(&hit.page), None, None);
    } else {
        show(gui, None, None, Some(&hit.plugin), None);
    }
    let settings = window.global::<Settings<'_>>();
    if !hit.key.is_empty() {
        settings.set_layered(false);
        let folded = SETTINGS.iter().any(|one| one.key == hit.key.as_str() && one.part() == ADVANCED);
        settings.set_advanced(folded || settings.get_advanced());
        settings.set_found(hit.key.clone());
        settings.set_found_request(settings.get_found_request().wrapping_add(1));
    }
}

/// 打開設定頁時從頭來：不留上次找的字
pub fn clear(window: &AppWindow) {
    let settings = window.global::<Settings<'_>>();
    settings.set_query(SharedString::new());
    settings.set_found(SharedString::new());
}

pub fn bind(window: &AppWindow, gui: &Rc<Gui>) {
    let settings = window.global::<Settings<'_>>();
    let looking = Rc::clone(gui);
    settings.on_look(move || {
        if let Some(shown) = looking.window.upgrade() {
            fill(&looking, &shown);
        }
    });
    let opening = Rc::clone(gui);
    settings.on_open_hit(move |hit| {
        if let Some(shown) = opening.window.upgrade() {
            open(&opening, &shown, &hit);
        }
    });
}
