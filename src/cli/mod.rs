//! 參數解析與分派；邏輯在 `actions/`。每個視窗操作都有對應的命令（docs/cli.md）。

mod app;
mod claude;
mod conversation;
mod memory;

/// 沒給 `--dir` 時用目前所在的資料夾
pub fn folder(dir: Option<PathBuf>) -> Outcome<PathBuf> {
    let current = || {
        env::current_dir().map_err(|error| Problem::Fatal(trf!("Could not read the current folder: {error}", error)))
    };
    dir.map_or_else(current, Ok)
}

#[cfg(test)]
mod messages;
mod output;
mod owner;
mod shell;
mod web;
mod work;

use std::env;
use std::path::{Path, PathBuf};

use clap::builder::StyledStr;
use clap::{Arg, Command, CommandFactory as _, FromArgMatches as _, Parser, Subcommand};

use crate::actions::inspect::{open_file, reveal};
use crate::actions::{Context, plugins};
use crate::gui;
use am_core::locale::lookup;
use am_core::problem::{Outcome, Problem};
use am_core::trf;
use app::{heavy, language, market, panel, plugin, probe, settings, theme, usage};
use output::Output;
use owner::owners;
use work::{approval, device, fileops, forge, git, inspect, jump, quick, remark, session, todo, waiting, workspace};

#[derive(Debug, Parser)]
#[command(name = "agent-management", version, about = "Manage Claude Code agent sessions and worktrees")]
pub struct Cli {
    /// Print JSON (for programs and AI)
    #[arg(long, global = true)]
    json: bool,
    #[command(subcommand)]
    command: Option<Action>,
}

