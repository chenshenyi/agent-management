//! 內建的待辦分頁：用 [`Plugin`] 介面交出列、篩選與按鈕，畫面由通用的分頁畫；動作呼叫 `actions::todo`（命令列同一組）。

mod rows;

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use self::rows::List;
use crate::actions::todo::Listed;
use crate::actions::{Context, inspect, todo};
use crate::gui::addons::tabs::directory;
use crate::gui::addons::tabs::tree::Tree;
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::trf;
use am_plugin::{Action, Confirm, Method, Plugin, Query, Response};
use am_todo::{Change, Item, Kind, Owner, Step, View, Waits, is_web, outline};

pub struct Todo {
    context: Context,
    /// 輸入框的字要給哪一項；沒有是新增一項
    target: Option<Target>,
    /// 篩選（`open`、`done`、`kind:<類型>`、`waiting:<等誰>`）
    filter: BTreeSet<String>,
    tree: Tree,
}

/// 輸入框的字給哪一項
struct Target {
    directory: PathBuf,
    id: String,
    text: String,
    /// 寫的是它在等什麼，不是新增子項目
    waits: bool,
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

/// 做完動作要給使用者看的
enum Told {
    Message(String),
    Ask(Confirm),
}

impl Default for Told {
    fn default() -> Self {
        Self::Message(String::new())
    }
}

impl Todo {
    pub fn new(context: Context) -> Self {
        Self { context, target: None, filter: BTreeSet::new(), tree: Tree::default() }
    }

    /// 送出輸入框的字
    fn submit(&mut self, directory: &Path, text: &str) -> Outcome {
        let context = &self.context;
        match self.target.take() {
            Some(Target { directory: home, id, waits: true, .. }) => {
                // 貼了網址就記成看進度的地方
                let (links, words): (Vec<&str>, Vec<&str>) = text.split_whitespace().partition(|one| is_web(one));
                let link = links.first().map(|one| (*one).to_owned());
                let change = Change { what: Some(words.join(" ")), link, ..Change::default() };
                todo::set(context, &home, &id, change)
            }
            Some(Target { directory: home, id, .. }) => {
                let new = todo::New { text, parent: Some(&id), ..todo::New::default() };
                todo::add(context, &home, new).map(drop)
            }
            None => todo::add(context, directory, todo::New { text, ..todo::New::default() }).map(drop),
        }
    }

    /// 改一項的類型、等誰、誰做；不認得的動作是錯誤
    fn revise(&mut self, home: &Path, item: Option<Item>, action: &str) -> Outcome {
        let (Some(item), Some((what, name))) = (item, action.split_once(':')) else {
            return Err(Problem::Refused(trf!("Unknown to-do action: {other}", other = action)));
        };
        let change = match what {
            "kind" => {
                return todo::set_kind(&self.context, home, &item.id, Kind::parse(name).map_err(Problem::Refused)?);
            }
            "wait" if name == "none" => Change { wait: Step::Clear, ..Change::default() },
            "wait" => {
                let who = Waits::parse(name).map_err(Problem::Refused)?;
                // 接著打的字就是它在等什麼
                self.target = Some(Target {
                    directory: home.to_path_buf(),
                    id: item.id.clone(),
                    text: item.text.clone(),
                    waits: true,
                });
                Change { wait: Step::For(who), ..Change::default() }
            }
            "owner" => {
                let owner = if item.owner == Owner::User { Owner::Agent } else { Owner::User };
                Change { owner: Some(owner), ..Change::default() }
            }
            _ => return Err(Problem::Refused(trf!("Unknown to-do action: {other}", other = action))),
        };
        todo::set(&self.context, home, &item.id, change)
    }

    /// 使用者做完了，請記下它的 session 接著做；那個 session 不在時先問要不要開新的
    fn tell(&self, home: &Path, item: &Item, asked: bool) -> Outcome<Told> {
        if asked || todo::has_author(&self.context, item) {
            return todo::done_tell(&self.context, home, &item.id, asked).map(Told::Message);
        }
        Ok(Told::Ask(Confirm {
            title: tr("Start a new session?").to_owned(),
            text: trf!("The session that wrote “{text}” is gone.", text = item.text),
            label: tr("Start and tell it").to_owned(),
            action: "tell-new".to_owned(),
            item: item.id.clone(),
            ..Confirm::default()
        }))
    }

