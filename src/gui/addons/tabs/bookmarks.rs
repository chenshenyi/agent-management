//! 內建的書籤分頁：自己的在上面，上層資料夾的一層一層列在下面；動作呼叫 `actions::web`（命令列同一組）。

use std::fs;
use std::path::Path;
use std::time::Duration;

use super::places;
use crate::actions::Context;
use crate::actions::session::open;
use crate::actions::web::{self, bookmarks, short};
use crate::model::bookmark::Bookmark;
use crate::model::plugins;
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::trf;
use am_plugin::{Action, Choose, Confirm, Field, Method, Plugin, Query, Response, TabRow};

const INTERVAL: Duration = Duration::from_secs(5);

/// 新增或編輯中的內容；`id` 是正在改的那一個
#[derive(Default)]
struct Form {
    id: Option<String>,
    title: String,
    address: String,
}

pub struct Bookmarks {
    context: Context,
    /// 開著的表單；`None` 是看清單
    form: Option<Form>,
}

fn button(id: &str, title: &str, icon: &str) -> Action {
    Action { id: id.to_owned(), title: title.to_owned(), icon: icon.to_owned(), ..Action::default() }
}

fn folder(path: &Path) -> String {
    path.file_name().map_or_else(|| path.display().to_string(), |name| name.to_string_lossy().into_owned())
}

impl Form {
    fn show(&self, message: String) -> Response {
        let field = |id: &str, placeholder: &str, value: &str| Field {
            id: id.to_owned(),
            placeholder: placeholder.to_owned(),
            value: value.to_owned(),
            ..Field::default()
        };
        let save = if self.id.is_some() { tr("Save") } else { tr("Add") };
        Response {
            fields: vec![
                field("address", tr("Address, such as localhost:5173"), &self.address),
                field("title", tr("Name (the address if empty)"), &self.title),
            ],
            commands: vec![button("save", save, ""), button("cancel", tr("Cancel"), "")],
            message,
            ..Response::default()
        }
    }
}

impl Bookmarks {
    pub const fn new(context: Context) -> Self {
        Self { context, form: None }
    }

    fn save(&mut self, directory: &Path) -> Outcome {
        if let Some(form) = &self.form {
            match &form.id {
                Some(id) => bookmarks::edit(&self.context, id, Some(&form.title), Some(&form.address))?,
                None => bookmarks::add(&self.context, directory, &form.title, &form.address)?,
            };
            self.form = None;
        }
        Ok(())
    }

    /// 做一個動作；回傳要顯示的字與要問使用者的事
    fn act(&mut self, directory: &Path, query: &Query) -> Outcome<Response> {
        let item = query.item.as_deref().unwrap_or_default();
        let input = || query.input.clone().unwrap_or_default();
        let get = || bookmarks::get(&self.context, item);
        let mut out = Response::default();
        match query.action.as_deref() {
            None if item.is_empty() => {}
            None | Some("open") => web::open(&self.context, &get()?.address, false)?,
            Some("browser") => web::open(&self.context, &get()?.address, true)?,
            Some("copy") => open::copy(&get()?.address)?,
            Some("new") => self.form = Some(Form::default()),
            Some("edit") => {
                let Bookmark { id, title, address, .. } = get()?;
                self.form = Some(Form { id: Some(id), title, address });
            }
            Some("cancel") => self.form = None,
            // 欄位裡按 Enter 也是儲存；最後打的字先收下
            Some("submit:title") => {
                self.fill("title", input());
                self.save(directory)?;
            }
            Some("submit:address") => {
                self.fill("address", input());
                self.save(directory)?;
            }
            Some("save") => self.save(directory)?,
            Some("set:title") => self.fill("title", input()),
            Some("set:address") => self.fill("address", input()),
            Some("move") => {
                let one = get()?;
                out.choose = Some(Choose {
                    title: trf!("Move “{title}” to", title = one.title),
                    options: places::list(&self.context, &one.directory)?,
                    action: "move-to".to_owned(),
                    item: one.id,
                });
            }
            Some("move-to") => {
                let moved = bookmarks::relocate(&self.context, item, Path::new(&input()))?;
                out.message = trf!("Moved to {folder}", folder = folder(&moved.directory));
            }
            Some("remove") => {
                let one = get()?;
                out.confirm = Some(Confirm {
                    title: tr("Remove bookmark").to_owned(),
                    text: trf!(
                        "“{title}” will be removed from {folder} and the folders inside it.",
                        title = one.title,
                        folder = folder(&one.directory)
                    ),
                    label: tr("Remove").to_owned(),
                    action: "confirm-remove".to_owned(),
                    item: one.id,
                    ..Confirm::default()
                });
            }
            Some("confirm-remove") => bookmarks::remove(&self.context, item)?,
            Some(action) => return Err(Problem::Refused(trf!("Unknown action: {action}", action))),
        }
        Ok(out)
    }

