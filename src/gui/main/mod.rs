//! 主畫面：側欄、資料夾與 session 頁。

pub mod cards;
pub mod completion;
pub mod conversation;
pub mod events;
pub mod external;
pub mod features;
pub mod filters;
pub mod monitors;
pub mod view;

use std::rc::Rc;

use super::Gui;
use super::ui::AppWindow;

/// 主畫面的補完、篩選與用量的事件
pub fn bind(window: &AppWindow, gui: &Rc<Gui>) {
    completion::bind(window, gui);
    monitors::usage::bind(window, gui);
    filters::bind(window, gui);
}
