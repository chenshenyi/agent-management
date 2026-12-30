//! 根資料夾、樹與 worktree 的命令。

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::iter;
use std::path::{Path, PathBuf};

use clap::Subcommand;
use serde_json::{Value, json};

use crate::actions::background;
use crate::actions::filter::{self, Search};
use crate::actions::plugins;
use crate::actions::session::open;
use crate::actions::web;
use crate::actions::worktree::{NewWorktree, Spot, clean, marks, prepare};
use crate::actions::{Context, worktree as actions};
use crate::cli;
use crate::cli::output::Output;
use crate::model::background::State;
use crate::model::workspace::Workspace;
use crate::model::workspace::tree::{self, Item, Kin, Line};
use crate::system::clock::clock;
use am_core::locale::tr;
use am_core::problem::Outcome;
use am_core::problem::Problem;
use am_core::trf;
use am_plugin::{Query, Target};

#[derive(Debug, Subcommand)]
pub enum Root {
    Add { path: PathBuf },
    Rm { path: PathBuf },
    List,
}

#[derive(Debug, Subcommand)]
pub enum Worktree {
    /// Create a worktree
    Add {
        repository: PathBuf,
        branch: String,
        /// Starting point
        #[arg(long, default_value = "")]
        base: String,
        /// Put it under this worktree (may belong to another repo)
        #[arg(long)]
        parent: Option<PathBuf>,
    },
    /// The worktree (or repo) a folder is in, and what it is under in the sidebar
    Current {
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// One line shown on a worktree (or repo) in the sidebar; without text or options it prints it
    Note {
        path: PathBuf,
        text: Option<String>,
        /// Mark it as not seen yet; clicking it in the sidebar marks it as seen
        #[arg(long, group = "change")]
        unread: bool,
        /// Mark it as seen
        #[arg(long, group = "change", conflicts_with = "text")]
        read: bool,
        #[arg(long, group = "change", conflicts_with = "text")]
        clear: bool,
    },
    /// Status of a worktree (or repo), out of the setting `worktree.statuses`; without a name it prints it
    Status {
        path: PathBuf,
        #[arg(conflicts_with = "clear")]
        name: Option<String>,
        #[arg(long)]
        clear: bool,
    },
    /// Setup of a worktree (copy, share and run what the settings say): show how the command went
    Setup {
        path: PathBuf,
        /// Do all the steps again; files that are already there stay as they are
        #[arg(long)]
        run: bool,
        /// Stop the command
        #[arg(long, conflicts_with = "run")]
        stop: bool,
    },
    /// Move it to another place in the sidebar; without options it goes back under its own repo. The folder on disk does not move
    Parent {
        path: PathBuf,
        /// Put it last under this worktree or repo (may be another repo)
        #[arg(long, group = "spot")]
        under: Option<PathBuf>,
        /// Same level as this worktree, before it
        #[arg(long, group = "spot")]
        before: Option<PathBuf>,
        /// Same level as this worktree, after it
        #[arg(long, group = "spot")]
        after: Option<PathBuf>,
    },
    /// Find worktrees you no longer need: merged, no uncommitted changes and idle for a while. Lists them; give paths and --apply to remove those
    Clean {
        paths: Vec<PathBuf>,
        /// Only list the ones idle for at least this many days
        #[arg(long, default_value_t = clean::DAYS)]
        days: u32,
        /// Only repos in this folder
        #[arg(long)]
        dir: Option<PathBuf>,
        #[arg(long, requires = "paths")]
        apply: bool,
    },
    /// Remove it (only a preview without --apply)
    Rm {
        path: PathBuf,
        #[arg(long)]
        apply: bool,
        /// Remove it even with uncommitted changes
        #[arg(long)]
        force: bool,
    },
}

pub fn root(context: &Context, output: Output, action: Root) -> Outcome {
    match action {
        Root::Add { path } => actions::add_root(context, &path),
        Root::Rm { path } => actions::remove_root(context, &path),
        Root::List => {
            let roots = context.workspace.load()?.roots;
            let lines: Vec<String> = roots.iter().map(|path| path.display().to_string()).collect();
            output.emit(&json!(roots), &lines);
            Ok(())
        }
    }
}

pub fn worktree(context: &Context, output: Output, action: Worktree) -> Outcome {
    match action {
        Worktree::Add { repository, branch, base, parent } => {
            let new = NewWorktree { branch: &branch, base: &base, parent: parent.as_deref(), changes: None };
            let added = actions::add(context, &repository, new)?;
            added.notes.iter().for_each(|note| Output::warn(note));
            let value = json!({ "path": added.path, "notes": added.notes });
            output.emit(&value, &[added.path.display().to_string()]);
        }
        Worktree::Current { dir } => {
            let (path, parent) = actions::current(context, &cli::folder(dir)?)?;
            let lines = iter::once(&path).chain(&parent).map(|one| one.display().to_string());
            output.emit(&json!({ "path": path, "parent": parent }), &lines.collect::<Vec<_>>());
        }
        Worktree::Note { path, text, unread, read, clear } => {
            match text.as_deref() {
                Some(text) => marks::write(context, &path, text, unread)?,
                None if clear => marks::write(context, &path, "", false)?,
                None if unread || read => marks::mark(context, &path, unread)?,
                None => {}
            }
            let note = marks::note(context, &path)?;
            let lines: Vec<String> = note.iter().map(|one| one.text.clone()).collect();
            output.emit(&json!(note), &lines);
        }
        Worktree::Status { path, name, clear } => {
            if clear || name.is_some() {
                marks::set_status(context, &path, name.as_deref())?;
            }
            let status = marks::status(context, &path)?;
            let known = marks::statuses(context, &path);
            output.emit(&json!({ "status": status, "available": known }), &status.into_iter().collect::<Vec<_>>());
        }
        Worktree::Setup { path, run, stop } => setup(context, output, &path, run, stop)?,
        Worktree::Parent { path, under, before, after } => {
            let spot = before.map(Spot::Before).or_else(|| after.map(Spot::After)).unwrap_or(Spot::Under(under));
            actions::place(context, &actions::snapshot(context)?, &path, spot)?;
        }
        Worktree::Clean { paths, apply: false, .. } if !paths.is_empty() => {
            return Err(Problem::Refused(tr("Add --apply to remove these worktrees").to_owned()));
        }
        Worktree::Clean { paths, days, dir, .. } => clean_up(context, output, &paths, days, dir.as_deref())?,
        Worktree::Rm { path, apply, force } => {
            let removal = actions::remove(context, &path, apply, force)?;
            let value = json!({ "lines": removal.lines, "dirty": removal.dirty, "applied": apply });
            let mut lines = removal.lines;
            if !apply {
                lines.push(tr(" (preview; add --apply to do it)").to_owned());
            }
            output.emit(&value, &lines);
        }
    }
    Ok(())
}

fn clean_up(context: &Context, output: Output, paths: &[PathBuf], days: u32, dir: Option<&Path>) -> Outcome {
    let real = |path: &Path| fs::canonicalize(path).map_err(|error| Problem::io(tr("open"), path, &error));
    if paths.is_empty() {
        let found = clean::find(context, dir.map(real).transpose()?.as_deref(), days)?;
        let value = found.iter().map(|one| {
            json!({ "path": one.path, "branch": one.branch, "into": one.into, "active": one.active, "lines": one.preview })
        });
        let lines = found.iter().flat_map(|one| {
            let first = format!("{}  {}  {} → {}", clock(one.active), one.path.display(), one.branch, one.into);
            iter::once(first).chain(one.preview.iter().map(|line| format!("    {line}")))
        });
        output.emit(&value.collect(), &lines.collect::<Vec<_>>());
        return Ok(());
    }
    let chosen = paths.iter().map(|one| real(one)).collect::<Outcome<BTreeSet<_>>>()?;
    let (removed, problems) = clean::remove(context, &chosen, days)?;
    let mut lines = vec![trf!("Removed {count} worktrees", count = removed)];
    lines.extend(problems.iter().cloned());
    output.emit(&json!({ "removed": removed, "problems": problems }), &lines);
    if problems.is_empty() { Ok(()) } else { Err(Problem::Refused(tr("Some worktrees were not removed").to_owned())) }
}

/// 印出最後幾行輸出
const SETUP_LINES: usize = 200;

fn setup(context: &Context, output: Output, path: &Path, run: bool, stop: bool) -> Outcome {
    let path = &fs::canonicalize(path).map_err(|error| Problem::io(tr("open"), path, &error))?;
    let notes = if run { prepare::run(context, path)? } else { Vec::new() };
    if stop {
        prepare::stop(context, path)?;
    }
    let latest = prepare::latest(context, path);
    let log = latest.as_ref().map_or_default(|one| background::tail(&one.log, SETUP_LINES));
    let state = latest.map(|one| one.state);
    let value = json!({ "state": state.map(State::name), "log": log, "notes": notes });
    let mut lines = notes;
    lines.push(state.map_or_else(|| tr("The setup command has not run here").to_owned(), State::label));
    lines.extend(log);
    output.emit(&value, &lines);
    Ok(())
}

fn describe(line: &Line, workspace: &Workspace) -> (Value, String) {
    let mut value = json!({ "label": line.label, "depth": line.depth, "tag": line.tag });
    let (kind, path, note) = match &line.item {
        Item::Folder { path, .. } => ("folder", Some(path), String::new()),
        Item::Others => ("group", None, String::new()),
        Item::Opened { kin: Kin::Page, id } => ("page", None, format!(" [{id}]")),
        Item::Opened { kin: Kin::Terminal, id } => ("terminal", None, format!(" [{id}]")),
        Item::Repository { path } => ("repository", Some(path), " [repo]".to_owned()),
        Item::Worktree { path, .. } => ("worktree", Some(path), " [worktree]".to_owned()),
        Item::Session { id, state } => {
            let short: String = id.chars().take(8).collect();
            ("session", None, format!(" [{short} {}]", state.label()))
        }
    };
    let mut marks = String::new();
    if let Some(object) = value.as_object_mut() {
        object.insert("kind".to_owned(), json!(kind));
        if let Some(path) = path {
            object.insert("path".to_owned(), json!(path));
            if let Some(status) = workspace.statuses.get(path) {
                object.insert("status".to_owned(), json!(status));
                marks.extend(["  ", status]);
            }
            if let Some(written) = workspace.notes.get(path) {
                object.insert("note".to_owned(), json!(written));
                marks.extend(["  ", &written.text]);
            }
        }
        if !line.branch.is_empty() {
            object.insert("branch".to_owned(), json!(line.branch));
        }
        if !line.jj.is_empty() {
            object.insert("jj".to_owned(), json!(line.jj));
            marks.extend(["  ", &line.jj]);
        }
        if line.running > 0 || line.attention > 0 {
            object.insert("agents".to_owned(), json!({ "running": line.running, "attention": line.attention }));
        }
        if let Item::Opened { id, .. } = &line.item {
            object.insert("id".to_owned(), json!(id));
        }
        if let Item::Session { id, state } = &line.item {
            object.insert("id".to_owned(), json!(id));
            object.insert("state".to_owned(), json!(state.name()));
        }
    }
    let tag = if line.tag.is_empty() { String::new() } else { format!(" ({})", line.tag) };
    (value, format!("{}{}{tag}{note}{marks}", "  ".repeat(line.depth), line.label))
}

/// 每一列掛在哪個路徑底下：往上最近、又比它淺的那一列。篩選留著每一層上層，所以找得到
fn with_parents(lines: &[Line], nodes: &mut [Value]) {
    let mut above: Vec<(usize, Option<&PathBuf>)> = Vec::new();
    for (line, node) in lines.iter().zip(nodes) {
        above.retain(|(depth, _)| *depth < line.depth);
        if let Some(fields) = node.as_object_mut() {
            fields.insert("parent".to_owned(), json!(above.iter().rev().find_map(|(_, path)| *path)));
        }
        above.push((line.depth, line.item.path()));
    }
}

pub fn tree(context: &Context, output: Output, filter: Option<&str>, only: &[String]) -> Outcome {
    let snapshot = actions::snapshot(context)?;
    let workspace = context.workspace.load()?;
    let mut sessions = Vec::new();
    for one in context.store.list()? {
        let state = context.store.state(&one.id)?;
        sessions.push((one, state));
    }
    let all = tree::lines(&snapshot, &workspace, &sessions, &web::opened(context)?, &BTreeSet::new());
    let mut search = Search {
        text: filter.unwrap_or_default().to_owned(),
        only: only.iter().cloned().collect(),
        ..Search::default()
    };
    search.found = plugin_matches(context, &all, &search.only)?;
    let drawn = filter::run(context, all, &search)?;
    let (mut nodes, mut lines): (Vec<Value>, Vec<String>) = drawn.iter().map(|line| describe(line, &workspace)).unzip();
    with_parents(&drawn, &mut nodes);
    lines.extend(snapshot.errors.iter().cloned());
    output.emit(&json!({ "nodes": nodes, "errors": snapshot.errors }), &lines);
    Ok(())
}

/// 選了的 plugin 篩選：問它們哪些 repo 與 worktree 符合
fn plugin_matches(
    context: &Context,
    lines: &[Line],
    keys: &BTreeSet<String>,
) -> Outcome<BTreeMap<String, BTreeSet<PathBuf>>> {
    let targets: Vec<Target> = lines
        .iter()
        .filter_map(|line| match &line.item {
            Item::Repository { path } | Item::Worktree { path, .. } => {
                Some(Target { path: path.display().to_string(), branch: line.branch.clone() })
            }
            Item::Folder { .. } | Item::Session { .. } | Item::Opened { .. } | Item::Others => None,
        })
        .collect();
    let installed = plugins::by_name(context);
    let mut found = BTreeMap::new();
    for name in keys.iter().filter_map(|key| filter::plugin_name(key)) {
        let one = installed.get(name).ok_or_else(|| Problem::Refused(trf!("{name} is not installed", name)))?;
        plugins::require(context, name)?;
        let query = Query { targets: targets.clone(), ..Query::default() };
        let answer = plugins::ask(context, one, "filter", &query).map_err(Problem::Fatal)?;
        found.insert(name.to_owned(), answer.matches.iter().map(PathBuf::from).collect());
    }
    Ok(found)
}

pub fn folder(context: &Context, path: &Path) -> Outcome {
    open::folder(context, path)
}

pub fn copy_path(output: Output, path: &Path) -> Outcome {
    let text = open::copy_path(path)?;
    output.emit(&json!({ "path": text }), &[text]);
    Ok(())
}

/// 沒給路徑時用目前所在的資料夾
pub fn terminal(context: &Context, path: Option<PathBuf>) -> Outcome {
    open::shell(context, &cli::folder(path)?)
}
