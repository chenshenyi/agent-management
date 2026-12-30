//! 新增與編輯快速指令的表單：由上到下是種類（標籤）、勾選框、輸入框、排程、按鈕。

use std::iter;
use std::path::{Path, PathBuf};

use crate::model::background::{Limits, Notify};
use crate::model::quick::schedule::{Schedule, duration_text, parse_duration};
use crate::model::quick::{Definition, Job, Quick, Ticked};
use crate::model::session::Receiver;
use am_core::locale::{Msg, msg_in, tr};
use am_core::trf;
use am_plugin::{Action, Field, Response};
use jiff::ZonedDateTime;
use std::time::Duration;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Kind {
    #[default]
    Terminal,
    Background,
    Prompt,
}

/// cron 的五欄：代號、標題
const CRON: [(&str, Msg); 5] = [
    ("minute", msg_in("cron", "Min")),
    ("hour", msg_in("cron", "Hour")),
    ("day", msg_in("cron", "Day")),
    ("month", msg_in("cron", "Month")),
    ("weekday", msg_in("cron", "Week")),
];

/// 預告接下來幾次
const UPCOMING: usize = 3;

/// 每種執行方式與排程的內容分開記，換來換去打過的字還在
#[derive(Debug, Clone)]
pub struct Form {
    /// 正在編輯的那一個；新增是 `None`
    id: Option<String>,
    /// 編輯時留在原本的資料夾
    directory: Option<PathBuf>,
    kind: Kind,
    name: String,
    text: String,
    timeout: String,
    retries: String,
    ticked: Ticked,
    scheduled: bool,
    cron: [String; 5],
    /// 每隔一段時間，不是在固定的時間
    repeats: bool,
    interval: String,
    catch_up: bool,
    /// 排程前的檢查指令
    only_if: String,
    /// 視窗關著時也跑（存好之後要核可）；沒有核可這個功能時不問
    pub launch: Option<bool>,
    /// 固定送給哪個 session
    pub to: Option<Chosen>,
}

/// 挑好的 session
#[derive(Debug, Clone)]
pub struct Chosen {
    pub id: String,
    pub title: String,
}

impl Default for Form {
    fn default() -> Self {
        Self {
            id: None,
            directory: None,
            kind: Kind::default(),
            name: String::new(),
            text: String::new(),
            timeout: String::new(),
            retries: String::new(),
            ticked: Ticked::default(),
            scheduled: false,
            // 每天早上九點，改起來比五個星號清楚
            cron: ["0", "9", "*", "*", "*"].map(str::to_owned),
            repeats: false,
            interval: String::new(),
            catch_up: false,
            only_if: String::new(),
            launch: None,
            to: None,
        }
    }
}

fn check(id: &str, title: &str, checked: bool) -> Field {
    Field { checked: Some(checked), ..input(&format!("form:{id}"), title, "") }
}

fn input(id: &str, placeholder: &str, value: &str) -> Field {
    Field { id: id.to_owned(), placeholder: placeholder.to_owned(), value: value.to_owned(), ..Field::default() }
}

impl Form {
    /// 新增用的空白表單，勾選框照 `ticked`
    pub fn add(ticked: Ticked) -> Self {
        Self { ticked, ..Self::default() }
    }

