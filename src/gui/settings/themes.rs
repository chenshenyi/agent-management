//! 「主題」分頁：列出主題、套用；套用走跟命令列一樣的 `actions::theme`。

use std::collections::BTreeMap;
use std::rc::Rc;

use slint::{Color, ComponentHandle as _};

use super::super::Gui;
use super::super::main::view::list;
use super::super::ui::{AppWindow, Settings, ThemeRow};
use crate::actions::theme;
use am_theme::{Rgba, Theme};

/// 每個主題挑幾個顏色當代表：底色、強調、文字、狀態與程式碼
const SWATCHES: [&str; 6] = ["window", "text", "accent", "success", "warning", "syntax-keyword"];

fn swatches(table: &BTreeMap<String, Rgba>) -> Vec<Color> {
    let pick = SWATCHES.iter().filter_map(|name| table.get(*name));
    pick.map(|one| Color::from_argb_u8(one[3], one[0], one[1], one[2])).collect()
}

fn row(name: &str, title: &str, current: bool, found: &Theme) -> ThemeRow {
    ThemeRow {
        id: name.into(),
        title: title.into(),
        current,
        removable: name != theme::DEFAULT,
        dark: list(swatches(&found.dark)),
        light: list(swatches(&found.light)),
    }
}

pub fn fill(gui: &Gui, window: &AppWindow) {
    let context = gui.context.borrow();
    let current = theme::chosen(&context);
    let all = theme::list(&context);
    // 選的主題不在了（解除安裝）時，用的是預設
    let using = if all.iter().any(|one| one.name == current) { current } else { theme::DEFAULT.to_owned() };
    let rows = all.iter().map(|one| row(&one.name, &one.title, one.name == using, &one.theme));
    window.global::<Settings<'_>>().set_themes(list(rows.collect()));
}

pub fn bind(window: &AppWindow, gui: &Rc<Gui>) {
    let choosing = Rc::clone(gui);
    window.global::<Settings<'_>>().on_use_theme(move |name| {
        // 先放掉 `borrow`：`write` 要 `borrow_mut` 設定，寫在同一個敘述裡會 panic
        let change = theme::change_to(&choosing.context.borrow(), &name);
        let outcome = change.and_then(|found| super::write(&choosing, &[found]));
        let Some(shown) = choosing.window.upgrade() else {
            return;
        };
        match outcome {
            Ok(()) => fill(&choosing, &shown),
            Err(problem) => shown.global::<Settings<'_>>().set_message(problem.to_string().into()),
        }
    });
}
