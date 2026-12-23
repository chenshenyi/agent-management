//! session 的命令。

use std::env;
use std::iter;
use std::path::PathBuf;

use clap::{Args, Subcommand};
use serde_json::{Value, json};

use crate::actions::config;
use crate::actions::conversation::modes::{self, Change};
use crate::actions::conversation::plan;
use crate::actions::session::approval::Verdict;
use crate::actions::session::queue::Chosen;
use crate::actions::session::{Launch, approval, attach, carry};
use crate::actions::session::{open as terminal, past, run as headless};
use crate::actions::{Context, commands, session, snapshot};
use crate::cli::output::Output;
use crate::model::session::Session;
use crate::model::session::State;
use crate::model::session::claude;
use crate::model::session::queue as pending;
use crate::system::clock;
use am_chat::transcripts;
use am_chat::turns::Log;
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::trf;

#[derive(Debug, Args)]
pub struct New {
    /// The task
    prompt: Option<String>,
    /// Folder, repo or worktree; the current folder when omitted
    #[arg(long)]
    dir: Option<PathBuf>,
    #[arg(long, default_value = "")]
    title: String,
    /// Open it in a terminal right away, with the task as the first message
    #[arg(long)]
    terminal: bool,
    /// Attach a file or image (repeatable)
    #[arg(long)]
    attach: Vec<PathBuf>,
}

fn launched(launch: Option<Launch>) -> (&'static str, Option<&'static str>) {
    match launch {
        None => ("none", None),
        Some(Launch::Background) => ("background", None),
        Some(Launch::Terminal) => ("terminal", None),
        Some(Launch::Queued) => ("queued", Some(tr("The agent is still running; queued behind it"))),
        Some(Launch::Untrusted) => {
            ("untrusted", Some(tr("This folder is not trusted in Claude Code yet, so it opens in a terminal")))
        }
    }
}

pub fn new(context: &Context, output: Output, new: New) -> Outcome {
    let current = || {
        env::current_dir().map_err(|error| Problem::Fatal(trf!("Could not read the current folder: {error}", error)))
    };
    let directory = new.dir.map_or_else(current, Ok)?;
    let prompt = new.prompt.unwrap_or_default();
    let created = session::create(context, &directory, &new.title, &prompt)?;
    let launch = if new.terminal {
        Some(session::view(context, &created, &prompt, &new.attach)?)
    } else if prompt.trim().is_empty() {
        None
    } else {
        Some(session::dispatch(context, &created, &prompt, &new.attach)?)
    };
    let (name, note) = launched(launch);
    let mut lines = vec![format!("{}  {}", created.short_id(), created.directory.display())];
    lines.extend(note.map(str::to_owned));
    output.emit(&json!({ "id": created.id, "directory": created.directory, "launch": name }), &lines);
    Ok(())
}

pub fn send(context: &Context, output: Output, id: &str, prompt: &str, attach: &[PathBuf]) -> Outcome {
    let found = context.store.find(id)?;
    sent(output, &found.id, session::dispatch(context, &found, prompt, attach)?);
    Ok(())
}

/// 話交出去之後印的結果
pub fn sent(output: Output, id: &str, launch: Launch) {
    let (name, note) = launched(Some(launch));
    let lines: Vec<String> = note.map(str::to_owned).into_iter().collect();
    output.emit(&json!({ "id": id, "launch": name }), &lines);
}

pub fn carry_on(context: &Context, output: Output, id: &str) -> Outcome {
    let found = context.store.find(id)?;
    sent(output, &found.id, carry::on(context, &found)?);
    Ok(())
}

/// `queue` 要對佇列做的改動；都不帶就只列出
#[derive(Debug, Args)]
pub struct QueueChange {
    /// Drop these messages (counted from 1); separate several with commas
    #[arg(long, value_name = "N,…", value_delimiter = ',')]
    remove: Vec<usize>,
    /// Merge these messages into one, at the place of the first of them
    #[arg(long, value_name = "N,…", value_delimiter = ',', conflicts_with_all = ["remove", "edit", "relocate"])]
    merge: Vec<usize>,
    /// Move these messages, together with `--before`
    #[arg(long = "move", value_name = "N,…", value_delimiter = ',', conflicts_with_all = ["remove", "edit"])]
    relocate: Vec<usize>,
    /// Move them before this message; to the end when omitted
    #[arg(long, value_name = "N", requires = "relocate")]
    before: Option<usize>,
    /// Send the queued messages in this order, after the last run failed or was stopped, or after they were put on hold because you took over in a terminal
    #[arg(long)]
    run: bool,
    /// Change the text of this message (counted from 1), together with `--text`
    #[arg(long, requires = "text")]
    edit: Option<usize>,
    #[arg(long, requires = "edit")]
    text: Option<String>,
}

