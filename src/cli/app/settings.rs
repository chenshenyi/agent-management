//! 設定與位置的命令。

use std::fs;
use std::path::Path;
use std::slice;

use clap::Subcommand;
use serde_json::{Value, json};

use crate::actions::config::{self as actions, Folder};
use crate::actions::look::{self, shortcuts::To};
use crate::actions::{Context, refuse_agents};
use crate::cli::output::Output;
use crate::model::layers::Resolved;
use crate::model::settings::{FILES_PREFIX, Kind, SETTINGS, change, values};
use crate::model::shortcuts::bindings::{Bindings, PREFIX, default_label};
use crate::model::shortcuts::key::Key;
use crate::model::shortcuts::places;
use crate::system::config::{Change, Config as Settings};
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::trf;

#[derive(Debug, Subcommand)]
pub enum Config {
    /// List all settings and their current values
    List,
    /// Table by layer: every setting after stacking global and each parent folder (`*` marks a value set by that layer); `--dir` is the innermost layer
    Table,
    /// Search the settings page: pages, settings and extensions whose name, description or key has every word
    Search {
        #[arg(required = true, num_args = 1..)]
        words: Vec<String>,
    },
    /// List the settings that this version does not recognize and skips (a typo, or written by another version)
    Unknown,
    Get {
        key: String,
    },
    /// Change a setting; for lists, every value is one item
    Set {
        key: String,
        #[arg(required = true, num_args = 1.., allow_hyphen_values = true, trailing_var_arg = true)]
        values: Vec<String>,
    },
    /// Go back to the default (with `--dir`, go back to inheriting)
    Unset {
        key: String,
    },
    /// Let the settings file in the `--dir` folder take effect (read it first if this app did not write it)
    Trust {
        /// Confirm that you trust it
        #[arg(long)]
        yes: bool,
    },
}

fn entry(config: &Settings, key: &str) -> Value {
    let found = SETTINGS.iter().find(|one| one.key == key);
    let kind = found.map_or(Kind::App, |one| one.kind);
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
        "label": found.map_or("", |one| one.label.tr()),
        "help": found.map_or("", |one| one.help.tr()),
    })
}

/// 這個鍵的值從哪裡來：`default`、`global` 或資料夾（JSON 用，不隨語言變）
fn source(found: &Resolved, key: &str) -> String {
    let fixed = if found.global.iter().any(|one| one == key) { "global" } else { "default" };
    found.origins.get(key).map_or_else(|| fixed.to_owned(), |directory| directory.display().to_string())
}

/// [`source`] 給人看的
fn source_label(found: &Resolved, key: &str) -> String {
    match source(found, key).as_str() {
        "global" => tr("global").to_owned(),
        "default" => tr("default").to_owned(),
        directory => directory.to_owned(),
    }
}

fn list(context: &Context, output: Output, directory: Option<&Path>) -> Outcome {
    let found = actions::resolved(context, directory)?;
    let config = &found.config;
    let files = config.open.files.keys().map(|extension| format!("{FILES_PREFIX}{extension}"));
    let keys: Vec<String> = SETTINGS.iter().map(|one| one.key.to_owned()).chain(files).collect();
    let value = keys.iter().map(|key| sourced(&found, key)).collect();
    let lines: Vec<String> = keys
        .iter()
        .map(|key| {
            trf!(
                "{key} = {values} ({source})",
                key,
                values = values(config, key).join(" "),
                source = source_label(&found, key)
            )
        })
        .chain(found.problems.iter().cloned())
        .chain(actions::unknown_lines(context, &found))
        .collect();
    output.emit(&Value::Array(value), &lines);
    Ok(())
}

fn unknown(context: &Context, output: Output, directory: Option<&Path>) -> Outcome {
    let found = actions::resolved(context, directory)?;
    let value = found.unknown.iter().map(|one| json!({ "file": actions::unknown_file(context, one), "key": one.key }));
    output.emit(&value.collect(), &actions::unknown_lines(context, &found));
    Ok(())
}

/// 欄的名稱：`global`（給人看時翻譯），或資料夾的完整路徑
fn column(directory: Option<&Path>, global: &str) -> String {
    directory.map_or_else(|| global.to_owned(), |one| one.display().to_string())
}

