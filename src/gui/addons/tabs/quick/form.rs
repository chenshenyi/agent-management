//! 新增與編輯快速指令的表單：種類是標籤，開關是勾選框，文字是輸入框；排程在按鈕下面。

use std::iter;
use std::path::{Path, PathBuf};

use crate::model::background::{Limits, Notify};
use crate::model::quick::schedule::{Schedule, duration_text, parse_duration};
use crate::model::quick::{Definition, Job, Quick};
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
#[expect(clippy::struct_excessive_bools, reason = "一個開關一個欄位")]
#[derive(Debug, Clone)]
pub struct Form {
    /// 正在編輯的那一個；新增是 `None`
    id: Option<String>,
    /// 編輯時留在原本的資料夾
    directory: Option<PathBuf>,
    kind: Kind,
    name: String,
    text: String,
    close: bool,
    timeout: String,
    retries: String,
    parallel: bool,
    notify: bool,
    /// 排進 pueue
    queue: bool,
    /// 優先送進已經開著的 session
    reuse: bool,
    scheduled: bool,
    cron: [String; 5],
    /// 原本是「每隔一段時間」（只有命令列能設）：五欄都空著就維持原樣
    interval: Option<Schedule>,
    catch_up: bool,
    /// 排程前的檢查指令
    only_if: String,
}

impl Default for Form {
    fn default() -> Self {
        Self {
            id: None,
            directory: None,
            kind: Kind::default(),
            name: String::new(),
            text: String::new(),
            close: false,
            timeout: String::new(),
            retries: String::new(),
            parallel: false,
            notify: false,
            queue: false,
            reuse: false,
            scheduled: false,
            // 每天早上九點，改起來比五個星號清楚
            cron: ["0", "9", "*", "*", "*"].map(str::to_owned),
            interval: None,
            catch_up: false,
            only_if: String::new(),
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
    pub fn edit(one: &Quick) -> Self {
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
        match &definition.job {
            Job::Terminal { close, .. } => form.close = *close,
            Job::Background { limits, .. } => {
                form.kind = Kind::Background;
                form.timeout =
                    limits.timeout_seconds.map_or_default(|seconds| duration_text(Duration::from_secs(seconds)));
                form.retries = if limits.retries == 0 { String::new() } else { limits.retries.to_string() };
                form.parallel = limits.parallel;
                form.notify = limits.notify == Notify::Failure;
                form.queue = limits.queue;
            }
            Job::Prompt { session, .. } => {
                form.kind = Kind::Prompt;
                form.reuse = *session == Receiver::Top;
            }
        }
        form.scheduled = definition.schedule.is_some();
        match &definition.schedule {
            None => {}
            Some(every @ Schedule::Every { .. }) => {
                form.interval = Some(every.clone());
                form.cron = Default::default();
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
            "close" => &mut self.close,
            "parallel" => &mut self.parallel,
            "notify" => &mut self.notify,
            "queue" => &mut self.queue,
            "reuse" => &mut self.reuse,
            "schedule" => &mut self.scheduled,
            "catch-up" => &mut self.catch_up,
            _ => return false,
        };
        *flag = !*flag;
        true
    }

    fn schedule(&self) -> Result<Option<Schedule>, String> {
        if !self.scheduled {
            return Ok(None);
        }
        if self.interval.is_some() && self.cron.iter().all(|one| one.trim().is_empty()) {
            return Ok(self.interval.clone());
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
                    notify: if self.notify { Notify::Failure } else { Notify::Never },
                    queue: self.queue,
                };
                Job::Background { command: text, limits }
            }
            Kind::Prompt => {
                let session = if self.reuse { Receiver::Top } else { Receiver::New };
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

    fn fields(&self) -> Vec<Field> {
        let text = if self.kind == Kind::Prompt { tr("What to tell the agent") } else { tr("Command to run") };
        let mut found = vec![
            input("name", tr("Name (first line of the content if empty)"), &self.name),
            Field { multiline: true, ..input("text", text, &self.text) },
        ];
        match self.kind {
            Kind::Terminal => found.push(check("close", tr("Close terminal on success"), self.close)),
            Kind::Background => found.extend([
                input("timeout", tr("Timeout (e.g. 10m; no limit if empty)"), &self.timeout),
                input("retries", tr("Retries on failure (none if empty)"), &self.retries),
                check("parallel", tr("Allow several at once"), self.parallel),
                check("notify", tr("Notify on failure"), self.notify),
                check("queue", tr("Wait in line in pueue (heavy command)"), self.queue),
            ]),
            Kind::Prompt => found.push(check("reuse", tr("Prefer a session that is already open"), self.reuse)),
        }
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

    /// 按鈕下面的排程
    fn below(&self) -> Vec<Field> {
        let mut found = vec![check("schedule", tr("Run on a schedule"), self.scheduled)];
        if self.scheduled {
            let columns = CRON.iter().zip(&self.cron).map(|((id, title), value)| input(id, title.tr(), value));
            let note = |id: &str, text: &str| Field { note: true, ..input(id, text, "") };
            found.extend([
                Field { id: "cron".to_owned(), columns: columns.collect(), ..Field::default() },
                note("preview", &self.preview(&ZonedDateTime::now())),
                note("syntax", tr("* any, */15 every 15, 1-5 a range, 1,3 several. Week: 0 is Sunday, 1 is Monday.")),
                check("catch-up", tr("Catch up once if missed"), self.catch_up),
                input("only-if", tr("Check first: skip unless this command succeeds"), &self.only_if),
            ]);
        }
        found
    }

    pub fn show(&self, message: String) -> Response {
        let save = if self.id.is_some() { tr("Save") } else { tr("Add") };
        let button = |id: &str, title: &str| Action { id: id.to_owned(), title: title.to_owned(), ..Action::default() };
        Response {
            filters: self.kinds(),
            fields: self.fields(),
            commands: vec![button("save", save), button("cancel", tr("Cancel"))],
            below: self.below(),
            message,
            ..Response::default()
        }
    }
}
