//! 跟 GitHub、GitLab 有關的分頁，一個 extension 一個：MR、issue、pipeline、里程碑，與 git 的標籤。
//! 這裡是共用的部分：問哪一家、怎麼畫。連網查的東西在背景查好記著（[`lookup`]），分頁先畫手上有的。

mod cards;
pub mod inbox;
pub mod issue;
mod lookup;
pub mod milestone;
pub mod mr;
mod picking;
pub mod pipeline;
pub mod release;
mod send;
pub mod tag;

use std::path::{Path, PathBuf};

use crate::actions::Context;
use crate::actions::inspect::Target;
use crate::actions::plugins::host;
use crate::actions::remote::hosting;
use crate::gui::addons::tabs::directory;
use am_core::problem::{Outcome, Problem};
use am_forge::Forge;
use am_forge::board::Entry;
use am_plugin::{Action, Query, TabRow};
use lookup::{Lookup, Pushes};

/// 哪個 repo、哪一家、查的是它的什麼（分支、一個項目的代號；整個 repo 的是空的）
type Key = (PathBuf, Forge, String);
/// 分頁正在看的 repo 最上層與要問的那一家；這次是使用者換一家時先記下來
fn place(context: &Context, query: &Query) -> Result<(PathBuf, Forge), String> {
    let look = || -> Outcome<(PathBuf, Forge)> {
        let target = Target::open(&directory(query).map_err(Problem::Refused)?)?;
        let top = target.repository()?;
        let picked = [Forge::GitHub, Forge::GitLab].into_iter().find(|one| query.action.as_deref() == Some(host(*one)));
        if let Some(forge) = picked {
            hosting::choose(context, top, forge)?;
        }
        Ok((top.to_path_buf(), hosting::forge(context, top)?))
    };
    look().map_err(|problem| problem.to_string())
}

/// 主機名稱看不出是哪一家時，讓使用者選的開關
fn sites(context: &Context, top: &Path, forge: Forge) -> Vec<Action> {
    let found = hosting::candidates(context, top).unwrap_or_default();
    let several = found.len() > 1;
    let all = found.into_iter().filter(|_| several);
    all.map(|one| Action { checked: one == forge, ..Action::new(host(one), one.name()) }).collect()
}

fn heading(text: &str, count: usize) -> TabRow {
    TabRow { text: text.to_owned(), detail: count.to_string(), strong: true, ..TabRow::default() }
}

/// 能拖進對話的那一列：`kind` 是 `mr` 或 `issue`
fn referred(kind: &str, one: &Entry, row: TabRow) -> TabRow {
    TabRow { refer: format!("{kind}:{}", one.url), ..row }
}

/// 列的代號是網址：點了就打開它
fn entry(one: &Entry, depth: u32) -> TabRow {
    TabRow {
        id: one.url.clone(),
        text: format!("{} {}", one.reference, one.title).trim_start().to_owned(),
        detail: one.note.clone(),
        detail_tone: one.tone.to_owned(),
        depth,
        ..TabRow::default()
    }
}
