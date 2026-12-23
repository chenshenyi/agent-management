//! 對一段對話做的事的對話框：context 用量、旁問、分支。

pub mod aside;
pub mod branch;
pub mod context;

use slint::ComponentHandle as _;

use super::super::main::conversation::goal;
use super::super::ui::{AppWindow, DialogKind, Dialogs};
use super::close;

/// 開著的是其中一個就收掉
pub fn leave(window: &AppWindow, kinds: &[DialogKind]) {
    if kinds.contains(&window.global::<Dialogs<'_>>().get_kind()) {
        close(window);
    }
}

/// 選了別的：對著原本那個 session 的對話框與打到一半的條件都不留，不然會做到另一段對話
pub fn switched(window: &AppWindow) {
    leave(window, &[DialogKind::Context, DialogKind::Aside, DialogKind::Branch]);
    goal::reset(window);
}