    /// 表單關掉之後才到的輸入沒有地方放，不是錯誤
    fn fill(&mut self, field: &str, input: String) {
        if let Some(form) = &mut self.form {
            if field == "title" { form.title = input } else { form.address = input }
        }
    }

    fn row(&self, one: &Bookmark, depth: u32) -> TabRow {
        let mut menu = vec![
            button("open", tr("Open"), ""),
            button("browser", tr("Open in browser"), ""),
            button("copy", tr("Copy address"), ""),
            button("edit", tr("Edit…"), ""),
            button("move", tr("Move to…"), ""),
            button("remove", tr("Remove…"), ""),
        ];
        if !plugins::enabled(&self.context.config, web::PLUGIN) {
            // 沒有網頁 plugin 時「打開」就是用瀏覽器
            menu.retain(|action| action.id != "browser");
        }
        let detail = short(&one.address);
        TabRow {
            id: one.id.clone(),
            text: one.title.clone(),
            detail: if detail == one.title { String::new() } else { detail.to_owned() },
            depth,
            icon: "bookmark".to_owned(),
            buttons: vec![
                button("browser", tr("Open in browser"), "external"),
                button("edit", tr("Edit…"), "pencil"),
                button("remove", tr("Remove…"), "close"),
            ],
            menu,
            ..TabRow::default()
        }
    }

    fn show(&self, directory: &Path, message: String) -> Outcome<Response> {
        if let Some(form) = &self.form {
            return Ok(form.show(message));
        }
        let here = fs::canonicalize(directory).ok();
        let mut rows = Vec::new();
        for (place, found) in bookmarks::levels(&self.context, directory)? {
            let own = Some(&place) == here.as_ref();
            if !own {
                rows.push(TabRow {
                    text: trf!("From {folder}", folder = folder(&place)),
                    tone: "muted".to_owned(),
                    ..TabRow::default()
                });
            }
            rows.extend(found.iter().map(|one| self.row(one, u32::from(!own))));
        }
        let lines = if rows.is_empty() {
            vec![tr("No bookmarks yet. Press + above to add one; folders inside this one will see it too.").to_owned()]
        } else {
            Vec::new()
        };
        Ok(Response {
            toggles: vec![button("new", tr("New bookmark"), "plus")],
            menu: vec![button("new", tr("New bookmark…"), "")],
            rows,
            lines,
            message,
            ..Response::default()
        })
    }
}

impl Plugin for Bookmarks {
    fn interval(&self) -> Duration {
        INTERVAL
    }

