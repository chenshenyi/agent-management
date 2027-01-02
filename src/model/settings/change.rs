//! 一個設定現在的值，與改成別的值之前的檢查。

use super::{
    ALLOW, COMMANDS, CONDITIONS, DISABLED, FILES_PREFIX, Kind, LOCALES_PREFIX, REQUIRES, SETTINGS, external, plugins,
};
use crate::model::shortcuts::bindings::{self as shortcuts, Bindings};
use crate::model::shortcuts::key::Key;
use crate::system::config::{Change, Config};
use am_core::locale::tr;
use am_core::trf;

/// 目前的值；沒有值是空清單
pub fn values(config: &Config, key: &str) -> Vec<String> {
    let one = |text: &str| if text.is_empty() { Vec::new() } else { vec![text.to_owned()] };
    match key {
        "terminal.open_in" => one(&config.terminal.open_in),
        "terminal.app" => one(&config.terminal.app),
        "terminal.command" => config.terminal.command.clone(),
        "claude.program" => one(&config.claude.program),
        "claude.model" => one(config.claude.model.as_deref().unwrap_or_default()),
        "claude.effort" => one(&config.claude.effort),
        "claude.permission_mode" => one(&config.claude.permission_mode),
        "claude.when_denied" => one(&config.claude.when_denied),
        ALLOW => config.agents.allow.clone(),
        "claude.on_limit" => one(&config.claude.on_limit),
        "claude.entrypoint" => one(&config.claude.entrypoint),
        "claude.extra_args" => config.claude.extra_args.clone(),
        "open.folder" => one(&config.open.folder),
        "open.text" => one(&config.open.text),
        "worktree.copy" => config.worktree.copy.clone(),
        "worktree.share" => config.worktree.share.clone(),
        "worktree.command" => one(&config.worktree.command),
        "worktree.statuses" => config.worktree.statuses.clone(),
        REQUIRES => config.merge.requires.clone(),
        "gitlab.hosts" => config.gitlab.hosts.clone(),
        "commit.model" => one(&config.commit.model),
        "commit.prompt" => one(config.commit.prompt()),
        "appearance.theme" => one(&config.appearance.theme),
        "appearance.language" => one(&config.appearance.language),
        DISABLED => config.plugins.disabled.clone(),
        _ => {
            if let Some(name) = key.strip_prefix(LOCALES_PREFIX) {
                return config.plugins.locales.get(name).map_or_default(|code| one(code));
            }
            if let Some(id) = key.strip_prefix(shortcuts::PREFIX) {
                return one(&Bindings::of(&config.shortcuts).label(id));
            }
            let extension = key.strip_prefix(FILES_PREFIX).unwrap_or_default();
            config.open.files.get(extension).map_or_default(|app| one(app))
        }
    }
}

fn kind_of(key: &str) -> Result<Kind, String> {
    if key == DISABLED {
        return Ok(Kind::List);
    }
    if key.strip_prefix(LOCALES_PREFIX).is_some_and(external::valid_name) {
        return Ok(Kind::Text);
    }
    if key.strip_prefix(shortcuts::PREFIX).is_some_and(shortcuts::exists) {
        return Ok(Kind::Text);
    }
    if let Some(extension) = key.strip_prefix(FILES_PREFIX) {
        let valid = !extension.is_empty() && extension.chars().all(|one| one.is_ascii_alphanumeric());
        return if valid {
            Ok(Kind::App)
        } else {
            Err(trf!("An extension can only use letters and digits: {extension}", extension))
        };
    }
    let found = SETTINGS.iter().find(|one| one.key == key);
    found.map(|one| one.kind).ok_or_else(|| trf!("No such setting: {key} (`config list` shows all of them)", key))
}

/// 檢查鍵與值。`values` 是 `None` 代表回到預設
pub fn change(key: &str, values: Option<Vec<String>>) -> Result<Change, String> {
    let kind = kind_of(key)?;
    if let Some(given) = &values {
        match (kind, given.as_slice()) {
            (Kind::List, _) | (Kind::Text | Kind::App | Kind::Multiline | Kind::Suggestions(_), [_]) => {}
            (Kind::Choice(choices), [value]) if choices.contains(&value.as_str()) => {}
            (Kind::Choice(choices), _) => {
                return Err(trf!("{key} can only be: {choices}", key, choices = choices.join(tr(", "))));
            }
            (Kind::Text | Kind::App | Kind::Multiline | Kind::Suggestions(_), _) => {
                return Err(trf!("{key} takes exactly one value", key));
            }
        }
    }
    if key.starts_with(shortcuts::PREFIX)
        && let Some(keys) = values.iter().flatten().find(|one| !one.is_empty())
    {
        Key::parse(keys)?;
    }
    if key == DISABLED
        // 內建的只有選用功能能停；其他名稱是外部 plugin 的
        && let Some(bad) = values
            .iter()
            .flatten()
            .find(|id| (plugins::exists(id) && !plugins::removable(id)) || !external::valid_name(id))
    {
        return Err(trf!("This extension cannot be removed or does not exist: {bad}", bad));
    }
    if key == ALLOW
        && let Some(bad) = values.iter().flatten().find(|one| !COMMANDS.contains(&one.as_str()))
    {
        return Err(trf!(
            "Agents cannot be allowed to use {bad} (available: {known})",
            bad,
            known = COMMANDS.join(tr(", "))
        ));
    }
    if key == REQUIRES
        && let Some(bad) = values.iter().flatten().find(|one| !CONDITIONS.contains(&one.as_str()))
    {
        return Err(trf!("Unknown condition {bad} (available: {known})", bad, known = CONDITIONS.join(tr(", "))));
    }
    Ok(Change { key: key.to_owned(), values, list: kind == Kind::List })
}
