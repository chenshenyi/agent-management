//! 本程式記著的東西：待辦、快速指令、佇列、書籤、記憶、session、網頁。

use std::iter;

use super::{Ask, Reference, Resolved, clipped, gone, needs};
use crate::actions::claude::memory;
use crate::actions::plugins;
use crate::actions::web;
use crate::actions::web::pages;
use crate::actions::{edit, heavy, quick, todo};
use crate::model::plugins::icon;
use crate::model::quick::Job;
use crate::model::quick::schedule::Schedule;
use am_chat::refs;
use am_core::problem::{Outcome, Problem};
use am_core::trf;
use am_plugin::{Method, Query};

/// 佇列指令帶最後幾行輸出
const TAIL: usize = 15;

/// 名稱只留一行、截短；放不下的才另外寫一次全文
fn whole(text: &str) -> &str {
    if text.contains('\n') || text.chars().count() > refs::TITLE { text } else { "" }
}

pub(super) fn todo(ask: &Ask<'_>, reference: &Reference) -> Outcome<Resolved> {
    needs(ask.context, &["todo"])?;
    let all = todo::load(ask.context)?;
    let found = all
        .lists
        .iter()
        .find_map(|(folder, items)| items.iter().find(|one| one.id == reference.code).map(|item| (folder, item)));
    let (folder, item) = found.ok_or_else(|| gone(reference))?;
    let folder = folder.display().to_string();
    let waiting = item.wait.as_ref();
    let facts = [
        ("folder", folder.as_str()),
        ("status", if item.done { "done" } else { "open" }),
        ("type", item.kind.name()),
        ("waiting for", waiting.map_or("", |one| one.kind.name())),
        ("what", waiting.map_or("", |one| one.what.as_str())),
        ("link", waiting.map_or("", |one| one.link.as_str())),
        ("text", whole(&item.text)),
    ];
    let commands = [
        vec!["todo", "done", &item.id, "--dir", &folder],
        vec!["todo", "set", &item.id, "--wait", "user|others|system|none", "--what", "…", "--dir", &folder],
        vec!["todo", "kind", &item.id, "todo|decision|review|running", "--dir", &folder],
    ];
    let referred = Ask::item("todo", (&item.id, &item.text), &facts, &commands);
    Ok(Resolved { label: item.text.clone(), icon: "todo", item: referred })
}

pub(super) fn quick(ask: &Ask<'_>, reference: &Reference) -> Outcome<Resolved> {
    needs(ask.context, &["quick"])?;
    let one = quick::get(ask.context, &reference.code).map_err(|_error| gone(reference))?;
    let definition = &one.definition;
    let folder = definition.directory.display().to_string();
    let schedule = definition.schedule.as_ref().map_or_default(Schedule::label);
    let flag = match definition.job {
        Job::Terminal { .. } => "--terminal",
        Job::Background { .. } => "--background",
        Job::Prompt { .. } => "--prompt",
    };
    let facts = [
        ("folder", folder.as_str()),
        ("type", definition.job.label()),
        ("schedule", schedule.as_str()),
        ("only if", definition.only_if.as_str()),
        ("content", definition.job.text()),
        ("note", "`quick set` replaces the whole command: pass every option it should keep"),
    ];
    let commands = [
        vec!["quick", "run", &one.id],
        vec!["quick", "log", &one.id],
        vec!["quick", "set", &one.id, flag, "…", "--dir", &folder],
    ];
    let item = Ask::item("quick", (&one.id, &definition.name), &facts, &commands);
    Ok(Resolved { label: definition.name.clone(), icon: icon("quick"), item })
}

