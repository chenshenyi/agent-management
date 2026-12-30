//! 開 session 與交代下一步：任務、附件與引用。

use std::fs;
use std::path::PathBuf;

use clap::Args;
use serde_json::json;

use super::{launched, sent};
use crate::actions::claude::commands;
use crate::actions::conversation::refer;
use crate::actions::session::peers;
use crate::actions::{Context, session};
use crate::cli::folder;
use crate::cli::output::Output;
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};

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
    /// Quote something of the app, as `<kind>:<id>` (repeatable): file, folder, line, change, commit, todo, quick, queue, bookmark, memory, mr, issue, session, web
    #[arg(long = "refer", value_name = tr("KIND:ID"))]
    references: Vec<String>,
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
    /// Quote something of the app, as `<kind>:<id>` (repeatable); see `new --help`
    #[arg(long = "refer", value_name = tr("KIND:ID"))]
    references: Vec<String>,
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
    // 讀不到引用的東西就不建 session；標題照使用者打的字
    let references = refer::parse_all(context, &new.references)?;
    let place = fs::canonicalize(&directory).unwrap_or_else(|_error| directory.clone());
    let (quoted, label) = refer::compose(context, &place, &prompt, &references)?;
    let named = if prompt.trim().is_empty() { label.unwrap_or_default() } else { prompt };
    let created = session::create(context, &directory, &new.title, &named)?;
    let (created, introduced) = peers::introduce(context, created, sender.as_ref(), parent.as_ref(), quoted)?;
    let launch = if new.terminal {
        Some(session::view(context, &created, &introduced, &new.attach)?)
    } else if introduced.trim().is_empty() {
        None
    } else {
        Some(session::dispatch(context, &created, &introduced, &new.attach)?)
    };
    let (name, note) = launched(launch);
    let mut lines = vec![format!("{}  {}", created.short_id(), created.directory.display())];
    lines.extend(note.map(str::to_owned));
    output.emit(&json!({ "id": created.id, "directory": created.directory, "launch": name }), &lines);
    Ok(())
}

pub fn send(context: &Context, output: Output, send: &Send) -> Outcome {
    let sender = peers::current(context)?;
    // 只給引用、不打字也能送，跟視窗只掛標籤一樣
    let nothing = String::new();
    let (found, prompt) = match (send.words.as_slice(), send.to_parent) {
        ([id, prompt], false) => (context.store.find(id)?, prompt),
        ([id], false) if !send.references.is_empty() => (context.store.find(id)?, &nothing),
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
    let quoted = refer::compose(context, &found.directory, prompt, &refer::parse_all(context, &send.references)?)?.0;
    let text = sender.map_or_else(|| quoted.clone(), |from| peers::signed(&from, &quoted, None));
    sent(output, &found.id, session::dispatch(context, &found, &text, &send.attach)?);
    Ok(())
}
