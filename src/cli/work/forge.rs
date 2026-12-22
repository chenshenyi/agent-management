//! `forge`：MR 與 issue 總覽，跟右側欄「MR」分頁查同一份資料。

use std::env;
use std::iter;
use std::path::PathBuf;
use std::slice;

use serde_json::json;

use crate::actions::Context;
use crate::actions::inspect::{self, Target};
use crate::actions::plugins::hosts;
use crate::cli::output::Output;
use am_core::problem::{Outcome, Problem};
use am_forge::board::{self, Board, Entry};
use am_git::changes;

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

pub fn run(context: &Context, output: Output, dir: Option<PathBuf>, open: Option<&str>) -> Outcome {
    let current = || env::current_dir().map_err(|error| Problem::Fatal(format!("讀不到目前的資料夾：{error}")));
    let target = Target::open(&dir.map_or_else(current, Ok)?)?;
    let top = target.top.ok_or_else(|| Problem::Refused("這裡不是 git repo".to_owned()))?;
    let found = board::fetch(&top, &changes::branch(&top), hosts(&context.config)).map_err(Problem::Refused)?;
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
