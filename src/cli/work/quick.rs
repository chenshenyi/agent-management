//! 快速指令的命令，跟右側欄「快速指令」分頁同一組動作。

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::slice;
use std::time::Duration;

use clap::{ArgGroup, Args, Subcommand};
use jiff::{Timestamp, ZonedDateTime};
use serde_json::{Value, json};

use crate::actions::background;
use crate::actions::session::SESSION_ENV;
use crate::actions::{Context, quick};
use crate::cli::folder;
use crate::cli::output::Output;
use crate::model::approval::Item;
use crate::model::background::{Limits, Notify, State};
use crate::model::quick::schedule::{Schedule, parse_duration};
use crate::model::quick::{Definition, Deleted, Job, Quick as Saved};
use crate::model::session::Receiver;
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::trf;

/// `log` 最多印最後幾行
const LOG_LINES: usize = 1000;

#[expect(clippy::struct_excessive_bools, reason = "一個旗標一個欄位")]
#[derive(Debug, Args)]
#[command(group(ArgGroup::new("job").required(true).args(["terminal", "background", "prompt"])))]
pub struct Given {
    /// Run this command in a terminal
    #[arg(long, value_name = tr("COMMAND"))]
    terminal: Option<String>,
    /// Run this command in the background
    #[arg(long, value_name = tr("COMMAND"))]
    background: Option<String>,
    /// Give this prompt to an agent
    #[arg(long, value_name = tr("PROMPT"))]
    prompt: Option<String>,
    /// Name; the first line of the contents when omitted
    #[arg(long, default_value = "")]
    name: String,
    /// Terminal: close it on success
    #[arg(long, conflicts_with_all = ["background", "prompt"])]
    close: bool,
    /// Background: how long one run may take (`90s`, `10m`, `1h`); no limit when omitted
    #[arg(long, conflicts_with_all = ["terminal", "prompt"], value_parser = parse_duration)]
    timeout: Option<Duration>,
    /// Background: how many more times to try after a failure or timeout
    #[arg(long, conflicts_with_all = ["terminal", "prompt"], default_value_t = 0)]
    retries: u8,
    /// Background: may start again while the last run is still going
    #[arg(long, conflicts_with_all = ["terminal", "prompt"])]
    parallel: bool,
    /// Background: show a system notification when it fails
    #[arg(long, conflicts_with_all = ["terminal", "prompt"], value_enum, default_value_t)]
    notify: Notify,
    /// Background: wait in line with other heavy commands; the timeout counts from when its turn comes
    #[arg(long, conflicts_with_all = ["terminal", "prompt"])]
    queue: bool,
    /// Agent prompt: `new` starts a session, `top` sends it to the topmost one in the folder (starts one if there is none), and the id of a session always sends it to that one
    #[arg(long, value_name = "new|top|ID", conflicts_with_all = ["terminal", "background"], default_value = "new")]
    session: String,
    /// Schedule: cron (`"0 9 * * 1-5"`), `09:00`, `mon,fri 09:00`, or every `30m`, `2h`; only runs while the window is open, unless you also run `quick launch`
    #[arg(long, value_parser = Schedule::parse)]
    schedule: Option<Schedule>,
    /// Catch up once on missed schedules when the window opens
    #[arg(long, requires = "schedule")]
    catch_up: bool,
    /// Before a scheduled run, run this command first and skip this time unless it succeeds (exit code 0)
    #[arg(long, value_name = tr("COMMAND"), requires = "schedule", default_value = "")]
    only_if: String,
    /// The folder it belongs to; folders inside it can use it too. The current folder when omitted
    #[arg(long)]
    dir: Option<PathBuf>,
}

