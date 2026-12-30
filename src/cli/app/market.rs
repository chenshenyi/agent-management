//! 市集與外部 plugin 的命令。

use am_git::changes;
use std::fs;
use std::iter;
use std::path::{Path, PathBuf};
use std::slice;

use clap::Subcommand;
use serde_json::{Value, json};

use crate::actions::Context;
use crate::actions::plugins::{self as market, self as plugins, Consent};
use crate::cli::folder;
use crate::cli::output::Output;
use crate::model::panel::{Command, Panel};
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::trf;
use am_market::external::PERSISTENT;
use am_market::sandbox;
use am_plugin::{Method, Query, Response, Target};

#[derive(Debug, Subcommand)]
pub enum Marketplace {
    /// Add a marketplace: `owner/repo`, a git URL or a repo on this computer
    Add { source: String },
    /// List marketplaces and the extensions in them
    List,
    /// Fetch the latest contents of a marketplace and the repos that come with it
    Update { name: String },
    /// Fetch a marketplace from a new place after it moved (same name; installed extensions stay)
    Move { name: String, source: String },
    /// Remove a marketplace (installed extensions stay)
    Remove { name: String },
}

pub fn marketplace(context: &Context, output: Output, action: Marketplace) -> Outcome {
    match action {
        Marketplace::Add { source } => {
            let name = market::add(context, &source)?;
            output.emit(&json!({ "name": name }), &[trf!("Added marketplace {name}", name)]);
        }
        Marketplace::List => {
            let mut values = Vec::new();
            let mut lines = Vec::new();
            for known in market::marketplaces(context)? {
                let plugins = market::listed(context, &known.name)?;
                lines.push(format!("{}  {}", known.name, known.url));
                lines.extend(plugins.iter().map(|one| format!("  {}@{}  {}", one.name, known.name, one.description)));
                values.push(
                    json!({ "name": known.name, "url": known.url, "from": known.from, "gone": market::gone(&known), "plugins": plugins }),
                );
            }
            output.emit(&Value::Array(values), &lines);
        }
        Marketplace::Update { name } => market::refresh(context, &name)?,
        Marketplace::Move { name, source } => {
            let url = market::relocate(context, &name, &source)?;
            output.emit(&json!({ "name": name, "url": url }), &[trf!("Marketplace {name} is now at {url}", name, url)]);
        }
        Marketplace::Remove { name } => market::remove(context, &name)?,
    }
    Ok(())
}

/// 沒帶 `--yes` 只顯示要裝什麼，不建置也不執行。權限預設都不給，`--grant` 逐項同意
pub fn install(context: &Context, output: Output, spec: &str, yes: bool, consent: &Consent) -> Outcome {
    let preview = market::preview(context, spec)?;
    let manifest = &preview.installed.manifest;
    let permissions: Vec<String> = manifest
        .permissions
        .iter()
        .map(|one| {
            let state = if consent.granted.contains(one) { tr("allowed") } else { tr("not given") };
            trf!(
                "Permission {one} ({state}): {describe}",
                one,
                state,
                describe = sandbox::describe(one).unwrap_or_default()
            )
        })
        .collect();
    if !yes {
        let also = plugins::required(context, &preview)?;
        let also = also.iter().map(|one| trf!("Also installs (data only): {name}", name = one.installed.manifest.name));
        let lines: Vec<String> = preview.lines().into_iter().chain(also).chain(permissions).collect();
        output.emit(&json!(preview.installed), &lines);
        let hint = tr(
            "Once you have checked the source and commit above, add `--yes` to install; add a `--grant <permission>` for each permission you want to give",
        );
        return Err(Problem::Refused(hint.to_owned()));
    }
    market::install(context, &preview, consent)?;
    let restart = manifest.restart.then(|| tr("Takes effect after the window is restarted.").to_owned());
    let done = iter::once(trf!("Installed {name}", name = manifest.name));
    let lines: Vec<String> = done.chain(restart).chain(permissions).collect();
    output.emit(&json!(preview.installed), &lines);
    Ok(())
}

fn answer(context: &Context, name: &str, method: &str, query: &Query) -> Outcome<Response> {
    let plugin =
        market::by_name(context).remove(name).ok_or_else(|| Problem::Refused(trf!("{name} is not installed", name)))?;
    plugins::require(context, name)?;
    market::ask(context, &plugin, method, query).map_err(Problem::Fatal)
}

