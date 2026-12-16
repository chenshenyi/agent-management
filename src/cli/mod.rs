//! 參數解析與輸出；邏輯在 `actions/`。

use std::collections::BTreeSet;
use std::env;
use std::io::{self, Read as _};
use std::path::PathBuf;

use clap::{Parser, Subcommand};

use crate::actions::session::Launch;
use crate::actions::worktree::NewWorktree;
use crate::actions::{Context, open, run as headless, session, worktree};
use crate::gui;
use crate::model::session::{Session, State, hook};
use crate::model::workspace::tree::{self, Item};
use crate::system::problem::{Outcome, Problem};

#[derive(Debug, Parser)]
#[command(name = "agent-management", version, about = "管理 Claude Code 的 agent session 與 worktree")]
pub struct Cli {
    #[command(subcommand)]
    command: Option<Action>,
}

#[derive(Debug, Subcommand)]
enum Action {
    /// 匯入的根資料夾
    #[command(subcommand)]
    Root(Root),
    /// worktree
    #[command(subcommand)]
    Worktree(Tree),
    /// 顯示資料夾、repo、worktree 與 session 的樹
    Tree,
    /// 開新 session；有任務內容就在背景執行（沒信任過的資料夾改開終端機），沒有就開終端機
    New {
        prompt: Option<String>,
        /// 資料夾、repo 或 worktree；省略時用目前的資料夾
        #[arg(long)]
        dir: Option<PathBuf>,
        #[arg(long, default_value = "")]
        title: String,
    },
    /// 列出 session
    List,
    /// 顯示一個 session 的回報
    Show { id: String },
    /// 給既有的 session 下一段指示，在背景執行
    Send { id: String, prompt: String },
    /// 在終端機用 resume 接手
    Open {
        id: String,
        /// agent 還在跑時先停掉
        #[arg(long)]
        stop: bool,
    },
    /// 停止背景執行
    Stop { id: String },
    /// 移除 session 的紀錄（工作目錄不動）
    Rm { id: String },
    #[command(hide = true)]
    Run { id: String },
    #[command(hide = true)]
    Attach { id: String },
    #[command(hide = true)]
    Hook {
        id: String,
        #[arg(long)]
        enforce: bool,
    },
}

#[derive(Debug, Subcommand)]
enum Root {
    Add { path: PathBuf },
    Rm { path: PathBuf },
    List,
}

#[derive(Debug, Subcommand)]
enum Tree {
    /// 新增 worktree
    Add {
        repository: PathBuf,
        branch: String,
        /// 起點
        #[arg(long, default_value = "")]
        base: String,
        /// 掛在哪個 worktree 底下（可以是別的 repo 的）
        #[arg(long)]
        parent: Option<PathBuf>,
        /// 放在哪個資料夾
        #[arg(long, default_value = "")]
        location: String,
    },
    /// 改掛到另一個 worktree 底下；不帶 --under 回到自己的 repo 底下
    Parent {
        path: PathBuf,
        #[arg(long)]
        under: Option<PathBuf>,
    },
    /// 看或改 repo 的預設 worktree 位置
    Location {
        repository: PathBuf,
        directory: Option<PathBuf>,
        /// 回到 XDG 的預設
        #[arg(long, conflicts_with = "directory")]
        reset: bool,
    },
    /// 移除（沒帶 --apply 只預覽）
    Rm {
        path: PathBuf,
        #[arg(long)]
        apply: bool,
        /// 有未 commit 的改動也移除
        #[arg(long)]
        force: bool,
    },
}

fn current_directory() -> Outcome<PathBuf> {
    env::current_dir().map_err(|error| Problem::Fatal(format!("讀不到目前的資料夾：{error}")))
}

pub fn run(cli: Cli) -> Outcome {
    let context = Context::load()?;
    let Some(action) = cli.command else {
        return gui::run(context);
    };
    let find = |id: &str| context.store.find(id);
    match action {
        Action::Root(action) => root(&context, action)?,
        Action::Worktree(action) => worktrees(&context, action)?,
        Action::Tree => print_lines(&tree_lines(&context)?),
        Action::New { prompt, dir, title } => {
            let directory = dir.map_or_else(current_directory, Ok)?;
            let prompt = prompt.unwrap_or_default();
            let created = session::create(&context, &directory, &title, &prompt)?;
            print_lines(&[format!("{}  {}", created.short_id(), created.directory.display())]);
            if prompt.trim().is_empty() {
                session::view(&context, &created, "")?;
            } else {
                announce(session::dispatch(&context, &created, &prompt)?);
            }
        }
        Action::List => print_lines(&list_lines(&context)?),
        Action::Show { id } => print_lines(&show_lines(&context, &find(&id)?)?),
        Action::Send { id, prompt } => announce(session::dispatch(&context, &find(&id)?, &prompt)?),
        Action::Open { id, stop } => open::open(&context, &find(&id)?, stop)?,
        Action::Stop { id } => open::stop(&context, &find(&id)?)?,
        Action::Rm { id } => session::remove(&context, &find(&id)?)?,
        Action::Run { id } => headless::execute(&context, &id)?,
        Action::Attach { id } => open::attach(&context, &id)?,
        Action::Hook { id, enforce } => {
            let mut input = String::new();
            io::stdin()
                .read_to_string(&mut input)
                .map_err(|error| Problem::Fatal(format!("讀取 hook 輸入失敗：{error}")))?;
            if let Some(response) = hook::handle(&context.store, &id, enforce, &input)? {
                print_lines(&[response]);
            }
        }
    }
    Ok(())
}