    /// `title` 查出 session 的標題
    pub fn edit(one: &Quick, title: impl Fn(&str) -> String) -> Self {
        let definition = &one.definition;
        let mut form = Self {
            id: Some(one.id.clone()),
            directory: Some(definition.directory.clone()),
            name: definition.name.clone(),
            text: definition.job.text().to_owned(),
            catch_up: definition.catch_up,
            only_if: definition.only_if.clone(),
            ..Self::default()
        };
        form.ticked.record(&definition.job);
        match &definition.job {
            Job::Terminal { .. } => {}
            Job::Background { limits, .. } => {
                form.kind = Kind::Background;
                form.timeout =
                    limits.timeout_seconds.map_or_default(|seconds| duration_text(Duration::from_secs(seconds)));
                form.retries = if limits.retries == 0 { String::new() } else { limits.retries.to_string() };
            }
            Job::Prompt { session, .. } => {
                form.kind = Kind::Prompt;
                if let Receiver::Id(id) = session {
                    form.to = Some(Chosen { id: id.clone(), title: title(id) });
                }
            }
        }
        form.scheduled = definition.schedule.is_some();
        match &definition.schedule {
            None => {}
            Some(every @ Schedule::Every { .. }) => {
                form.repeats = true;
                form.interval = every.to_string();
            }
            Some(Schedule::Cron(cron)) => form.cron.clone_from(&cron.fields),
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
            "only-if" => &mut self.only_if,
            _ => {
                let at = CRON.iter().position(|(id, _)| *id == field);
                let Some(column) = at.and_then(|at| self.cron.get_mut(at)) else {
                    return false;
                };
                column
            }
        };
        *target = value;
        true
    }

    /// 按了一個標籤或勾選框；不認得的回傳 `false`
    pub fn choose(&mut self, key: &str) -> bool {
        let flag = match key {
            "kind:terminal" | "kind:background" | "kind:prompt" => {
                self.kind = match key {
                    "kind:background" => Kind::Background,
                    "kind:prompt" => Kind::Prompt,
                    _ => Kind::Terminal,
                };
                return true;
            }
            "close" => &mut self.ticked.close,
            "parallel" => &mut self.ticked.parallel,
            "notify" => &mut self.ticked.notify,
            "queue" => &mut self.ticked.queue,
            "reuse" => &mut self.ticked.reuse,
            "schedule" => &mut self.scheduled,
            "repeats" => &mut self.repeats,
            "catch-up" => &mut self.catch_up,
            "launch" => self.launch.get_or_insert_default(),
            _ => return false,
        };
        *flag = !*flag;
        true
    }

    fn schedule(&self) -> Result<Option<Schedule>, String> {
        if !self.scheduled {
            return Ok(None);
        }
        if self.repeats {
            // 只收一段時間：`09:00` 與五欄的寫法是另一種
            parse_duration(&self.interval.trim().to_lowercase())?;
            return Schedule::parse(&self.interval).map(Some);
        }
        if self.cron.iter().any(|one| one.trim().is_empty()) {
            return Err(tr("Fill in all five schedule fields; * means any").to_owned());
        }
        Schedule::parse(&self.cron.each_ref().map(|one| one.replace(char::is_whitespace, "")).join(" ")).map(Some)
    }

