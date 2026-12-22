//! 參數解析與分派；邏輯在 `actions/`。每個視窗操作都有對應的命令（docs/cli.md）。

mod app;
#[cfg(test)]
mod messages;
mod output;
mod web;
mod work;

use std::path::{Path, PathBuf};

use clap::builder::StyledStr;
use clap::{Arg, Command, CommandFactory as _, FromArgMatches as _, Parser, Subcommand};

use crate::actions::inspect::{open_file, reveal};
use crate::actions::{Context, plugins};
use crate::gui;
use am_core::locale::lookup;
use am_core::problem::{Outcome, Problem};
use am_core::trf;
use am_forge::Forge;
use app::{language, panel, plugin, probe, pueue, settings, system, theme, usage};
use output::Output;
use work::{approval, fileops, forge, inspect, jump, quick, remark, session, todo, waiting, workspace};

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
        /// Only matching items (repeatable; any one of the to-do filters and any one of the plugin filters has to match, and different groups all have to match): `repos`, `sessions`, `todo`, `todo:<type>`, `plugin:<name>`
        #[arg(long)]
        only: Vec<String>,
    },
    /// Start a session; with a task it runs in the background (in a terminal if the folder is not trusted yet), without one it is only created
    New(session::New),
    /// List sessions
    List,
    /// Show the report of a session; `--turns` or `--turn N` shows its turns and replies
    Show(session::Show),
    /// Give an existing session its next instruction
    Send {
        id: String,
        prompt: String,
        /// Attach a file or image (repeatable)
        #[arg(long)]
        attach: Vec<PathBuf>,
    },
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
    /// Pick up a turn that was cut off (stopped, or its terminal was closed), in the background
    Continue { id: String },
    /// Stop a background run, or end the terminal it is open in, so you can go on here
    Stop { id: String },
    #[command(flatten)]
    Answer(session::Decision),
    /// Remove the record and snapshots of a session (the working folder stays)
    Rm { id: String },
    /// List the Claude Code conversations of a folder (also those not started here); continue one with `adopt`
    History {
        /// Folder, repo or worktree; the current folder when omitted
        #[arg(long)]
        dir: Option<PathBuf>,
        /// How many to list at most
        #[arg(short = 'n', long, default_value_t = 30)]
        limit: usize,
    },
    /// Move a conversation listed by `history` to the Trash (it also leaves Claude Code's resume list)
    Forget {
        id: String,
        #[arg(long)]
        dir: Option<PathBuf>,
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
    /// List the snapshots taken before each message of a session and what that turn changed (changed ones come with a commit for `show <hash>`)
    Snapshots { id: String },
    /// Open a folder with the app from the settings
    Folder { path: PathBuf },
    /// Copy the full path of a folder to the clipboard
    CopyPath { path: PathBuf },
    /// Open a plain terminal in a folder (not a session)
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
    /// Heavy commands (builds, whole test suites) wait in line in pueue instead of all running at once; needs pueue
    #[command(subcommand)]
    Pueue(pueue::Pueue),
    #[command(flatten)]
    Browse(web::Browse),
    /// Items waiting for approval: things an agent wants to send out, sent only after you approve them
    #[command(subcommand)]
    Approval(approval::Approval),
    /// Everything waiting for you in all folders: sessions that need an answer, failed or finished since you last looked, and items waiting for approval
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
    /// GitHub pull requests and issues
    #[command(subcommand)]
    Github(forge::Host),
    /// GitLab merge requests and issues
    #[command(subcommand)]
    Gitlab(forge::Host),
    #[command(flatten)]
    Find(jump::Find),
    /// Status, diffs, staging and commits
    #[command(subcommand)]
    Git(inspect::Git),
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
    /// System performance (CPU, memory, disk, network, battery)
    System {
        /// Open Activity Monitor instead
        #[arg(long)]
        activity_monitor: bool,
    },
    /// Claude commands available in a folder (what typing `/` in the input box lists)
    Commands {
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// Plugins of this app: features, tags and settings
    #[command(subcommand)]
    Plugin(plugin::Plugin),
    /// Themes: list, switch, show all colors
    #[command(subcommand)]
    Theme(theme::Theme),
    /// Language of the app: list, switch
    #[command(subcommand)]
    Language(language::Language),
    /// List the keyboard shortcuts of the window
    Shortcuts,
    /// List where this app keeps its files on this computer
    Paths,
    /// Control the open window
    #[command(subcommand)]
    Ui(panel::Ui),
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
        Action::List => session::list(context, output),
        Action::Show(args) => session::show(context, output, &args),
        Action::Send { id, prompt, attach } => session::send(context, output, &id, &prompt, &attach),
        Action::Queue { id, change } => session::queue(context, output, &id, change),
        Action::Open { id, stop } => session::open(context, &id, stop),
        Action::Continue { id } => session::carry_on(context, output, &id),
        Action::Stop { id } => session::stop(context, &id),
        Action::Answer(action) => session::answer(context, action),
        Action::Rm { id } => session::remove(context, &id),
        Action::History { dir, limit } => session::history(context, output, dir, limit),
        Action::Forget { id, dir } => session::forget(context, &id, dir),
        Action::Adopt { id, dir, title } => session::adopt(context, output, &id, dir, title.as_deref()),
        Action::Report { text } => session::report(context, output, &text),
        Action::Rename { id, title } => session::rename(context, output, &id, &title),
        Action::Snapshots { id } => session::snapshots(context, output, &id),
        Action::Options(args) => session::options(context, output, &args),
        Action::Folder { path } => workspace::folder(context, &path),
        Action::Terminal { path } => workspace::terminal(context, path),
        Action::CopyPath { path } => workspace::copy_path(output, &path),
        Action::OpenFile { path, reveal } => open(context, &path, reveal),
        Action::Comment(action) => remark::run(context, output, action),
        Action::Todo(action) => todo::run(context, output, action),
        Action::Quick(action) => quick::run(context, output, action),
        Action::Pueue(action) => pueue::run(output, action),
        Action::Browse(action) => web::run(context, output, action),
        Action::Approval(action) => approval::run(context, output, action),
        Action::Waiting(action) => waiting::run(context, output, action),
        Action::Mute { id, off } => waiting::mute(context, &id, !off),
        Action::File(action) => fileops::run(output, action),
        Action::Github(action) => forge::run(context, output, Forge::GitHub, action),
        Action::Gitlab(action) => forge::run(context, output, Forge::GitLab, action),
        Action::Look(action) => inspect::look(output, action),
        Action::Find(action) => jump::run(context, output, action),
        Action::Git(action) => inspect::git(context, output, action),
        Action::Config { dir, action } => settings::config(context, output, action, dir.as_deref()),
        Action::Usage { days } => usage::show(context, output, days),
        Action::System { activity_monitor } => system::show(output, activity_monitor),
        Action::Commands { dir } => session::commands(context, output, dir),
        Action::Plugin(action) => plugin::run(context, output, action),
        Action::Language(action) => language::run(context, output, action),
        Action::Theme(action) => theme::run(context, output, action),
        Action::Shortcuts => settings::shortcuts(output),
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
            if !matches!(action, Action::Config { .. } | Action::Paths | Action::Shortcuts | Action::Hook { .. }) =>
        {
            Err(problem)
        }
        Some(_) | None => require_plugin(context, action),
    }
}

