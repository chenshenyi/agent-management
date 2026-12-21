//! 側欄的篩選：有哪些、選了哪些會變成什麼條件。視窗與命令列都呼叫這裡。

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use super::Context;
use crate::model::workspace::filter::{Only, apply};
use crate::model::workspace::tree::Line;
use am_core::problem::{Outcome, Problem};
use am_todo::Kind;

pub const REPOS: &str = "repos";
pub const SESSIONS: &str = "sessions";
pub const TODO: &str = "todo";
/// plugin 的篩選：`plugin:<名稱>`
pub const PLUGIN: &str = "plugin:";

/// 一次篩選：搜尋字、選了哪些條件，與 plugin 已經回答的結果
#[derive(Debug, Default, Clone)]
pub struct Search {
    pub text: String,
    pub only: BTreeSet<String>,
    /// plugin 名稱 → 它說符合的路徑（還沒回答的沒有）
    pub found: BTreeMap<String, BTreeSet<PathBuf>>,
}

impl Search {
    pub fn is_empty(&self) -> bool {
        self.text.trim().is_empty() && self.only.is_empty()
    }
}

/// 選單上的一項
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choice {
    pub key: String,
    pub label: String,
}

fn choice(key: &str, label: &str) -> Choice {
    Choice { key: key.to_owned(), label: label.to_owned() }
}

/// 內建的篩選；待辦的在待辦 plugin 移除時不列
pub fn builtin(context: &Context) -> Vec<Choice> {
    let mut found = vec![choice(REPOS, "只有 repo"), choice(SESSIONS, "有 session 的")];
    if context.config.enabled("todo") {
        found.push(choice(TODO, "有待辦（任何狀態）"));
        found.extend(
            Kind::ALL.map(|kind| choice(&format!("{TODO}:{}", kind.name()), &format!("待辦狀態：{}", kind.label()))),
        );
    }
    found
}

/// 條件代號對應的 plugin 名稱
pub fn plugin_name(key: &str) -> Option<&str> {
    key.strip_prefix(PLUGIN)
}

/// 把選了的條件變成 [`Only`]；不認得的代號是錯誤，plugin 還沒回答的先不算
pub fn resolve(context: &Context, search: &Search) -> Outcome<Only> {
    let mut only = Only::default();
    let mut todos = None;
    for key in &search.only {
        match key.as_str() {
            REPOS => only.repos = true,
            SESSIONS => only.sessions = true,
            other => {
                if let Some(name) = plugin_name(other) {
                    only.folders.extend(search.found.get(name).cloned());
                } else if let Some(kind) =
                    other.strip_prefix(TODO).filter(|rest| rest.is_empty() || rest.starts_with(':'))
                {
                    let kind = match kind.strip_prefix(':') {
                        Some(name) => Some(Kind::parse(name).map_err(Problem::Refused)?),
                        None => None,
                    };
                    if todos.is_none() {
                        todos = Some(context.todos.load()?);
                    }
                    only.folders.extend(todos.as_ref().map(|all| all.open_in(kind)));
                } else {
                    return Err(Problem::Refused(format!("不認得的篩選：{other}")));
                }
            }
        }
    }
    Ok(only)
}

/// 篩選整棵樹（要是全部展開的）
pub fn run(context: &Context, lines: Vec<Line>, search: &Search) -> Outcome<Vec<Line>> {
    if search.is_empty() {
        return Ok(lines);
    }
    Ok(apply(lines, &search.text, &resolve(context, search)?))
}
