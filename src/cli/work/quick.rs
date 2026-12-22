//! 快速指令的命令，跟右側欄「快速指令」分頁同一組動作。

use std::env;
use std::path::PathBuf;
use std::slice;
use std::time::Duration;

use clap::{ArgGroup, Args, Subcommand};
use jiff::ZonedDateTime;
use serde_json::{Value, json};

use crate::actions::quick::background;
use crate::actions::{Context, quick};
use crate::cli::output::Output;
use crate::model::quick::schedule::{Schedule, parse_duration};
use crate::model::quick::{Definition, Job, Limits, Notify, Quick as Saved, Receiver};
use am_core::problem::{Outcome, Problem};

/// `log` 最多印最後幾行
const LOG_LINES: usize = 1000;

#[expect(clippy::struct_excessive_bools, reason = "一個旗標一個欄位")]
#[derive(Debug, Args)]
#[command(group(ArgGroup::new("job").required(true).args(["terminal", "background", "prompt"])))]
pub struct Given {
    /// 開終端機執行這個指令
    #[arg(long, value_name = "指令")]
    terminal: Option<String>,
    /// 在背景執行這個指令
    #[arg(long, value_name = "指令")]
    background: Option<String>,
    /// 把這段話交給 agent
    #[arg(long, value_name = "內容")]
    prompt: Option<String>,
    /// 名稱；省略時用內容的第一行
    #[arg(long, default_value = "")]
    name: String,
    /// 終端機：成功後關閉
    #[arg(long, conflicts_with_all = ["background", "prompt"])]
    close: bool,
    /// 背景：每一次最多跑多久（`90s`、`10m`、`1h`），省略是不限
    #[arg(long, conflicts_with_all = ["terminal", "prompt"], value_parser = parse_duration)]
    timeout: Option<Duration>,
    /// 背景：失敗或逾時後再試幾次
    #[arg(long, conflicts_with_all = ["terminal", "prompt"], default_value_t = 0)]
    retries: u8,
    /// 背景：上一次還沒跑完也能再跑一個
    #[arg(long, conflicts_with_all = ["terminal", "prompt"])]
    parallel: bool,
    /// 背景：做完跳系統通知
    #[arg(long, conflicts_with_all = ["terminal", "prompt"], value_enum, default_value_t)]
    notify: Notify,
    /// 給 agent 的話：新開 session，或送進資料夾裡最上面的（沒有就新開）
    #[arg(long, conflicts_with_all = ["terminal", "background"], value_enum, default_value_t)]
    session: Receiver,
    /// 排程：`30m`、`2h`、`09:00`、`mon,fri 09:00`；視窗開著時才會跑
    #[arg(long, value_parser = Schedule::parse)]
    schedule: Option<Schedule>,
    /// 錯過的排程在視窗打開後補跑一次
    #[arg(long, requires = "schedule")]
    catch_up: bool,
    /// 每個資料夾都列出
    #[arg(long)]
    everywhere: bool,
    /// 省略時用目前的資料夾
    #[arg(long)]
    dir: Option<PathBuf>,
}

