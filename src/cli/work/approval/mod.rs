//! 等待核可的命令，跟右側欄「核可」分頁同一組動作。核可、退回與改字只給使用者用。

mod given;

use std::env;
use std::path::PathBuf;

use clap::Subcommand;
use jiff::Timestamp;
use serde_json::{Value, json};

use crate::actions;
use crate::actions::session::SESSION_ENV;
use crate::actions::{Context, approval, background, inspect};
use crate::cli::folder;
use crate::cli::output::Output;
use crate::model::approval::kind::{SERVICES, covers, full_name};
use crate::model::approval::part::{Checked, Part, PartReply, Via};
use crate::model::approval::reply::Reply;
use crate::model::approval::{Content, Item, usage};
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::{trf, trn};
pub use given::{Given, body};

/// JSON 帶上的指令輸出行數
const RUN_LINES: usize = 20;

#[derive(Debug, Subcommand)]
pub enum Approval {
    /// List all categories, or how to propose the ones of a service or a category
    Kinds {
        /// `github`, `github/pr` or `github:pr`
        of: Option<String>,
    },
    /// List what is waiting for approval in a folder (and below it)
    List {
        /// Also list the ones already handled
        #[arg(long)]
        all: bool,
        /// Only this category (repeatable): `github`, `github/pr` (everything about PRs) or `github:pr` (opening one)
        #[arg(long)]
        kind: Vec<String>,
        /// Only the ones with this label (repeatable)
        #[arg(long)]
        tag: Vec<String>,
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// Show everything about an item
    Show { id: String },
    /// Where the images of an item are; `--open` opens one
    Image {
        id: String,
        /// Which one, counting from 1
        number: Option<usize>,
        #[arg(long)]
        open: bool,
    },
    /// Propose an item and wait for approval
    Add(Box<Given>),
    /// Approve and send (agents cannot use this)
    Approve {
        id: String,
        /// For an acceptance: passed on to the session that asked
        #[arg(long, default_value = "")]
        comment: String,
        /// Start a session to continue when the one that asked is gone
        #[arg(long)]
        new_session: bool,
        /// For an acceptance that was not tested as described: how it was confirmed instead
        #[arg(long, value_enum)]
        via: Option<Via>,
    },
    /// Run the command on an acceptance card, without waiting for it (agents cannot use this)
    Run { id: String },
    /// Mark one part of an acceptance; send the conclusion with `approve` once every part has a result (agents cannot use this)
    Check {
        id: String,
        /// Which part, counting from 1
        number: usize,
        #[arg(value_enum)]
        result: Checked,
        #[arg(long)]
        comment: Option<String>,
    },
    /// Put an acceptance on hold; it no longer counts as waiting for you (agents cannot use this)
    Pause {
        id: String,
        #[arg(long, default_value = "")]
        reason: String,
    },
    /// An acceptance on hold can be tested now (agents cannot use this)
    Resume { id: String },
    /// Answer a question; the session that asked continues with it (agents cannot use this)
    Answer {
        id: String,
        /// Number of the chosen option, counting from 1 (repeatable)
        #[arg(long)]
        pick: Vec<usize>,
        /// Answer to one small question: `number=option number`, or `number=text` (repeatable)
        #[arg(long)]
        item: Vec<String>,
        #[arg(long, default_value = "")]
        comment: String,
        /// Ask the session something first; the question stays open
        #[arg(long, conflicts_with_all = ["pick", "item", "comment", "new_session"])]
        ask: Option<String>,
        /// Start a session to continue when the one that asked is gone
        #[arg(long)]
        new_session: bool,
    },
    /// Reject; a reason is passed on to the session that proposed it (agents cannot use this)
    Reject {
        id: String,
        #[arg(long, default_value = "")]
        reason: String,
        /// Start a session to continue when the one that asked is gone
        #[arg(long)]
        new_session: bool,
    },
    /// Change the title or contents before approving (agents cannot use this)
    Edit {
        id: String,
        #[arg(long)]
        title: Option<String>,
        #[arg(long)]
        body: Option<String>,
    },
    /// It no longer needs an answer: close it and keep it on record with the reason
    Resolve {
        id: String,
        #[arg(long)]
        note: String,
    },
    /// Withdraw an item and take it off the list
    Rm { id: String },
    /// Clear the handled items of a folder
    Clear {
        #[arg(long)]
        dir: Option<PathBuf>,
    },
}

/// agent 只能結自己這個 session 提的；別的 session 還等著答案，只有使用者能收掉
fn resolve(context: &Context, id: &str, note: &str) -> Outcome<Item> {
    let own = env::var(SESSION_ENV).ok();
    if own.is_none() || approval::get(context, id)?.session != own {
        only_user()?;
    }
    approval::resolve(context, id, note)
}

fn only_user() -> Outcome {
    actions::only_user(tr("Only the user can run this command; an agent cannot decide for them"))
}

fn value(context: &Context, item: &Item) -> Value {
    let mut all = serde_json::to_value(item).unwrap_or_default();
    if let Some(fields) = all.as_object_mut() {
        fields.insert("label".to_owned(), approval::label(&item.kind).into());
        fields.insert("facts".to_owned(), approval::facts(item).into());
        let images: Vec<String> = context.approvals.images(item).iter().map(|one| one.display().to_string()).collect();
        fields.insert("images".to_owned(), images.into());
        fields.insert("tags".to_owned(), item.content.tags.clone().into());
        let ran = approval::last_run(context, item).map(|run| {
            json!({ "state": run.state.name(), "ran_seconds": run.ran(Timestamp::now().as_second()),
                "output": background::tail(&run.log, RUN_LINES).join("\n") })
        });
        fields.insert("command_run".to_owned(), ran.into());
    }
    all
}

fn heading(item: &Item) -> String {
    let label = approval::label(&item.kind);
    let mut parts = vec![item.id.clone(), item.state.label().to_owned(), label, item.content.title.clone()];
    parts.push(approval::facts(item));
    parts.retain(|one| !one.is_empty());
    parts.join("  ")
}

/// 一個子項目或小題：結果，與底下怎麼試、有哪些選項
fn part(item: &Item, number: usize, part: &Part) -> Vec<String> {
    let said = item.reply.as_ref().map_or_default(|reply| approval::result(part, &reply.part(number)));
    let mut lines = vec![format!("{number}. {}  {said}", part.title).trim_end().to_owned()];
    lines.extend(part.body.lines().map(|line| format!("   {line}")));
    lines.extend((1..).zip(&part.options).map(|(at, option): (usize, _)| format!("   {at}) {option}")));
    lines
}

fn shown(context: &Context, item: &Item) -> Vec<String> {
    let mut lines = vec![heading(item), item.directory.display().to_string()];
    lines.extend([&item.note, &item.url].into_iter().filter(|one| !one.is_empty()).cloned());
    if !item.content.run.is_empty() {
        lines.push(trf!("Command: {command}", command = item.content.run));
        lines.extend(approval::last_run(context, item).map(|run| run.label(Timestamp::now().as_second())));
    }
    let picks = item.reply.as_ref().map_or(&[][..], |reply| &reply.picks);
    lines.extend((1..).zip(&item.content.options).map(|(number, option)| {
        let mark = if picks.contains(&number) { "x" } else { " " };
        let detail = item.content.details.get(&number).map_or_default(|one| format!("\n   {one}"));
        format!("{number}. [{mark}] {option}{detail}")
    }));
    lines.extend((1..).zip(&item.content.parts).flat_map(|(number, one)| part(item, number, one)));
    lines.extend(item.paused.iter().map(|one| trf!("On hold: {reason}", reason = one.reason)));
    lines.extend(item.asked.iter().map(|one| trf!("You asked: {text}", text = one)));
    lines.extend(item.reply.iter().map(|reply| reply.comment.clone()).filter(|one| !one.is_empty()));
    lines.extend(item.content.links.iter().map(|link| format!("{}  {}", link.label, link.url)));
    lines.extend(item.content.whole().lines().map(str::to_owned));
    lines.extend(context.approvals.images(item).iter().map(|one| one.display().to_string()));
    lines
}

/// 驗收被移除時不列它的分類：提了會被拒絕
fn kinds(context: &Context, output: Output, of: Option<&str>) -> Outcome {
    let wanted = of.map(full_name);
    let offered = SERVICES.iter().filter(|one| one.id != approval::ACCEPTANCE || context.enabled(approval::ACCEPTANCE));
    let (values, lines): (Vec<Value>, Vec<String>) = offered
        .flat_map(|service| service.kinds().map(move |(group, kind)| (service, group, kind)))
        .filter_map(|(service, group, kind)| {
            let id = format!("{}:{}", service.id, kind.id);
            if wanted.as_deref().is_some_and(|one| !covers(one, &id)) {
                return None;
            }
            let (name, label, usage) = (service.label.tr(), kind.label.tr(), usage::of(&id, kind));
            // 整份清單只列名稱；問了哪一種才寫怎麼提出
            let how = if wanted.is_some() { format!("\n    {usage}") } else { String::new() };
            let value = json!({ "id": id, "service": name, "group": group.id, "label": label, "usage": usage });
            Some((value, format!("{id}  {name} · {label}{how}")))
        })
        .unzip();
    if let Some(name) = of.filter(|_| values.is_empty()) {
        return Err(Problem::Refused(trf!("No category “{name}”; see all of them with `approval kinds`", name)));
    }
    output.emit(&Value::Array(values), &lines);
    Ok(())
}

fn approve(context: &Context, output: Output, id: &str) -> Outcome {
    settle(context, output, &approval::begin(context, id)?)
}

/// 送出並印出結果
fn settle(context: &Context, output: Output, started: &Item) -> Outcome {
    let item = approval::finish(context, started)?;
    if !item.state.handled() {
        return Err(Problem::Fatal(item.note));
    }
    output.emit(&value(context, &item), &[if item.url.is_empty() { item.note.clone() } else { item.url.clone() }]);
    Ok(())
}

/// 附的圖片：列出位置，或打開其中一張
fn image(context: &Context, output: Output, id: &str, number: Option<usize>, open: bool) -> Outcome {
    let mut found = context.approvals.images(&approval::get(context, id)?);
    let missing = || Problem::Refused(tr("This item has no such image").to_owned());
    if let Some(number) = number {
        found = vec![number.checked_sub(1).and_then(|at| found.get(at).cloned()).ok_or_else(missing)?];
    }
    let first = found.first().ok_or_else(missing)?;
    if open {
        return inspect::open_file(context, first);
    }
    let lines: Vec<String> = found.iter().map(|one| one.display().to_string()).collect();
    output.emit(&json!({ "images": lines }), &lines);
    Ok(())
}

/// `2=1` 是第二題選第一個，`2=文字` 是用寫的；給的字跟某個選項一樣也算選它
fn answered(content: &Content, given: &[String]) -> Outcome<Vec<PartReply>> {
    let mut reply = Reply::default();
    for one in given {
        let parsed = one.split_once('=').and_then(|(number, text)| Some((number.trim().parse().ok()?, text.trim())));
        let part = |number: usize| number.checked_sub(1).and_then(|at| content.parts.get(at));
        let Some((number, text)) = parsed else {
            return Err(Problem::Refused(tr("Write each answer as `number=answer` (--item)").to_owned()));
        };
        let Some(part) = part(number) else {
            return Err(Problem::Refused(trf!("There is no question {number}", number)));
        };
        let same = |(_, option): &(usize, &String)| option.as_str() == text;
        let named = (1..).zip(&part.options).find(same).map(|(at, _)| at);
        let pick = named.or_else(|| text.parse().ok().filter(|_| !part.options.is_empty()));
        reply.revise_part(number, |found| {
            found.pick = pick;
            found.comment = if pick.is_some() { String::new() } else { text.to_owned() };
        });
    }
    Ok(reply.parts)
}

fn say(output: Output, message: String) {
    output.emit(&json!({ "message": message }), &[message]);
}

/// 只有使用者能做的決定
fn decide(context: &Context, output: Output, action: Approval) -> Outcome {
    only_user()?;
    let emit = |item: &Item| output.emit(&value(context, item), &[heading(item)]);
    match action {
        Approval::Approve { id, comment, new_session, via } => {
            if comment.is_empty() && !new_session && via.is_none() {
                return approve(context, output, &id);
            }
            settle(
                context,
                output,
                &approval::answer(context, &id, Reply { comment, new_session, via, ..Reply::default() })?,
            )?;
        }
        Approval::Run { id } => {
            let item = approval::run(context, &id)?;
            say(output, trf!("{id}: the command is in the queue", id = item.id));
        }
        Approval::Check { id, number, result, comment } => {
            emit(&approval::check(context, &id, number, result, comment.as_deref())?);
        }
        Approval::Pause { id, reason } => {
            say(output, approval::pause(context, &id, &reason)?);
        }
        Approval::Resume { id } => {
            say(output, approval::resume(context, &id)?);
        }
        Approval::Answer { id, ask: Some(text), .. } => {
            say(output, approval::ask(context, &id, &text)?);
        }
        Approval::Answer { id, pick, item, comment, ask: None, new_session } => {
            let parts = answered(&approval::get(context, &id)?.content, &item)?;
            let reply = Reply { picks: pick, comment, new_session, parts, via: None };
            settle(context, output, &approval::answer(context, &id, reply)?)?;
        }
        Approval::Reject { id, reason, new_session } => {
            say(output, approval::reject(context, &id, &reason, new_session)?);
        }
        Approval::Edit { id, title, body } => {
            emit(&approval::edit(context, &id, title.as_deref(), body.as_deref())?);
        }
        Approval::Kinds { .. }
        | Approval::List { .. }
        | Approval::Show { .. }
        | Approval::Image { .. }
        | Approval::Add(_)
        | Approval::Resolve { .. }
        | Approval::Rm { .. }
        | Approval::Clear { .. } => {}
    }
    Ok(())
}

pub fn run(context: &Context, output: Output, action: Approval) -> Outcome {
    let emit = |item: &Item| output.emit(&value(context, item), &[heading(item)]);
    match action {
        Approval::Kinds { of } => kinds(context, output, of.as_deref())?,
        Approval::List { all, kind, tag, dir } => {
            let mut found = approval::list(context, Some(&folder(dir)?))?;
            let wanted = |one: &Item| kind.iter().any(|name| covers(name, &one.kind));
            let tagged = |one: &Item| tag.is_empty() || one.content.tags.iter().any(|name| tag.contains(name));
            found.retain(|one| (all || !one.state.handled()) && (kind.is_empty() || wanted(one)) && tagged(one));
            let lines: Vec<String> = found.iter().map(heading).collect();
            output.emit(&Value::Array(found.iter().map(|one| value(context, one)).collect()), &lines);
        }
        Approval::Show { id } => {
            let item = approval::get(context, &id)?;
            output.emit(&value(context, &item), &shown(context, &item));
        }
        Approval::Image { id, number, open } => image(context, output, &id, number, open)?,
        Approval::Add(given) => emit(&given::add(context, *given)?),
        Approval::Resolve { id, note } => emit(&resolve(context, &id, &note)?),
        Approval::Rm { id } => approval::remove(context, &id)?,
        Approval::Clear { dir } => {
            let count = approval::clear(context, &folder(dir)?)?;
            output.emit(&json!({ "removed": count }), &[trn!(count, "Cleared {count} item" | "Cleared {count} items")]);
        }
        decision @ (Approval::Approve { .. }
        | Approval::Run { .. }
        | Approval::Check { .. }
        | Approval::Pause { .. }
        | Approval::Resume { .. }
        | Approval::Answer { .. }
        | Approval::Reject { .. }
        | Approval::Edit { .. }) => decide(context, output, decision)?,
    }
    Ok(())
}