fn table(context: &Context, output: Output, directory: Option<&Path>) -> Outcome {
    let grid = actions::table(context, directory)?;
    let columns = |global| grid.columns.iter().map(|one| column(one.as_deref(), global)).collect::<Vec<_>>();
    let rows = grid.rows.iter().map(|(key, cells)| {
        let label = SETTINGS.iter().find(|one| one.key == key).map_or("", |one| one.label.tr());
        let cells: Vec<Value> = cells.iter().map(|cell| json!({ "values": cell.values, "own": cell.own })).collect();
        json!({ "key": key, "label": label, "cells": cells })
    });
    let mut lines = vec![trf!("Columns (outer to inner): {columns}", columns = columns(tr("global")).join(" → "))];
    lines.extend(grid.rows.iter().map(|(key, cells)| {
        let shown: Vec<String> = cells
            .iter()
            .map(|cell| format!("{}{}", cell.values.join(" ").replace('\n', " "), if cell.own { "*" } else { "" }))
            .collect();
        format!("{key}: {}", shown.join(" | "))
    }));
    output.emit(&json!({ "columns": columns("global"), "rows": rows.collect::<Vec<_>>() }), &lines);
    Ok(())
}

fn sourced(found: &Resolved, key: &str) -> Value {
    let mut value = entry(&found.config, key);
    if let Some(object) = value.as_object_mut() {
        object.insert("source".to_owned(), Value::String(source(found, key)));
    }
    value
}

/// 跟設定頁搜尋框一樣的結果；一行一項：打開它要用的代號、名稱與所在的分頁
fn search(context: &Context, output: Output, words: &str, folder: bool) {
    let hits = actions::search(context, words, folder);
    let value = hits.iter().map(|hit| {
        let own = |text: &str| (!text.is_empty()).then(|| text.to_owned());
        json!({ "page": hit.page, "key": own(hit.key), "plugin": own(&hit.plugin), "title": hit.title, "place": hit.place })
    });
    let lines: Vec<String> = hits
        .iter()
        .map(|hit| {
            let id = [hit.key, hit.plugin.as_str(), hit.page].into_iter().find(|one| !one.is_empty());
            let place = if hit.place.is_empty() { String::new() } else { format!(" ({})", hit.place) };
            format!("{}: {}{place}", id.unwrap_or_default(), hit.title)
        })
        .collect();
    output.emit(&value.collect(), &lines);
}

/// 會放寬 agent 的權限，或決定要執行哪個程式的設定
fn guarded(key: &str) -> bool {
    let runs = SETTINGS.iter().any(|one| one.key == key && one.kind == Kind::App) || key.starts_with(FILES_PREFIX);
    runs || matches!(
        key,
        "claude.permission_mode"
            | "claude.when_denied"
            | "claude.program"
            | "claude.extra_args"
            | "agents.allow"
            | "merge.requires"
            | "terminal.command"
            | "terminal.open_in"
            | "worktree.command"
    )
}

/// 寫全域設定檔，或某個資料夾的。檢查放在這裡而不是共用的動作：從 Claude Code 裡開的視窗照樣能改
fn write(context: &Context, directory: Option<&Path>, change: Change) -> Outcome {
    if guarded(&change.key) {
        refuse_agents()?;
    }
    match directory {
        Some(directory) => actions::set(context, directory, &[change]),
        None => actions::set_global(context, &[change]),
    }
}

fn trust(context: &Context, output: Output, directory: Option<&Path>, yes: bool) -> Outcome {
    let directory = directory.ok_or_else(|| Problem::Refused(tr("`--dir` is required").to_owned()))?;
    let canonical = fs::canonicalize(directory).map_err(|error| Problem::io(tr("open"), directory, &error))?;
    let Folder::Untrusted(shown) = actions::folder(context, &canonical) else {
        return Err(Problem::Refused(tr("This folder has no settings file waiting to be trusted").to_owned()));
    };
    output.emit(&json!({ "content": shown }), slice::from_ref(&shown));
    if !yes {
        return Err(Problem::Refused(tr("Once you have read the content above, add `--yes` to apply it").to_owned()));
    }
    refuse_agents()?;
    actions::trust(context, &canonical, &shown)
}