/// extension 加的子命令。`--json` 與 `--dir <資料夾>` 是主程式的，其餘照原樣交給它
pub fn command(context: &Context, mut output: Output, given: Vec<String>) -> Outcome {
    let mut args = Vec::new();
    let mut directory = None;
    let mut rest = given.into_iter();
    while let Some(one) = rest.next() {
        match one.as_str() {
            "--json" => output = Output::new(true),
            "--dir" => directory = rest.next().map(PathBuf::from),
            _ => match one.strip_prefix("--dir=") {
                Some(path) => directory = Some(PathBuf::from(path)),
                None => args.push(one),
            },
        }
    }
    let name = args.first().cloned().unwrap_or_default();
    let provider = plugins::declaring(context, |one| one.commands.contains(&name)).ok_or_else(|| {
        Problem::Refused(if name == "bookmark" {
            tr("Bookmarks is now an extension, and your bookmarks are kept. Install it with `agent-management extension install bookmarks@am-plugins`").to_owned()
        } else {
            trf!("No command {name}: not built in, and no installed extension adds it (see --help)", name)
        })
    })?;
    let directory = folder(directory)?;
    let directory = fs::canonicalize(&directory).map_err(|error| Problem::io(tr("open"), &directory, &error))?;
    let query = Query { directory: Some(directory), args, ..Query::default() };
    let mut found = market::ask(context, &provider, Method::Command.name(), &query).map_err(Problem::Fatal)?;
    if !found.error.is_empty() {
        return Err(Problem::Refused(found.error));
    }
    plugins::perform(context, &mut found)?;
    let mut lines = found.lines.clone();
    if !found.message.is_empty() {
        lines.push(found.message.clone());
    }
    output.emit(&found.output.unwrap_or_else(|| json!(found.lines)), &lines);
    Ok(())
}

/// 狀態列那一格現在的內容
pub fn status(context: &Context, output: Output, name: &str) -> Outcome {
    let found = answer(context, name, "statusbar", &Query::default())?;
    let lines: Vec<String> = iter::once(found.text.clone())
        .chain(found.lines.iter().cloned())
        .chain(found.actions.iter().map(|one| trf!("Action {id}: {title}", id = one.id, title = one.title)))
        .collect();
    output.emit(&json!(found), &lines);
    Ok(())
}

/// 按一個動作。常駐的交給開著的視窗（它的行程才留著），結果顯示在視窗裡
pub fn act(context: &Context, output: Output, name: &str, action: &str) -> Outcome {
    let plugin = market::by_name(context).remove(name);
    if plugin.is_some_and(|one| one.manifest.protocol == PERSISTENT) {
        plugins::require(context, name)?;
        let wanted = Command::ExternalAction { name: name.to_owned(), press: action.to_owned() };
        return Panel::new(&context.local.state()).send(&wanted);
    }
    let found = answer(context, name, "action", &Query { action: Some(action.to_owned()), ..Query::default() })?;
    output.emit(&json!(found), slice::from_ref(&found.message));
    Ok(())
}

/// 側欄卡片上的字
pub fn card(context: &Context, output: Output, name: &str, directory: &Path) -> Outcome {
    let top = am_git::toplevel(directory).ok_or_else(|| Problem::Refused(tr("This is not a git repo").to_owned()))?;
    let branch = changes::branch(&top);
    let target = Target { path: top.display().to_string(), branch };
    let found = answer(context, name, "card", &Query { targets: vec![target], ..Query::default() })?;
    let lines: Vec<String> = found.chips.iter().map(|one| one.text.clone()).collect();
    output.emit(&json!(found), &lines);
    Ok(())
}

pub fn tab(
    context: &Context,
    output: Output,
    name: &str,
    directory: &Path,
    input: Option<String>,
    item: Option<String>,
) -> Outcome {
    let directory = fs::canonicalize(directory).map_err(|error| Problem::io(tr("open"), directory, &error))?;
    let query = Query { directory: Some(directory), input, item, ..Query::default() };
    let found = answer(context, name, "tab", &query)?;
    let lines: Vec<String> = found
        .rows
        .iter()
        .map(|row| {
            format!(
                "{}{}  {}",
                "  ".repeat(usize::try_from(row.depth.min(20)).unwrap_or_default()),
                row.text,
                row.detail
            )
        })
        .collect();
    output.emit(&json!(found), &lines);
    Ok(())
}
