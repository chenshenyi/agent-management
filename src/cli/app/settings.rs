//! 設定與位置的命令。

use std::fs;
use std::path::Path;
use std::slice;

use clap::Subcommand;
use serde_json::{Value, json};

use crate::actions::Context;
use crate::actions::config::{self as actions, Folder};
use crate::cli::output::Output;
use crate::model::layers::Resolved;
use crate::model::settings::{FILES_PREFIX, Kind, SETTINGS, TAGS_PREFIX, change, values};
use crate::system::config::{Change, Config as Settings, apply};
use am_core::problem::{Outcome, Problem};

#[derive(Debug, Subcommand)]
pub enum Config {
    /// 列出全部設定與目前的值
    List,
    /// 逐層表：每個設定在全域與各層父層資料夾疊上去之後的值（`*` 是那一層自己設的）；`--dir` 是最內層
    Table,
    Get {
        key: String,
    },
    /// 改一個設定；清單類的每個值是一項
    Set {
        key: String,
        #[arg(required = true, num_args = 1.., allow_hyphen_values = true, trailing_var_arg = true)]
        values: Vec<String>,
    },
    /// 回到預設值（帶 `--dir` 時是回到繼承）
    Unset {
        key: String,
    },
    /// 讓 `--dir` 的資料夾設定檔生效（不是本程式寫的要先看過）
    Trust {
        /// 確認信任
        #[arg(long)]
        yes: bool,
    },
}

fn entry(config: &Settings, key: &str) -> Value {
    let found = SETTINGS.iter().find(|one| one.key == key);
    let other = if key.starts_with(TAGS_PREFIX) { Kind::List } else { Kind::App };
    let kind = found.map_or(other, |one| one.kind);
    let choices: &[&str] = match kind {
        Kind::Choice(choices) | Kind::Suggestions(choices) => choices,
        Kind::Text | Kind::List | Kind::App | Kind::Multiline => &[],
    };
    json!({
        "key": key,
        "value": values(config, key),
        "default": values(&Settings::default(), key),
        "list": kind == Kind::List,
        "choices": choices,
        "label": found.map_or("", |one| one.label),
        "help": found.map_or("", |one| one.help),
    })
}

/// 這個鍵的值從哪裡來：`預設`、`全域` 或資料夾
fn source(found: &Resolved, key: &str) -> String {
    found.origins.get(key).map_or_else(
        || if found.global.iter().any(|one| one == key) { "全域" } else { "預設" }.to_owned(),
        |directory| directory.display().to_string(),
    )
}

fn list(context: &Context, output: Output, directory: Option<&Path>) -> Outcome {
    let found = actions::resolved(context, directory)?;
    let config = &found.config;
    let files = config.open.files.keys().map(|extension| format!("{FILES_PREFIX}{extension}"));
    let tags = config.plugins.tags.keys().map(|id| format!("{TAGS_PREFIX}{id}"));
    let keys: Vec<String> = SETTINGS.iter().map(|one| one.key.to_owned()).chain(files).chain(tags).collect();
    let value = keys.iter().map(|key| sourced(&found, key)).collect();
    let lines: Vec<String> = keys
        .iter()
        .map(|key| format!("{key} = {}（{}）", values(config, key).join(" "), source(&found, key)))
        .chain(found.problems.iter().cloned())
        .collect();
    output.emit(&Value::Array(value), &lines);
    Ok(())
}

/// 欄的名稱：全域，或資料夾的完整路徑
fn column(directory: Option<&Path>) -> String {
    directory.map_or_else(|| "全域".to_owned(), |one| one.display().to_string())
}

fn table(context: &Context, output: Output, directory: Option<&Path>) -> Outcome {
    let grid = actions::table(context, directory)?;
    let columns: Vec<String> = grid.columns.iter().map(|one| column(one.as_deref())).collect();
    let rows = grid.rows.iter().map(|(key, cells)| {
        let label = SETTINGS.iter().find(|one| one.key == key).map_or("", |one| one.label);
        let cells: Vec<Value> = cells.iter().map(|cell| json!({ "values": cell.values, "own": cell.own })).collect();
        json!({ "key": key, "label": label, "cells": cells })
    });
    let mut lines = vec![format!("欄（由外到內）：{}", columns.join(" → "))];
    lines.extend(grid.rows.iter().map(|(key, cells)| {
        let shown: Vec<String> = cells
            .iter()
            .map(|cell| format!("{}{}", cell.values.join(" ").replace('\n', " "), if cell.own { "*" } else { "" }))
            .collect();
        format!("{key}: {}", shown.join(" | "))
    }));
    output.emit(&json!({ "columns": columns, "rows": rows.collect::<Vec<_>>() }), &lines);
    Ok(())
}

fn sourced(found: &Resolved, key: &str) -> Value {
    let mut value = entry(&found.config, key);
    if let Some(object) = value.as_object_mut() {
        object.insert("source".to_owned(), Value::String(source(found, key)));
    }
    value
}

/// 寫全域設定檔，或某個資料夾的
fn write(context: &Context, directory: Option<&Path>, change: Change) -> Outcome {
    match directory {
        Some(directory) => actions::set(context, directory, &[change]),
        None => apply(&context.local.config_file(), &[change]),
    }
}

fn trust(context: &Context, output: Output, directory: Option<&Path>, yes: bool) -> Outcome {
    let directory = directory.ok_or_else(|| Problem::Refused("要帶 `--dir`".to_owned()))?;
    let canonical = fs::canonicalize(directory).map_err(|error| Problem::io("開啟", directory, &error))?;
    let Folder::Untrusted(shown) = actions::folder(context, &canonical) else {
        return Err(Problem::Refused("這個資料夾沒有待信任的設定檔".to_owned()));
    };
    output.emit(&json!({ "content": shown }), slice::from_ref(&shown));
    if !yes {
        return Err(Problem::Refused("看過上面的內容後，加 `--yes` 才會生效".to_owned()));
    }
    actions::trust(context, &canonical, &shown)
}

pub fn config(context: &Context, output: Output, action: Config, directory: Option<&Path>) -> Outcome {
    match action {
        Config::List => return list(context, output, directory),
        Config::Table => return table(context, output, directory),
        Config::Get { key } => {
            change(&key, None).map_err(Problem::Refused)?;
            let found = actions::resolved(context, directory)?;
            output.emit(&sourced(&found, &key), &values(&found.config, &key));
        }
        Config::Set { key, values } => {
            // 值可以用 `-` 開頭，寫在後面的 `--dir` 會被當成值
            if values.iter().any(|one| one == "--dir") {
                return Err(Problem::Refused("`--dir` 要寫在 `set` 前面：`config --dir <資料夾> set …`".to_owned()));
            }
            write(context, directory, change(&key, Some(values)).map_err(Problem::Refused)?)?;
        }
        Config::Unset { key } => write(context, directory, change(&key, None).map_err(Problem::Refused)?)?,
        Config::Trust { yes } => return trust(context, output, directory, yes),
    }
    Ok(())
}

#[expect(clippy::unnecessary_wraps, reason = "跟其他命令同一個型別，分派表才能一行一個")]
pub fn paths(context: &Context, output: Output) -> Outcome {
    let listing = context.local.listing();
    let value = listing.iter().map(|(name, path)| ((*name).to_owned(), json!(path))).collect();
    let lines: Vec<String> = listing.iter().map(|(name, path)| format!("{name}: {}", path.display())).collect();
    output.emit(&Value::Object(value), &lines);
    Ok(())
}
