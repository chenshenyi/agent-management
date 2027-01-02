//! 通知匣的命令，跟右側欄的通知匣分頁同一份資料。不分 repo，在哪裡執行都一樣。

use clap::Subcommand;
use serde_json::{Value, json};

use crate::actions::Context;
use crate::actions::remote::inbox;
use crate::cli::output::Output;
use am_core::problem::{Outcome, Problem};
use am_core::trn;
use am_forge::inbox::Notice;

#[derive(Debug, Subcommand)]
pub enum Inbox {
    /// Unread notifications on GitHub and pending to-dos on GitLab, newest first
    List,
    /// Mark notifications as read on the website (to-dos on GitLab are marked as done)
    Read {
        /// IDs from `list`, for example `github.com:123`
        #[arg(required = true, value_name = "ID")]
        ids: Vec<String>,
    },
}

fn value(one: &Notice) -> Value {
    json!({
        "id": one.code(),
        "repository": format!("{}/{}", one.host, one.place).trim_end_matches('/'),
        "kind": one.kind,
        "reference": one.reference,
        "title": one.title,
        "url": one.url,
        "reason": one.reason,
        "at": one.at,
    })
}

fn line(one: &Notice) -> String {
    let parts = [&one.code(), &one.place, &one.reference, &one.title, one.why(), &one.url];
    parts.into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join("  ")
}

pub fn run(context: &Context, output: Output, action: Inbox) -> Outcome {
    match action {
        Inbox::List => {
            let (found, problems) = inbox::everything(context)?;
            let lines: Vec<String> = found.iter().map(line).collect();
            output.emit(&Value::Array(found.iter().map(value).collect()), &lines);
            // 有一台問不到時其他的照樣列出來
            if problems.is_empty() { Ok(()) } else { Err(Problem::Fatal(problems.join("\n"))) }
        }
        Inbox::Read { ids } => {
            inbox::read(context, &ids)?;
            let told =
                trn!(count = ids.len(), "Marked {count} notification as read" | "Marked {count} notifications as read");
            output.emit(&json!({ "message": told }), &[told]);
            Ok(())
        }
    }
}
