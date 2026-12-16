//! 參數解析與輸出；邏輯在 `actions/`。

use std::env;
use std::io::{self, Read as _};
use std::path::PathBuf;

use clap::{Parser, Subcommand};

use crate::actions::{Context, create, open, remove, run as headless};
use crate::gui;
use crate::session::{Session, State, hook};
use crate::system::problem::{Outcome, Problem};

#[derive(Debug, Parser)]
#[command(name = "agent-management", version, about = "管理 Claude Code 的 agent session")]
pub struct Cli {
    #[command(subcommand)]
    command: Option<Action>,
}

#[derive(Debug, Subcommand)]
enum Action {
    /// 開新 session：建立 worktree，在背景無頭執行
    New {
        /// 任務內容
        prompt: String,
        /// repo 裡的任一資料夾；省略時用目前的資料夾
        #[arg(long)]
        repo: Option<PathBuf>,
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
    /// 移除 session 與它的 worktree（沒帶 --apply 只預覽）
    Rm {
        id: String,
        #[arg(long)]
        apply: bool,
        /// worktree 有未 commit 的改動也移除
        #[arg(long)]
        force: bool,
    },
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

pub fn run(cli: Cli) -> Outcome {
    let context = Context::load()?;
    let Some(action) = cli.command else {
        return gui::run(context);
    };
    let find = |id: &str| context.store.find(id);
    match action {
        Action::New { prompt, repo, title } => {
            let directory = match repo {
                Some(directory) => directory,
                None => env::current_dir().map_err(|error| Problem::Fatal(format!("讀不到目前的資料夾：{error}")))?,
            };
            let session = create::create(&context, &directory, &title, &prompt)?;
            print_lines(&[format!("{}  {}", session.short_id(), session.worktree.display())]);
        }
        Action::List => print_lines(&list_lines(&context)?),
        Action::Show { id } => print_lines(&show_lines(&context, &find(&id)?)?),
        Action::Send { id, prompt } => headless::start(&context, &find(&id)?, &prompt)?,
        Action::Open { id, stop } => open::open(&context, &find(&id)?, stop)?,
        Action::Stop { id } => open::stop(&context, &find(&id)?)?,
        Action::Rm { id, apply, force } => {
            let mut lines = remove::remove(&context, &find(&id)?, apply, force)?;
            if !apply {
                lines.push("（預覽；加 --apply 執行）".to_owned());
            }
            print_lines(&lines);
        }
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

fn list_lines(context: &Context) -> Outcome<Vec<String>> {
    context
        .store
        .list()?
        .iter()
        .map(|session| {
            let state = context.store.state(&session.id)?;
            Ok(format!("{}  {}  {}", session.short_id(), state.label(), session.title))
        })
        .collect()
}

fn show_lines(context: &Context, session: &Session) -> Outcome<Vec<String>> {
    let mut lines = vec![
        format!("{}  {}", session.title, context.store.state(&session.id)?.label()),
        format!("分支：{}", session.branch),
        format!("worktree：{}", session.worktree.display()),
    ];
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
    } else if context.store.state(&session.id)? == State::Failed {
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