    fn call(&mut self, method: Method, query: &Query) -> Result<Response, String> {
        if method != Method::Tab {
            return Ok(Response::default());
        }
        let directory = query.directory.clone().ok_or_else(|| tr("No folder is selected").to_owned())?;
        self.context.refresh();
        let failed = |problem: Problem| Response { message: problem.to_string(), ..Response::default() };
        let Response { message, confirm, choose, .. } = self.act(&directory, query).unwrap_or_else(failed);
        let shown = self.show(&directory, message).map_err(|problem| problem.to_string())?;
        Ok(Response { confirm, choose, ..shown })
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;

    use am_plugin::{Method, Plugin as _, Query, Response};

    use super::Bookmarks;
    use crate::actions::Context;

    fn ask(plugin: &mut Bookmarks, directory: &Path, action: &str, item: &str, input: &str) -> Response {
        let given = |text: &str| Some(text.to_owned()).filter(|one| !one.is_empty());
        let query = Query {
            directory: Some(directory.to_path_buf()),
            action: given(action),
            item: given(item),
            input: Some(input.to_owned()),
            ..Query::default()
        };
        plugin.call(Method::Tab, &query).unwrap()
    }

    fn texts(response: &Response) -> Vec<(u32, &str)> {
        response.rows.iter().map(|row| (row.depth, row.text.as_str())).collect()
    }

    #[test]
    fn bookmarks_are_added_edited_and_seen_from_inside() {
        let root = tempfile::tempdir().unwrap();
        let [shop, web] = ["shop", "shop/web"].map(|name| root.path().join(name));
        fs::create_dir_all(&web).unwrap();
        let mut plugin = Bookmarks::new(Context::at(root.path()));
        assert!(ask(&mut plugin, &shop, "", "", "").lines[0].contains("No bookmarks yet"));

        let form = ask(&mut plugin, &shop, "new", "", "");
        assert_eq!(form.fields.iter().map(|one| one.id.as_str()).collect::<Vec<_>>(), ["address", "title"]);
        ask(&mut plugin, &shop, "set:address", "", "nonsense");
        // 寫錯時表單留著，字也還在
        let wrong = ask(&mut plugin, &shop, "save", "", "");
        assert!(wrong.message.contains("not a web address") && wrong.fields[0].value == "nonsense");
        ask(&mut plugin, &shop, "set:address", "", "wiki.example.com/start");
        let saved = ask(&mut plugin, &shop, "submit:title", "", "Wiki");
        assert_eq!((texts(&saved), saved.rows[0].detail.as_str()), (vec![(0, "Wiki")], "wiki.example.com/start"));

        // 裡面的資料夾看得到，標出是哪一層的
        ask(&mut plugin, &web, "new", "", "");
        let inside = ask(&mut plugin, &web, "submit:address", "", "localhost:5173");
        assert_eq!(texts(&inside), [(0, "localhost:5173"), (0, "From shop"), (1, "Wiki")]);

        let id = saved.rows[0].id.clone();
        let editing = ask(&mut plugin, &web, "edit", &id, "");
        assert_eq!((editing.fields[1].value.as_str(), editing.commands[0].title.as_str()), ("Wiki", "Save"));
        ask(&mut plugin, &web, "cancel", "", "");
        assert!(ask(&mut plugin, &web, "move", &id, "").choose.is_some());
        let moved = ask(&mut plugin, &web, "move-to", &id, web.to_str().unwrap());
        assert_eq!((moved.message.as_str(), moved.rows.len()), ("Moved to web", 2));

        // 刪除先問
        let asked = ask(&mut plugin, &web, "remove", &id, "");
        assert_eq!((asked.rows.len(), asked.confirm.unwrap().action.as_str()), (2, "confirm-remove"));
        assert_eq!(texts(&ask(&mut plugin, &web, "confirm-remove", &id, "")), [(0, "localhost:5173")]);
        assert!(ask(&mut plugin, &web, "nonsense", "", "").message.contains("Unknown action"));
    }
    /// 視窗開著時移除或加回「網頁」，分頁要馬上跟上，不然點書籤會開錯地方
    #[test]
    fn removing_the_web_page_while_open_is_noticed() {
        let root = tempfile::tempdir().unwrap();
        let context = Context::at(root.path());
        let file = context.local.config_file();
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        let mut plugin = Bookmarks::new(context);
        ask(&mut plugin, root.path(), "new", "", "");
        ask(&mut plugin, root.path(), "submit:address", "", "localhost:5173");
        let mut offers_browser = |disabled: &str| {
            fs::write(&file, format!("[plugins]\ndisabled = [{disabled}]\n")).unwrap();
            let shown = ask(&mut plugin, root.path(), "", "", "");
            shown.rows[0].menu.iter().any(|one| one.id == "browser")
        };
        assert!(offers_browser(""));
        assert!(!offers_browser("\"webview\""));
        assert!(offers_browser(""));
    }
}
