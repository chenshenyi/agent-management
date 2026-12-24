//! `claude`：Claude Code 本身的版本與登入、它的 plugin 與技能、MCP 伺服器；跟設定頁的「Claude Code」同一組動作。

use std::io::{self, Read as _};
use std::path::PathBuf;

use clap::builder::PossibleValuesParser;
use clap::{Args, Subcommand};
use jiff::Timestamp;
use serde_json::{Value, json};

use super::output::Output;
use crate::actions::Context;
use crate::actions::claude::mcp::{self, New, Server};
use crate::actions::claude::plugins::{self, Installed, Offer};
use crate::actions::claude::skills::{self, Skill};
use crate::actions::claude::{off, status};
use crate::actions::session::trust;
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::trf;

/// 標頭與環境變數最多讀多少
const SECRETS_BYTES: u64 = 32 * 1024;

#[derive(Debug, Subcommand)]
pub enum Claude {
    /// Version of Claude Code and how it is signed in
    Status,
    /// Look up the newest version online
    Newest,
    /// Update Claude Code
    Update,
    /// Let Claude Code check its own installation
    Doctor,
    /// Sign in again in a terminal
    SignIn,
    /// List the skills and MCP servers turned off in this app, without asking Claude Code
    Disabled,
    /// Trust a folder in Claude Code, so that sessions there can run in the background; without `--yes`, only show what it means. Not available inside Claude Code
    Trust {
        /// Folder, repo or worktree; the current folder when omitted
        #[arg(long)]
        dir: Option<PathBuf>,
        /// Confirm that you trust it
        #[arg(long)]
        yes: bool,
    },
    /// Plugins of Claude Code itself (the ones of this app are under `extension`)
    #[command(subcommand)]
    Plugin(Plugin),
    /// Skills of Claude Code: how much context they take and how often they were used
    #[command(subcommand)]
    Skill(Skills),
    /// MCP servers of Claude Code
    #[command(subcommand)]
    Mcp(Mcp),
}

#[derive(Debug, Subcommand)]
pub enum Plugin {
    /// List the installed ones
    List,
    /// Find ones to install in the marketplaces Claude Code knows; the most installed first
    Search {
        words: Vec<String>,
        /// How many to list at most
        #[arg(short = 'n', long, default_value_t = 30)]
        limit: usize,
    },
    /// Install one (`name@marketplace`); without `--yes`, only show where it comes from
    Install {
        id: String,
        /// Confirm the installation
        #[arg(long)]
        yes: bool,
    },
    /// Turn one on, also for claude in a terminal
    Enable { id: String },
    /// Turn one off, also for claude in a terminal
    Disable { id: String },
    /// Update one
    Update { id: String },
    /// Uninstall one
    Uninstall { id: String },
}

#[derive(Debug, Subcommand)]
pub enum Skills {
    /// List them
    List,
    /// Let agents started by this app use a skill again
    Enable { name: String },
    /// Keep a skill from agents started by this app
    Disable { name: String },
}

#[derive(Debug, Subcommand)]
pub enum Mcp {
    /// List the servers and connect to each to see its state
    List,
    /// Add a server for every folder
    Add(Add),
    /// Remove a server from Claude Code
    Remove { name: String },
    /// Let agents started by this app use a server again
    Enable { name: String },
    /// Keep a server from agents started by this app
    Disable { name: String },
    /// Sign in to a server in a terminal
    SignIn { name: String },
}

#[derive(Debug, Args)]
pub struct Add {
    name: String,
    /// Address, or the command that starts the server (in one quoted argument) with `--type stdio`
    target: String,
    #[arg(long = "type", default_value = "http", value_parser = PossibleValuesParser::new(mcp::TYPES))]
    kind: String,
    /// Read headers (environment variables with `--type stdio`) from standard input, one `NAME=value` per line, so keys stay out of the command line
    #[arg(long)]
    secrets: bool,
}

fn state(enabled: bool) -> &'static str {
    if enabled { tr("on") } else { tr("off") }
}

fn plugin_value(one: &Installed) -> Value {
    json!({
        "id": one.id, "title": one.title(), "version": one.version, "scope": one.scope,
        "enabled": one.enabled, "builtin": one.builtin(),
    })
}

fn offer_value(one: &Offer) -> Value {
    json!({
        "id": one.plugin_id, "description": one.description, "source": one.origin(), "installs": one.install_count,
    })
}

fn skill_value(one: &Skill) -> Value {
    json!({
        "name": one.name, "source": one.source, "context": one.context, "uses": one.uses,
        "last_used": one.last, "plugin": one.of_plugin, "enabled": one.enabled,
    })
}

fn server_value(one: &Server) -> Value {
    json!({ "name": one.name, "type": one.kind, "url": one.address, "state": one.state, "enabled": one.enabled })
}

fn show_status(context: &Context, output: Output) -> Outcome {
    let version = status::version(context)?;
    let found = status::check(context)?;
    let now = Timestamp::now().as_second();
    let value = json!({
        "version": version, "signed_in": found.signed_in, "method": found.method, "plan": found.plan,
        "expires": found.expires,
    });
    let lines = [Some(format!("Claude Code {version}")), Some(found.label()), found.remaining(now)];
    output.emit(&value, &lines.into_iter().flatten().collect::<Vec<_>>());
    Ok(())
}

