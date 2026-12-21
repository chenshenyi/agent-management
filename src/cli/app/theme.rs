//! `theme` 命令：看有哪些主題、換一個。

use std::collections::BTreeMap;

use clap::Subcommand;
use serde_json::json;

use crate::actions::Context;
use crate::actions::theme;
use crate::cli::output::Output;
use am_core::problem::Outcome;
use am_core::problem::Problem;
use am_theme::{Rgba, TOKENS};

#[derive(Debug, Subcommand)]
pub enum Theme {
    /// 列出主題（預設的與裝好的主題 plugin），標出現在用的
    List,
    /// 換主題；開著的視窗會跟著換
    Use { name: String },
    /// 一個主題的全部顏色（深色與淺色）
    Show { name: Option<String> },
}

pub fn run(context: &Context, output: Output, action: Theme) -> Outcome {
    match action {
        Theme::List => {
            let current = theme::chosen(context);
            let all = theme::list(context);
            let lines: Vec<String> = all
                .iter()
                .map(|one| format!("{}{}  {}", if one.name == current { "* " } else { "  " }, one.name, one.title))
                .collect();
            let value: Vec<_> = all
                .iter()
                .map(|one| json!({ "name": one.name, "title": one.title, "current": one.name == current }))
                .collect();
            output.emit(&json!(value), &lines);
        }
        Theme::Use { name } => theme::set(context, &name)?,
        Theme::Show { name } => {
            let wanted = name.unwrap_or_else(|| theme::chosen(context));
            let all = theme::list(context);
            let found = all
                .iter()
                .find(|one| one.name == wanted)
                .ok_or_else(|| Problem::Refused(format!("沒有主題 {wanted}（`theme list` 列出全部）")))?;
            let hex = |color: &Rgba| format!("#{:02x}{:02x}{:02x}{:02x}", color[0], color[1], color[2], color[3]);
            let lines: Vec<String> = TOKENS
                .iter()
                .map(|token| {
                    let pair = |mode: &BTreeMap<String, Rgba>| mode.get(*token).map_or_default(hex);
                    format!("{token:<18} {}  {}", pair(&found.theme.dark), pair(&found.theme.light))
                })
                .collect();
            output.emit(&json!({ "name": found.name, "dark": found.theme.dark, "light": found.theme.light }), &lines);
        }
    }
    Ok(())
}
