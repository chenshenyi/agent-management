//! 內建的待辦分頁：用 [`Plugin`] 介面交出列、篩選與按鈕，畫面由通用的分頁畫；動作呼叫 `actions::todo`（命令列同一組）。

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use crate::actions::todo::Listed;
use crate::actions::{Context, todo};
use crate::gui::addons::tabs::directory;
use crate::gui::addons::tabs::tree::{Place, Tree};
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::trf;
use am_plugin::{Action, Method, Plugin, Query, Response, TabRow};
use am_todo::{Item, Kind, View, outline, visible};

pub struct Todo {
    context: Context,
    /// 下一個新增的項目加在哪一項底下
    parent: Option<Parent>,
    /// 篩選（`open`、`done`、`kind:<類型>`）
    filter: BTreeSet<String>,
    tree: Tree,
}

struct Parent {
    directory: PathBuf,
    id: String,
    text: String,
}

/// 一個最上層的項目，與它底下的（各自的深度）
type Branch = Vec<(usize, Item)>;

/// 照最上層的項目切開
fn branches(items: &[Item]) -> Vec<Branch> {
    let mut found: Vec<Branch> = Vec::new();
    for (depth, item) in outline(items) {
        match found.last_mut().filter(|_| depth > 0) {
            Some(last) => last.push((depth, item.clone())),
            None => found.push(vec![(depth, item.clone())]),
        }
    }
    found
}

/// 項目在哪個資料夾的清單裡
fn owner(folders: Vec<Listed>, id: &str) -> Option<(PathBuf, Item)> {
    folders.into_iter().find_map(|one| {
        let item = one.items.into_iter().find(|item| item.id == id)?;
        Some((one.directory, item))
    })
}

impl Todo {
    pub fn new(context: Context) -> Self {
        Self { context, parent: None, filter: BTreeSet::new(), tree: Tree::default() }
    }

    /// 做一個動作；失敗的原因顯示在分頁上
    fn act(&mut self, directory: &Path, query: &Query) -> Outcome {
        let item = query.item.as_deref().unwrap_or_default();
        let Some(action) = query.action.as_deref() else {
            if !item.is_empty() {
                self.tree.toggle(item);
            }
            return Ok(());
        };
        let context = &self.context;
        // 底下資料夾的項目要改它自己那一份；項目剛好不見了就照目前的資料夾，由動作說找不到
        let owner = if item.is_empty() { None } else { owner(todo::below(context, directory)?, item) };
        let (home, target) = owner.map_or_else(|| (directory.to_path_buf(), None), |(home, one)| (home, Some(one)));
        match action {
            "submit" => {
                let text = query.input.as_deref().unwrap_or_default();
                let parent = self.parent.take();
                let (place, id) =
                    parent.as_ref().map_or((directory, None), |one| (&one.directory, Some(one.id.as_str())));
                todo::add(context, place, text, Kind::Todo, id, None).map(drop)
            }
            "toggle" => {
                let done = target.is_some_and(|one| one.done);
                todo::set_done(context, &home, item, !done)
            }
            "remove" => todo::remove(context, &home, item),
            "clear-done" => todo::clear_done(context, directory, true).map(drop),
            "add-child" => {
                self.parent = target.map(|one| Parent { directory: home, id: one.id, text: one.text });
                Ok(())
            }
            "top-level" => {
                self.parent = None;
                Ok(())
            }
            other => {
                if let Some(key) = other.strip_prefix("filter:") {
                    if !self.filter.remove(key) {
                        self.filter.insert(key.to_owned());
                    }
                    Ok(())
                } else if let Some(name) = other.strip_prefix("kind:") {
                    todo::set_kind(context, &home, item, Kind::parse(name).map_err(Problem::Refused)?)
                } else {
                    Err(Problem::Refused(trf!("Unknown to-do action: {other}", other)))
                }
            }
        }
    }

    /// 一個項目與底下的；收起來的那一層以下不畫。`nested` 是清單裡有箭頭，沒有箭頭的要對齊
    fn draw(&self, branch: Branch, base: u32, nested: bool) -> Vec<TabRow> {
        let mut rows = Vec::new();
        let mut hidden = usize::MAX;
        let mut left = branch.into_iter().peekable();
        while let Some((depth, item)) = left.next() {
            let parent = left.peek().is_some_and(|(next, _)| *next > depth);
            if depth > hidden {
                continue;
            }
            let open = self.tree.open(&item.id);
            hidden = if open { usize::MAX } else { depth };
            let depth = u32::try_from(depth).unwrap_or_default().saturating_add(base);
            rows.push(TabRow { expanded: parent.then_some(open), leaf: nested && !parent, ..Self::row(depth, &item) });
        }
        rows
    }

