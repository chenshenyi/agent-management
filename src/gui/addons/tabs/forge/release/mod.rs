//! Releases 分頁：發過的，新的在前。點一個在中間欄看說明與附檔，「＋」在那裡寫新的（見 [`page`]）。

pub mod page;
#[cfg(test)]
mod tests;

use std::path::{Path, PathBuf};

use super::cards::age;
use super::{Lookup, place, sites};
use crate::actions::Context;
use crate::actions::inspect;
use am_core::locale::tr;
use am_forge::Forge;
use am_forge::tracker::release::{self, Release};
use am_plugin::{Action, Jump, Method, Plugin, Query, Response, TabRow};
use page::{NEW, PAGE, Page, SHOW};

/// 分頁與中間欄的頁看的同一份清單：說明與附檔都在裡面
#[derive(Debug, Default, Clone)]
struct Shelf(Lookup<Vec<Release>, (PathBuf, Forge)>);

impl Shelf {
    fn look(&self, top: &Path, forge: Forge, again: bool) {
        let place = top.to_path_buf();
        self.0.refresh(&(top.to_path_buf(), forge), again, move || release::list(&place, forge));
    }

    fn found(&self, top: &Path, forge: Forge) -> (bool, Option<Result<Vec<Release>, String>>) {
        self.0.known(&(top.to_path_buf(), forge))
    }

    fn outdated(&self, top: &Path, forge: Forge) {
        self.0.outdated(&(top.to_path_buf(), forge));
    }
}

#[derive(Debug)]
pub struct Releases {
    context: Context,
    shelf: Shelf,
}

/// 側欄的分頁與中間欄的頁
pub fn pair(context: &Context) -> (Releases, Page) {
    let shelf = Shelf::default();
    (Releases { context: context.clone(), shelf: shelf.clone() }, Page::new(context.clone(), shelf))
}

/// 在中間欄寫 `tag` 的 release；空的是還沒決定標籤
pub fn writes(tag: &str) -> Jump {
    Jump { tab: PAGE.to_owned(), action: format!("{NEW}{tag}") }
}

/// 在中間欄看 `tag` 的 release
pub fn opens(tag: &str) -> Jump {
    Jump { tab: PAGE.to_owned(), action: format!("{SHOW}{tag}") }
}

/// 草稿、還不是正式版；正式版不寫
fn standing(one: &Release) -> Option<&'static str> {
    match (one.draft, one.prerelease) {
        (true, _) => Some(tr("Draft")),
        (false, true) => Some(tr("Pre-release")),
        (false, false) => None,
    }
}

/// 標題說了標籤沒說的事；`v1.0` 的 `1.0` 不算
fn titled(one: &Release) -> bool {
    !one.title.is_empty() && one.title != one.tag && Some(one.title.as_str()) != one.tag.strip_prefix('v')
}

fn row(one: &Release) -> TabRow {
    TabRow {
        id: one.tag.clone(),
        text: if titled(one) { format!("{} {}", one.tag, one.title) } else { one.tag.clone() },
        // 側欄窄，兩樣都寫會被截掉；頁上有時間
        detail: standing(one).map_or_else(|| age(&one.at), str::to_owned),
        detail_tone: if one.draft { "warning" } else { "" }.to_owned(),
        icon: "tag".to_owned(),
        menu: vec![Action::new("web", tr("Open on the web"))],
        // 草稿還沒有標籤可以查
        refer: if one.draft { String::new() } else { format!("release:{}", one.tag) },
        ..TabRow::default()
    }
}

impl Plugin for Releases {
    fn call(&mut self, _method: Method, query: &Query) -> Result<Response, String> {
        self.context.refresh();
        let (top, forge) = place(&self.context, query)?;
        let mut response = Response::default();
        let item = query.item.as_deref().unwrap_or_default();
        match query.action.as_deref() {
            None if !item.is_empty() => {
                response.page = Some(opens(item));
            }
            Some("new") => response.page = Some(writes("")),
            Some("web") => {
                let all = self.shelf.found(&top, forge).1.and_then(Result::ok).unwrap_or_default();
                if let Some(Err(problem)) =
                    all.iter().find(|one| one.tag == item).map(|one| inspect::open_url(&one.url))
                {
                    response.message = problem.to_string();
                }
            }
            _ => {}
        }
        self.shelf.look(&top, forge, query.action.as_deref() == Some("refresh"));
        let (loading, found) = self.shelf.found(&top, forge);
        match found {
            Some(Ok(all)) if all.is_empty() => response.lines.push(tr("No releases yet").to_owned()),
            Some(Ok(all)) => response.rows = all.iter().map(row).collect(),
            Some(Err(problem)) => response.lines.push(problem),
            None => {}
        }
        self.shelf.0.tell(&(top.clone(), forge), &mut response);
        if loading {
            response.lines.push(tr("Loading…").to_owned());
        }
        response.pending = loading;
        response.toggles = sites(&self.context, &top, forge);
        response.corner = vec![
            Action::new("new", tr("New release")).icon("plus"),
            Action::new("refresh", tr("Refresh")).icon("refresh"),
        ];
        Ok(response)
    }
}
