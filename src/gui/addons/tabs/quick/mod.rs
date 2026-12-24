//! 內建的快速指令分頁：清單（執行、停止、最近一次的輸出）與新增、編輯的表單；動作呼叫 `actions::quick`（命令列同一組）。

mod form;
mod rows;

use std::collections::BTreeSet;
use std::path::Path;

use super::places;
use crate::actions::{Context, quick};
use crate::gui::addons::tabs::directory;
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::trf;
use am_plugin::{Action, Choose, Confirm, Method, Plugin, Query, Response};
use form::Form;

pub struct Commands {
    context: Context,
    /// 開著的表單；`None` 是看清單
    form: Option<Form>,
    expanded: BTreeSet<String>,
    /// 列出所有資料夾的，不只這裡用得到的
    all: bool,
}

impl Commands {
    pub const fn new(context: Context) -> Self {
        Self { context, form: None, expanded: BTreeSet::new(), all: false }
    }

    fn save(&mut self, directory: &Path) -> Outcome {
        if let Some(form) = &self.form {
            let definition = form.definition(directory).map_err(Problem::Refused)?;
            let adding = form.id().is_none();
            let saved = quick::save(&self.context, form.id(), definition)?;
            // 已經存好了：記不住勾選時也要關掉表單，再按一次才不會多一個
            self.form = None;
            if adding {
                quick::remember_ticked(&self.context, &saved.definition.job)?;
            }
        }
        Ok(())
    }

    /// 挑要複製到哪裡
    fn places(&self, item: &str) -> Outcome<Choose> {
        let one = quick::get(&self.context, item)?;
        Ok(Choose {
            title: trf!("Copy “{name}” to", name = one.definition.name),
            options: places::list(&self.context, &one.definition.directory)?,
            action: "copy-to".to_owned(),
            item: one.id,
        })
    }

    /// 做一個動作；回傳要顯示的字與要問使用者的事
    fn act(&mut self, directory: &Path, query: &Query) -> Outcome<Response> {
        let item = query.item.as_deref().unwrap_or_default();
        let input = || query.input.clone().unwrap_or_default();
        let mut out = Response::default();
        match query.action.as_deref() {
            None if item.is_empty() => {}
            None => {
                if !self.expanded.remove(item) {
                    self.expanded.insert(item.to_owned());
                }
            }
            Some("new") => self.form = Some(Form::add(quick::ticked(&self.context)?)),
            Some("edit") => self.form = Some(Form::edit(&quick::get(&self.context, item)?)),
            Some("cancel") => self.form = None,
            Some("all") => self.all = !self.all,
            Some("save") => self.save(directory)?,
            Some("run") => out.message = quick::run(&self.context, item, Some(directory))?,
            Some("stop") => quick::stop(&self.context, item)?,
            Some("pause") => quick::set_paused(&self.context, item, true)?,
            Some("resume") => quick::set_paused(&self.context, item, false)?,
            Some("copy") => out.choose = Some(self.places(item)?),
            Some("copy-to") => {
                let target = input();
                let made = quick::copy(&self.context, item, Path::new(&target))?;
                let place = Path::new(&target).file_name().unwrap_or_default().to_string_lossy();
                out.message = if made.paused {
                    trf!("Copied to {place}; its schedule is paused there", place)
                } else {
                    trf!("Copied to {place}", place)
                };
            }
            Some("remove") => quick::remove(&self.context, item)?,
            Some("restore") => quick::restore(&self.context, item)?,
            Some("purge") => {
                out.confirm = Some(Confirm {
                    title: tr("Delete quick command").to_owned(),
                    text: tr("It and its run history will be deleted for good.").to_owned(),
                    label: tr("Delete").to_owned(),
                    action: "confirm-purge".to_owned(),
                    item: item.to_owned(),
                    ..Confirm::default()
                });
            }
            Some("confirm-purge") => quick::purge(&self.context, item)?,
            Some(other) => self.fill(other, input())?,
        }
        Ok(out)
    }

    /// 表單裡的標籤與輸入框
    fn fill(&mut self, action: &str, input: String) -> Outcome {
        // 表單關掉之後才到的輸入沒有地方放，不是錯誤
        let Some(form) = &mut self.form else {
            return Ok(());
        };
        let known = if let Some(key) = action.strip_prefix("form:") {
            form.choose(key)
        } else {
            action.split_once(':').is_some_and(|(_, field)| form.set(field, input))
        };
        if known { Ok(()) } else { Err(Problem::Refused(trf!("Unknown action: {action}", action))) }
    }

