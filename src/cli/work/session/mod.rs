//! session 的命令。

mod watch;

pub use watch::{Watch, watch};

use std::iter;
use std::path::PathBuf;

use clap::{Args, Subcommand};
use serde_json::{Value, json};

use crate::actions::claude::commands;
use crate::actions::config;
use crate::actions::conversation::modes::{self, Change};
use crate::actions::conversation::plan;
use crate::actions::session::approval::Verdict;
use crate::actions::session::queue::{Chosen, Listing};
use crate::actions::session::{Launch, approval, attach, carry};
use crate::actions::session::{open as terminal, past, peers, run as headless};
use crate::actions::{Context, session};
use crate::cli::folder;
use crate::cli::output::Output;
use crate::model::session::State;
use crate::model::session::claude;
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
    /// Session it reports to with `send --to-parent`; the session that runs this command when omitted
    #[arg(long, value_name = tr("ID"))]
    report_to: Option<String>,
}

#[derive(Debug, Args)]
pub struct Send {
    /// The session and what to tell it; only the text with `--to-parent`
    #[arg(required = true, num_args = 1..=2, value_names = [tr("ID"), tr("TEXT")])]
    words: Vec<String>,
    /// Send it to the session that started this one
    #[arg(long)]
    to_parent: bool,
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
        Some(Launch::Later) => ("queued", Some(tr("It is open in a terminal; sent once that ends"))),
        Some(Launch::Untrusted) => {
            ("untrusted", Some(tr("This folder is not trusted in Claude Code yet, so it opens in a terminal")))
        }
    }
}

pub fn new(context: &Context, output: Output, new: New) -> Outcome {
    let directory = folder(new.dir)?;
    let prompt = new.prompt.unwrap_or_default();
    if !new.terminal {
        commands::check(&prompt)?;
    }
    let sender = peers::current(context)?;
    let parent = match new.report_to {
        Some(id) => Some(context.store.find(&id)?),
        None => sender.clone(),
    };
    let created = session::create(context, &directory, &new.title, &prompt)?;
    let (created, prompt) = peers::introduce(context, created, sender.as_ref(), parent.as_ref(), prompt)?;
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

pub fn send(context: &Context, output: Output, send: &Send) -> Outcome {
    let sender = peers::current(context)?;
    let (found, prompt) = match (send.words.as_slice(), send.to_parent) {
        ([id, prompt], false) => (context.store.find(id)?, prompt),
        ([prompt], true) => {
            let own = sender.as_ref().ok_or_else(|| {
                Problem::Refused(tr("`--to-parent` only works inside a session of this app").to_owned())
            })?;
            (peers::parent(context, own)?, prompt)
        }
        _ => {
            return Err(Problem::Refused(tr("Give a session and a text, or `--to-parent` and only a text").to_owned()));
        }
    };
    commands::check(prompt)?;
    let text = sender.map_or_else(|| prompt.clone(), |from| peers::signed(&from, prompt, None));
    sent(output, &found.id, session::dispatch(context, &found, &text, &send.attach)?);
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
    /// Stop the agent if it is running and send this message right away (counted from 1); the others stay queued
    #[arg(long, value_name = "N", conflicts_with_all = ["remove", "merge", "relocate", "run", "edit"])]
    now: Option<usize>,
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
    if let Some(position) = change.now {
        session::queue::interrupt(context, &found, &position.into())?;
    }
    if change.run {
        session::queue::resume(context, &found)?;
    }
    let Listing { queued, held, carried } = session::queue::listing(context, &found)?;
    let note = if carried && context.store.state(&found.id)? == State::InTerminal {
        Some(tr(
            "The terminal was given one of the queued messages. It leaves this list once it is in the conversation.",
        ))
    } else {
        held.then(|| {
            tr("On hold because you took over in a terminal, or the terminal did not take the first one; `--run` sends them in this order")
        })
    };
    let lines: Vec<String> = queued
        .iter()
        .enumerate()
        .map(|(index, one)| format!("{}  {}", index.saturating_add(1), one.prompt.lines().next().unwrap_or_default()))
        .chain(note.map(str::to_owned))
        .collect();
    output.emit(&json!({ "id": found.id, "queued": queued, "held": held }), &lines);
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
        State::Planned => plan::waiting(context, &found.id, state).unwrap_or_default(),
        State::Running | State::InTerminal | State::Done | State::Interrupted | State::Idle => String::new(),
    };
    let log = context.store.with_hook_notice(&found.id, log);
    // 結果就是對話裡最後一則 AI 回覆（讀 Claude Code 存在磁碟上的對話紀錄）
    let config = claude::config_directory(&context.local.home);
    let reply = transcripts::last_reply_of(&config, &found.directory, &found.id).unwrap_or_default();

    let mut lines = vec![
        format!("{}  {}", found.title, state.label()),
        trf!("Working directory: {directory}", directory = found.directory.display()),
    ];
    let mut value = watch::summary(context, &found, state);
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
    if let Some(file) = transcripts::find_file(&config, Some(&found.directory), &found.id) {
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
        .map(|(row, turn)| {
            json!({
                "turn": row, "at": turn.at, "question": turn.question, "replies": turn.replies,
                "from": peers::sender(&turn.question).0.map(|one| one.id),
            })
        })
        .collect();
    // 沒指定哪一問時只列問題
    let lines: Vec<String> = wanted
        .iter()
        .flat_map(|(row, turn)| {
            let first = peers::sender(&turn.question).1.lines().next().unwrap_or_default();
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

pub fn history(context: &Context, output: Output, dir: Option<PathBuf>, limit: usize) -> Outcome {
    let entries = past::history(context, &folder(dir)?, limit)?;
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
    past::forget(context, &folder(dir)?, id)
}

pub fn adopt(context: &Context, output: Output, id: &str, dir: Option<PathBuf>, title: Option<&str>) -> Outcome {
    let adopted = past::adopt(context, &folder(dir)?, id, title)?;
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

pub fn commands(context: &Context, output: Output, dir: Option<PathBuf>) -> Outcome {
    let list = commands::list(context, &folder(dir)?).map_err(Problem::Fatal)?;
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
        Launch::Later => trf!("It is open in a terminal; sent to “{title}” once that ends", title = session.title),
        Launch::Untrusted => {
            trf!("The folder is not trusted yet; opened “{title}” in a terminal", title = session.title)
        }
        Launch::Background | Launch::Terminal => trf!("Sent to “{title}”", title = session.title),
    };
    output.emit(&json!({ "id": session.id, "title": session.title }), &[line]);
    Ok(())
}