fn announce(launch: Launch) {
    if launch == Launch::Untrusted {
        print_lines(&["這個資料夾還沒在 Claude Code 信任過，改在終端機開啟".to_owned()]);
    }
}

fn root(context: &Context, action: Root) -> Outcome {
    match action {
        Root::Add { path } => worktree::add_root(context, &path),
        Root::Rm { path } => worktree::remove_root(context, &path),
        Root::List => {
            let roots = context.workspace.load()?.roots;
            print_lines(&roots.iter().map(|path| path.display().to_string()).collect::<Vec<_>>());
            Ok(())
        }
    }
}

fn worktrees(context: &Context, action: Tree) -> Outcome {
    match action {
        Tree::Add { repository, branch, base, parent, location } => {
            let new = NewWorktree { branch: &branch, base: &base, location: &location, parent: parent.as_deref() };
            let path = worktree::add(context, &repository, new)?;
            print_lines(&[path.display().to_string()]);
        }
        Tree::Parent { path, under } => worktree::set_parent(context, &path, under.as_deref())?,
        Tree::Location { repository, directory, reset } => {
            if directory.is_some() || reset {
                worktree::set_location(context, &repository, directory.as_deref())?;
            }
            let repository = worktree::main_checkout(&repository)?;
            print_lines(&[worktree::location(context, &repository)?.display().to_string()]);
        }
        Tree::Rm { path, apply, force } => {
            let mut lines = worktree::remove(context, &path, apply, force)?;
            if !apply {
                lines.push("（預覽；加 --apply 執行）".to_owned());
            }
            print_lines(&lines);
        }
    }
    Ok(())
}

fn states(context: &Context) -> Outcome<Vec<(Session, State)>> {
    context.store.list()?.into_iter().map(|one| context.store.state(&one.id).map(|state| (one, state))).collect()
}

fn tree_lines(context: &Context) -> Outcome<Vec<String>> {
    let snapshot = worktree::snapshot(context)?;
    let workspace = context.workspace.load()?;
    let lines = tree::lines(&snapshot, &workspace, &states(context)?, &BTreeSet::new());
    let drawn = lines.into_iter().map(|line| {
        let kind = match line.item {
            Item::Folder { .. } | Item::Others => String::new(),
            Item::Repository { .. } => " [repo]".to_owned(),
            Item::Worktree { .. } => " [worktree]".to_owned(),
            Item::Session { ref id, state } => {
                format!(" [{} {}]", id.chars().take(8).collect::<String>(), state.label())
            }
        };
        let tag = if line.tag.is_empty() { String::new() } else { format!(" ({})", line.tag) };
        format!("{}{}{tag}{kind}", "  ".repeat(line.depth), line.label)
    });
    Ok(drawn.chain(snapshot.errors).collect())
}

fn list_lines(context: &Context) -> Outcome<Vec<String>> {
    Ok(states(context)?
        .into_iter()
        .map(|(one, state)| format!("{}  {}  {}", one.short_id(), state.label(), one.title))
        .collect())
}

fn show_lines(context: &Context, session: &Session) -> Outcome<Vec<String>> {
    let state = context.store.state(&session.id)?;
    let mut lines =
        vec![format!("{}  {}", session.title, state.label()), format!("工作目錄：{}", session.directory.display())];
    if let Some(delivery) = context.store.delivery(&session.id)? {
        if let Some(report) = delivery.report {
            lines.push(format!("\n{}", report.summary));
            let sections = [("改動", &report.changes), ("問題", &report.questions), ("下一步", &report.next_steps)];
            for (heading, items) in sections.into_iter().filter(|(_, items)| !items.is_empty()) {
                lines.push(format!("\n{heading}："));
                lines.extend(items.iter().map(|item| format!("- {item}")));
            }
            if !report.verification.is_empty() {
                lines.push(format!("\n驗證：{}", report.verification));
            }
        }
        lines.extend(delivery.problem.map(|problem| format!("\n{problem}")));
        lines.extend(delivery.raw);
    } else if state == State::Failed {
        lines.push(format!("\n{}", context.store.log_tail(&session.id)));
    }
    Ok(lines)
}

#[expect(clippy::print_stdout, reason = "命令列唯一的輸出處")]
fn print_lines(lines: &[String]) {
    for line in lines {
        println!("{line}");
    }
}
