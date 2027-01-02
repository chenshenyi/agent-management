//! 狀態列上的那句話：做完的結果或失敗的原因，新的蓋掉舊的。全文在點開的小視窗裡。

use std::fmt::Display;
use std::rc::Rc;

use slint::{ComponentHandle as _, SharedString};

use crate::gui::ui::{AppWindow, Said};
use crate::gui::{Gui, inspector};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    /// 做完了：過幾秒自己收掉
    Done,
    /// 要看到的一般的話：留到下一句
    Note,
    /// 失敗的原因：留到下一句，換色
    Problem,
}

/// 說一句話；`from` 是哪一處說的，空的是整個視窗。沒有字就收掉
pub fn put(window: &AppWindow, from: &str, tone: Tone, text: &str) {
    let said = window.global::<Said<'_>>();
    said.set_problem(tone == Tone::Problem);
    said.set_fades(tone == Tone::Done);
    said.set_from(from.into());
    said.set_text(text.into());
}

/// 現在說的是什麼
#[cfg(test)]
pub fn text(window: &AppWindow) -> String {
    window.global::<Said<'_>>().get_text().into()
}

pub fn clear(window: &AppWindow) {
    put(window, "", Tone::Note, "");
}

/// 收掉 `from` 說的；後來別處又說了別的就留著
pub fn clear_from(window: &AppWindow, from: &str) {
    if window.global::<Said<'_>>().get_from() == from {
        clear(window);
    }
}

/// 檔案畫面自己有話要說（寫在它自己的屬性裡，狀態列替它顯示）：先前那句讓開，才看得到新的
pub fn make_way(gui: &Gui) {
    if let Some(window) = gui.window.upgrade() {
        clear(&window);
    }
}

/// 做完說結果，失敗說原因
pub fn outcome(window: &AppWindow, outcome: Result<impl AsRef<str>, impl Display>) {
    match outcome {
        Ok(text) => put(window, "", Tone::Done, text.as_ref()),
        Err(problem) => put(window, "", Tone::Problem, &problem.to_string()),
    }
}

/// 命令列的 `ui notice`：打開全文，或收掉
pub fn act(gui: &Gui, open: bool) {
    let Some(window) = gui.window.upgrade() else {
        return;
    };
    let said = window.global::<Said<'_>>();
    if open {
        said.set_opens(said.get_opens().wrapping_add(1));
    } else {
        said.invoke_clear();
    }
}

/// 換行接成一行
pub fn flatten(window: &AppWindow) {
    window.global::<Said<'_>>().on_flat(|text| {
        let parts: Vec<&str> = text.lines().map(str::trim).filter(|line| !line.is_empty()).collect();
        SharedString::from(parts.join(" · "))
    });
}

pub fn bind(window: &AppWindow, gui: &Rc<Gui>) {
    flatten(window);
    let said = window.global::<Said<'_>>();
    on!(gui, said, on_clear, |_target, shown| clear(&shown));
    on!(gui, said, on_copy, |target, _shown, text| inspector::copy_text(&target, &text));
}
