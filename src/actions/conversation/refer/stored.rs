//! 本程式記著的東西：待辦、快速指令、佇列、書籤、記憶、session、網頁。

use super::{Ask, Reference, Resolved, clipped, gone, needs};
use crate::actions::claude::memory;
use crate::actions::plugins;
use crate::actions::web;
use crate::actions::web::{bookmarks, pages};
use crate::actions::{edit, heavy, quick, todo};
use crate::model::quick::Job;
use crate::model::quick::schedule::Schedule;
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::trf;
use am_plugin::{Method, Query};

/// 佇列指令帶最後幾行輸出
const TAIL: usize = 15;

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
        ("id", item.id.as_str()),
        ("folder", folder.as_str()),
        ("status", if item.done { "done" } else { "open" }),
        ("type", item.kind.name()),
        ("waiting for", waiting.map_or("", |one| one.kind.name())),
        ("what", waiting.map_or("", |one| one.what.as_str())),
        ("link", waiting.map_or("", |one| one.link.as_str())),
        ("text", item.text.as_str()),
    ];
    let commands = [
        vec!["todo", "done", &item.id, "--dir", &folder],
        vec!["todo", "set", &item.id, "--wait", "user|others|system|none", "--what", "…", "--dir", &folder],
        vec!["todo", "kind", &item.id, "todo|decision|review|running", "--dir", &folder],
    ];
    let text = ask.write(tr("Referenced to-do"), &facts, &commands)?;
    Ok(Resolved { label: item.text.clone(), icon: "todo", text })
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
        ("id", one.id.as_str()),
        ("folder", folder.as_str()),
        ("name", definition.name.as_str()),
        ("type", definition.job.label()),
        ("schedule", schedule.as_str()),
        ("only if", definition.only_if.as_str()),
        ("content", definition.job.text()),
    ];
    let commands = [
        vec!["quick", "run", &one.id],
        vec!["quick", "log", &one.id],
        vec!["quick", "set", &one.id, flag, "…", "--dir", &folder],
    ];
    let mut text = ask.write(tr("Referenced quick command"), &facts, &commands)?;
    text.push_str(tr("`quick set` replaces the whole command: pass every option it should keep."));
    text.push('\n');
    Ok(Resolved { label: definition.name.clone(), icon: "play", text })
}

pub(super) fn queue(ask: &Ask<'_>, reference: &Reference) -> Outcome<Resolved> {
    needs(ask.context, &["heavy"])?;
    let one = heavy::find(ask.context, &reference.code).map_err(|_error| gone(reference))?;
    let folder = one.directory.display().to_string();
    let output = heavy::output(&one, TAIL).join("\n");
    let facts = [
        ("id", one.code.as_str()),
        ("folder", folder.as_str()),
        ("state", one.state.name()),
        ("command", one.command.as_str()),
        ("last output", output.as_str()),
    ];
    let commands = [vec!["heavy", "log", &one.code], vec!["heavy", "stop", &one.code]];
    let text = ask.write(tr("Referenced queued command"), &facts, &commands)?;
    Ok(Resolved { label: one.command.lines().next().unwrap_or_default().to_owned(), icon: "layers", text })
}

pub(super) fn bookmark(ask: &Ask<'_>, reference: &Reference) -> Outcome<Resolved> {
    needs(ask.context, &["bookmarks"])?;
    let one = bookmarks::get(ask.context, &reference.code).map_err(|_error| gone(reference))?;
    let folder = one.directory.display().to_string();
    let facts = [
        ("id", one.id.as_str()),
        ("folder", folder.as_str()),
        ("title", one.title.as_str()),
        ("address", one.address.as_str()),
    ];
    let commands = [vec!["bookmark", "edit", &one.id, "--title", "…", "--address", "…"]];
    let text = ask.write(tr("Referenced bookmark"), &facts, &commands)?;
    Ok(Resolved { label: one.title.clone(), icon: "bookmark", text })
}

pub(super) fn extension(ask: &Ask<'_>, reference: &Reference) -> Outcome<Resolved> {
    let (kind, code) = reference.code.split_once(':').ok_or_else(|| gone(reference))?;
    let provider = plugins::declaring(ask.context, |one| one.refers.iter().any(|own| own == kind))
        .ok_or_else(|| Problem::Refused(trf!("No installed extension provides {kind}", kind)))?;
    let query = Query { item: Some(code.to_owned()), directory: Some(ask.directory.to_path_buf()), ..Query::default() };
    let answer = plugins::ask(ask.context, &provider, Method::Refer.name(), &query).map_err(Problem::Fatal)?;
    let found = answer.referenced.ok_or_else(|| gone(reference))?;
    let title = &provider.manifest.title;
    let facts: Vec<(&str, &str)> = found.facts.iter().map(|(key, value)| (key.as_str(), value.as_str())).collect();
    // 只能叫 agent 跑它自己的子命令
    let commands: Vec<Vec<&str>> = found
        .commands
        .iter()
        .filter(|line| line.first().is_some_and(|first| provider.manifest.commands.contains(first)))
        .map(|line| line.iter().map(String::as_str).collect())
        .collect();
    let heading = trf!("Referenced item from the {title} extension", title);
    let text = ask.write(&heading, &facts, &commands)?;
    let icon = if found.icon == "bookmark" { "bookmark" } else { "layers" };
    Ok(Resolved { label: clipped(&found.label), icon, text })
}

pub(super) fn memory(ask: &Ask<'_>, reference: &Reference) -> Outcome<Resolved> {
    needs(ask.context, &[memory::PLUGIN])?;
    let (path, place) = ask.placed(&reference.code);
    let note = memory::find(ask.context, &place, path).map_err(|_error| gone(reference))?;
    let content = edit::read(&note.path).map_err(|_error| gone(reference))?;
    let file = note.path.display().to_string();
    let place = place.display().to_string();
    let shown = ask.shown(&note.path);
    let facts = [("path", shown.as_str()), ("content", content.as_str())];
    let commands = [vec!["memory", "show", &file, "--dir", &place], vec!["memory", "write", &file, "--dir", &place]];
    let text = ask.write(tr("Referenced instructions or memory file"), &facts, &commands)?;
    Ok(Resolved { label: note.label, icon: "memory", text })
}

pub(super) fn session(ask: &Ask<'_>, reference: &Reference) -> Outcome<Resolved> {
    let one = ask.context.store.find(&reference.code).map_err(|_error| gone(reference))?;
    let state = ask.context.store.state(&one.id)?;
    let folder = one.directory.display().to_string();
    let facts =
        [("id", one.id.as_str()), ("title", one.title.as_str()), ("folder", folder.as_str()), ("state", state.label())];
    let commands = [vec!["show", &one.id], vec!["send", &one.id, "…"]];
    let text = ask.write(tr("Referenced session"), &facts, &commands)?;
    Ok(Resolved { label: one.title.clone(), icon: "session", text })
}

pub(super) fn web(ask: &Ask<'_>, reference: &Reference) -> Outcome<Resolved> {
    needs(ask.context, &[web::PLUGIN])?;
    let page = pages::get(ask.context, &reference.code).map_err(|_error| gone(reference))?;
    let facts = [("id", page.id.as_str()), ("title", page.title.as_str()), ("address", page.address.as_str())];
    let text = ask.write(tr("Referenced web page"), &facts, &[vec!["web", "show", &page.id]])?;
    Ok(Resolved { label: page.label(), icon: "globe", text })
}
