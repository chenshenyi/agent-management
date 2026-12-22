//! `github` 與 `gitlab`：各自的 MR 與 issue，跟右側欄的分頁、側欄卡片查同一份資料。

use std::env;
use std::iter;
use std::path::PathBuf;
use std::slice;

use clap::Subcommand;
use serde_json::json;

use crate::actions::Context;
use crate::actions::inspect::{self, Target};
use crate::actions::plugins;
use crate::cli::output::Output;
use am_core::problem::{Outcome, Problem};
use am_forge::Forge;
use am_forge::board::{self, Board, Entry};
use am_git::changes;

#[derive(Debug, Subcommand)]
pub enum Host {
    /// MR 與 issue 總覽（右側欄的分頁）：目前分支的 MR、開啟中的 MR 與 issue
    Board {
        #[arg(long)]
        dir: Option<PathBuf>,
        /// 用瀏覽器打開這一筆（`#12`、`!12`）
        #[arg(long)]
        open: Option<String>,
    },
    /// 目前分支最近的 MR（側欄卡片）
    Mr {
        #[arg(long)]
        dir: Option<PathBuf>,
    },
}

fn entries(board: &Board) -> impl Iterator<Item = &Entry> {
    let current = board.current.iter().flat_map(|one| iter::once(&one.request).chain(&one.closes));
    current.chain(&board.requests).chain(&board.issues)
}

fn line(entry: &Entry) -> String {
    format!("  {} {}  {}  {}", entry.reference, entry.title, entry.note, entry.url)
}

fn lines(board: &Board) -> Vec<String> {
    let mut found = vec![format!("目前分支 {}", board.branch)];
    if let Some(current) = &board.current {
        found.push(line(&current.request));
        found.extend(current.facts.iter().map(|one| format!("    {}", one.text)));
        found.extend(current.closes.iter().map(|one| format!("    會關掉 {} {}", one.reference, one.title)));
    } else {
        found.push("  沒有 MR".to_owned());
    }
    found.push("開啟中的 MR".to_owned());
    found.extend(board.requests.iter().map(line));
    found.push("開啟中的 issue".to_owned());
    found.extend(board.issues.iter().map(line));
    found.extend(board.problems.iter().cloned());
    found
}

/// 所在 repo 的最上層與目前分支
fn place(dir: Option<PathBuf>) -> Outcome<(PathBuf, String)> {
    let current = || env::current_dir().map_err(|error| Problem::Fatal(format!("讀不到目前的資料夾：{error}")));
    let target = Target::open(&dir.map_or_else(current, Ok)?)?;
    let top = target.top.ok_or_else(|| Problem::Refused("這裡不是 git repo".to_owned()))?;
    let branch = changes::branch(&top);
    Ok((top, branch))
}

pub fn run(context: &Context, output: Output, forge: Forge, action: Host) -> Outcome {
    plugins::require(
        context,
        match forge {
            Forge::GitHub => "github",
            Forge::GitLab => "gitlab",
        },
    )?;
    match action {
        Host::Board { dir, open } => overview(output, forge, dir, open.as_deref()),
        Host::Mr { dir } => merge_request(output, forge, dir),
    }
}

fn overview(output: Output, forge: Forge, dir: Option<PathBuf>, open: Option<&str>) -> Outcome {
    let (top, branch) = place(dir)?;
    let found = board::fetch(&top, &branch, forge).map_err(Problem::Refused)?;
    if let Some(reference) = open {
        let entry = entries(&found)
            .find(|one| one.reference == reference)
            .ok_or_else(|| Problem::Refused(format!("清單裡沒有 {reference}")))?;
        inspect::open_url(&entry.url)?;
        output.emit(&json!({ "url": entry.url }), slice::from_ref(&entry.url));
        return Ok(());
    }
    output.emit(&json!(found), &lines(&found));
    Ok(())
}

fn merge_request(output: Output, forge: Forge, dir: Option<PathBuf>) -> Outcome {
    let (top, branch) = place(dir)?;
    let found = am_forge::lookup(&top, &branch, forge);
    let value = found.as_ref().map_or_else(
        || json!({ "branch": branch, "mr": null }),
        |one| json!({ "branch": branch, "mr": { "number": one.number, "state": one.state.name(), "url": one.url } }),
    );
    let line = found.map_or_else(
        || format!("{branch}：沒有 {} 的 MR（或沒安裝、沒登入查詢工具）", forge.name()),
        |one| format!("{branch}：{} {} {}", one.reference(), one.state.label(), one.url),
    );
    output.emit(&value, &[line]);
    Ok(())
}