pub fn queue(context: &Context, output: Output, id: &str, change: QueueChange) -> Outcome {
    let found = context.store.find(id)?;
    if let Some((position, text)) = change.edit.zip(change.text) {
        session::queue::edit(context, &found, &position.into(), &text)?;
    }
    let chosen = |positions: Vec<usize>| positions.into_iter().map(Chosen::from).collect::<Vec<_>>();
    if !change.remove.is_empty() {
        session::queue::remove(context, &found, &chosen(change.remove))?;
    }
    if !change.merge.is_empty() {
        session::queue::merge(context, &found, &chosen(change.merge))?;
    }
    if !change.relocate.is_empty() {
        let before = change.before.map(Chosen::from);
        session::queue::relocate(context, &found, &chosen(change.relocate), before.as_ref())?;
    }
    if change.run {
        session::queue::resume(context, &found)?;
    }
    let queued = pending::load(&context.store, &found.id)?;
    let held = pending::held(&context.store, &found.id);
    let note =
        held.then(|| tr("On hold since you took over in a terminal; `--run` sends them in this order").to_owned());
    let lines: Vec<String> = queued
        .iter()
        .enumerate()
        .map(|(index, one)| format!("{}  {}", index.saturating_add(1), one.prompt.lines().next().unwrap_or_default()))
        .chain(note)
        .collect();
    output.emit(&json!({ "id": found.id, "queued": queued, "held": held }), &lines);
    Ok(())
}

fn states(context: &Context) -> Outcome<Vec<(Session, State)>> {
    context.store.list()?.into_iter().map(|one| context.store.state(&one.id).map(|state| (one, state))).collect()
}

fn summary(session: &Session, state: State) -> Value {
    json!({
        "id": session.id, "title": session.title, "state": state.name(),
        "directory": session.directory, "created_at": session.created_at,
    })
}

pub fn list(context: &Context, output: Output) -> Outcome {
    let all = states(context)?;
    let value = all.iter().map(|(one, state)| summary(one, *state)).collect();
    let lines: Vec<String> =
        all.iter().map(|(one, state)| format!("{}  {}  {}", one.short_id(), state.label(), one.title)).collect();
    output.emit(&Value::Array(value), &lines);
    Ok(())
}

#[derive(Debug, Args)]
pub struct Show {
    id: String,
    /// List every turn (read from the Claude Code conversation)
    #[arg(long)]
    turns: bool,
    /// Only this turn and its reply (counted from 1)
    #[arg(long)]
    turn: Option<usize>,
}

impl Show {
    /// 是不是在看一問一答（屬於「對話分頁」plugin）
    pub const fn conversation(&self) -> bool {
        self.turns || self.turn.is_some()
    }
}

pub fn show(context: &Context, output: Output, args: &Show) -> Outcome {
    let id = args.id.as_str();
    if args.conversation() {
        return turns(context, output, id, args.turn);
    }
    let found = context.store.find(id)?;
    let state = context.store.state(&found.id)?;
    let log = match state {
        State::Failed => context.store.log_tail(&found.id),
        State::WaitingLimit => context.store.waiting_until(&found.id).map_or_default(|until| {
            trf!("Usage limit reached; continuing by itself after {until}", until = clock::clock(until))
        }),
        State::NeedsApproval => context.store.approval_notice(&found.id),
        State::Asking => approval::pending(context, &found.id)
            .map_or_default(|ask| trf!("Waiting for your permission: {text}", text = ask.text())),
        State::Planned => plan::waiting(context, &found.id).unwrap_or_default(),
        State::Running | State::InTerminal | State::Done | State::Interrupted | State::Idle => String::new(),
    };
    // 結果就是對話裡最後一則 AI 回覆（讀 Claude Code 存在磁碟上的對話紀錄）
    let config = claude::config_directory(&context.local.home);
    let reply = transcripts::last_reply_of(&config, &found.id).unwrap_or_default();

    let mut lines = vec![
        format!("{}  {}", found.title, state.label()),
        trf!("Working directory: {directory}", directory = found.directory.display()),
    ];
    let mut value = summary(&found, state);
    if let Some(object) = value.as_object_mut() {
        object.insert("last_reply".to_owned(), json!(reply));
        object.insert("log".to_owned(), json!(log));
    }
    if !log.is_empty() {
        lines.push(format!("\n{log}"));
    }
    if !reply.is_empty() {
        lines.push(format!("\n{reply}"));
    }
    output.emit(&value, &lines);
    Ok(())
}