    /// 填好的內容；`directory` 是目前選的資料夾，新增時用
    pub fn definition(&self, directory: &Path) -> Result<Definition, String> {
        let text = self.text.clone();
        let job = match self.kind {
            Kind::Terminal => Job::Terminal { command: text, close: self.ticked.close },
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
                    parallel: self.ticked.parallel,
                    notify: if self.ticked.notify { Notify::Failure } else { Notify::Never },
                    queue: self.ticked.queue,
                };
                Job::Background { command: text, limits }
            }
            Kind::Prompt => {
                let session = match &self.to {
                    Some(chosen) => Receiver::Id(chosen.id.clone()),
                    None if self.ticked.reuse => Receiver::Top,
                    None => Receiver::New,
                };
                Job::Prompt { prompt: text, session }
            }
        };
        Ok(Definition {
            name: self.name.clone(),
            directory: self.directory.clone().unwrap_or_else(|| directory.to_path_buf()),
            job,
            schedule: self.schedule()?,
            catch_up: self.catch_up,
            only_if: if self.scheduled { self.only_if.clone() } else { String::new() },
        })
    }

    fn kinds(&self) -> Vec<Action> {
        let kinds = [
            ("terminal", tr("Terminal"), Kind::Terminal),
            ("background", tr("Background"), Kind::Background),
            ("prompt", "Agent", Kind::Prompt),
        ];
        let chip = |(id, title, kind): (&str, &str, Kind)| Action {
            id: format!("form:kind:{id}"),
            title: title.to_owned(),
            checked: self.kind == kind,
            section: "kind".to_owned(),
            ..Action::default()
        };
        kinds.map(chip).into()
    }

    fn checks(&self) -> Vec<Field> {
        let Ticked { close, parallel, notify, queue, reuse } = self.ticked;
        match self.kind {
            Kind::Terminal => vec![check("close", tr("Close terminal on success"), close)],
            Kind::Background => vec![
                check("parallel", tr("Allow several at once"), parallel),
                check("notify", tr("Notify on failure"), notify),
                check("queue", tr("Wait in line (heavy command)"), queue),
            ],
            Kind::Prompt if let Some(chosen) = &self.to => {
                vec![check("to", &trf!("Always send it to “{title}”", title = chosen.title), true)]
            }
            Kind::Prompt => vec![
                check("reuse", tr("Prefer a session that is already open"), reuse),
                check("to", tr("Always send it to one session…"), false),
            ],
        }
    }

    fn fields(&self) -> Vec<Field> {
        let text = if self.kind == Kind::Prompt { tr("What to tell the agent") } else { tr("Command to run") };
        let mut found = self.checks();
        found.extend([
            input("name", tr("Name (first line of the content if empty)"), &self.name),
            Field { multiline: true, ..input("text", text, &self.text) },
        ]);
        if self.kind == Kind::Background {
            found.extend([
                input("timeout", tr("Timeout (e.g. 10m; no limit if empty)"), &self.timeout),
                input("retries", tr("Retries on failure (none if empty)"), &self.retries),
            ]);
        }
        found.extend(self.schedule_fields());
        found
    }

    /// 接下來幾次，或哪裡寫錯了
    fn preview(&self, now: &ZonedDateTime) -> String {
        let schedule = match self.schedule() {
            Ok(Some(schedule)) => schedule,
            Ok(None) => return String::new(),
            Err(problem) => return problem,
        };
        let coming = iter::successors(schedule.next(now), |last| schedule.next(last)).take(UPCOMING);
        let times: Vec<String> = coming.map(|one| one.strftime("%m/%d %H:%M").to_string()).collect();
        trf!("{schedule}. Next: {times}", schedule = schedule.label(), times = times.join(tr(", ")))
    }

    fn schedule_fields(&self) -> Vec<Field> {
        let mut found = vec![check("schedule", tr("Run on a schedule"), self.scheduled)];
        if self.scheduled {
            found.push(check("repeats", tr("Repeat after a length of time"), self.repeats));
            let columns = CRON.iter().zip(&self.cron).map(|((id, title), value)| input(id, title.tr(), value));
            let note = |id: &str, text: &str| Field { note: true, ..input(id, text, "") };
            let preview = note("preview", &self.preview(&ZonedDateTime::now()));
            if self.repeats {
                found.extend([input("interval", tr("How long, such as 30m or 2h"), &self.interval), preview]);
            } else {
                let syntax = tr("* any, */15 every 15, 1-5 a range, 1,3 several. Week: 0 is Sunday, 1 is Monday.");
                found.extend([
                    Field { id: "cron".to_owned(), columns: columns.collect(), ..Field::default() },
                    preview,
                    note("syntax", syntax),
                ]);
            }
            let launch = |on| check("launch", tr("Also run while the window is closed (you approve it first)"), on);
            found.extend(self.launch.map(launch));
            found.extend([
                check("catch-up", tr("Catch up once if missed"), self.catch_up),
                input("only-if", tr("Check first: skip unless this command succeeds"), &self.only_if),
            ]);
        }
        found
    }

    pub fn show(&self, message: String) -> Response {
        let save = if self.id.is_some() { tr("Save") } else { tr("Add") };
        Response {
            filters: self.kinds(),
            fields: self.fields(),
            commands: vec![Action::new("save", save), Action::new("cancel", tr("Cancel"))],
            message,
            ..Response::default()
        }
    }
}