/// 屬於某個可移除 plugin 的命令，那個 plugin 被移除時拒絕
fn require_plugin(context: &Context, action: &Action) -> Outcome {
    let owners = [
        ("todo", matches!(action, Action::Todo(_))),
        ("comments", matches!(action, Action::Comment(_))),
        // `keep` 是照顧背景指令的那個行程，worktree 的準備步驟也用
        ("quick", matches!(action, Action::Quick(one) if !matches!(one, quick::Quick::Keep { .. }))),
        ("pueue", matches!(action, Action::Pueue(_))),
        ("bookmarks", matches!(action, Action::Browse(web::Browse::Bookmark(_)))),
        ("webview", matches!(action, Action::Browse(web::Browse::Web(_)))),
        ("safari-cookies", matches!(action, Action::Browse(web::Browse::Cookies(_)))),
        ("approval", matches!(action, Action::Approval(_))),
        ("attention", matches!(action, Action::Waiting(_) | Action::Mute { .. } | Action::Ui(panel::Ui::Waiting))),
        ("files", matches!(action, Action::Look(inspect::Look::Files(_)) | Action::File(_))),
        ("search", matches!(action, Action::Look(inspect::Look::Search(_)))),
        ("git", matches!(action, Action::Git(_))),
        ("jump", matches!(action, Action::Find(jump::Find::Jump(_)))),
        ("chats", matches!(action, Action::Find(jump::Find::Chats(_)))),
        ("pick", matches!(action, Action::Report { .. })),
        ("usage", matches!(action, Action::Usage { .. })),
        ("system", matches!(action, Action::System { .. })),
        ("past", matches!(action, Action::History { .. } | Action::Forget { .. } | Action::Adopt { .. })),
        ("completion", matches!(action, Action::Commands { .. })),
        ("snapshots", matches!(action, Action::Snapshots { .. })),
        ("turns", matches!(action, Action::Show(args) if args.conversation())),
    ];
    owners.iter().filter(|(_, owned)| *owned).try_for_each(|(id, _)| plugins::require(context, id))
}
