//! pipeline 的命令，跟右側欄的 pipeline 分頁同一份資料與操作。agent 也能跑，所以會改到網站的只放進「核可」。

use std::env;

use clap::Subcommand;
use serde_json::json;

use super::listing::Place;
use crate::actions::Context;
use crate::actions::remote::pipeline::{self as actions, Act};
use crate::actions::session::SESSION_ENV;
use crate::actions::worktree::jj;
use crate::cli::output::Output;
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::time::ago;
use am_core::{trf, trn};
use am_forge::runs::{self, Job, Jobs, Run, log, took};

#[derive(Debug, Subcommand)]
pub enum Pipeline {
    /// Recent pipelines of the repo (workflow runs on GitHub), those of the current branch first
    List {
        #[command(flatten)]
        place: Place,
    },
    /// Jobs of one pipeline
    Jobs {
        /// Number of the pipeline (`list` shows it last on each line)
        run: u64,
        #[command(flatten)]
        place: Place,
    },
    /// Log of one job; only the end of a very long one
    Log {
        /// Number of the job (`jobs` shows it last on each line)
        job: u64,
        #[command(flatten)]
        place: Place,
    },
    /// Send the end of a failed job's log to a session
    Send {
        job: u64,
        /// The session to send it to; the topmost one of the folder when omitted, a new one if there is none
        #[arg(long)]
        session: Option<String>,
        #[command(flatten)]
        place: Place,
    },
    /// Propose running a finished pipeline again; it goes to Approvals and nothing is sent until you approve it
    Rerun {
        run: u64,
        /// Only the jobs that failed (the only way on GitLab)
        #[arg(long)]
        failed: bool,
        #[command(flatten)]
        place: Place,
    },
    /// Propose running one job again; it goes to Approvals and nothing is sent until you approve it
    RerunJob {
        job: u64,
        #[command(flatten)]
        place: Place,
    },
    /// Propose cancelling a running pipeline; it goes to Approvals and nothing is sent until you approve it
    Cancel {
        run: u64,
        #[command(flatten)]
        place: Place,
    },
    /// Propose starting a manual job (GitLab); it goes to Approvals and nothing is sent until you approve it
    Play {
        job: u64,
        #[command(flatten)]
        place: Place,
    },
}

impl Pipeline {
    /// 要放進「核可」的那幾個
    pub const fn proposes(&self) -> bool {
        matches!(self, Self::Rerun { .. } | Self::RerunJob { .. } | Self::Cancel { .. } | Self::Play { .. })
    }
}

fn spent(seconds: Option<u64>) -> String {
    seconds.map_or_default(took)
}

fn line(one: &Run) -> String {
    let parts = [
        one.state.clone(),
        one.label(),
        one.branch.clone(),
        one.title.clone(),
        one.created.map_or_default(ago),
        spent(one.seconds),
        one.id.to_string(),
    ];
    let shown: Vec<String> = parts.into_iter().filter(|part| !part.is_empty()).collect();
    format!("  {}", shown.join("  "))
}

fn job_line(one: &Job) -> String {
    let name = if one.stage.is_empty() { one.name.clone() } else { format!("{} / {}", one.stage, one.name) };
    let parts = [one.state.clone(), name, spent(one.seconds), one.id.to_string()];
    let shown: Vec<String> = parts.into_iter().filter(|part| !part.is_empty()).collect();
    format!("  {}", shown.join("  "))
}

fn job_lines(found: &Jobs) -> Vec<String> {
    let mut lines: Vec<String> = found.jobs.iter().map(job_line).collect();
    if lines.is_empty() {
        lines.push(tr("No jobs").to_owned());
    }
    if found.partial {
        lines.push(trf!("Only {count} jobs are listed; open it on the web to see the rest", count = found.jobs.len()));
    }
    lines
}

fn propose(context: &Context, output: Output, place: Place, act: Act, id: u64) -> Outcome {
    let (top, forge) = place.open(context)?;
    let session = env::var(SESSION_ENV).ok();
    let item = actions::propose(context, &top, forge, act, id, session.as_deref())?;
    let told = trf!("Waiting for approval: {id}", id = item.id);
    let value = json!({ "id": item.id, "kind": item.kind, "target": item.content.target, "title": item.content.title });
    output.emit(&value, &[told, item.content.title, item.content.body]);
    Ok(())
}

pub fn run(context: &Context, output: Output, action: Pipeline) -> Outcome {
    match action {
        Pipeline::List { place } => {
            let (top, forge) = place.open(context)?;
            let branch = jj::forge_branch(context, &top);
            let found = runs::overview(&top, forge, &branch).map_err(Problem::Refused)?;
            let mut lines = Vec::new();
            if !found.current.is_empty() {
                lines.push(trf!("Current branch: {branch}", branch = found.branch));
                lines.extend(found.current.iter().map(line));
            }
            lines.push(tr("Recent pipelines").to_owned());
            lines.extend(found.others.iter().map(line));
            output.emit(&json!(found), &lines);
        }
        Pipeline::Jobs { run, place } => {
            let (top, forge) = place.open(context)?;
            let found = runs::jobs(&top, forge, run).map_err(Problem::Refused)?;
            output.emit(&json!(found), &job_lines(&found));
        }
        Pipeline::Log { job, place } => {
            let (top, forge) = place.open(context)?;
            let found = log::fetch(&top, forge, job).map_err(Problem::Refused)?;
            let omitted = Some(found.omitted).filter(|&count| count > 0).map(|count| {
                trn!(count = count, "({count} earlier line is left out)" | "({count} earlier lines are left out)")
            });
            let lines: Vec<String> = omitted.into_iter().chain(found.lines.iter().cloned()).collect();
            output.emit(&json!(found), &lines);
        }
        Pipeline::Send { job, session, place } => {
            let (top, forge) = place.open(context)?;
            let told = actions::hand(context, &top, forge, job, session.as_deref())?;
            output.emit(&json!({ "message": told }), &[told]);
        }
        Pipeline::Rerun { run, failed, place } => {
            let act = if failed { Act::RerunFailed } else { Act::Rerun };
            return propose(context, output, place, act, run);
        }
        Pipeline::RerunJob { job, place } => return propose(context, output, place, Act::RerunJob, job),
        Pipeline::Cancel { run, place } => return propose(context, output, place, Act::Cancel, run),
        Pipeline::Play { job, place } => return propose(context, output, place, Act::Play, job),
    }
    Ok(())
}