pub(super) fn queue(ask: &Ask<'_>, reference: &Reference) -> Outcome<Resolved> {
    needs(ask.context, &["heavy"])?;
    let one = heavy::find(ask.context, &reference.code).map_err(|_error| gone(reference))?;
    let folder = one.directory.display().to_string();
    let output = heavy::output(&one, TAIL).join("\n");
    let facts = [
        ("folder", folder.as_str()),
        ("state", one.state.name()),
        ("command", whole(&one.command)),
        ("last output", output.as_str()),
    ];
    let commands = [vec!["heavy", "log", &one.code], vec!["heavy", "stop", &one.code]];
    let item = Ask::item("queue", (&one.code, &one.command), &facts, &commands);
    Ok(Resolved { label: one.command.lines().next().unwrap_or_default().to_owned(), icon: icon("heavy"), item })
}

pub(super) fn extension(ask: &Ask<'_>, reference: &Reference) -> Outcome<Resolved> {
    let (kind, code) = reference.code.split_once(':').ok_or_else(|| gone(reference))?;
    let provider = plugins::declaring(ask.context, |one| one.refers.iter().any(|own| own == kind))
        .ok_or_else(|| Problem::Refused(trf!("No installed extension provides {kind}", kind)))?;
    let query = Query { item: Some(code.to_owned()), directory: Some(ask.directory.to_path_buf()), ..Query::default() };
    let answer = plugins::ask(ask.context, &provider, Method::Refer.name(), &query).map_err(Problem::Fatal)?;
    let found = answer.referenced.ok_or_else(|| gone(reference))?;
    let title = &provider.manifest.title;
    let own = found.facts.iter().map(|(key, value)| (key.as_str(), value.as_str()));
    let facts: Vec<(&str, &str)> = iter::once(("extension", title.as_str())).chain(own).collect();
    // 只能叫 agent 跑它自己的子命令
    let commands: Vec<Vec<&str>> = found
        .commands
        .iter()
        .filter(|line| line.first().is_some_and(|first| provider.manifest.commands.contains(first)))
        .map(|line| line.iter().map(String::as_str).collect())
        .collect();
    let item = Ask::item(kind, (code, &found.label), &facts, &commands);
    let icon = if found.icon == "bookmark" { "bookmark" } else { "plugin" };
    Ok(Resolved { label: clipped(&found.label), icon, item })
}

pub(super) fn memory(ask: &Ask<'_>, reference: &Reference) -> Outcome<Resolved> {
    needs(ask.context, &[memory::PLUGIN])?;
    let (path, place) = ask.placed(&reference.code);
    let note = memory::find(ask.context, &place, path).map_err(|_error| gone(reference))?;
    let content = edit::read(&note.path).map_err(|_error| gone(reference))?;
    let file = note.path.display().to_string();
    let place = place.display().to_string();
    let shown = ask.shown(&note.path);
    let commands = [vec!["memory", "show", &file, "--dir", &place], vec!["memory", "write", &file, "--dir", &place]];
    let item = Ask::item("memory", (&shown, ""), &[("content", &content)], &commands);
    Ok(Resolved { label: note.label, icon: "memory", item })
}

pub(super) fn session(ask: &Ask<'_>, reference: &Reference) -> Outcome<Resolved> {
    let one = ask.context.store.find(&reference.code).map_err(|_error| gone(reference))?;
    let state = ask.context.store.state(&one.id)?;
    let folder = one.directory.display().to_string();
    let facts = [("folder", folder.as_str()), ("state", state.label())];
    let commands = [vec!["show", &one.id], vec!["send", &one.id, "…"]];
    let item = Ask::item("session", (&one.id, &one.title), &facts, &commands);
    Ok(Resolved { label: one.title, icon: "session", item })
}

pub(super) fn web(ask: &Ask<'_>, reference: &Reference) -> Outcome<Resolved> {
    needs(ask.context, &[web::PLUGIN])?;
    let page = pages::get(ask.context, &reference.code).map_err(|_error| gone(reference))?;
    let item =
        Ask::item("web", (&page.id, &page.title), &[("address", &page.address)], &[vec!["web", "show", &page.id]]);
    Ok(Resolved { label: page.label(), icon: "globe", item })
}
