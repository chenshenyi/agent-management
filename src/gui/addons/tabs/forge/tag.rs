//! 標籤分頁：這個 repo 的標籤，新的在前；點一個在中間欄看它指到的 commit。

use std::iter;

use super::heading;
use crate::actions::Context;
use crate::actions::inspect::Target;
use crate::gui::addons::tabs::directory;
use am_core::locale::tr;
use am_core::time::ago;
use am_git::tags;
use am_plugin::{Action, Method, Plugin, Query, Response, Show, TabRow};

#[derive(Debug)]
pub struct Tags {
    context: Context,
}

impl Tags {
    pub const fn new(context: Context) -> Self {
        Self { context }
    }
}

impl Plugin for Tags {
    fn call(&mut self, _method: Method, query: &Query) -> Result<Response, String> {
        self.context.refresh();
        let target = Target::open(&directory(query)?).map_err(|problem| problem.to_string())?;
        let top = target.repository().map_err(|problem| problem.to_string())?;
        let found = tags::list(top).map_err(|problem| problem.to_string())?;
        let picked = query.item.as_deref().filter(|_| query.action.is_none());
        let commit = picked.and_then(|name| found.iter().find(|one| one.name == name)).map(|one| one.commit.clone());
        let rows = found.iter().map(|one| TabRow {
            id: one.name.clone(),
            text: one.name.clone(),
            detail: ago(one.at),
            depth: 1,
            ..TabRow::default()
        });
        Ok(Response {
            rows: iter::once(heading(tr("Tags"), found.len())).chain(rows).collect(),
            corner: vec![Action::new("refresh", tr("Refresh")).icon("refresh")],
            show: commit.map(|commit| Show { commit, ..Show::default() }),
            ..Response::default()
        })
    }
}
