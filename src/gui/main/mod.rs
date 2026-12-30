//! 主畫面：側欄、資料夾與 session 頁。

pub mod cards;
pub mod completion;
pub mod conversation;
pub mod drag;
pub mod events;
pub mod external;
pub mod features;
pub mod filters;
pub mod handover;
pub mod marks;
pub mod monitors;
pub mod pages;
pub mod queue;
pub mod view;

use std::rc::Rc;

use super::native;

use super::Gui;
use super::theme;
use super::ui::AppWindow;

/// 主畫面的補完、篩選與用量的事件
pub fn bind(window: &AppWindow, gui: &Rc<Gui>) {
    // 第一次畫面出來之前先填好顏色
    theme::refresh(gui);
    completion::bind(window, gui);
    monitors::usage::bind(window, gui);
    monitors::attention::bind(window, gui);
    filters::bind(window, gui);
    conversation::turns::bind(window, gui);
    drag::bind(window, gui);
    queue::bind(window, gui);
    events::bind(window, gui);
    pages::directory::bind(window, gui);
    handover::bind(window, gui);
    native::bind(window, gui);
}
