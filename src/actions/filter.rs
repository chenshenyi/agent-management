//! 側欄的篩選：有哪些、選了哪些會變成什麼條件。視窗與命令列都呼叫這裡。

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use super::Context;
use crate::model::workspace::filter::{Only, apply};
use crate::model::workspace::tree::Line;
use am_core::locale::{Msg, msg, tr};
use am_core::problem::{Outcome, Problem};
use am_core::trf;
use am_todo::Kind;

pub const REPOS: &str = "repos";
pub const SESSIONS: &str = "sessions";
pub const TODO: &str = "todo";
/// plugin 的篩選：`plugin:<名稱>`
pub const PLUGIN: &str = "plugin:";
/// 標了某個狀態的：`status:<名稱>`
pub const STATUS: &str = "status:";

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
    /// 選單上的分組標題；待辦、狀態與 plugin 組裡選多項是「任一項符合」，其餘都要符合
    pub section: Msg,
}

pub const SECTION_SCOPE: Msg = msg("Show");
pub const SECTION_TODO: Msg = msg("To-do");
pub const SECTION_STATUS: Msg = msg("Status");
pub const SECTION_PLUGIN: Msg = msg("From extensions");

fn choice(key: &str, label: &str, section: Msg) -> Choice {
    Choice { key: key.to_owned(), label: label.to_owned(), section }
}

/// 內建的篩選；待辦的在待辦 plugin 移除時不列，狀態列出正在用的
pub fn builtin(context: &Context, statuses: &BTreeSet<String>) -> Vec<Choice> {
    let mut found =
        vec![choice(REPOS, tr("Repos only"), SECTION_SCOPE), choice(SESSIONS, tr("With sessions only"), SECTION_SCOPE)];
    if context.enabled("todo") {
        found.push(choice(TODO, tr("Has unfinished to-dos"), SECTION_TODO));
        found.extend(Kind::ALL.map(|kind| {
            choice(&format!("{TODO}:{}", kind.name()), &trf!("Type is “{kind}”", kind = kind.label()), SECTION_TODO)
        }));
    }
    found.extend(statuses.iter().map(|one| choice(&format!("{STATUS}{one}"), one, SECTION_STATUS)));
    found
}

/// 條件代號對應的 plugin 名稱
pub fn plugin_name(key: &str) -> Option<&str> {
    key.strip_prefix(PLUGIN)
}

/// 把選了的條件變成 [`Only`]；不認得的代號是錯誤，plugin 還沒回答的先不算。
/// 待辦、狀態、plugin 各自合成一組（組內任一項符合），組與組之間都要符合
pub fn resolve(context: &Context, search: &Search) -> Outcome<Only> {
    let mut only = Only::default();
    let mut todos: Option<BTreeSet<PathBuf>> = None;
    let mut plugins: Option<BTreeSet<PathBuf>> = None;
    let mut marked: Option<BTreeSet<PathBuf>> = None;
    let mut all_todos = None;
    for key in &search.only {
        match key.as_str() {
            REPOS => only.repos = true,
            SESSIONS => only.sessions = true,
            other => {
                if let Some(name) = plugin_name(other) {
                    if let Some(found) = search.found.get(name) {
                        plugins.get_or_insert_with(BTreeSet::new).extend(found.iter().cloned());
                    }
                } else if let Some(status) = other.strip_prefix(STATUS) {
                    let all = context.workspace.load()?.statuses;
                    let found = all.into_iter().filter(|(_, one)| one == status).map(|(path, _)| path);
                    marked.get_or_insert_with(BTreeSet::new).extend(found);
                } else if let Some(kind) =
                    other.strip_prefix(TODO).filter(|rest| rest.is_empty() || rest.starts_with(':'))
                {
                    let kind = match kind.strip_prefix(':') {
                        Some(name) => Some(Kind::parse(name).map_err(Problem::Refused)?),
                        None => None,
                    };
                    if all_todos.is_none() {
                        all_todos = Some(context.todos.load()?);
                    }
                    if let Some(all) = all_todos.as_ref() {
                        todos.get_or_insert_with(BTreeSet::new).extend(all.open_in(kind));
                    }
                } else {
                    return Err(Problem::Refused(trf!("Unknown filter: {other}", other)));
                }
            }
        }
    }
    only.folders.extend(todos);
    only.folders.extend(marked);
    only.folders.extend(plugins);
    Ok(only)
}

/// 篩選整棵樹（要是全部展開的）
pub fn run(context: &Context, lines: Vec<Line>, search: &Search) -> Outcome<Vec<Line>> {
    if search.is_empty() {
        return Ok(lines);
    }
    Ok(apply(lines, &search.text, &resolve(context, search)?))
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::path::PathBuf;

    use super::{Search, resolve};
    use crate::actions::Context;
    use crate::model::workspace::Workspace;
    use am_todo::{Item, Kind, Owner};

    fn item(kind: Kind) -> Item {
        Item {
            id: "a".into(),
            text: "t".into(),
            done: false,
            created_at: String::new(),
            kind,
            parent: None,
            session: None,
            wait: None,
            owner: Owner::Agent,
        }
    }

    fn search(keys: &[&str]) -> Search {
        Search { only: keys.iter().map(|key| (*key).to_owned()).collect(), ..Search::default() }
    }

    #[test]
    fn todo_kinds_are_alternatives_and_other_sections_still_have_to_match() {
        let root = tempfile::tempdir().expect("temp dir");
        let context = Context::at(root.path());
        context
            .todos
            .update(|todos| {
                todos.lists.insert(PathBuf::from("/a"), vec![item(Kind::Decision)]);
                todos.lists.insert(PathBuf::from("/b"), vec![item(Kind::Review)]);
                Ok(())
            })
            .expect("write todos");

        let both = resolve(&context, &search(&["todo:decision", "todo:review"])).expect("resolve");
        assert_eq!(both.folders.len(), 1, "same section: one union set");
        assert_eq!(both.folders[0], BTreeSet::from([PathBuf::from("/a"), PathBuf::from("/b")]));

        let mut with_plugin = search(&["todo:decision", "plugin:x"]);
        with_plugin.found.insert("x".into(), BTreeSet::from([PathBuf::from("/b")]));
        assert_eq!(resolve(&context, &with_plugin).expect("resolve").folders.len(), 2, "different sections: AND");

        let marked = |workspace: &mut Workspace| {
            workspace.statuses.insert(PathBuf::from("/a"), "merged".to_owned());
            Ok(())
        };
        context.workspace.update(marked).expect("write statuses");
        let status = resolve(&context, &search(&["status:merged", "status:unused"])).expect("resolve");
        assert_eq!(status.folders, [BTreeSet::from([PathBuf::from("/a")])]);

        let waiting = search(&["plugin:x"]);
        assert!(resolve(&context, &waiting).expect("resolve").folders.is_empty(), "unanswered plugin is ignored");
        assert!(resolve(&context, &search(&["nope"])).is_err());
    }
}
