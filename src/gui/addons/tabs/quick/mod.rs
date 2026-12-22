//! 內建的快速指令分頁：清單（執行、停止、最近一次的輸出）與新增、編輯的表單；動作呼叫 `actions::quick`（命令列同一組）。

mod form;

use std::collections::BTreeSet;
use std::path::Path;
use std::time::Duration;

use jiff::tz::TimeZone;
use jiff::{Timestamp, ZonedDateTime};

use crate::actions::quick::background::{self, End, State};
use crate::actions::{Context, quick, usage};
use crate::model::quick::Quick;
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::trf;
use am_plugin::{Action, Confirm, Method, Plugin, Query, Response, TabRow};
use form::Form;

const INTERVAL: Duration = Duration::from_secs(5);
/// 展開時顯示輸出的最後幾行
const TAIL: usize = 15;

pub struct Commands {
    context: Context,
    /// 開著的表單；`None` 是看清單
    form: Option<Form>,
    expanded: BTreeSet<String>,
}

fn button(id: &str, title: &str, icon: &str) -> Action {
    Action { id: id.to_owned(), title: title.to_owned(), icon: icon.to_owned(), ..Action::default() }
}

fn line(text: String, tone: &str) -> TabRow {
    TabRow { text, tone: tone.to_owned(), depth: 1, ..TabRow::default() }
}

fn clock(moment: &ZonedDateTime) -> String {
    moment.strftime("%m/%d %H:%M").to_string()
}

const fn tone(state: State) -> &'static str {
    match state {
        State::Running => "accent",
        State::Ended(End::Exit(0)) => "success",
        State::Ended(End::Stopped) => "muted",
        State::Ended(End::Exit(_) | End::TimedOut) | State::Interrupted => "danger",
    }
}

fn menu(one: &Quick) -> Vec<Action> {
    let mut found = vec![button("run", tr("Run"), ""), button("edit", tr("Edit…"), "")];
    if one.definition.schedule.is_some() {
        let (id, title) = if one.paused { ("resume", tr("Resume schedule")) } else { ("pause", tr("Pause schedule")) };
        found.push(button(id, title, ""));
    }
    found.push(button("remove", tr("Delete…"), ""));
    found
}

impl Commands {
    pub const fn new(context: Context) -> Self {
        Self { context, form: None, expanded: BTreeSet::new() }
    }

    fn save(&mut self, directory: &Path) -> Outcome {
        if let Some(form) = &self.form {
            let definition = form.definition(directory).map_err(Problem::Refused)?;
            quick::save(&self.context, form.id(), definition)?;
            self.form = None;
        }
        Ok(())
    }

