//! 市集與外部 plugin 的命令。

use std::iter;
use std::path::Path;
use std::slice;

use clap::Subcommand;
use serde_json::{Value, json};

use crate::actions::{Context, market, plugins};
use crate::cli::output::Output;
use crate::model::plugins::external::{Response, Target};
use crate::system::git;
use crate::system::problem::{Outcome, Problem};

#[derive(Debug, Subcommand)]
pub enum Marketplace {
    /// 加入市集：`擁有者/repo`、git 網址或本機的 repo
    Add { source: String },
    /// 列出市集與裡面的 plugin
    List,
    /// 抓市集最新的內容
    Update { name: String },
    /// 移除市集（裝好的 plugin 不動）
    Remove { name: String },
}

pub fn marketplace(context: &Context, output: Output, action: Marketplace) -> Outcome {
    match action {
        Marketplace::Add { source } => {
            let name = market::add(context, &source)?;
            output.emit(&json!({ "name": name }), &[format!("已加入市集 {name}")]);
        }
        Marketplace::List => {
            let mut values = Vec::new();
            let mut lines = Vec::new();
            for known in market::marketplaces(context)? {
                let plugins = market::listed(context, &known.name)?;
                lines.push(format!("{}  {}", known.name, known.url));
                lines.extend(plugins.iter().map(|one| format!("  {}@{}  {}", one.name, known.name, one.description)));
                values.push(json!({ "name": known.name, "url": known.url, "plugins": plugins }));
            }
            output.emit(&Value::Array(values), &lines);
        }
        Marketplace::Update { name } => market::refresh(context, &name)?,
        Marketplace::Remove { name } => market::remove(context, &name)?,
    }
    Ok(())
}

/// 沒帶 `--yes` 只顯示要裝什麼，不建置也不執行
pub fn install(context: &Context, output: Output, spec: &str, yes: bool) -> Outcome {
    let preview = market::preview(context, spec)?;
    if !yes {
        output.emit(&json!(preview.installed), &preview.lines());
        return Err(Problem::Refused("看過上面的來源與 commit 後，加 `--yes` 才會安裝".to_owned()));
    }
    market::install(context, &preview)?;
    output.emit(&json!(preview.installed), &[format!("已安裝 {}", preview.installed.manifest.name)]);
    Ok(())
}

fn answer(context: &Context, name: &str, method: &str, action: Option<&str>, targets: &[Target]) -> Outcome<Response> {
    let plugin = market::by_name(context).remove(name).ok_or_else(|| Problem::Refused(format!("沒有裝 {name}")))?;
    plugins::require(context, name)?;
    market::ask(context, &plugin, method, action, targets).map_err(Problem::Fatal)
}

/// 狀態列那一格現在的內容
pub fn status(context: &Context, output: Output, name: &str) -> Outcome {
    let found = answer(context, name, "statusbar", None, &[])?;
    let lines: Vec<String> = iter::once(found.text.clone())
        .chain(found.lines.iter().cloned())
        .chain(found.actions.iter().map(|one| format!("動作 {}：{}", one.id, one.title)))
        .collect();
    output.emit(&json!(found), &lines);
    Ok(())
}

pub fn act(context: &Context, output: Output, name: &str, action: &str) -> Outcome {
    let found = answer(context, name, "action", Some(action), &[])?;
    output.emit(&json!(found), slice::from_ref(&found.message));
    Ok(())
}

/// 側欄卡片上的字
pub fn card(context: &Context, output: Output, name: &str, directory: &Path) -> Outcome {
    let top = git::toplevel(directory).ok_or_else(|| Problem::Refused("這裡不是 git repo".to_owned()))?;
    let branch = git::changes::branch(&top);
    let target = Target { path: top.display().to_string(), branch };
    let found = answer(context, name, "card", None, &[target])?;
    let lines: Vec<String> = found.chips.iter().map(|one| one.text.clone()).collect();
    output.emit(&json!(found), &lines);
    Ok(())
}
