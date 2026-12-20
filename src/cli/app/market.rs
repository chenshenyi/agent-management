//! 市集與外部 plugin 的命令。

use am_git::changes;
use std::fs;
use std::iter;
use std::path::Path;
use std::slice;

use clap::Subcommand;
use serde_json::{Value, json};

use crate::actions::Context;
use crate::actions::plugins::{self as market, self as plugins, Consent};
use crate::cli::output::Output;
use am_core::problem::{Outcome, Problem};
use am_market::sandbox;
use am_plugin::{Query, Response, Target};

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

/// 沒帶 `--yes` 只顯示要裝什麼，不建置也不執行。權限預設都不給，`--grant` 逐項同意
pub fn install(context: &Context, output: Output, spec: &str, yes: bool, consent: &Consent) -> Outcome {
    let preview = market::preview(context, spec)?;
    let manifest = &preview.installed.manifest;
    let permissions: Vec<String> = manifest
        .permissions
        .iter()
        .map(|one| {
            let state = if consent.granted.contains(one) { "同意" } else { "不給" };
            format!("權限 {one}（{state}）：{}", sandbox::describe(one).unwrap_or_default())
        })
        .collect();
    if !yes {
        let also = plugins::required(context, &preview)?;
        let also = also.iter().map(|one| format!("一起安裝（資料檔）：{}", one.installed.manifest.name));
        let lines: Vec<String> = preview.lines().into_iter().chain(also).chain(permissions).collect();
        output.emit(&json!(preview.installed), &lines);
        let hint = "看過上面的來源與 commit 後，加 `--yes` 安裝；要給的權限各加一個 `--grant <權限>`";
        return Err(Problem::Refused(hint.to_owned()));
    }
    market::install(context, &preview, consent)?;
    let lines: Vec<String> = iter::once(format!("已安裝 {}", manifest.name)).chain(permissions).collect();
    output.emit(&json!(preview.installed), &lines);
    Ok(())
}

fn answer(context: &Context, name: &str, method: &str, query: &Query) -> Outcome<Response> {
    let plugin = market::by_name(context).remove(name).ok_or_else(|| Problem::Refused(format!("沒有裝 {name}")))?;
    plugins::require(context, name)?;
    market::ask(context, &plugin, method, query).map_err(Problem::Fatal)
}

/// 狀態列那一格現在的內容
pub fn status(context: &Context, output: Output, name: &str) -> Outcome {
    let found = answer(context, name, "statusbar", &Query::default())?;
    let lines: Vec<String> = iter::once(found.text.clone())
        .chain(found.lines.iter().cloned())
        .chain(found.actions.iter().map(|one| format!("動作 {}：{}", one.id, one.title)))
        .collect();
    output.emit(&json!(found), &lines);
    Ok(())
}

pub fn act(context: &Context, output: Output, name: &str, action: &str) -> Outcome {
    let found = answer(context, name, "action", &Query { action: Some(action.to_owned()), ..Query::default() })?;
    output.emit(&json!(found), slice::from_ref(&found.message));
    Ok(())
}

/// 側欄卡片上的字
pub fn card(context: &Context, output: Output, name: &str, directory: &Path) -> Outcome {
    let top = am_git::toplevel(directory).ok_or_else(|| Problem::Refused("這裡不是 git repo".to_owned()))?;
    let branch = changes::branch(&top);
    let target = Target { path: top.display().to_string(), branch };
    let found = answer(context, name, "card", &Query { targets: vec![target], ..Query::default() })?;
    let lines: Vec<String> = found.chips.iter().map(|one| one.text.clone()).collect();
    output.emit(&json!(found), &lines);
    Ok(())
}

pub fn tab(
    context: &Context,
    output: Output,
    name: &str,
    directory: &Path,
    input: Option<String>,
    item: Option<String>,
) -> Outcome {
    let directory = fs::canonicalize(directory).map_err(|error| Problem::io("開啟", directory, &error))?;
    let query = Query { directory: Some(directory), input, item, ..Query::default() };
    let found = answer(context, name, "tab", &query)?;
    let lines: Vec<String> = found
        .rows
        .iter()
        .map(|row| {
            format!(
                "{}{}  {}",
                "  ".repeat(usize::try_from(row.depth.min(20)).unwrap_or_default()),
                row.text,
                row.detail
            )
        })
        .collect();
    output.emit(&json!(found), &lines);
    Ok(())
}
