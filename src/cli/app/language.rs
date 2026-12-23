//! `language` 命令：看有哪些語系、換一個；`plugin language` 是各 plugin 自己的。

use clap::Subcommand;
use serde_json::json;

use crate::actions::plugins::{self, ENGLISH, Installed};
use crate::actions::{Context, locale};
use crate::cli::output::Output;
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::trf;

#[derive(Debug, Subcommand)]
pub enum Language {
    /// List languages (English and installed language extensions) and mark the one in use
    List,
    /// Change the language (a name from `list` or a code such as `zh-Hant`); an open window follows
    Use { name: String },
}

#[derive(Debug, Subcommand)]
pub enum PluginLanguage {
    /// List the language of every installed extension, and which translations are downloaded or available
    List { names: Vec<String> },
    /// Download a translation, for all installed extensions that have it when none is named
    Add { code: String, names: Vec<String> },
    /// Delete a downloaded translation, for all installed extensions when none is named
    Remove { code: String, names: Vec<String> },
    /// Choose the language of an extension (`en` is always available); it follows the app when no code is given
    Use { name: String, code: Option<String> },
}

pub fn run(context: &Context, output: Output, action: Language) -> Outcome {
    match action {
        Language::List => {
            let current = locale::chosen(context);
            let all = locale::list(context);
            let line = |one: &locale::Entry| {
                format!("{}{}  {}  {}", if one.name == current { "* " } else { "  " }, one.name, one.code, one.title)
            };
            let lines: Vec<String> = all.iter().map(line).collect();
            let value = |one: &locale::Entry| json!({ "name": one.name, "code": one.code, "title": one.title, "current": one.name == current });
            output.emit(&all.iter().map(value).collect(), &lines);
            Ok(())
        }
        Language::Use { name } => locale::set(context, &name),
    }
}

pub fn plugin(context: &Context, output: Output, action: PluginLanguage) -> Outcome {
    match action {
        PluginLanguage::List { names } => return list(context, output, &names),
        PluginLanguage::Add { code, names } => {
            let done = plugins::download(context, &names, &code)?;
            let lines: Vec<String> = done.iter().map(|name| trf!("Downloaded {code} for {name}", code, name)).collect();
            output.emit(&json!(done), &lines);
        }
        PluginLanguage::Remove { code, names } => plugins::discard(context, &names, &code)?,
        PluginLanguage::Use { name, code } => plugins::set_language(context, &name, code.as_deref())?,
    }
    Ok(())
}

fn list(context: &Context, output: Output, names: &[String]) -> Outcome {
    let all = plugins::installed(context);
    if let Some(name) = names.iter().find(|name| !all.iter().any(|one| one.manifest.name == **name)) {
        return Err(Problem::Refused(trf!("{name} is not installed", name)));
    }
    let wanted = |one: &&Installed| names.is_empty() || names.contains(&one.manifest.name);
    let mut lines = Vec::new();
    let mut values = Vec::new();
    for one in all.iter().filter(wanted) {
        let found = plugins::languages_of(context, one);
        let name = &one.manifest.name;
        let using = if one.locale.is_empty() { ENGLISH } else { &one.locale };
        let follows = if found.chosen.is_none() { tr(" (same as the app)") } else { "" };
        let downloaded = found.downloaded.join(tr(", "));
        let offered = found.offered.join(tr(", "));
        lines.push(trf!(
            "{name}  {using}{follows}  downloaded: {downloaded}  available: {offered}",
            name,
            using,
            follows,
            downloaded,
            offered
        ));
        values.push(json!({ "name": name, "using": using, "chosen": found.chosen,
                            "downloaded": found.downloaded, "available": found.offered }));
    }
    output.emit(&json!(values), &lines);
    Ok(())
}
