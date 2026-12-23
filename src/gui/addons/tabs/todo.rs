//! 內建的待辦分頁：用 [`Plugin`] 介面交出列、篩選與按鈕，畫面由通用的分頁畫；動作呼叫 `actions::todo`（命令列同一組）。

use std::collections::BTreeSet;
use std::path::Path;
use std::time::Duration;

use crate::actions::{Context, todo};
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::trf;
use am_plugin::{Action, Method, Plugin, Query, Response, TabRow};
use am_todo::{Item, Kind, View, outline, visible};

/// 待辦在狀態列與卡片上沒有東西，間隔只影響分頁開著時的重讀
const INTERVAL: Duration = Duration::from_secs(5);

pub struct Todo {
    context: Context,
    /// 下一個新增的項目加在哪一項底下：代號與文字
    parent: Option<(String, String)>,
    /// 篩選（`open`、`done`、`kind:<類型>`）
    filter: BTreeSet<String>,
}

impl Todo {
    pub const fn new(context: Context) -> Self {
        Self { context, parent: None, filter: BTreeSet::new() }
    }

    /// 做一個動作；失敗的原因顯示在分頁上
    fn act(&mut self, directory: &Path, query: &Query) -> Outcome {
        let item = query.item.as_deref().unwrap_or_default();
        let Some(action) = query.action.as_deref() else {
            return Ok(());
        };
        let context = &self.context;
        match action {
            "submit" => {
                let parent = self.parent.take().map(|(id, _)| id);
                todo::add(context, directory, query.input.as_deref().unwrap_or_default(), Kind::Todo, parent.as_deref())
                    .map(drop)
            }
            "toggle" => {
                let items = todo::list(context, directory)?;
                let done = items.iter().find(|one| one.id == item).is_some_and(|one| one.done);
                todo::set_done(context, directory, item, !done)
            }
            "remove" => todo::remove(context, directory, item),
            "clear-done" => todo::clear_done(context, directory).map(drop),
            "add-child" => {
                let items = todo::list(context, directory)?;
                self.parent = items.iter().find(|one| one.id == item).map(|one| (one.id.clone(), one.text.clone()));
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
                    todo::set_kind(context, directory, item, Kind::parse(name).map_err(Problem::Refused)?)
                } else {
                    Err(Problem::Refused(trf!("Unknown to-do action: {other}", other)))
                }
            }
        }
    }

    fn row(depth: usize, item: &Item) -> TabRow {
        let (icon, tone, spin) = match (item.done, item.kind) {
            (true, _) => ("", "muted", false),
            (false, Kind::Todo) => ("", "", false),
            (false, Kind::Decision) => ("question", "warning", false),
            (false, Kind::Review) => ("eye", "warning", false),
            (false, Kind::Running) => ("spinner", "accent", true),
        };
        let mut menu =
            vec![Action { id: "add-child".to_owned(), title: tr("Add child item").to_owned(), ..Action::default() }];
        menu.extend(Kind::ALL.map(|kind| Action {
            id: format!("kind:{}", kind.name()),
            title: kind.label().to_owned(),
            checked: item.kind == kind,
            section: tr("Type").to_owned(),
            ..Action::default()
        }));
        menu.push(Action { id: "remove".to_owned(), title: tr("Remove this item").to_owned(), ..Action::default() });
        TabRow {
            id: item.id.clone(),
            text: item.text.clone(),
            depth: u32::try_from(depth).unwrap_or_default(),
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

    fn show(&self, directory: &Path, message: String) -> Outcome<Response> {
        let all = todo::list(&self.context, directory)?;
        let view = View::parse(self.filter.iter().map(String::as_str)).map_err(Problem::Refused)?;
        let shown = visible(&all, &view);
        let rows = outline(&shown).into_iter().map(|(depth, item)| Self::row(depth, item)).collect();
        let mut footer = Vec::new();
        if self.parent.is_some() {
            footer.push(Action {
                id: "top-level".to_owned(),
                title: tr("Add at the top level instead").to_owned(),
                ..Action::default()
            });
        }
        if all.iter().any(|one| one.done) {
            footer.push(Action {
                id: "clear-done".to_owned(),
                title: tr("Clear completed").to_owned(),
                ..Action::default()
            });
        }
        let placeholder = self
            .parent
            .as_ref()
            .map_or_else(|| tr("New to-do (Enter)").to_owned(), |(_, text)| trf!("Add under “{text}” (Enter)", text));
        let empty = if all.is_empty() {
            tr("This folder has no to-dos yet.")
        } else if shown.is_empty() {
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
    fn interval(&self) -> Duration {
        INTERVAL
    }

    fn call(&mut self, method: Method, query: &Query) -> Result<Response, String> {
        if method != Method::Tab {
            return Ok(Response::default());
        }
        let directory = query.directory.clone().ok_or_else(|| tr("No folder is selected").to_owned())?;
        let message = self.act(&directory, query).err().map_or_else(String::new, |problem| problem.to_string());
        self.show(&directory, message).map_err(|problem| problem.to_string())
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;

    use am_plugin::{Method, Plugin, Query, Response};

    use super::Todo;
    use crate::actions::Context;

    fn ask(
        plugin: &mut Todo,
        directory: &Path,
        action: Option<&str>,
        item: Option<&str>,
        input: Option<&str>,
    ) -> Response {
        let query = Query {
            directory: Some(directory.to_path_buf()),
            action: action.map(str::to_owned),
            item: item.map(str::to_owned),
            input: input.map(str::to_owned),
            ..Query::default()
        };
        plugin.call(Method::Tab, &query).unwrap()
    }

    fn texts(response: &Response) -> Vec<(u32, &str)> {
        response.rows.iter().map(|row| (row.depth, row.text.as_str())).collect()
    }

    /// 舊的待辦分頁會做的事，通用分頁也都要做得到
    #[test]
    fn everything_the_old_todo_tab_did_still_works() {
        let root = tempfile::tempdir().unwrap();
        let directory = root.path().join("project");
        fs::create_dir_all(&directory).unwrap();
        let mut plugin = Todo::new(Context::at(root.path()));

        assert_eq!(ask(&mut plugin, &directory, None, None, None).lines, ["This folder has no to-dos yet."]);
        ask(&mut plugin, &directory, Some("submit"), None, Some("第一項"));
        let first = ask(&mut plugin, &directory, None, None, None);
        let id = first.rows[0].id.clone();
        assert_eq!(first.placeholder, "New to-do (Enter)");
        assert_eq!(first.rows[0].checked, Some(false));

        // 新增子項目：之後的 Enter 加在它底下，加完回到最上層
        let waiting = ask(&mut plugin, &directory, Some("add-child"), Some(&id), None);
        assert!(waiting.placeholder.contains("第一項") && waiting.footer.iter().any(|one| one.id == "top-level"));
        let nested = ask(&mut plugin, &directory, Some("submit"), None, Some("子項目"));
        assert_eq!(texts(&nested), [(0, "第一項"), (1, "子項目")]);
        assert_eq!(ask(&mut plugin, &directory, None, None, None).placeholder, "New to-do (Enter)");

        // 類型：選單有勾、圖示照類型
        let kind = ask(&mut plugin, &directory, Some("kind:decision"), Some(&id), None);
        assert_eq!((kind.rows[0].icon.as_str(), kind.rows[0].tone.as_str()), ("question", "warning"));
        assert!(kind.rows[0].menu.iter().any(|one| one.id == "kind:decision" && one.checked));
        let running = ask(&mut plugin, &directory, Some("kind:running"), Some(&id), None);
        assert!(running.rows[0].spin);

        // 勾選：完成後圖示消失，出現「清除已完成」；清掉後子項目往上接
        let done = ask(&mut plugin, &directory, Some("toggle"), Some(&id), None);
        assert_eq!(
            (done.rows[0].checked, done.rows[0].icon.as_str(), done.rows[0].tone.as_str()),
            (Some(true), "", "muted")
        );
        assert!(done.footer.iter().any(|one| one.id == "clear-done"));
        let cleared = ask(&mut plugin, &directory, Some("clear-done"), None, None);
        assert_eq!(texts(&cleared), [(0, "子項目")]);

        // 篩選與移除
        let filtered = ask(&mut plugin, &directory, Some("filter:kind:review"), None, None);
        assert_eq!(filtered.lines, ["No to-dos match the filter."]);
        assert!(filtered.filters.iter().any(|one| one.id == "filter:kind:review" && one.checked));
        ask(&mut plugin, &directory, Some("filter:kind:review"), None, None);
        let sub = ask(&mut plugin, &directory, None, None, None).rows[0].id.clone();
        assert_eq!(texts(&ask(&mut plugin, &directory, Some("remove"), Some(&sub), None)), []);
        assert_ne!(ask(&mut plugin, &directory, Some("nonsense"), None, None).message, "");
    }
}
