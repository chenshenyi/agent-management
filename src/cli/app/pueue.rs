//! `pueue` 命令，跟右側欄「Pueue」分頁同一組動作；agent 的技能也用這裡的 `run`、`wait`。

use std::env;
use std::path::PathBuf;
use std::time::Duration;

use clap::Subcommand;
use serde_json::{Value, json};

use crate::actions::approval::SESSION_ENV;
use crate::actions::pueue::{self, Look};
use crate::cli::output::Output;
use crate::model::pueue::{Origin, Phase, Task};
use crate::model::quick::schedule::parse_duration;
use crate::model::session::claude::quote;
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::trf;

#[derive(Debug, Subcommand)]
pub enum Pueue {
    /// List the queue: what is running, what waits and what has ended
    List,
    /// Queue a heavy command and wait for its result; exits with 3 when it has not ended in time (go on with `wait`)
    Run {
        /// How long to wait for the result (`90s`, `9m`)
        #[arg(long = "for", value_name = tr("DURATION"), value_parser = parse_duration, default_value = "100s")]
        limit: Duration,
        /// Only queue it, do not wait for the result
        #[arg(long, conflicts_with = "limit")]
        no_wait: bool,
        /// How many of the last lines of output to print
        #[arg(long, default_value_t = 200)]
        lines: usize,
        /// Where to run it; the current folder when omitted
        #[arg(long)]
        dir: Option<PathBuf>,
        /// The command after `--`; a single argument is read by the shell, for example 'make && make test'
        #[arg(required = true, trailing_var_arg = true, allow_hyphen_values = true)]
        command: Vec<String>,
    },
    /// Go on waiting for a queued command
    Wait {
        id: String,
        /// How long to wait for the result (`90s`, `9m`)
        #[arg(long = "for", value_name = tr("DURATION"), value_parser = parse_duration, default_value = "100s")]
        limit: Duration,
        /// How many of the last lines of output to print
        #[arg(long, default_value_t = 200)]
        lines: usize,
    },
    /// Output of a queued command so far
    Log {
        id: String,
        /// How many of the last lines of output to print
        #[arg(long, default_value_t = 1000)]
        lines: usize,
    },
    /// Stop a running command, or take a waiting one out of the queue
    Stop { id: String },
    /// Remove the ended ones from the list
    Clear,
    /// Start nothing new; what is running finishes (`--off` resumes)
    Pause {
        #[arg(long)]
        off: bool,
    },
    /// How many may run at the same time
    Parallel { count: usize },
}

fn listed(one: &Task) -> (Value, String) {
    let value = json!({
        "id": one.code, "command": one.command, "directory": one.directory,
        "state": one.phase.name(), "pueue_id": one.number,
    });
    (value, [one.code.as_str(), &one.phase.label(), &one.command].join("  "))
}

fn list(output: Output) -> Outcome {
    let board = match pueue::look()? {
        Look::Ready(board) => board,
        Look::Missing => return Err(Problem::Refused(pueue::missing_text().to_owned())),
        Look::Asleep(_) => {
            let line = tr("pueue is not running yet; it starts with the first command.").to_owned();
            output.emit(&json!({ "running": false, "tasks": [] }), &[line]);
            return Ok(());
        }
    };
    let (values, mut lines): (Vec<Value>, Vec<String>) = board.tasks.iter().map(listed).unzip();
    let paused = if board.paused { tr(", paused") } else { "" };
    lines.push(trf!("At most {count} at a time{paused}", count = board.parallel, paused));
    let value = json!({ "running": true, "parallel": board.parallel, "paused": board.paused, "tasks": values });
    output.emit(&value, &lines);
    Ok(())
}

/// 一個參數照 shell 解讀，好幾個就是一個程式加它的參數
fn command_line(arguments: &[String]) -> String {
    match arguments {
        [one] => one.clone(),
        many => many.iter().map(|one| quote(one)).collect::<Vec<_>>().join(" "),
    }
}

/// 印出目前的輸出與狀態；沒做完、失敗的都不是 0 結束
fn report(output: Output, one: &Task, lines: usize) -> Outcome {
    let state = one.phase.label();
    let mut text = pueue::output(one, lines)?;
    let value = json!({ "id": one.code, "state": one.phase.name(), "label": state, "output": text.join("\n") });
    if !text.is_empty() || one.phase.name() == "succeeded" {
        text.push(format!("── {state} ──"));
    }
    output.emit(&value, &text);
    // 暫停中一直等也等不到，叫 agent 停下來問
    let paused = one.phase == Phase::Waiting && pueue::board()?.paused;
    match one.phase {
        Phase::Waiting if paused => Err(Problem::Refused(trf!(
            "{id} is in line, but the queue is paused, so waiting does not help. Tell the user; do not queue it again",
            id = one.code
        ))),
        Phase::Ended { .. } if one.phase.name() == "succeeded" => Ok(()),
        Phase::Ended { .. } => Err(Problem::Fatal(state)),
        Phase::Waiting | Phase::Running { .. } => Err(Problem::Refused(trf!(
            "{id} has not ended yet ({state}). Go on waiting with `pueue wait {id}`; do not queue it again",
            id = one.code,
            state
        ))),
    }
}

fn origin() -> Origin {
    env::var(SESSION_ENV).ok().filter(|id| !id.is_empty()).map_or(Origin::Person, Origin::Session)
}

pub fn run(output: Output, action: Pueue) -> Outcome {
    match action {
        Pueue::List => list(output),
        Pueue::Run { limit, no_wait, lines, dir, command } => {
            let failed = |error| Problem::Fatal(trf!("Could not read the current folder: {error}", error));
            let directory = dir.map_or_else(|| env::current_dir().map_err(failed), Ok)?;
            let line = command_line(&command);
            if pueue::nested() {
                return match pueue::run_here(&directory, &line)? {
                    0 => Ok(()),
                    code => Err(Problem::Fatal(trf!("Failed (exit code {code})", code))),
                };
            }
            let code = pueue::add(&directory, &line, &origin())?;
            if no_wait {
                output.emit(&json!({ "id": code }), &[trf!("{code} is in the queue", code)]);
                return Ok(());
            }
            // 等到一半被砍掉時，代號已經印出來了，不會再排一次
            Output::warn(&trf!("{code} is in the queue", code));
            report(output, &pueue::wait(&code, limit)?, lines)
        }
        Pueue::Wait { id, limit, lines } => report(output, &pueue::wait(&id, limit)?, lines),
        Pueue::Log { id, lines } => {
            let one = pueue::find(&id)?;
            let mut text = pueue::output(&one, lines)?;
            let value = json!({ "id": one.code, "state": one.phase.name(), "output": text.join("\n") });
            text.push(format!("── {} ──", one.phase.label()));
            output.emit(&value, &text);
            Ok(())
        }
        Pueue::Stop { id } => pueue::find(&id).and_then(|one| pueue::stop(&one.code)),
        Pueue::Clear => pueue::clear(),
        Pueue::Pause { off } => pueue::set_paused(!off),
        Pueue::Parallel { count } => pueue::set_parallel(count),
    }
}