#[derive(Debug, Subcommand)]
pub enum Quick {
    /// 列出資料夾看得到的
    List {
        /// 全部資料夾的都列
        #[arg(long, conflicts_with = "dir")]
        all: bool,
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// 新增
    Add(Box<Given>),
    /// 整個換掉一個（沒給的選項回到預設）
    Set {
        id: String,
        #[command(flatten)]
        given: Box<Given>,
    },
    /// 執行
    Run {
        id: String,
        /// 每個資料夾都列出的在哪裡執行，省略時用目前的資料夾；其他的一律在自己的資料夾
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// 停掉正在跑的背景指令
    Stop { id: String },
    /// 背景指令最近一次的結果與輸出
    Log { id: String },
    /// 暫停排程（`--off` 恢復）
    Pause {
        id: String,
        #[arg(long)]
        off: bool,
    },
    /// 刪除，連同執行記錄
    Rm { id: String },
    /// 執行到時間的排程（視窗開著時會自己做）
    Due,
    /// 照顧一次背景執行，直到它結束
    #[command(hide = true)]
    Keep { id: String, moment: String },
}

fn directory(dir: Option<PathBuf>) -> Outcome<PathBuf> {
    dir.map_or_else(|| env::current_dir().map_err(|error| Problem::Fatal(format!("讀不到目前的資料夾：{error}"))), Ok)
}

fn definition(given: Given) -> Outcome<Definition> {
    let job = if let Some(command) = given.terminal {
        Job::Terminal { command, close: given.close }
    } else if let Some(command) = given.background {
        let limits = Limits {
            timeout_seconds: given.timeout.map(|one| one.as_secs()),
            retries: given.retries,
            parallel: given.parallel,
            notify: given.notify,
        };
        Job::Background { command, limits }
    } else {
        Job::Prompt { prompt: given.prompt.unwrap_or_default(), session: given.session }
    };
    Ok(Definition {
        name: given.name,
        directory: directory(given.dir)?,
        everywhere: given.everywhere,
        job,
        schedule: given.schedule,
        catch_up: given.catch_up,
    })
}

fn listed(context: &Context, one: &Saved, now: &ZonedDateTime) -> (Value, String) {
    let definition = &one.definition;
    let next = one.next(now).map(|at| at.strftime("%Y-%m-%d %H:%M").to_string());
    let state = background::latest(context, &one.id).map(|run| run.state.label());
    let mut parts = vec![one.id.clone(), definition.job.label().to_owned(), definition.name.clone()];
    parts.extend(definition.schedule.as_ref().map(Schedule::label));
    parts.extend(one.paused.then(|| "暫停中".to_owned()));
    parts.extend(next.as_ref().map(|at| format!("下次 {at}")));
    parts.extend(state.clone());
    let value = json!({
        "id": one.id, "name": definition.name, "directory": definition.directory, "everywhere": definition.everywhere,
        "job": definition.job, "schedule": definition.schedule, "catch_up": definition.catch_up,
        "paused": one.paused, "next": next, "state": state, "problem": one.problem,
    });
    (value, parts.join("  "))
}

pub fn run(context: &Context, output: Output, action: Quick) -> Outcome {
    let saved = |one: &Saved| {
        output.emit(
            &json!({ "id": one.id, "name": one.definition.name }),
            &[format!("{}  {}", one.id, one.definition.name)],
        );
    };
    match action {
        Quick::List { all, dir } => {
            let place = if all { None } else { Some(directory(dir)?) };
            let now = ZonedDateTime::now();
            let found = quick::list(context, place.as_deref())?;
            let (values, lines): (Vec<Value>, Vec<String>) = found.iter().map(|one| listed(context, one, &now)).unzip();
            output.emit(&Value::Array(values), &lines);
        }
        Quick::Add(given) => saved(&quick::save(context, None, definition(*given)?)?),
        Quick::Set { id, given } => saved(&quick::save(context, Some(&id), definition(*given)?)?),
        Quick::Run { id, dir } => {
            let message = quick::run(context, &id, Some(&directory(dir)?))?;
            output.emit(&json!({ "message": message }), slice::from_ref(&message));
        }
        Quick::Stop { id } => quick::stop(context, &id)?,
        Quick::Log { id } => {
            let one = quick::get(context, &id)?;
            let run = background::latest(context, &one.id)
                .ok_or_else(|| Problem::Refused(format!("「{}」沒有背景執行的記錄", one.definition.name)))?;
            let mut lines = background::tail(&run.log, LOG_LINES);
            let state = run.state.label();
            let value = json!({ "state": state, "started": run.started, "log": run.log, "output": lines.join("\n") });
            lines.push(format!("── {state} ──"));
            output.emit(&value, &lines);
        }
        Quick::Keep { id, moment } => background::keep(context, &id, &moment)?,
        Quick::Pause { id, off } => quick::set_paused(context, &id, !off)?,
        Quick::Rm { id } => quick::remove(context, &id)?,
        Quick::Due => {
            let done = quick::run_due(context)?;
            let text = |outcome: &Outcome<String>| outcome.as_ref().map_or_else(ToString::to_string, Clone::clone);
            let values =
                done.iter().map(|(name, one)| json!({ "name": name, "ok": one.is_ok(), "message": text(one) }));
            let lines: Vec<String> = done.iter().map(|(name, one)| format!("{name}：{}", text(one))).collect();
            output.emit(&Value::Array(values.collect()), &lines);
        }
    }
    Ok(())
}