fn turns(context: &Context, output: Output, id: &str, number: Option<usize>) -> Outcome {
    let found = context.store.find(id)?;
    let config = claude::config_directory(&context.local.home);
    let mut log = Log::default();
    if let Some(file) = transcripts::find_file(&config, &found.id) {
        log.refresh(&file);
    }
    let all = log.turns().iter().enumerate().map(|(index, turn)| (index.saturating_add(1), turn));
    let wanted: Vec<_> = all.filter(|(row, _)| number.is_none_or(|wanted| wanted == *row)).collect();
    if let (Some(asked), true) = (number, wanted.is_empty()) {
        return Err(Problem::Refused(trf!(
            "There is no question {asked} ({turns} in total)",
            asked,
            turns = log.turns().len()
        )));
    }
    let value = wanted
        .iter()
        .map(|(row, turn)| json!({ "turn": row, "at": turn.at, "question": turn.question, "replies": turn.replies }))
        .collect();
    // 沒指定哪一問時只列問題
    let lines: Vec<String> = wanted
        .iter()
        .flat_map(|(row, turn)| {
            let first = turn.question.lines().next().unwrap_or_default();
            if number.is_none() {
                vec![format!("{row}. {first}")]
            } else {
                iter::once(turn.question.clone()).chain(turn.replies.iter().map(|one| format!("\n{one}"))).collect()
            }
        })
        .collect();
    output.emit(&Value::Array(value), &lines);
    Ok(())
}

pub fn open(context: &Context, id: &str, stop: bool) -> Outcome {
    terminal::open(context, &context.store.find(id)?, stop)
}

#[derive(Debug, Subcommand)]
pub enum Decision {
    /// Allow the action a background run is waiting to confirm
    Approve {
        id: String,
        /// Also allow it from now on in this folder, with this rule, such as `Bash(npm install *)`; without a value, the suggested one
        #[arg(long, num_args = 0..=1, default_missing_value = "")]
        always: Option<String>,
    },
    /// Deny it
    Deny { id: String },
    /// claude 起的 MCP 伺服器：權限確認
    #[command(hide = true)]
    ApprovalServer { id: String },
}

pub fn answer(context: &Context, decision: Decision) -> Outcome {
    let (id, always) = match decision {
        Decision::Approve { id, always } => (id, always),
        Decision::Deny { id } => return approval::answer(context, &context.store.find(&id)?.id, None, Verdict::Deny),
        Decision::ApprovalServer { id } => return approval::serve(context, &id),
    };
    let id = context.store.find(&id)?.id;
    let suggested = || approval::pending(context, &id).and_then(|one| one.rule);
    let none =
        || Problem::Refused(tr("There is no rule to suggest for this action; write one after --always").to_owned());
    let rule = match always.as_deref() {
        Some("") => Some(suggested().ok_or_else(none)?),
        given => given.map(str::to_owned),
    };
    approval::answer(context, &id, None, rule.as_deref().map_or(Verdict::Once, Verdict::Always))
}

pub fn stop(context: &Context, id: &str) -> Outcome {
    terminal::stop(context, &context.store.find(id)?)
}

pub fn remove(context: &Context, id: &str) -> Outcome {
    session::remove(context, &context.store.find(id)?)
}

pub fn directory_or_current(dir: Option<PathBuf>) -> Outcome<PathBuf> {
    dir.map_or_else(
        || {
            env::current_dir()
                .map_err(|error| Problem::Fatal(trf!("Could not read the current folder: {error}", error)))
        },
        Ok,
    )
}

pub fn history(context: &Context, output: Output, dir: Option<PathBuf>, limit: usize) -> Outcome {
    let entries = past::history(context, &directory_or_current(dir)?, limit)?;
    let value = entries
        .iter()
        .map(|one| json!({ "id": one.past.id, "title": one.past.title, "preview": one.past.preview, "modified": one.modified_label(), "managed": one.managed }))
        .collect();
    let lines: Vec<String> = entries
        .iter()
        .map(|one| {
            let mark = if one.managed { tr("managed") } else { "" };
            format!("{}  {}  {mark}  {}", one.past.id, one.modified_label(), one.past.title)
        })
        .collect();
    output.emit(&Value::Array(value), &lines);
    Ok(())
}

pub fn forget(context: &Context, id: &str, dir: Option<PathBuf>) -> Outcome {
    past::forget(context, &directory_or_current(dir)?, id)
}