#[derive(Debug, Subcommand)]
enum Action {
    /// Imported root folders
    #[command(subcommand)]
    Root(workspace::Root),
    /// Worktrees
    #[command(subcommand)]
    Worktree(workspace::Worktree),
    /// Show the tree of folders, repos, worktrees and sessions
    Tree {
        /// Only items whose name contains this text, and their parents (like the search box in the sidebar)
        #[arg(long)]
        filter: Option<String>,
        /// Only matching items (repeatable; any one of the to-do filters, of the status filters and of the extension filters has to match, and different groups all have to match): `repos`, `sessions`, `todo`, `todo:<type>`, `status:<name>`, `plugin:<name>`
        #[arg(long)]
        only: Vec<String>,
    },
    /// Start a session; with a task it runs in the background (in a terminal if the folder is not trusted yet), without one it is only created
    New(session::New),
    #[command(flatten)]
    Watch(session::Watch),
    /// Show the report of a session; `--turns` or `--turn N` shows its turns and replies
    Show(session::Show),
    /// Give an existing session its next instruction
    Send(session::Send),
    /// Show queued messages (from `send` while the agent was running)
    Queue {
        id: String,
        #[command(flatten)]
        change: session::QueueChange,
    },
    /// Take over in a terminal with resume
    Open {
        id: String,
        /// Stop the agent first if it is running
        #[arg(long)]
        stop: bool,
    },
    #[command(flatten)]
    Talk(conversation::Talk),
    #[command(flatten)]
    Answer(session::Decision),
    /// Remove the record and snapshots of sessions (the working folder and the conversations stay)
    Rm {
        #[arg(required = true)]
        ids: Vec<String>,
        /// Stop the ones that are running first (only you can, not an agent)
        #[arg(long)]
        stop: bool,
    },
    /// List the Claude Code conversations of a folder (also those not started here); continue one with `adopt`
    History {
        /// Folder, repo or worktree; the current folder when omitted
        #[arg(long)]
        dir: Option<PathBuf>,
        /// How many to list at most
        #[arg(short = 'n', long, default_value_t = 30)]
        limit: usize,
    },
    /// Move conversations listed by `history` to the Trash (they also leave Claude Code's resume list and the sidebar)
    Forget {
        #[arg(required = true)]
        ids: Vec<String>,
        #[arg(long)]
        dir: Option<PathBuf>,
        /// Stop the ones that are running first (only you can, not an agent)
        #[arg(long)]
        stop: bool,
    },
    /// Manage a past conversation here (it appears in the sidebar), then continue it with `send` or `open`
    Adopt {
        /// Conversation id (listed by `history`)
        id: String,
        #[arg(long)]
        dir: Option<PathBuf>,
        #[arg(long)]
        title: Option<String>,
    },
    /// Send a report to the session that develops this app (“Send” in the picker): the topmost session in the first worktree of this app's repo
    Report { text: String },
    /// Rename a session
    Rename { id: String, title: String },
    /// Set the model and effort of this session (an empty string goes back to the settings; takes effect on the next start); without flags, only show the current ones
    Options(session::Options),
    /// Open a folder with the app from the settings
    Folder { path: PathBuf },
    /// Copy the full path of a folder to the clipboard
    CopyPath { path: PathBuf },
    /// Open a plain terminal in a folder with the app from the settings (not a session)
    Terminal { path: Option<PathBuf> },
    /// Open a file with the app from the settings
    OpenFile {
        path: PathBuf,
        /// Select it in Finder instead of opening it
        #[arg(long)]
        reveal: bool,
    },
    /// Comments on lines of code: write them while looking at changes, then send them all at once
    #[command(subcommand)]
    Comment(remark::Comment),
    /// To-do list of a folder
    #[command(subcommand)]
    Todo(todo::Todo),
    /// Quick commands: saved terminal commands, background commands and agent prompts, which can be scheduled
    #[command(subcommand)]
    Quick(quick::Quick),
    /// Heavy commands (builds, whole test suites) wait in line instead of all running at once
    #[command(subcommand)]
    Heavy(heavy::Heavy),
    #[command(flatten)]
    Browse(web::Browse),
    /// Terminals in the left sidebar of the open window
    #[command(subcommand)]
    Shell(shell::Shell),
    /// Claude Code itself: version and sign-in, its plugins and skills, MCP servers
    #[command(subcommand)]
    Claude(claude::Claude),
    /// Instruction files agents read in a folder (`CLAUDE.md` and rules) and what Claude Code remembered
    #[command(subcommand)]
    Memory(memory::Memory),
    /// iOS simulators and Android emulators: one for each worktree
    #[command(subcommand)]
    Device(device::Devices),
    /// Items waiting for approval: things an agent wants to send out, sent only after you approve them
    #[command(subcommand)]
    Approval(approval::Approval),
    /// Everything waiting for you in all folders: sessions that need an answer, failed or finished since you last looked, items waiting for approval, and MRs you are asked to review
    Waiting(waiting::Waiting),
    /// Stop notifications about a session; it also no longer counts as waiting for you
    Mute {
        id: String,
        /// Turn them on again
        #[arg(long)]
        off: bool,
    },
    /// Create, rename, move and delete files and folders (deleting moves them to the Trash)
    #[command(subcommand)]
    File(fileops::File),
    #[command(flatten)]
    Look(inspect::Look),
    #[command(flatten)]
    Forge(forge::Hosted),
    #[command(flatten)]
    Find(jump::Find),
    /// Status, diffs, staging and commits
    #[command(subcommand)]
    Git(git::Git),
    /// View and change settings
    Config {
        /// View and change the settings of a folder (global when omitted)
        #[arg(long, global = true)]
        dir: Option<PathBuf>,
        #[command(subcommand)]
        action: settings::Config,
    },
    /// Token usage (read from the Claude Code conversations on this computer)
    Usage {
        /// How many recent days to show
        #[arg(long, default_value_t = 14)]
        days: u16,
    },
    /// Claude commands available in a folder (what typing `/` in the input box lists)
    Commands {
        #[arg(long)]
        dir: Option<PathBuf>,
        /// Only those that also work in the middle of a message: skills and custom commands the agent can use by itself
        #[arg(long)]
        inline: bool,
    },
    /// Extensions of this app: features, tags and settings
    #[command(subcommand, name = "extension", visible_alias = "plugin")]
    Plugin(plugin::Plugin),
    /// Themes: list, switch, show all colors
    #[command(subcommand)]
    Theme(theme::Theme),
    /// Language of the app: list, switch
    #[command(subcommand)]
    Language(language::Language),
    /// List the keyboard shortcuts of the window, or change one
    Shortcuts {
        #[command(subcommand)]
        change: Option<settings::Shortcut>,
    },
    /// List where this app keeps its files on this computer
    Paths,
    /// Control the open window
    #[command(subcommand)]
    Ui(panel::Ui),
    // 市集 extension 加的子命令
    #[command(external_subcommand)]
    Extension(Vec<String>),
    #[command(hide = true)]
    Probe,
    #[command(hide = true)]
    Run { id: String },
    #[command(hide = true)]
    Attach { id: String },
    /// 舊版啟動的 claude 還帶著 Stop hook 會呼叫這個；什麼都不做，讓它們不出錯
    #[command(hide = true)]
    Hook {
        id: String,
        #[arg(long)]
        enforce: bool,
    },
}

/// 說明文字換成現在的語系
fn translated(command: Command) -> Command {
    let text = |found: Option<&StyledStr>| found.map(ToString::to_string).map(|one| look_up(&one));
    let (about, long_about) = (text(command.get_about()), text(command.get_long_about()));
    let command = command.mut_args(|arg| {
        let (help, long) = (text(arg.get_help()), text(arg.get_long_help()));
        let arg = help.into_iter().fold(arg, Arg::help);
        long.into_iter().fold(arg, Arg::long_help)
    });
    let command = about.into_iter().fold(command, Command::about);
    long_about.into_iter().fold(command, Command::long_about).mut_subcommands(translated)
}

fn look_up(source: &str) -> String {
    lookup("", source).unwrap_or(source).to_owned()
}

/// 解析參數；不對就印出說明並結束
pub fn parse() -> Cli {
    let matches = translated(Cli::command()).get_matches();
    Cli::from_arg_matches(&matches).unwrap_or_else(|error| error.exit())
}