    fn row(depth: u32, item: &Item) -> TabRow {
        let (icon, tone, spin) = match (item.done, item.kind) {
            (true, _) => ("", "muted", false),
            (false, Kind::Todo) => ("", "", false),
            (false, Kind::Decision) => ("question", "warning", false),
            (false, Kind::Review) => ("eye", "warning", false),
            (false, Kind::Running) => ("spinner", "accent", true),
        };
        let mut menu = vec![Action::new("add-child", tr("Add child item"))];
        menu.extend(Kind::ALL.map(|kind| Action {
            id: format!("kind:{}", kind.name()),
            title: kind.label().to_owned(),
            checked: item.kind == kind,
            section: tr("Type").to_owned(),
            ..Action::default()
        }));
        menu.push(Action::new("remove", tr("Remove this item")));
        TabRow {
            id: item.id.clone(),
            text: item.text.clone(),
            depth,
            checked: Some(item.done),
            icon: icon.to_owned(),
            spin,
            tone: tone.to_owned(),
            menu,
            ..TabRow::default()
        }
    }

    fn filters(&self) -> Vec<Action> {
        let option = |key: String, title: &str, section: &str| Action {
            checked: self.filter.contains(&key),
            id: format!("filter:{key}"),
            title: title.to_owned(),
            section: section.to_owned(),
            ..Action::default()
        };
        let mut found = vec![
            option("open".into(), tr("Not done"), tr("Status")),
            option("done".into(), tr("Completed"), tr("Status")),
        ];
        found.extend(Kind::ALL.map(|kind| option(format!("kind:{}", kind.name()), kind.label(), tr("Type"))));
        found
    }

    fn show(&self, directory: &Path, session: Option<&str>, message: String) -> Outcome<Response> {
        let all = todo::below(&self.context, directory)?;
        let view = View::parse(self.filter.iter().map(String::as_str)).map_err(Problem::Refused)?;
        let shown: Vec<(&Listed, Branch)> = all
            .iter()
            .flat_map(|one| branches(&visible(&one.items, &view)).into_iter().map(move |branch| (one, branch)))
            .collect();
        let nested = shown.iter().any(|(_, branch)| branch.len() > 1);
        let sessions: Vec<Option<String>> =
            shown.iter().map(|(_, branch)| branch.first().and_then(|(_, item)| item.session.clone())).collect();
        let placed = shown.into_iter().zip(&sessions).map(|((one, branch), author)| {
            let place =
                Place { directory: &one.directory, repository: one.repository.as_deref(), session: author.as_deref() };
            (place, branch)
        });
        let rows = self.tree.rows(&self.context, directory, session, placed.collect(), |branch, depth| {
            self.draw(branch, depth, nested)
        });
        let mut footer = Vec::new();
        if self.parent.is_some() {
            footer.push(Action::new("top-level", tr("Add at the top level instead")));
        }
        if all.iter().flat_map(|one| &one.items).any(|one| one.done) {
            footer.push(Action::new("clear-done", tr("Clear completed")));
        }
        let placeholder = self.parent.as_ref().map_or_else(
            || tr("New to-do (Enter)").to_owned(),
            |one| trf!("Add under “{text}” (Enter)", text = one.text),
        );
        let empty = if all.is_empty() {
            tr("This folder has no to-dos yet.")
        } else if rows.is_empty() {
            tr("No to-dos match the filter.")
        } else {
            ""
        };
        let lines = if empty.is_empty() { Vec::new() } else { vec![empty.to_owned()] };
        // 還沒有東西可以篩
        let filters = if all.is_empty() { Vec::new() } else { self.filters() };
        Ok(Response { placeholder, rows, filters, footer, lines, message, ..Response::default() })
    }
}

impl Plugin for Todo {
    fn call(&mut self, method: Method, query: &Query) -> Result<Response, String> {
        if method != Method::Tab {
            return Ok(Response::default());
        }
        let directory = directory(query)?;
        // 存的是正規化過的路徑，要跟它比
        let directory = directory.canonicalize().unwrap_or(directory);
        let message = self.act(&directory, query).err().map_or_else(String::new, |problem| problem.to_string());
        self.show(&directory, query.session.as_deref(), message).map_err(|problem| problem.to_string())
    }
}

#[cfg(test)]
mod tests;