pub fn adopt(context: &Context, output: Output, id: &str, dir: Option<PathBuf>, title: Option<&str>) -> Outcome {
    let adopted = past::adopt(context, &directory_or_current(dir)?, id, title)?;
    output.emit(
        &json!({ "id": adopted.id, "title": adopted.title }),
        &[format!("{}  {}", adopted.short_id(), adopted.title)],
    );
    Ok(())
}

pub fn rename(context: &Context, output: Output, id: &str, title: &str) -> Outcome {
    let renamed = session::rename(context, &context.store.find(id)?, title)?;
    output.emit(
        &json!({ "id": renamed.id, "title": renamed.title }),
        &[format!("{} {}", renamed.short_id(), renamed.title)],
    );
    Ok(())
}

#[derive(Debug, Args)]
pub struct Options {
    id: String,
    #[arg(long)]
    model: Option<String>,
    #[arg(long)]
    effort: Option<String>,
    /// Permission mode of background runs; `plan` only writes a plan and changes nothing until you approve it
    #[arg(long)]
    mode: Option<String>,
    /// Output style of Claude Code, such as Explanatory or Learning
    #[arg(long)]
    style: Option<String>,
}

pub fn options(context: &Context, output: Output, args: &Options) -> Outcome {
    let change = Change {
        model: args.model.as_deref(),
        effort: args.effort.as_deref(),
        mode: args.mode.as_deref(),
        style: args.style.as_deref(),
    };
    let found = context.store.find(&args.id)?;
    let current = if change.is_empty() { found } else { modes::set(context, &found, change)? };
    let shown = |own: &Option<String>, setting: &str| own.clone().unwrap_or_else(|| setting.to_owned());
    let inherited = config::config_for(context, &current.directory).claude;
    let used_model = shown(&current.model, inherited.model.as_deref().unwrap_or_default());
    let used_effort = shown(&current.effort, &inherited.effort);
    let used_mode = shown(&current.permission_mode, &inherited.permission_mode);
    let style = current.output_style.as_deref().unwrap_or_default();
    output.emit(
        &json!({ "id": current.id, "model": used_model, "effort": used_effort, "own_model": current.model, "own_effort": current.effort, "mode": used_mode, "own_mode": current.permission_mode, "style": current.output_style }),
        &[trf!("{short_id} model {model} · effort {effort} · permission mode {mode} · output style {style}", short_id = current.short_id(), model = or_default(&used_model), effort = or_default(&used_effort), mode = used_mode, style = or_default(style))],
    );
    Ok(())
}

fn or_default(value: &str) -> &str {
    if value.is_empty() { tr("default") } else { value }
}

pub fn snapshots(context: &Context, output: Output, id: &str) -> Outcome {
    let turns = snapshot::turns(context, &context.store.find(id)?)?;
    let value = turns
        .iter()
        .map(|turn| json!({ "changes": turn.changes, "title": turn.commit.subject, "message": turn.commit.message, "when": turn.commit.when }))
        .collect();
    let lines: Vec<String> = turns
        .iter()
        .map(|turn| {
            let mark = turn
                .changes
                .as_deref()
                .map_or_else(|| tr("(no changes)").to_owned(), |hash| hash.chars().take(7).collect());
            format!("{mark}  {}  {}", turn.commit.when, turn.commit.subject)
        })
        .collect();
    output.emit(&Value::Array(value), &lines);
    Ok(())
}

pub fn commands(context: &Context, output: Output, dir: Option<PathBuf>) -> Outcome {
    let list = commands::list(context, &directory_or_current(dir)?).map_err(Problem::Fatal)?;
    let lines: Vec<String> = list.iter().map(|name| format!("/{name}")).collect();
    output.emit(&json!(list), &lines);
    Ok(())
}

pub fn run(context: &Context, id: &str) -> Outcome {
    headless::execute(context, id)
}

pub fn attach(context: &Context, id: &str) -> Outcome {
    attach::run(context, id)
}

/// 把回報送給開發本程式的 session
pub fn report(context: &Context, output: Output, text: &str) -> Outcome {
    let (session, launch) = session::report::send(context, text)?;
    let line = match launch {
        Launch::Queued => trf!("The agent is still running; queued for “{title}”", title = session.title),
        Launch::Untrusted => {
            trf!("The folder is not trusted yet; opened “{title}” in a terminal", title = session.title)
        }
        Launch::Background | Launch::Terminal => trf!("Sent to “{title}”", title = session.title),
    };
    output.emit(&json!({ "id": session.id, "title": session.title }), &[line]);
    Ok(())
}
