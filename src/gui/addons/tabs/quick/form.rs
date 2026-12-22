//! 新增與編輯快速指令的表單：選項是一行一行的標籤，文字是輸入框。

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use crate::model::quick::schedule::{DAYS, Schedule, duration_text, parse_duration};
use crate::model::quick::{Definition, Job, Limits, Notify, Quick, Receiver};
use am_core::locale::tr;
use am_core::trf;
use am_plugin::{Action, Field, Response};
use std::time::Duration;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Kind {
    #[default]
    Terminal,
    Background,
    Prompt,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum When {
    #[default]
    Never,
    Every,
    Daily,
    Weekly,
}

/// 每種執行方式與排程的內容分開記，換來換去打過的字還在
#[expect(clippy::struct_excessive_bools, reason = "一個開關一個欄位")]
#[derive(Debug, Clone, Default)]
pub struct Form {
    /// 正在編輯的那一個；新增是 `None`
    id: Option<String>,
    /// 編輯時留在原本的資料夾
    directory: Option<PathBuf>,
    kind: Kind,
    name: String,
    text: String,
    everywhere: bool,
    close: bool,
    timeout: String,
    retries: String,
    parallel: bool,
    notify: Notify,
    receiver: Receiver,
    when: When,
    interval: String,
    clock: String,
    days: BTreeSet<usize>,
    catch_up: bool,
}

fn chip(section: &str, id: &str, title: &str, checked: bool) -> Action {
    Action {
        id: format!("form:{section}:{id}"),
        title: title.to_owned(),
        checked,
        section: section.to_owned(),
        ..Action::default()
    }
}

fn input(id: &str, placeholder: &str, value: &str) -> Field {
    Field { id: id.to_owned(), placeholder: placeholder.to_owned(), value: value.to_owned(), ..Field::default() }
}

impl Form {
    pub fn edit(one: &Quick) -> Self {
        let definition = &one.definition;
        let mut form = Self {
            id: Some(one.id.clone()),
            directory: Some(definition.directory.clone()),
            name: definition.name.clone(),
            text: definition.job.text().to_owned(),
            everywhere: definition.everywhere,
            catch_up: definition.catch_up,
            ..Self::default()
        };
        match &definition.job {
            Job::Terminal { close, .. } => form.close = *close,
            Job::Background { limits, .. } => {
                form.kind = Kind::Background;
                form.timeout =
                    limits.timeout_seconds.map_or_default(|seconds| duration_text(Duration::from_secs(seconds)));
                form.retries = if limits.retries == 0 { String::new() } else { limits.retries.to_string() };
                form.parallel = limits.parallel;
                form.notify = limits.notify;
            }
            Job::Prompt { session, .. } => {
                form.kind = Kind::Prompt;
                form.receiver = *session;
            }
        }
        match &definition.schedule {
            None => {}
            Some(schedule @ Schedule::Every { .. }) => {
                form.when = When::Every;
                form.interval = schedule.to_string();
            }
            Some(Schedule::At { hour, minute, days }) => {
                form.when = if days.is_empty() { When::Daily } else { When::Weekly };
                form.clock = format!("{hour:02}:{minute:02}");
                form.days = days.iter().copied().collect();
            }
        }
        form
    }

    pub fn id(&self) -> Option<&str> {
        self.id.as_deref()
    }

    /// 輸入框的字；不認得的欄位回傳 `false`
    pub fn set(&mut self, field: &str, value: String) -> bool {
        let target = match field {
            "name" => &mut self.name,
            "text" => &mut self.text,
            "timeout" => &mut self.timeout,
            "retries" => &mut self.retries,
            "interval" => &mut self.interval,
            "clock" => &mut self.clock,
            _ => return false,
        };
        *target = value;
        true
    }

    /// 按了一個標籤（`<哪一行>:<哪一個>`）；不認得的回傳 `false`
    pub fn choose(&mut self, key: &str) -> bool {
        match key {
            "kind:terminal" => self.kind = Kind::Terminal,
            "kind:background" => self.kind = Kind::Background,
            "kind:prompt" => self.kind = Kind::Prompt,
            "where:here" => self.everywhere = false,
            "where:everywhere" => self.everywhere = true,
            "option:close" => self.close = !self.close,
            "option:parallel" => self.parallel = !self.parallel,
            "option:catch-up" => self.catch_up = !self.catch_up,
            "notify:never" => self.notify = Notify::Never,
            "notify:failure" => self.notify = Notify::Failure,
            "notify:always" => self.notify = Notify::Always,
            "session:new" => self.receiver = Receiver::New,
            "session:top" => self.receiver = Receiver::Top,
            "when:never" => self.when = When::Never,
            "when:every" => self.when = When::Every,
            "when:daily" => self.when = When::Daily,
            "when:weekly" => self.when = When::Weekly,
            _ => {
                let name = key.strip_prefix("days:").unwrap_or_default();
                let Some(day) = DAYS.iter().position(|(known, _)| *known == name) else {
                    return false;
                };
                if !self.days.remove(&day) {
                    self.days.insert(day);
                }
            }
        }
        true
    }

    fn schedule(&self) -> Result<Option<Schedule>, String> {
        let text = match self.when {
            When::Never => return Ok(None),
            When::Every if self.interval.contains(':') => {
                return Err(tr("“Every” needs a length of time, e.g. 30m").to_owned());
            }
            When::Every => self.interval.clone(),
            When::Daily | When::Weekly if !self.clock.contains(':') => {
                return Err(tr("Enter the time to run at, e.g. 09:00").to_owned());
            }
            When::Daily => self.clock.trim().to_owned(),
            When::Weekly if self.days.is_empty() => return Err(tr("Pick the days of the week").to_owned()),
            When::Weekly => {
                let days: Vec<&str> =
                    self.days.iter().filter_map(|day| DAYS.get(*day)).map(|(name, _)| *name).collect();
                format!("{} {}", days.join(","), self.clock.trim())
            }
        };
        Schedule::parse(&text).map(Some)
    }

    /// 填好的內容；`directory` 是目前選的資料夾，新增時用
    pub fn definition(&self, directory: &Path) -> Result<Definition, String> {
        let text = self.text.clone();
        let job = match self.kind {
            Kind::Terminal => Job::Terminal { command: text, close: self.close },
            Kind::Background => {
                let timeout = self.timeout.trim();
                let retries = self.retries.trim();
                let limits = Limits {
                    timeout_seconds: if timeout.is_empty() { None } else { Some(parse_duration(timeout)?.as_secs()) },
                    retries: if retries.is_empty() {
                        0
                    } else {
                        retries
                            .parse()
                            .map_err(|_error| trf!("The number of retries has to be 0–255: {retries}", retries))?
                    },
                    parallel: self.parallel,
                    notify: self.notify,
                };
                Job::Background { command: text, limits }
            }
            Kind::Prompt => Job::Prompt { prompt: text, session: self.receiver },
        };
        Ok(Definition {
            name: self.name.clone(),
            directory: self.directory.clone().unwrap_or_else(|| directory.to_path_buf()),
            everywhere: self.everywhere,
            job,
            schedule: self.schedule()?,
            catch_up: self.catch_up,
        })
    }

    fn chips(&self) -> Vec<Action> {
        let mut found = vec![
            chip("kind", "terminal", tr("Terminal"), self.kind == Kind::Terminal),
            chip("kind", "background", tr("Background"), self.kind == Kind::Background),
            chip("kind", "prompt", "Agent", self.kind == Kind::Prompt),
            chip("where", "here", tr("This folder"), !self.everywhere),
            chip("where", "everywhere", tr("All folders"), self.everywhere),
        ];
        match self.kind {
            Kind::Terminal => found.push(chip("option", "close", tr("Close terminal on success"), self.close)),
            Kind::Background => {
                found.push(chip("option", "parallel", tr("Allow several at once"), self.parallel));
                found.extend(
                    [
                        ("never", tr("Do not notify"), Notify::Never),
                        ("failure", tr("Notify on failure"), Notify::Failure),
                        ("always", tr("Always notify"), Notify::Always),
                    ]
                    .map(|(id, title, value)| chip("notify", id, title, self.notify == value)),
                );
            }
            Kind::Prompt => {
                found.push(chip("session", "new", tr("Start a new session"), self.receiver == Receiver::New));
                found.push(chip("session", "top", tr("Send to the top one"), self.receiver == Receiver::Top));
            }
        }
        found.extend(
            [
                ("never", tr("No schedule"), When::Never),
                ("every", tr("Every"), When::Every),
                ("daily", tr("Every day"), When::Daily),
                ("weekly", tr("Weekly"), When::Weekly),
            ]
            .map(|(id, title, value)| chip("when", id, title, self.when == value)),
        );
        if self.when == When::Weekly {
            found.extend(
                DAYS.iter()
                    .enumerate()
                    .map(|(day, (id, title))| chip("days", id, title.tr(), self.days.contains(&day))),
            );
        }
        if self.when != When::Never {
            // 跟上面的選項不同行，分組名稱另取
            let missed = chip("option", "catch-up", tr("Catch up once if missed"), self.catch_up);
            found.push(Action { section: "missed".to_owned(), ..missed });
        }
        found
    }

    fn fields(&self) -> Vec<Field> {
        let text = if self.kind == Kind::Prompt { tr("What to tell the agent") } else { tr("Command to run") };
        let mut found = vec![
            input("name", tr("Name (first line of the content if empty)"), &self.name),
            Field { multiline: true, ..input("text", text, &self.text) },
        ];
        if self.kind == Kind::Background {
            found.push(input("timeout", tr("Timeout (e.g. 10m; no limit if empty)"), &self.timeout));
            found.push(input("retries", tr("Retries on failure (none if empty)"), &self.retries));
        }
        match self.when {
            When::Never => {}
            When::Every => found.push(input("interval", tr("How often (e.g. 30m, 2h, 1d)"), &self.interval)),
            When::Daily | When::Weekly => found.push(input("clock", tr("What time (e.g. 09:00)"), &self.clock)),
        }
        found
    }

    pub fn show(&self, message: String) -> Response {
        let save = if self.id.is_some() { tr("Save") } else { tr("Add") };
        Response {
            filters: self.chips(),
            fields: self.fields(),
            commands: vec![Action { id: "save".to_owned(), title: save.to_owned(), ..Action::default() }],
            footer: vec![Action { id: "cancel".to_owned(), title: tr("Cancel").to_owned(), ..Action::default() }],
            message,
            ..Response::default()
        }
    }
}