    /// 做一個動作；回傳要顯示的字與要問使用者的事
    fn act(&mut self, directory: &Path, query: &Query) -> Outcome<(String, Option<Confirm>)> {
        let item = query.item.as_deref().unwrap_or_default();
        let input = || query.input.clone().unwrap_or_default();
        let mut confirm = None;
        let mut message = String::new();
        match query.action.as_deref() {
            None if item.is_empty() => {}
            None => {
                if !self.expanded.remove(item) {
                    self.expanded.insert(item.to_owned());
                }
            }
            Some("new") => self.form = Some(Form::default()),
            Some("edit") => self.form = Some(Form::edit(&quick::get(&self.context, item)?)),
            Some("cancel") => self.form = None,
            Some("save") => self.save(directory)?,
            Some("run") => message = quick::run(&self.context, item, Some(directory))?,
            Some("stop") => quick::stop(&self.context, item)?,
            Some("pause") => quick::set_paused(&self.context, item, true)?,
            Some("resume") => quick::set_paused(&self.context, item, false)?,
            Some("remove") => {
                let name = quick::get(&self.context, item)?.definition.name;
                confirm = Some(Confirm {
                    title: tr("Delete quick command").to_owned(),
                    text: trf!("“{name}” and its run history will be deleted.", name),
                    label: tr("Delete").to_owned(),
                    action: "confirm-remove".to_owned(),
                    item: item.to_owned(),
                    ..Confirm::default()
                });
            }
            Some("confirm-remove") => quick::remove(&self.context, item)?,
            Some(other) => self.fill(other, input())?,
        }
        Ok((message, confirm))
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

    fn details(one: &Quick, latest: Option<&background::Run>, now: &ZonedDateTime) -> Vec<TabRow> {
        let job = &one.definition.job;
        let mut found: Vec<TabRow> = job.text().lines().map(|text| line(text.to_owned(), "")).collect();
        if let Some(schedule) = &one.definition.schedule {
            let next = one
                .next(now)
                .map_or_else(|| tr("Paused").to_owned(), |next| trf!("Next: {clock}", clock = clock(&next)));
            found.push(line(trf!("{schedule}, {next}", schedule = schedule.label(), next), "muted"));
        }
        if !one.problem.is_empty() {
            found.push(line(trf!("The last scheduled run did not happen: {problem}", problem = one.problem), "danger"));
        }
        if let Some(run) = latest {
            let started = usage::clock(run.started);
            found.push(line(trf!("started {started}, {state}", started, state = run.state.label()), tone(run.state)));
            found.extend(background::tail(&run.log, TAIL).into_iter().map(|text| line(text, "muted")));
        }
        found
    }

    fn rows(&self, one: &Quick, now: &ZonedDateTime) -> Vec<TabRow> {
        let latest = background::latest(&self.context, &one.id);
        let state = latest.as_ref().map(|run| run.state);
        let running = state == Some(State::Running);
        let open = self.expanded.contains(&one.id);
        let mut detail = vec![one.definition.job.label().to_owned()];
        detail.extend(one.next(now).map(|next| clock(&next)));
        detail.extend(state.map(State::label));
        let mut buttons = vec![button("run", tr("Run"), "play")];
        if running {
            buttons.insert(0, button("stop", tr("Stop"), "close"));
        }
        let mut found = vec![TabRow {
            id: one.id.clone(),
            text: one.definition.name.clone(),
            detail: detail.join(" · "),
            icon: if running { "spinner".to_owned() } else { String::new() },
            spin: running,
            tone: if one.problem.is_empty() { String::new() } else { "danger".to_owned() },
            expanded: Some(open),
            buttons,
            menu: menu(one),
            ..TabRow::default()
        }];
        if open {
            found.extend(Self::details(one, latest.as_ref(), now));
        }
        found
    }

    fn show(&self, directory: &Path, message: String) -> Outcome<Response> {
        if let Some(form) = &self.form {
            return Ok(form.show(message));
        }
        let now = Timestamp::now().to_zoned_datetime(TimeZone::system());
        let all = quick::list(&self.context, Some(directory))?;
        let lines = if all.is_empty() {
            vec![tr("No quick commands yet. Press + above to add one.").to_owned()]
        } else {
            Vec::new()
        };
        Ok(Response {
            toggles: vec![button("new", tr("New quick command"), "plus")],
            menu: vec![button("new", tr("New quick command…"), "")],
            rows: all.iter().flat_map(|one| self.rows(one, &now)).collect(),
            lines,
            message,
            ..Response::default()
        })
    }
}

impl Plugin for Commands {
    fn interval(&self) -> Duration {
        INTERVAL
    }