/// 把舊格式的紀錄搬到新的；hook 每次 agent 停下都跑，不做搬移
fn migrate(context: &Context, command: Option<&Action>) -> Option<Problem> {
    if matches!(command, Some(Action::Hook { .. })) { None } else { context.store.migrate().err() }
}

fn open(context: &Context, path: &Path, in_finder: bool) -> Outcome {
    if in_finder { reveal(path) } else { open_file(context, path) }
}

/// `problem` 是設定檔讀不進來的原因：改設定的命令那時也要能用
#[expect(clippy::too_many_lines, reason = "一個命令一行的分派")]
pub fn run(cli: Cli, context: &Context, problem: Option<Problem>) -> Outcome {
    let output = Output::new(cli.json);
    let migration = migrate(context, cli.command.as_ref());
    let Some(action) = cli.command else {
        return gui::run(context.clone(), problem.or(migration));
    };
    start_check(context, &action, problem, migration)?;
    match action {
        Action::Root(action) => workspace::root(context, output, action),
        Action::Worktree(action) => workspace::worktree(context, output, action),
        Action::Tree { filter, only } => workspace::tree(context, output, filter.as_deref(), &only),
        Action::New(new) => session::new(context, output, new),
        Action::Watch(action) => session::watch(context, output, action),
        Action::Show(args) => session::show(context, output, &args),
        Action::Send(args) => session::send(context, output, &args),
        Action::Queue { id, change } => session::queue(context, output, &id, change),
        Action::Open { id, stop } => session::open(context, &id, stop),
        Action::Talk(action) => conversation::run(context, output, action),
        Action::Answer(action) => session::answer(context, action),
        Action::Rm { ids, stop } => session::remove(context, output, &ids, stop),
        Action::History { dir, limit } => session::history(context, output, dir, limit),
        Action::Forget { ids, dir, stop } => session::forget(context, output, &ids, dir, stop),
        Action::Adopt { id, dir, title } => session::adopt(context, output, &id, dir, title.as_deref()),
        Action::Report { text } => session::report(context, output, &text),
        Action::Rename { id, title } => session::rename(context, output, &id, &title),
        Action::Options(args) => session::options(context, output, &args),
        Action::Folder { path } => workspace::folder(context, &path),
        Action::Terminal { path } => workspace::terminal(context, path),
        Action::CopyPath { path } => workspace::copy_path(output, &path),
        Action::OpenFile { path, reveal } => open(context, &path, reveal),
        Action::Comment(action) => remark::run(context, output, action),
        Action::Todo(action) => todo::run(context, output, action),
        Action::Quick(action) => quick::run(context, output, action),
        Action::Heavy(action) => heavy::run(context, output, action),
        Action::Browse(action) => web::run(context, output, action),
        Action::Extension(args) => market::command(context, output, args),
        Action::Shell(action) => shell::run(context, output, action),
        Action::Claude(action) => claude::run(context, output, action),
        Action::Memory(action) => memory::run(context, output, action),
        Action::Device(action) => device::run(context, output, action),
        Action::Approval(action) => approval::run(context, output, action),
        Action::Waiting(action) => waiting::run(context, output, action),
        Action::Mute { id, off } => waiting::mute(context, &id, !off),
        Action::File(action) => fileops::run(output, action),
        Action::Forge(action) => forge::hosted(context, output, action),
        Action::Look(action) => inspect::look(context, output, action),
        Action::Find(action) => jump::run(context, output, action),
        Action::Git(action) => git::run(context, output, action),
        Action::Config { dir, action } => settings::config(context, output, action, dir.as_deref()),
        Action::Usage { days } => usage::show(context, output, days),
        Action::Commands { dir, inline } => session::commands(context, output, dir, inline),
        Action::Plugin(action) => plugin::run(context, output, action),
        Action::Language(action) => language::run(context, output, action),
        Action::Theme(action) => theme::run(context, output, action),
        Action::Shortcuts { change } => settings::shortcuts(context, output, change),
        Action::Paths => settings::paths(context, output),
        Action::Ui(action) => panel::ui(context, action),
        Action::Probe => probe::probe(context, output),
        Action::Run { id } => session::run(context, &id),
        Action::Attach { id } => session::attach(context, &id),
        Action::Hook { .. } => Ok(()),
    }
}

/// 搬移失敗只警告；設定檔壞了的話，除了修設定的命令以外都不做；命令的 plugin 被移除時也拒絕
fn start_check(context: &Context, action: &Action, problem: Option<Problem>, migration: Option<Problem>) -> Outcome {
    if let Some(failure) = migration {
        Output::warn(&trf!("Could not migrate old data: {failure}", failure));
    }
    match problem {
        Some(problem)
            if !matches!(
                action,
                Action::Config { .. } | Action::Paths | Action::Shortcuts { .. } | Action::Hook { .. }
            ) =>
        {
            Err(problem)
        }
        Some(_) | None => owners(action).into_iter().try_for_each(|id| plugins::require(context, id)),
    }
}
