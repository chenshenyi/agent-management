//! `usage` 命令。

use serde_json::json;

use crate::actions::{Context, usage};
use crate::cli::output::Output;
use crate::model::usage::{Scanner, Share, Tokens, compact};
use crate::system::problem::{Outcome, Problem};

fn line(name: &str, tokens: Tokens) -> String {
    format!(
        "{name}  輸出 {} · 輸入 {} · 快取寫入 {} · 快取讀取 {}",
        compact(tokens.output),
        compact(tokens.input),
        compact(tokens.cache_write),
        compact(tokens.cache_read)
    )
}

pub fn show(context: &Context, output: Output, days: u16) -> Outcome {
    if days == 0 {
        return Err(Problem::Refused("天數至少是 1".to_owned()));
    }
    let report = usage::report(context, &mut Scanner::default(), days);
    let mut lines = vec![line("今天", report.today), line(&format!("最近 {} 天", report.days.len()), report.total)];
    let quota = usage::quota(&report);
    if !quota.is_empty() {
        lines.push(format!("額度  {quota}"));
    }
    let mut section = |title: &str, shares: &[Share]| {
        lines.push(format!("\n{title}"));
        lines.extend(shares.iter().map(|one| line(&one.name, one.tokens)));
    };
    section("每天", &report.days);
    section("模型", &report.models);
    section("資料夾", &report.projects);
    output.emit(&json!(report), &lines);
    Ok(())
}