/// 跟視窗送出前的確認同一件事：先印出內容，帶 `--yes` 才寫
fn trust_folder(context: &Context, output: Output, directory: Option<PathBuf>, yes: bool) -> Outcome {
    trust::refuse_agents()?;
    let directory = directory.unwrap_or_else(|| PathBuf::from("."));
    let Some(found) = trust::question(context, &directory)? else {
        output.emit(&json!({ "trusted": true }), &[tr("Claude Code already trusts this folder").to_owned()]);
        return Ok(());
    };
    let value = json!({ "trusted": yes, "folder": found.folder, "repository": found.repository, "runs": found.runs });
    let mut lines = vec![found.folder.display().to_string(), found.about()];
    lines.extend(found.runs.iter().cloned());
    if yes {
        trust::accept(context, &directory, &found)?;
    }
    output.emit(&value, &lines);
    if yes {
        return Ok(());
    }
    Err(Problem::Refused(tr("Not trusted yet; read this and add --yes to trust it in Claude Code").to_owned()))
}

fn plugin(context: &Context, output: Output, action: Plugin) -> Outcome {
    match action {
        Plugin::List => {
            let found = plugins::installed(context)?;
            let line =
                |one: &Installed| format!("{}  {}  {}  {}", state(one.enabled), one.id, one.title(), one.detail());
            output.emit(&found.iter().map(plugin_value).collect(), &found.iter().map(line).collect::<Vec<_>>());
        }
        Plugin::Search { words, limit } => {
            let found = plugins::search(&plugins::available(context)?, &words.join(" "), limit);
            let line = |one: &Offer| format!("{}  {}", one.plugin_id, one.description);
            output.emit(&found.iter().map(offer_value).collect(), &found.iter().map(line).collect::<Vec<_>>());
        }
        Plugin::Install { id, yes: true } => plugins::install(context, &id)?,
        Plugin::Install { id, yes: false } => {
            let offers = plugins::available(context)?;
            let one = offers.iter().find(|one| one.plugin_id == id).ok_or_else(|| {
                Problem::Refused(trf!(
                    "No marketplace of Claude Code has {id}; use the full name, such as name@marketplace",
                    id
                ))
            })?;
            output.emit(&offer_value(one), &[one.review()]);
            return Err(Problem::Refused(tr("Not installed yet; read this and add --yes to install").to_owned()));
        }
        Plugin::Enable { id } => plugins::set_enabled(context, &id, true)?,
        Plugin::Disable { id } => plugins::set_enabled(context, &id, false)?,
        Plugin::Update { id } => plugins::update(context, &id)?,
        Plugin::Uninstall { id } => plugins::uninstall(context, &id)?,
    }
    Ok(())
}

fn skill(context: &Context, output: Output, action: Skills) -> Outcome {
    match action {
        Skills::List => {
            let found = skills::list(context)?;
            let line = |one: &Skill| format!("{}  {}  {}", state(one.enabled), one.name, one.detail());
            output.emit(&found.iter().map(skill_value).collect(), &found.iter().map(line).collect::<Vec<_>>());
            Ok(())
        }
        Skills::Enable { name } => skills::set_enabled(context, &name, true),
        Skills::Disable { name } => skills::set_enabled(context, &name, false),
    }
}

fn server(context: &Context, output: Output, action: Mcp) -> Outcome {
    match action {
        Mcp::List => {
            let found = mcp::list(context)?;
            let line = |one: &Server| format!("{}  {}  {}", one.name, one.state_label(), one.address);
            output.emit(&found.iter().map(server_value).collect(), &found.iter().map(line).collect::<Vec<_>>());
            Ok(())
        }
        Mcp::Add(Add { name, target, kind, secrets }) => {
            let mut given = String::new();
            if secrets {
                let read = io::stdin().lock().take(SECRETS_BYTES).read_to_string(&mut given);
                read.map_err(|error| Problem::Fatal(trf!("Could not read standard input: {error}", error)))?;
            }
            mcp::add(context, &New { name, kind, target, secrets: given })
        }
        Mcp::Remove { name } => mcp::remove(context, &name),
        Mcp::Enable { name } => mcp::set_enabled(context, &name, true),
        Mcp::Disable { name } => mcp::set_enabled(context, &name, false),
        Mcp::SignIn { name } => mcp::sign_in(context, &name),
    }
}

pub fn run(context: &Context, output: Output, action: Claude) -> Outcome {
    let said = |name: &str, text: String| output.emit(&json!({ name: text }), &[text]);
    match action {
        Claude::Status => show_status(context, output)?,
        Claude::Newest => said("version", status::newest(context)?),
        Claude::Update => said("message", status::update(context)?),
        Claude::Doctor => said("message", status::doctor(context)?),
        Claude::SignIn => status::sign_in(context)?,
        Claude::Disabled => {
            let found = off::load(context)?;
            let lines: Vec<String> = found.skills.iter().chain(&found.servers).cloned().collect();
            output.emit(&json!({ "skills": found.skills, "servers": found.servers }), &lines);
        }
        Claude::Trust { dir, yes } => trust_folder(context, output, dir, yes)?,
        Claude::Plugin(action) => plugin(context, output, action)?,
        Claude::Skill(action) => skill(context, output, action)?,
        Claude::Mcp(action) => server(context, output, action)?,
    }
    Ok(())
}
