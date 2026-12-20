//! plugin 目錄的命令；改 tag 用 `config set plugins.tags.<id> …`。

use clap::Subcommand;
use serde_json::{Value, json};

use crate::actions::{Context, plugins};
use crate::cli::output::Output;
use crate::model::plugins::{Entry, filtered, removable};
use crate::model::settings::SETTINGS;
use crate::system::problem::{Outcome, Problem};

#[derive(Debug, Subcommand)]
pub enum Plugin {
    /// 列出 plugin（可依 tag 篩選、搜尋）
    List {
        #[arg(long)]
        tag: Option<String>,
        /// 名稱、說明、id 或 tag 含這段文字
        #[arg(long)]
        search: Option<String>,
    },
    /// 一個 plugin 的說明與它的設定
    Show { id: String },
    /// 加回移除掉的 plugin
    Enable { id: String },
    /// 移除 plugin（停用它的畫面與背景工作）
    Disable { id: String },
}

fn value(context: &Context, entry: &Entry) -> Value {
    let plugin = entry.plugin;
    let settings: Vec<&str> = SETTINGS.iter().filter(|one| one.plugin == plugin.id).map(|one| one.key).collect();
    json!({ "id": plugin.id, "title": plugin.title, "description": plugin.description,
            "tags": entry.tags, "lines": entry.lines, "settings": settings, "sources": plugin.sources,
            "enabled": context.config.enabled(plugin.id), "removable": removable(plugin.id) })
}

pub fn run(context: &Context, output: Output, action: Plugin) -> Outcome {
    let tags = &context.config.plugins.tags;
    match action {
        Plugin::List { tag, search } => {
            let found = filtered(tags, tag.as_deref().unwrap_or_default(), search.as_deref().unwrap_or_default());
            let lines: Vec<String> = found
                .iter()
                .map(|one| {
                    let state = if context.config.enabled(one.plugin.id) { "" } else { "（已移除）" };
                    let labels = one.tags.join("、");
                    format!("{}  {}（{} 行）[{labels}]{state}", one.plugin.id, one.plugin.title, one.lines)
                })
                .collect();
            output.emit(&found.iter().map(|one| value(context, one)).collect(), &lines);
        }
        Plugin::Show { id } => {
            let found = filtered(tags, "", "")
                .into_iter()
                .find(|one| one.plugin.id == id)
                .ok_or_else(|| Problem::Refused(format!("沒有這個 plugin：{id}")))?;
            let shown = value(context, &found);
            let settings = SETTINGS.iter().filter(|one| one.plugin == id).map(|one| format!("設定 {}", one.key));
            let lines: Vec<String> = [
                format!("{}（{} 行）", found.plugin.title, found.lines),
                found.plugin.description.to_owned(),
                format!("tag：{}", found.tags.join("、")),
            ]
            .into_iter()
            .chain(settings)
            .collect();
            output.emit(&shown, &lines);
        }
        Plugin::Enable { id } => plugins::set_enabled(context, &id, true)?,
        Plugin::Disable { id } => plugins::set_enabled(context, &id, false)?,
    }
    Ok(())
}