    /// 做一個動作；失敗的原因顯示在分頁上
    fn act(&mut self, directory: &Path, query: &Query) -> Outcome<Told> {
        let item = query.item.as_deref().unwrap_or_default();
        let Some(action) = query.action.as_deref() else {
            if !item.is_empty() {
                self.tree.toggle(item);
            }
            return Ok(Told::default());
        };
        let context = &self.context;
        // 底下資料夾的項目要改它自己那一份；項目剛好不見了就照目前的資料夾，由動作說找不到
        let owner = if item.is_empty() { None } else { owner(todo::below(context, directory)?, item) };
        let (home, target) = owner.map_or_else(|| (directory.to_path_buf(), None), |(home, one)| (home, Some(one)));
        match action {
            "submit" => self.submit(directory, query.input.as_deref().unwrap_or_default()),
            "toggle" => {
                let done = target.is_some_and(|one| one.done);
                todo::set_done(context, &home, item, !done)
            }
            "remove" => todo::remove(context, &home, item),
            "clear-done" => todo::clear_done(context, directory, true).map(drop),
            "add-child" => {
                self.target = target.map(|one| Target { directory: home, id: one.id, text: one.text, waits: false });
                Ok(())
            }
            "top-level" => {
                self.target = None;
                Ok(())
            }
            "tell" | "tell-new" => {
                let Some(one) = target else { return Ok(Told::default()) };
                return self.tell(&home, &one, action == "tell-new");
            }
            "link" => {
                let link = target.and_then(|one| one.wait).map_or_default(|wait| wait.link);
                inspect::open_url(&link)
            }
            other => {
                let Some(key) = other.strip_prefix("filter:") else {
                    return self.revise(&home, target, other).map(|()| Told::default());
                };
                if !self.filter.remove(key) {
                    self.filter.insert(key.to_owned());
                }
                Ok(())
            }
        }
        .map(|()| Told::default())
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
        found.extend(Waits::ALL.map(|one| option(format!("waiting:{}", one.name()), one.label(), tr("Waiting for"))));
        found
    }

    fn show(&self, directory: &Path, session: Option<&str>, told: Told) -> Outcome<Response> {
        let all = todo::below(&self.context, directory)?;
        let view = View::parse(self.filter.iter().map(String::as_str)).map_err(Problem::Refused)?;
        let rows = List { context: &self.context, tree: &self.tree }.rows(directory, session, &all, &view);
        let mut footer = Vec::new();
        if let Some(target) = &self.target {
            let other = if target.waits { tr("Leave it out") } else { tr("Add at the top level instead") };
            footer.push(Action::new("top-level", other));
        }
        if all.iter().flat_map(|one| &one.items).any(|one| one.done) {
            footer.push(Action::new("clear-done", tr("Clear completed")));
        }
        let placeholder = self.target.as_ref().map_or_else(
            || tr("New to-do (Enter)").to_owned(),
            |one| {
                if one.waits {
                    trf!("What “{text}” is waiting for, with a link if there is one (Enter)", text = one.text)
                } else {
                    trf!("Add under “{text}” (Enter)", text = one.text)
                }
            },
        );
        let empty = if all.is_empty() {
            tr("This folder has no to-dos yet.")
        } else if rows.is_empty() {
            tr("No to-dos match the filter.")
        } else {
            ""
        };
        let line = if empty.is_empty() {
            let done = all.iter().flat_map(|one| &one.items).filter(|one| one.done).count();
            let open = all.iter().map(|one| one.items.len()).sum::<usize>().saturating_sub(done);
            trf!("{open} to do, {done} completed", open, done)
        } else {
            empty.to_owned()
        };
        // 還沒有東西可以篩
        let filters = if all.is_empty() { Vec::new() } else { self.filters() };
        let (message, confirm) = match told {
            Told::Message(message) => (message, None),
            Told::Ask(confirm) => (String::new(), Some(confirm)),
        };
        Ok(Response { placeholder, rows, filters, footer, lines: vec![line], message, confirm, ..Response::default() })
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
        let told = self.act(&directory, query).unwrap_or_else(|problem| Told::Message(problem.to_string()));
        self.show(&directory, query.session.as_deref(), told).map_err(|problem| problem.to_string())
    }
}

#[cfg(test)]
mod tests;