pub fn config(context: &Context, output: Output, action: Config, directory: Option<&Path>) -> Outcome {
    match action {
        Config::List => return list(context, output, directory),
        Config::Table => return table(context, output, directory),
        Config::Unknown => return unknown(context, output, directory),
        Config::Search { words } => search(context, output, &words.join(" "), directory.is_some()),
        Config::Get { key } => {
            change(&key, None).map_err(Problem::Refused)?;
            let found = actions::resolved(context, directory)?;
            output.emit(&sourced(&found, &key), &values(&found.config, &key));
        }
        Config::Set { key, values } => {
            // 值可以用 `-` 開頭，寫在後面的 `--dir` 會被當成值
            if values.iter().any(|one| one == "--dir") {
                return Err(Problem::Refused(
                    tr("Write `--dir` before `set`: `config --dir <folder> set …`").to_owned(),
                ));
            }
            let change = change(&key, Some(values)).map_err(Problem::Refused)?;
            // 快捷鍵還要看有沒有被別的動作用著，跟 `shortcuts set` 走同一條路
            if let (Some(id), None, [keys]) =
                (key.strip_prefix(PREFIX), directory, change.values.as_deref().unwrap_or_default())
            {
                let to =
                    if keys.is_empty() { To::Nothing } else { To::Key(Key::parse(keys).map_err(Problem::Refused)?) };
                return look::shortcuts::change(context, id, to);
            }
            write(context, directory, change)?;
        }
        Config::Unset { key } => write(context, directory, change(&key, None).map_err(Problem::Refused)?)?,
        Config::Trust { yes } => return trust(context, output, directory, yes),
    }
    Ok(())
}

#[derive(Debug, Subcommand)]
pub enum Shortcut {
    /// Give an action other keys, e.g. `shortcuts set new-session Cmd+N`; `shortcuts` lists the ids
    Set { id: String, keys: String },
    /// Use no shortcut for an action
    Clear { id: String },
    /// Go back to the default shortcut
    Reset {
        #[arg(required_unless_present = "all")]
        id: Option<String>,
        /// All of them
        #[arg(long, conflicts_with = "id")]
        all: bool,
    },
}

pub fn shortcuts(context: &Context, output: Output, change: Option<Shortcut>) -> Outcome {
    match change {
        None => {
            list_shortcuts(context, output);
            Ok(())
        }
        Some(Shortcut::Set { id, keys }) => {
            look::shortcuts::change(context, &id, To::Key(Key::parse(&keys).map_err(Problem::Refused)?))
        }
        Some(Shortcut::Clear { id }) => look::shortcuts::change(context, &id, To::Nothing),
        Some(Shortcut::Reset { id: Some(id), .. }) => look::shortcuts::change(context, &id, To::Default),
        Some(Shortcut::Reset { id: None, .. }) => look::shortcuts::reset_all(context),
    }
}

fn list_shortcuts(context: &Context, output: Output) {
    let bindings = Bindings::of(&context.config.shortcuts);
    let found = places(&context.config);
    let all = || found.iter().flat_map(|(title, shortcuts)| shortcuts.iter().map(move |one| (title.tr(), one)));
    let value = all().map(|(place, one)| {
        json!({
            "place": place, "keys": one.keys(&bindings), "action": one.action.tr(), "id": one.id(),
            "default": one.id().map(default_label),
        })
    });
    let lines: Vec<String> = all()
        .map(|(place, one)| {
            let keys = one.keys(&bindings);
            let keys = if keys.is_empty() { "—" } else { &keys };
            let id = one.id().map_or_default(|id| format!("  ({id})"));
            format!("{place}  {keys}  {}{id}", one.action.tr())
        })
        .collect();
    output.emit(&value.collect(), &lines);
}

#[expect(clippy::unnecessary_wraps, reason = "跟其他命令同一個型別，分派表才能一行一個")]
pub fn paths(context: &Context, output: Output) -> Outcome {
    let listing = context.local.listing();
    let value = listing.iter().map(|(name, path)| ((*name).to_owned(), json!(path))).collect();
    let lines: Vec<String> = listing.iter().map(|(name, path)| format!("{name}: {}", path.display())).collect();
    output.emit(&Value::Object(value), &lines);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::guarded;
    use crate::model::settings::SETTINGS;

    /// 新的設定要決定 agent 能不能改
    #[test]
    fn every_setting_is_either_guarded_or_free() {
        let free = [
            "claude.model",
            "claude.effort",
            "claude.on_limit",
            "claude.entrypoint",
            "worktree.copy",
            "worktree.share",
            "worktree.statuses",
            "appearance.theme",
            "appearance.language",
            "commit.model",
            "commit.prompt",
            "gitlab.hosts",
        ];
        for one in SETTINGS {
            assert_ne!(guarded(one.key), free.contains(&one.key), "{}", one.key);
        }
        assert!(guarded("open.files.md") && !guarded("plugins.disabled"));
    }
}