    fn call(&mut self, method: Method, query: &Query) -> Result<Response, String> {
        if method != Method::Tab {
            return Ok(Response::default());
        }
        let directory = query.directory.clone().ok_or_else(|| tr("No folder is selected").to_owned())?;
        let (message, confirm) = self.act(&directory, query).unwrap_or_else(|problem| (problem.to_string(), None));
        let shown = self.show(&directory, message).map_err(|problem| problem.to_string())?;
        Ok(Response { confirm, ..shown })
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;

    use am_plugin::{Method, Plugin, Query, Response};

    use super::Commands;
    use crate::actions::{Context, quick};
    use crate::model::quick::{Job, Limits, Notify, Receiver};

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

    #[test]
    fn a_background_command_is_made_edited_and_removed() {
        let root = tempfile::tempdir().unwrap();
        let directory = root.path().join("project");
        fs::create_dir_all(&directory).unwrap();
        let context = Context::at(root.path());
        let mut plugin = Commands::new(context.clone());
        let empty = ask(&mut plugin, &directory, "", "", "");
        assert!(empty.lines[0].contains("No quick commands") && empty.toggles[0].id == "new");

        assert_eq!(fields(&ask(&mut plugin, &directory, "new", "", "")), [("name", ""), ("text", "")]);
        ask(&mut plugin, &directory, "set:text", "", "make test");
        for chip in
            ["form:kind:background", "form:notify:failure", "form:when:weekly", "form:days:fri", "form:days:mon"]
        {
            ask(&mut plugin, &directory, chip, "", "");
        }
        ask(&mut plugin, &directory, "set:timeout", "", "10m");
        ask(&mut plugin, &directory, "set:retries", "", "x");
        // 填錯：留在表單、說原因，打過的字都在
        assert!(ask(&mut plugin, &directory, "save", "", "").message.contains("retries"));
        ask(&mut plugin, &directory, "set:retries", "", "2");
        assert!(ask(&mut plugin, &directory, "save", "", "").message.contains("time"));
        let wrong = ask(&mut plugin, &directory, "set:clock", "", "09:00");
        assert_eq!(
            fields(&wrong),
            [("name", ""), ("text", "make test"), ("timeout", "10m"), ("retries", "2"), ("clock", "09:00")]
        );
        let list = ask(&mut plugin, &directory, "save", "", "");
        assert_eq!((list.message.as_str(), list.rows[0].text.as_str()), ("", "make test"));
        let id = list.rows[0].id.clone();

        let made = quick::get(&context, &id).unwrap();
        let limits = Limits { timeout_seconds: Some(600), retries: 2, parallel: false, notify: Notify::Failure };
        assert_eq!(made.definition.job, Job::Background { command: "make test".to_owned(), limits });
        assert_eq!(made.definition.schedule.as_ref().unwrap().to_string(), "mon,fri 09:00");

        // 編輯帶出原本的內容，原樣存回去什麼都不變
        let edit = ask(&mut plugin, &directory, "edit", &id, "");
        assert_eq!(fields(&edit)[2..], [("timeout", "10m"), ("retries", "2"), ("clock", "09:00")]);
        ask(&mut plugin, &directory, "save", "", "");
        assert_eq!(quick::get(&context, &id).unwrap(), made);

        // 展開看內容；暫停；刪除要先確認
        let open = ask(&mut plugin, &directory, "", &id, "");
        assert!(open.rows[1].text == "make test" && open.rows[2].text.contains("Every Mon, Fri at 09:00"));
        let paused = ask(&mut plugin, &directory, "pause", &id, "");
        assert!(paused.rows[2].text.contains("Paused"));
        let asked = ask(&mut plugin, &directory, "remove", &id, "").confirm.unwrap();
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
            ("form:option:close", ""),
            ("form:kind:prompt", ""),
            ("form:session:top", ""),
            ("form:where:everywhere", ""),
            ("form:when:every", ""),
            ("set:interval", "2h"),
            ("save", ""),
        ] {
            assert_eq!(ask(&mut plugin, root.path(), action, "", input).message, "", "{action}");
        }
        let made = quick::list(&context, None).unwrap().remove(0).definition;
        assert_eq!(made.job, Job::Prompt { prompt: "看一下 CI".to_owned(), session: Receiver::Top });
        assert_eq!((made.everywhere, made.schedule.unwrap().to_string()), (true, "2h".to_owned()));
        assert!(ask(&mut plugin, root.path(), "nonsense", "", "").message.is_empty(), "表單關掉後晚到的輸入");
        ask(&mut plugin, root.path(), "new", "", "");
        assert!(ask(&mut plugin, root.path(), "form:nope", "", "").message.contains("Unknown"));
    }
}
