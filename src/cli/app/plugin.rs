//! plugin 目錄的命令；改 tag 用 `config set plugins.tags.<id> …`。

use std::path::PathBuf;

use clap::Subcommand;
use serde_json::{Value, json};

use super::market;
use crate::actions::plugins as installer;
use crate::actions::plugins::{Consent, Kind};
use crate::actions::{Context, plugins};
use crate::cli::output::Output;
use crate::model::plugins::Entry;
use crate::model::plugins::enabled;
use crate::model::plugins::filtered;
use crate::model::plugins::matches;
use crate::model::plugins::removable;
use crate::model::plugins::size_text;
use crate::model::settings::SETTINGS;
use am_core::problem::{Outcome, Problem};

#[derive(Debug, Subcommand)]
pub enum Plugin {
    /// 列出 plugin（可依 tag 篩選、搜尋）
    List {
        #[arg(long)]
        tag: Option<String>,
        /// 名稱、說明、id 或 tag 含這段文字
        #[arg(long)]
        search: Option<String>,
        /// 只列一類：設定頁 Plugins 底下的分頁
        #[arg(long)]
        kind: Option<Kind>,
    },
    /// 一個 plugin 的說明與它的設定
    Show { id: String },
    /// 加回移除掉的 plugin（可以一次給幾個）
    Enable {
        #[arg(required = true)]
        ids: Vec<String>,
    },
    /// 移除 plugin（停用它的畫面與背景工作；可以一次給幾個）
    Disable {
        #[arg(required = true)]
        ids: Vec<String>,
    },
    /// plugin 市集
    #[command(subcommand)]
    Marketplace(market::Marketplace),
    /// 從市集安裝：`名稱@市集`
    Install {
        spec: String,
        /// 確認要安裝（會建置並執行它）
        #[arg(long)]
        yes: bool,
        /// 同意一項權限（可重複）；沒列的不給
        #[arg(long)]
        grant: Vec<String>,
        /// 同意讓 `full` 級的 plugin 不受沙箱限制（只能由人下這個指令）
        #[arg(long)]
        trust: bool,
    },
    /// 給一個裝好的 plugin 一項權限
    Grant { name: String, permission: String },
    /// 收回權限
    Revoke { name: String, permission: String },
    /// 解除安裝外部 plugin（可以一次給幾個）
    Uninstall {
        #[arg(required = true)]
        names: Vec<String>,
    },
    /// 外部 plugin 狀態列那一格的內容
    Status { name: String },
    /// 按外部 plugin 的一個動作
    Action { name: String, action: String },
    /// 外部 plugin 分頁的內容
    Tab {
        name: String,
        #[arg(long, default_value = ".")]
        dir: PathBuf,
        /// 輸入框的字
        #[arg(long)]
        input: Option<String>,
        /// 點哪一列
        #[arg(long)]
        item: Option<String>,
    },
    /// 外部 plugin 在這個 repo 卡片上顯示的字
    Card {
        name: String,
        #[arg(long, default_value = ".")]
        dir: PathBuf,
    },
}

fn value(context: &Context, entry: &Entry) -> Value {
    let plugin = entry.plugin;
    let settings: Vec<&str> = SETTINGS.iter().filter(|one| one.plugin == plugin.id).map(|one| one.key).collect();
    json!({ "id": plugin.id, "title": plugin.title, "description": plugin.description,
            "tags": entry.tags, "source_bytes": entry.bytes, "settings": settings, "sources": plugin.sources,
            "enabled": enabled(&context.config, plugin.id), "removable": removable(plugin.id) })
}

/// 內建的與市集裝的，用同一套 tag 篩選與搜尋
fn list(context: &Context, output: Output, tag: Option<&str>, search: Option<&str>, kind: Option<Kind>) {
    let tags = &context.config.plugins.tags;
    let (wanted, search) = (tag.unwrap_or_default(), search.unwrap_or_default());
    let mut found = filtered(tags, wanted, search);
    found.retain(|one| kind.is_none_or(|only| only == Kind::of_builtin(one.plugin.id)));
    let query = search.trim().to_lowercase();
    let external: Vec<installer::Installed> = installer::installed(context)
        .into_iter()
        .filter(|one| {
            let manifest = &one.manifest;
            if kind.is_some_and(|only| only != Kind::of(&manifest.contributes)) {
                return false;
            }
            let own = tags.get(&manifest.name).unwrap_or(&manifest.tags);
            matches(&[&manifest.name, &manifest.title, &manifest.description], own, wanted, &query)
        })
        .collect();
    let builtin = found.iter().map(|one| {
        let state = if enabled(&context.config, one.plugin.id) { "" } else { "（已移除）" };
        let labels = one.tags.join("、");
        format!("{}  {}（原始碼 {}）[{labels}]{state}", one.plugin.id, one.plugin.title, size_text(one.bytes))
    });
    let added = external.iter().map(|one| {
        let state = if context.config.enabled(&one.manifest.name) { "" } else { "（已停用）" };
        format!("{}@{}  {}（外部）{state}", one.manifest.name, one.marketplace, one.manifest.title)
    });
    let lines: Vec<String> = builtin.chain(added).collect();
    let values = found.iter().map(|one| value(context, one)).chain(external.iter().map(|one| json!(one))).collect();
    output.emit(&values, &lines);
}

pub fn run(context: &Context, output: Output, action: Plugin) -> Outcome {
    let tags = &context.config.plugins.tags;
    match action {
        Plugin::List { tag, search, kind } => list(context, output, tag.as_deref(), search.as_deref(), kind),
        Plugin::Show { id } => {
            let found = filtered(tags, "", "")
                .into_iter()
                .find(|one| one.plugin.id == id)
                .ok_or_else(|| Problem::Refused(format!("沒有這個 plugin：{id}")))?;
            let shown = value(context, &found);
            let settings = SETTINGS.iter().filter(|one| one.plugin == id).map(|one| format!("設定 {}", one.key));
            let lines: Vec<String> = [
                format!("{}（原始碼 {}）", found.plugin.title, size_text(found.bytes)),
                found.plugin.description.to_owned(),
                format!("tag：{}", found.tags.join("、")),
            ]
            .into_iter()
            .chain(settings)
            .collect();
            output.emit(&shown, &lines);
        }
        Plugin::Marketplace(action) => return market::marketplace(context, output, action),
        Plugin::Install { spec, yes, grant, trust } => {
            return market::install(context, output, &spec, yes, &Consent { granted: grant, trust });
        }
        Plugin::Grant { name, permission } => installer::set_grant(context, &name, &permission, true)?,
        Plugin::Revoke { name, permission } => installer::set_grant(context, &name, &permission, false)?,
        Plugin::Uninstall { names } => installer::uninstall(context, &names)?,
        Plugin::Status { name } => return market::status(context, output, &name),
        Plugin::Action { name, action } => return market::act(context, output, &name, &action),
        Plugin::Card { name, dir } => return market::card(context, output, &name, &dir),
        Plugin::Tab { name, dir, input, item } => return market::tab(context, output, &name, &dir, input, item),
        Plugin::Enable { ids } => plugins::set_enabled(context, &ids, true)?,
        Plugin::Disable { ids } => plugins::set_enabled(context, &ids, false)?,
    }
    Ok(())
}