    fn show(&self, directory: &Path, message: String) -> Outcome<Response> {
        if let Some(form) = &self.form {
            return Ok(form.show(message));
        }
        let rows = rows::list(&self.context, Some(directory).filter(|_| !self.all), &self.expanded)?;
        let lines = if rows.is_empty() {
            vec![tr("No quick commands yet. Press + above to add one.").to_owned()]
        } else {
            Vec::new()
        };
        Ok(Response {
            toggles: vec![
                Action::new("all", tr("All folders")).icon("folder").checked(self.all),
                Action::new("new", tr("New quick command")).icon("plus"),
            ],
            menu: vec![Action::new("new", tr("New quick command…"))],
            rows,
            lines,
            message,
            ..Response::default()
        })
    }
}

impl Plugin for Commands {
    fn call(&mut self, method: Method, query: &Query) -> Result<Response, String> {
        if method != Method::Tab {
            return Ok(Response::default());
        }
        let directory = directory(query)?;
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

    use am_plugin::{Method, Plugin, Query, Response};

    use super::Commands;
    use crate::actions::{Context, quick, worktree};
    use crate::model::background::{Limits, Notify};
    use crate::model::quick::schedule::Schedule;
    use crate::model::quick::{Definition, Job};
    use crate::model::session::Receiver;

    fn ask(plugin: &mut Commands, directory: &Path, action: &str, item: &str, input: &str) -> Response {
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

    fn fields(response: &Response) -> Vec<(&str, &str)> {
        response.fields.iter().map(|one| (one.id.as_str(), one.value.as_str())).collect()
    }

    fn columns(response: &Response) -> Vec<&str> {
        let cron = response.fields.iter().find(|one| one.id == "cron");
        cron.into_iter().flat_map(|one| &one.columns).map(|one| one.value.as_str()).collect()
    }

    fn note(response: &Response) -> &str {
        response.fields.iter().find(|one| one.id == "preview").map_or("", |one| one.placeholder.as_str())
    }

    #[test]
    fn a_background_command_is_made_edited_and_removed() {
        let root = tempfile::tempdir().unwrap();
        let directory = root.path().join("project");
        fs::create_dir_all(&directory).unwrap();
        let context = Context::at(root.path());
        let mut plugin = Commands::new(context.clone());
        let empty = ask(&mut plugin, &directory, "", "", "");
        assert!(empty.lines[0].contains("No quick commands") && empty.toggles[1].id == "new");

        let form = ask(&mut plugin, &directory, "new", "", "");
        assert_eq!(fields(&form), [("form:close", ""), ("name", ""), ("text", ""), ("form:schedule", "")]);
        // 新增與取消並排；排程沒勾就只有那個勾選框
        assert_eq!(form.commands.iter().map(|one| one.id.as_str()).collect::<Vec<_>>(), ["save", "cancel"]);
        assert_eq!(form.fields[3].checked, Some(false));
        ask(&mut plugin, &directory, "set:text", "", "make test");
        for key in ["form:kind:background", "form:notify", "form:schedule"] {
            ask(&mut plugin, &directory, key, "", "");
        }
        ask(&mut plugin, &directory, "set:timeout", "", "10m");
        ask(&mut plugin, &directory, "set:retries", "", "x");
        // 填錯：留在表單、說原因，打過的字都在
        assert!(ask(&mut plugin, &directory, "save", "", "").message.contains("retries"));
        ask(&mut plugin, &directory, "set:retries", "", "2");
        assert!(note(&ask(&mut plugin, &directory, "set:hour", "", "25")).contains("hour"));
        assert!(ask(&mut plugin, &directory, "save", "", "").message.contains("25"));
        ask(&mut plugin, &directory, "set:hour", "", "9");
        let right = ask(&mut plugin, &directory, "set:weekday", "", "1,5");
        assert!(note(&right).contains("Every Mon, Fri at 09:00") && note(&right).contains("Next:"), "{}", note(&right));
        assert_eq!(fields(&right)[4..7], [("text", "make test"), ("timeout", "10m"), ("retries", "2")]);
        let list = ask(&mut plugin, &directory, "save", "", "");
        assert_eq!((list.message.as_str(), list.rows[0].text.as_str()), ("", "make test"));
        let id = list.rows[0].id.clone();

        let made = quick::get(&context, &id).unwrap();
        let limits =
            Limits { timeout_seconds: Some(600), retries: 2, parallel: false, notify: Notify::Failure, queue: false };
        assert_eq!(made.definition.job, Job::Background { command: "make test".to_owned(), limits });
        assert_eq!(made.definition.schedule.as_ref().unwrap().to_string(), "0 9 * * 1,5");

        // 編輯帶出原本的內容，原樣存回去什麼都不變
        assert_eq!(columns(&ask(&mut plugin, &directory, "edit", &id, "")), ["0", "9", "*", "*", "1,5"]);
        ask(&mut plugin, &directory, "save", "", "");
        assert_eq!(quick::get(&context, &id).unwrap(), made);

        // 展開看內容；暫停；刪掉的在近期刪除裡，可以放回來
        let open = ask(&mut plugin, &directory, "", &id, "");
        assert!(open.rows[1].text == "make test" && open.rows[2].text.contains("Every Mon, Fri at 09:00"));
        let paused = ask(&mut plugin, &directory, "pause", &id, "");
        assert!(paused.rows[2].text.contains("Paused"));
        assert_eq!(
            open.rows[0].buttons.iter().map(|one| one.id.as_str()).collect::<Vec<_>>(),
            ["run", "copy", "remove"]
        );
        let gone = ask(&mut plugin, &directory, "remove", &id, "");
        assert!(gone.confirm.is_none() && gone.rows.len() == 1 && gone.rows[0].text.contains("(1)"));
        assert_eq!(ask(&mut plugin, &directory, "", "deleted", "").rows[1].detail, "30 days left");
        assert_eq!(ask(&mut plugin, &directory, "restore", &id, "").rows[0].text, "make test");
        ask(&mut plugin, &directory, "remove", &id, "");
        let asked = ask(&mut plugin, &directory, "purge", &id, "").confirm.unwrap();
        assert_eq!(ask(&mut plugin, &directory, &asked.action, &asked.item, "").rows.len(), 0);
    }

    #[test]
    fn switching_kinds_keeps_what_was_typed() {
        let root = tempfile::tempdir().unwrap();
        let context = Context::at(root.path());
        let mut plugin = Commands::new(context.clone());
        for (action, input) in [
            ("new", ""),
            ("set:text", "看一下 CI"),
            ("form:close", ""),
            ("form:kind:prompt", ""),
            ("form:reuse", ""),
            ("save", ""),
        ] {
            assert_eq!(ask(&mut plugin, root.path(), action, "", input).message, "", "{action}");
        }
        let made = quick::list(&context, None).unwrap().remove(0).definition;
        assert_eq!(made.job, Job::Prompt { prompt: "看一下 CI".to_owned(), session: Receiver::Top });
        assert_eq!(made.schedule, None);
        assert!(ask(&mut plugin, root.path(), "nonsense", "", "").message.is_empty(), "表單關掉後晚到的輸入");
        ask(&mut plugin, root.path(), "new", "", "");
        assert!(ask(&mut plugin, root.path(), "form:nope", "", "").message.contains("Unknown"));
    }

    #[test]
    fn a_new_command_starts_with_what_was_ticked_last_time() {
        let root = tempfile::tempdir().unwrap();
        let context = Context::at(root.path());
        // 每次都是新的分頁，跟重開 App 一樣只剩檔案裡的
        let run = |steps: &[(&str, &str, &str)]| {
            let mut plugin = Commands::new(context.clone());
            let mut last = Response::default();
            for (action, item, input) in steps {
                last = ask(&mut plugin, root.path(), action, item, input);
                assert_eq!(last.message, "", "{action}");
            }
            let checks = last.fields.into_iter().filter(|one| one.checked == Some(true));
            checks.map(|one| one.id).collect::<Vec<_>>()
        };
        let background = ("form:kind:background", "", "");
        run(&[
            ("new", "", ""),
            ("form:close", "", ""),
            background,
            ("form:notify", "", ""),
            ("form:queue", "", ""),
            ("form:schedule", "", ""),
            ("form:catch-up", "", ""),
            ("set:text", "", "make"),
            ("save", "", ""),
        ]);
        let remembered = ["form:notify", "form:queue"];
        assert_eq!(run(&[("new", "", ""), background]), remembered, "排程不記");
        assert!(run(&[("new", "", "")]).is_empty(), "只記新增的那個種類的");

        // 取消、編輯、複製與命令列用的 `quick::save` 都不改
        run(&[("new", "", ""), background, ("form:parallel", "", ""), ("cancel", "", "")]);
        let id = quick::list(&context, None).unwrap().remove(0).id;
        run(&[("edit", &id, ""), ("form:notify", "", ""), ("form:queue", "", ""), ("save", "", "")]);
        assert_eq!(run(&[("edit", &id, "")]), ["form:schedule", "form:catch-up"], "編輯看的是它自己的");
        quick::copy(&context, &id, root.path()).unwrap();
        assert_eq!(run(&[("new", "", ""), background]), remembered);

        // 取消勾選再新增也記得
        run(&[("new", "", ""), background, ("form:notify", "", ""), ("set:text", "", "make"), ("save", "", "")]);
        assert_eq!(run(&[("new", "", ""), background]), ["form:queue"]);
    }

    #[test]
    fn a_length_of_time_is_another_kind_of_schedule() {
        let root = tempfile::tempdir().unwrap();
        let context = Context::at(root.path());
        let mut plugin = Commands::new(context.clone());
        let definition = Definition {
            name: String::new(),
            directory: root.path().to_path_buf(),
            job: Job::Terminal { command: "ls".to_owned(), close: false },
            schedule: Some(Schedule::parse("90m").unwrap()),
            catch_up: false,
            only_if: String::new(),
        };
        let id = quick::save(&context, None, definition).unwrap().id;
        let form = ask(&mut plugin, root.path(), "edit", &id, "");
        let interval = |form: &Response| fields(form).into_iter().find(|(id, _)| *id == "interval").map(|one| one.1.to_owned());
        assert_eq!((columns(&form).len(), interval(&form).as_deref()), (0, Some("90m")));
        assert!(note(&form).contains("Every 90 min"), "{}", note(&form));
        ask(&mut plugin, root.path(), "save", "", "");
        let kept = quick::get(&context, &id).unwrap().definition.schedule.unwrap();
        assert_eq!(kept.to_string(), "90m");
        // 固定的時間不是一段時間；換成五欄時從預設的時間開始，存了就只剩一種
        ask(&mut plugin, root.path(), "edit", &id, "");
        ask(&mut plugin, root.path(), "set:interval", "", "09:00");
        assert!(ask(&mut plugin, root.path(), "save", "", "").message.contains("length of time"));
        let fixed = ask(&mut plugin, root.path(), "form:repeats", "", "");
        assert_eq!((columns(&fixed), interval(&fixed)), (vec!["0", "9", "*", "*", "*"], None));
        ask(&mut plugin, root.path(), "set:hour", "", "");
        assert!(ask(&mut plugin, root.path(), "save", "", "").message.contains("five"));
        ask(&mut plugin, root.path(), "set:hour", "", "7");
        ask(&mut plugin, root.path(), "save", "", "");
        let saved = || quick::get(&context, &id).unwrap().definition.schedule.unwrap().to_string();
        assert_eq!(saved(), "0 7 * * *");
        ask(&mut plugin, root.path(), "edit", &id, "");
        ask(&mut plugin, root.path(), "form:repeats", "", "");
        ask(&mut plugin, root.path(), "set:interval", "", "2h");
        ask(&mut plugin, root.path(), "save", "", "");
        assert_eq!(saved(), "2h");
    }

    #[test]
    fn a_copy_goes_to_the_folder_that_was_picked() {
        let root = tempfile::tempdir().unwrap();
        let context = Context::at(root.path());
        let mut plugin = Commands::new(context.clone());
        let top = fs::canonicalize(root.path()).unwrap().join("top");
        let [here, there] = ["here", "there"].map(|name| top.join(name));
        for directory in [&here, &there] {
            fs::create_dir_all(directory.join(".git")).unwrap();
        }
        worktree::add_root(&context, &top).unwrap();
        for (action, input) in [("new", ""), ("set:text", "make"), ("save", "")] {
            ask(&mut plugin, &here, action, "", input);
        }
        let id = quick::list(&context, None).unwrap().remove(0).id;
        let choose = ask(&mut plugin, &here, "copy", &id, "").choose.unwrap();
        let offered: Vec<&str> = choose.options.iter().map(|one| one.text.as_str()).collect();
        assert_eq!(offered, ["top", "there"], "現在的資料夾不列");
        let done = ask(&mut plugin, &here, &choose.action, &choose.item, &choose.options[1].id);
        assert!(done.message.contains("Copied"));
        assert_eq!(quick::list(&context, Some(&there)).unwrap().len(), 1);
    }

    #[test]
    fn commands_of_every_folder_can_be_listed_and_changed() {
        let root = tempfile::tempdir().unwrap();
        let context = Context::at(root.path());
        let top = fs::canonicalize(root.path()).unwrap();
        let [here, there] = ["here", "there"].map(|name| top.join(name));
        let mut plugin = Commands::new(context.clone());
        for directory in [&here, &there] {
            fs::create_dir_all(directory).unwrap();
            for (action, input) in [("new", ""), ("set:text", "make"), ("save", "")] {
                ask(&mut plugin, directory, action, "", input);
            }
        }
        assert_eq!(ask(&mut plugin, &here, "", "", "").rows.len(), 1);
        let all = ask(&mut plugin, &here, "all", "", "");
        // 每個資料夾一行，底下是它的指令
        let ids: Vec<bool> = all.rows.iter().map(|one| one.id.is_empty()).collect();
        assert_eq!(ids, [true, false, true, false]);
        assert!(all.rows[2].text.ends_with("there") && all.toggles[0].checked);
        // 改別的資料夾的指令，它還是那個資料夾的
        let id = all.rows[3].id.clone();
        ask(&mut plugin, &here, "edit", &id, "");
        ask(&mut plugin, &here, "set:text", "", "make test");
        ask(&mut plugin, &here, "save", "", "");
        let changed = quick::get(&context, &id).unwrap().definition;
        assert_eq!((changed.directory, changed.job.text()), (there, "make test"));
        // 刪掉的也從這裡放回來
        ask(&mut plugin, &here, "remove", &id, "");
        assert_eq!(ask(&mut plugin, &here, "restore", &id, "").rows.len(), 4);
        assert_eq!(ask(&mut plugin, &here, "all", "", "").rows.len(), 1);
    }

    #[test]
    fn a_result_shows_only_in_the_folder_it_ran_in() {
        let root = tempfile::tempdir().unwrap();
        let context = Context::at(root.path());
        let top = fs::canonicalize(root.path()).unwrap();
        let [first, second] = ["first", "second"].map(|name| top.join(name));
        for directory in [&first, &second] {
            fs::create_dir_all(directory).unwrap();
        }
        let mut plugin = Commands::new(context.clone());
        for (action, input) in [("new", ""), ("form:kind:background", ""), ("set:text", "make"), ("save", "")] {
            ask(&mut plugin, &top, action, "", input);
        }
        let id = quick::list(&context, None).unwrap().remove(0).id;
        // 從底下的資料夾編輯，仍然屬於上層
        ask(&mut plugin, &first, "edit", &id, "");
        ask(&mut plugin, &first, "save", "", "");
        assert_eq!(quick::get(&context, &id).unwrap().definition.directory, top);

        let run = context.local.state().join("quick").join(&id).join("1");
        fs::create_dir_all(&run).unwrap();
        let task =
            serde_json::json!({ "name": "make", "command": "make", "directory": first, "limits": Limits::default() });
        fs::write(run.join("job.json"), task.to_string()).unwrap();
        fs::write(run.join("result.json"), r#"{"exit":0}"#).unwrap();
        let mut detail = |directory: &Path| ask(&mut plugin, directory, "", "", "").rows[0].detail.clone();
        assert_eq!(detail(&first), "Succeeded");
        assert_eq!(detail(&second), top.file_name().unwrap().to_string_lossy());

        // 還在跑的在哪裡都看得到、停得掉
        let lock = fs::File::create(run.join("run.lock")).unwrap();
        lock.lock().unwrap();
        let shown = ask(&mut plugin, &second, "", &id, "");
        assert_eq!((shown.rows[0].detail.as_str(), shown.rows[0].buttons[0].id.as_str()), ("Running", "stop"));
        assert!(shown.rows.iter().any(|one| one.text == "Running in first"));
    }
}
