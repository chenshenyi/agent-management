//! `usage` 命令。

use jiff::Timestamp;
use serde_json::json;

use crate::actions::{Context, usage};
use crate::cli::output::Output;
use crate::system::clock;
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::{trf, trn};
use am_usage::{Scanner, Share, Tokens, compact};

fn line(name: &str, tokens: Tokens) -> String {
    trf!(
        "{name}  output {output} · input {input} · cache write {cache_write} · cache read {cache_read}",
        name,
        output = compact(tokens.output),
        input = compact(tokens.input),
        cache_write = compact(tokens.cache_write),
        cache_read = compact(tokens.cache_read)
    )
}

pub fn show(context: &Context, output: Output, days: u16) -> Outcome {
    if days == 0 {
        return Err(Problem::Refused(tr("The number of days has to be at least 1").to_owned()));
    }
    let refreshed = usage::refresh_quota(context);
    let report = usage::report(context, &mut Scanner::default(), days);
    let mut lines = vec![
        line(tr("Today"), report.today),
        line(&trn!(days = report.days.len(), "Last {days} day" | "Last {days} days"), report.total),
    ];
    if let Err(usage::QuotaError { reason, .. }) = &refreshed {
        lines.push(trf!("Could not query the quota: {reason}", reason));
    }
    if let Some(quota) = &report.quota {
        lines.push(trf!("\nQuota (updated {updated_at})", updated_at = clock::stamp(quota.updated_at)));
        let now = Timestamp::now().as_second();
        for one in &quota.limits {
            lines.push(trf!(
                "{label}  {percent}% used  {now}",
                label = one.label(),
                percent = format!("{:.0}", one.percent),
                now = usage::countdown(one, now)
            ));
            let period = usage::period(one, now);
            if !period.is_empty() {
                lines.push(format!("  {period}"));
            }
        }
        lines.extend(
            quota.limits.iter().map(|one| line(&trf!("{label} on this computer", label = one.label()), one.tokens)),
        );
    }
    let mut section = |title: &str, shares: &[Share]| {
        lines.push(format!("\n{title}"));
        lines.extend(shares.iter().map(|one| line(&one.name, one.tokens)));
    };
    section(tr("By day"), &report.days);
    section(tr("Models"), &report.models);
    section(tr("Folders"), &report.projects);
    output.emit(&json!(report), &lines);
    Ok(())
}
