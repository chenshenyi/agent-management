//! 設定與位置的命令。

use clap::Subcommand;
use serde_json::{Value, json};

use crate::actions::Context;
use crate::cli::output::Output;
use crate::model::settings::{FILES_PREFIX, Kind, SETTINGS, TAGS_PREFIX, change, values};
use crate::system::config::{Config as Settings, apply};
use crate::system::problem::{Outcome, Problem};

#[derive(Debug, Subcommand)]
pub enum Config {
    /// 列出全部設定與目前的值
    List,
    Get {
        key: String,
    },
    /// 改一個設定；清單類的每個值是一項
    Set {
        key: String,
        #[arg(required = true, num_args = 1.., allow_hyphen_values = true, trailing_var_arg = true)]
        values: Vec<String>,
    },
    /// 回到預設值
    Unset {
        key: String,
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

pub fn config(context: &Context, output: Output, action: Config) -> Outcome {
    let file = context.local.config_file();
    match action {
        Config::List => {
            let config = Settings::load(&file)?;
            let files = config.open.files.keys().map(|extension| format!("{FILES_PREFIX}{extension}"));
            let tags = config.plugins.tags.keys().map(|id| format!("{TAGS_PREFIX}{id}"));
            let keys: Vec<String> = SETTINGS.iter().map(|one| one.key.to_owned()).chain(files).chain(tags).collect();
            let value = keys.iter().map(|key| entry(&config, key)).collect();
            let lines: Vec<String> =
                keys.iter().map(|key| format!("{key} = {}", values(&config, key).join(" "))).collect();
            output.emit(&Value::Array(value), &lines);
        }
        Config::Get { key } => {
            change(&key, None).map_err(Problem::Refused)?;
            let config = Settings::load(&file)?;
            output.emit(&entry(&config, &key), &values(&config, &key));
        }
        Config::Set { key, values } => apply(&file, &[change(&key, Some(values)).map_err(Problem::Refused)?])?,
        Config::Unset { key } => apply(&file, &[change(&key, None).map_err(Problem::Refused)?])?,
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
