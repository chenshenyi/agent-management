//! `usage` 命令。

use jiff::Timestamp;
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
    let refreshed = usage::refresh_quota(context);
    let report = usage::report(context, &mut Scanner::default(), days);
    let mut lines = vec![line("今天", report.today), line(&format!("最近 {} 天", report.days.len()), report.total)];
    if let Err(usage::QuotaError { reason, .. }) = &refreshed {
        lines.push(format!("額度查詢失敗：{reason}"));
    }
    if let Some(quota) = &report.quota {
        lines.push(format!("\n額度（{} 更新）", usage::stamp(quota.updated_at)));
        let now = Timestamp::now().as_second();
        for one in &quota.limits {
            lines.push(format!("{}  已用 {:.0}%  {}", one.label(), one.percent, usage::countdown(one, now)));
            let period = usage::period(one, now);
            if !period.is_empty() {
                lines.push(format!("  {period}"));
            }
        }
        lines.extend(quota.limits.iter().map(|one| line(&format!("{}本機", one.label()), one.tokens)));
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
