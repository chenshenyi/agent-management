//! `heavy` 命令，跟右側欄「佇列」分頁同一組動作；agent 的技能也用這裡的 `run`、`wait`。

use std::env;
use std::path::PathBuf;
use std::time::Duration;

use clap::Subcommand;
use serde_json::{Value, json};

use crate::actions::Context;
use crate::actions::heavy;
use crate::actions::session::SESSION_ENV;
use crate::cli::output::Output;
use crate::model::background::{End, State};
use crate::model::heavy::{Entry, Origin};
use crate::model::quick::schedule::parse_duration;
use crate::model::session::claude::quote;
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::trf;

#[derive(Debug, Subcommand)]
pub enum Heavy {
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
    /// Looks after one command; started by `run`
    #[command(hide = true)]
    Keep {
        name: String,
        #[arg(long)]
        detach: bool,
    },
}

impl Heavy {
    /// 要用到的 plugin。`keep` 不看：移除這個功能時，已經排的也要能做完
    pub const fn owner(&self) -> Option<&'static str> {
        if matches!(self, Self::Keep { .. }) { None } else { Some(heavy::PLUGIN) }
    }
}

fn listed(one: &Entry) -> (Value, String) {
    let value =
        json!({ "id": one.code, "command": one.command, "directory": one.directory, "state": one.state.name() });
    (value, [one.code.as_str(), &one.state.label(), &one.command].join("  "))
}

fn list(context: &Context, output: Output) -> Outcome {
    let board = heavy::board(context)?;
    let (values, mut lines): (Vec<Value>, Vec<String>) = board.entries.iter().map(listed).unzip();
    let paused = if board.rules.paused { tr(", paused") } else { "" };
    lines.push(trf!("At most {count} at a time{paused}", count = board.rules.parallel, paused));
    let value = json!({ "parallel": board.rules.parallel, "paused": board.rules.paused, "tasks": values });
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
fn report(context: &Context, output: Output, one: &Entry, lines: usize) -> Outcome {
    let state = one.state.label();
    let mut text = heavy::output(one, lines);
    let value = json!({ "id": one.code, "state": one.state.name(), "label": state, "output": text.join("\n") });
    let succeeded = one.state == State::Ended(End::Exit(0));
    if !text.is_empty() || succeeded {
        text.push(format!("── {state} ──"));
    }
    output.emit(&value, &text);
    // 暫停中一直等也等不到，叫 agent 停下來問
    if one.state == State::Waiting && heavy::board(context)?.rules.paused {
        return Err(Problem::Refused(trf!(
            "{id} is in line, but the queue is paused, so waiting does not help. Tell the user; do not queue it again",
            id = one.code
        )));
    }
    if one.state.active() {
        return Err(Problem::Refused(trf!(
            "{id} has not ended yet ({state}). Go on waiting with `heavy wait {id}`; do not queue it again",
            id = one.code,
            state
        )));
    }
    if succeeded { Ok(()) } else { Err(Problem::Fatal(state)) }
}

fn origin() -> Origin {
    env::var(SESSION_ENV).ok().filter(|id| !id.is_empty()).map_or(Origin::Person, Origin::Session)
}

pub fn run(context: &Context, output: Output, action: Heavy) -> Outcome {
    match action {
        Heavy::List => list(context, output),
        Heavy::Run { limit, no_wait, lines, dir, command } => {
            let failed = |error| Problem::Fatal(trf!("Could not read the current folder: {error}", error));
            let directory = dir.map_or_else(|| env::current_dir().map_err(failed), Ok)?;
            let line = command_line(&command);
            if heavy::nested(context) {
                return match heavy::run_here(&directory, &line)? {
                    0 => Ok(()),
                    code => Err(Problem::Fatal(trf!("Failed (exit code {code})", code))),
                };
            }
            let code = heavy::add(context, &directory, &line, origin())?;
            if no_wait {
                output.emit(&json!({ "id": code }), &[trf!("{code} is in the queue", code)]);
                return Ok(());
            }
            // 等到一半被砍掉時，代號已經印出來了，不會再排一次
            Output::warn(&trf!("{code} is in the queue", code));
            report(context, output, &heavy::wait(context, &code, limit)?, lines)
        }
        Heavy::Wait { id, limit, lines } => report(context, output, &heavy::wait(context, &id, limit)?, lines),
        Heavy::Log { id, lines } => {
            let one = heavy::find(context, &id)?;
            let mut text = heavy::output(&one, lines);
            let value = json!({ "id": one.code, "state": one.state.name(), "output": text.join("\n") });
            text.push(format!("── {} ──", one.state.label()));
            output.emit(&value, &text);
            Ok(())
        }
        Heavy::Stop { id } => heavy::find(context, &id).and_then(|one| heavy::stop(context, &one.code)),
        Heavy::Clear => heavy::clear(context),
        Heavy::Pause { off } => heavy::set_paused(context, !off),
        Heavy::Parallel { count } => heavy::set_parallel(context, count),
        Heavy::Keep { name, detach } => heavy::keep(context, &name, detach),
    }
}
