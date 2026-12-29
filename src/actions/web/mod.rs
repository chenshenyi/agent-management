//! 視窗中間的網頁：請開著的視窗打開它。

pub mod bookmarks;
pub mod pages;
pub mod safari;
mod url;

pub use url::{address, host, short};

use std::path::PathBuf;

use super::{Context, inspect};
use crate::model::panel::{Command, Panel, Web};
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};

pub const PLUGIN: &str = "webview";

/// 請開著的視窗做一件事
pub fn send(context: &Context, action: Web) -> Outcome {
    Panel::new(&context.local.state()).send(&Command::Web(action))
}

/// 在視窗裡打開網址，列在 `directory`（空的是視窗選到的資料夾）的卡片裡；`browser` 或沒有網頁 plugin 時用預設的瀏覽器
pub fn open(context: &Context, text: &str, browser: bool, directory: PathBuf) -> Outcome {
    let address = address(text)?;
    if browser || !context.enabled(PLUGIN) {
        inspect::open_url(&address)
    } else {
        send(context, Web::Open { address, directory })
    }
}

/// 沒有網址
pub fn nothing_open() -> Problem {
    Problem::Refused(tr("No web page is open").to_owned())
}