#[derive(Debug, Subcommand)]
pub enum Quick {
    /// List the ones a folder can use: its own and those of the folders above it
    List {
        /// List the ones of all folders
        #[arg(long, conflicts_with = "dir")]
        all: bool,
        /// List recently deleted ones instead (kept for 30 days)
        #[arg(long)]
        deleted: bool,
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// Add a quick command
    Add(Box<Given>),
    /// Replace one entirely (options you leave out go back to their defaults)
    Set {
        id: String,
        #[command(flatten)]
        given: Box<Given>,
    },
    /// Run it
    Run {
        id: String,
        /// Where to run it, the current folder when omitted; outside the folder it belongs to, it runs in its own folder
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// Stop a running background command
    Stop { id: String },
    /// Result and output of the last run of a background command
    Log { id: String },
    /// Pause the schedule (`--off` resumes it)
    Pause {
        id: String,
        #[arg(long)]
        off: bool,
    },
    /// Copy it to another folder; a copied schedule starts paused
    Copy {
        id: String,
        /// The folder to copy it to
        to: PathBuf,
    },
    /// Delete it; it can be restored for 30 days
    Rm {
        id: String,
        /// Delete a recently deleted one for good, with its run records
        #[arg(long)]
        forever: bool,
    },
    /// Delete every recently deleted one for good, with their run records
    Empty {
        /// Those of all folders
        #[arg(long, conflicts_with = "dir")]
        all: bool,
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// Bring back a recently deleted one
    Restore { id: String },
    /// Also run its schedule while the window is closed: puts a card in Approvals, and once you approve it macOS runs it. Changing the command needs a new approval
    Launch {
        id: String,
        /// Only run it while the window is open again; needs no approval
        #[arg(long)]
        off: bool,
    },
    /// Run the commands that are due (an open window does this by itself)
    Due {
        /// Only this one (macOS runs this while the window is closed)
        #[arg(long, hide = true)]
        only: Option<String>,
    },
    /// 照顧一次背景執行，直到它結束
    #[command(hide = true)]
    Keep { id: String, moment: String },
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
            queue: given.queue,
        };
        Job::Background { command, limits }
    } else {
        Job::Prompt { prompt: given.prompt.unwrap_or_default(), session: Receiver::parse(&given.session) }
    };
    Ok(Definition {
        name: given.name,
        directory: folder(given.dir)?,
        job,
        schedule: given.schedule,
        catch_up: given.catch_up,
        only_if: given.only_if,
    })
}

fn listed(context: &Context, one: &Saved, cards: &[Item], now: &ZonedDateTime, here: Option<&Path>) -> (Value, String) {
    let definition = &one.definition;
    let next = one.next(now).map(|at| at.strftime("%Y-%m-%d %H:%M").to_string());
    let state = background::latest(context, &one.id, here).map(|run| run.state);
    let mut parts = vec![one.id.clone(), definition.job.label().to_owned(), definition.name.clone()];
    parts.extend(definition.schedule.as_ref().map(Schedule::label));
    parts.extend(one.paused.then(|| tr("Paused").to_owned()));
    parts.extend(next.as_ref().map(|at| trf!("Next: {at}", at)));
    parts.extend(state.map(State::label));
    let standing = quick::launch::standing(context, cards, one);
    parts.extend(standing.label().map(str::to_owned));
    let value = json!({
        "id": one.id, "name": definition.name, "directory": definition.directory,
        "job": definition.job, "schedule": definition.schedule, "catch_up": definition.catch_up,
        "only_if": definition.only_if, "skipped": one.skipped,
        "paused": one.paused, "next": next, "state": state.map(State::name), "problem": one.problem,
        "launch": standing.name(),
    });
    (value, parts.join("  "))
}

/// 近期刪除的一個
fn gone(one: &Deleted, now: Timestamp) -> (Value, String) {
    let definition = &one.quick.definition;
    let days = one.days_left(now).unwrap_or_default();
    let left = trf!("{days} days left", days);
    let value = json!({
        "id": one.quick.id, "name": definition.name, "directory": definition.directory, "job": definition.job,
        "days_left": days,
    });
    (value, [one.quick.id.as_str(), definition.job.label(), &definition.name, &left].join("  "))
}

/// 跑到時間的；`only` 只看這一個
fn due(context: &Context, output: Output, only: Option<&str>) -> Outcome {
    let done = match only {
        Some(id) => quick::due::run_only(context, id)?,
        None => quick::due::run_due(context)?,
    };
    let text = |outcome: &Outcome<String>| outcome.as_ref().map_or_else(ToString::to_string, Clone::clone);
    let values = done.iter().map(|(name, one)| json!({ "name": name, "ok": one.is_ok(), "message": text(one) }));
    let lines: Vec<String> = done.iter().map(|(name, one)| trf!("{name}: {text}", name, text = text(one))).collect();
    output.emit(&Value::Array(values.collect()), &lines);
    Ok(())
}

/// 哪個資料夾看得到的；全部是 `None`
fn scope(all: bool, dir: Option<PathBuf>) -> Outcome<Option<PathBuf>> {
    if all { Ok(None) } else { folder(dir).map(Some) }
}

pub fn run(context: &Context, output: Output, action: Quick) -> Outcome {
    let saved = |one: &Saved| {
        output.emit(
            &json!({ "id": one.id, "name": one.definition.name }),
            &[format!("{}  {}", one.id, one.definition.name)],
        );
    };
    match action {
        Quick::List { all, deleted, dir } => {
            let place = scope(all, dir)?;
            let now = ZonedDateTime::now();
            if deleted {
                let found = quick::deleted(context, place.as_deref())?;
                let (values, lines): (Vec<Value>, Vec<String>) =
                    found.iter().map(|one| gone(one, now.timestamp())).unzip();
                output.emit(&Value::Array(values), &lines);
                return Ok(());
            }
            let found = quick::list(context, place.as_deref())?;
            let here = place.and_then(|place| fs::canonicalize(place).ok());
            let cards = quick::launch::cards(context)?;
            let (values, lines): (Vec<Value>, Vec<String>) =
                found.iter().map(|one| listed(context, one, &cards, &now, here.as_deref())).unzip();
            output.emit(&Value::Array(values), &lines);
        }
        Quick::Add(given) => saved(&quick::save(context, None, definition(*given)?)?),
        Quick::Set { id, given } => saved(&quick::save(context, Some(&id), definition(*given)?)?),
        Quick::Run { id, dir } => {
            let message = quick::run(context, &id, Some(&folder(dir)?))?;
            output.emit(&json!({ "message": message }), slice::from_ref(&message));
        }
        Quick::Stop { id } => quick::stop(context, &id)?,
        Quick::Log { id } => {
            let one = quick::get(context, &id)?;
            let run = background::latest(context, &one.id, None).ok_or_else(|| {
                Problem::Refused(trf!("“{name}” has no background run on record", name = one.definition.name))
            })?;
            let mut lines = background::tail(&run.log, LOG_LINES);
            let state = run.state.label();
            let value = json!({ "state": run.state.name(), "started": run.started, "directory": run.directory, "log": run.log, "output": lines.join("\n") });
            lines.push(format!("── {state} ──"));
            output.emit(&value, &lines);
        }
        Quick::Keep { id, moment } => background::keep(context, &id, &moment)?,
        Quick::Pause { id, off } => quick::set_paused(context, &id, !off)?,
        Quick::Copy { id, to } => saved(&quick::copy(context, &id, &to)?),
        Quick::Rm { id, forever: true } => quick::purge(context, &id)?,
        Quick::Rm { id, forever: false } => quick::remove(context, &id)?,
        Quick::Empty { all, dir } => quick::empty(context, scope(all, dir)?.as_deref())?,
        Quick::Restore { id } => quick::restore(context, &id)?,
        Quick::Launch { id, off: true } => quick::launch::stop(context, &id)?,
        Quick::Launch { id, off: false } => {
            let session = env::var(SESSION_ENV).ok();
            let card = quick::launch::propose(context, &id, session.as_deref())?;
            let message = tr("Waiting for your approval in Approvals");
            output.emit(&json!({ "id": card.id, "message": message }), &[format!("{}  {message}", card.id)]);
        }
        Quick::Due { only } => due(context, output, only.as_deref())?,
    }
    Ok(())
}
