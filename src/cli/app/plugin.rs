//! plugin 目錄的命令。

use std::path::PathBuf;

use clap::Subcommand;
use serde_json::{Value, json};

use super::{language, market, scan};
use crate::actions::plugins as installer;
use crate::actions::plugins::{Consent, Kind};
use crate::actions::{Context, plugins, refuse_agents};
use crate::cli::output::Output;
use crate::model::plugins::Entry;
use crate::model::plugins::enabled;
use crate::model::plugins::filtered;
use crate::model::plugins::matches;
use crate::model::plugins::removable;
use crate::model::plugins::size_text;
use crate::model::settings::SETTINGS;
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::trf;

#[derive(Debug, Subcommand)]
pub enum Plugin {
    /// List extensions (filter by tag, search)
    List {
        #[arg(long)]
        tag: Option<String>,
        /// Text in the name, description, id or a tag
        #[arg(long)]
        search: Option<String>,
        /// Only one kind: a page under Extensions in the settings
        #[arg(long)]
        kind: Option<Kind>,
    },
    /// Description and settings of an extension
    Show { id: String },
    /// Add removed extensions back (several at once is fine)
    Enable {
        #[arg(required = true)]
        ids: Vec<String>,
    },
    /// Remove extensions (stops their screens and background work; several at once is fine)
    Disable {
        #[arg(required = true)]
        ids: Vec<String>,
    },
    /// Extension marketplaces
    #[command(subcommand)]
    Marketplace(market::Marketplace),
    /// Install from a marketplace: `name@marketplace`
    Install {
        spec: String,
        /// Confirm the installation (this builds and runs it)
        #[arg(long)]
        yes: bool,
        /// Allow a permission (repeatable); anything not listed is not given
        #[arg(long)]
        grant: Vec<String>,
        /// Let a `full` extension run outside the sandbox (only a person may run this)
        #[arg(long)]
        trust: bool,
    },
    /// Give an installed extension a permission
    Grant { name: String, permission: String },
    /// Take a permission back
    Revoke { name: String, permission: String },
    /// Uninstall external extensions (several at once is fine)
    Uninstall {
        #[arg(required = true)]
        names: Vec<String>,
    },
    /// Scan the folders in the sidebar for file types: languages to install, types no extension colors, installed languages without files
    Scan(scan::Scan),
    /// Languages of installed extensions: they follow the app, or use one of their own
    #[command(subcommand)]
    Language(language::PluginLanguage),
    /// Contents of an external extension's status bar item
    Status { name: String },
    /// Run an action of an external extension (the window has to be open for one that keeps running)
    Action { name: String, action: String },
    /// Contents of an external extension's tab
    Tab {
        name: String,
        #[arg(long, default_value = ".")]
        dir: PathBuf,
        /// Text of the input box
        #[arg(long)]
        input: Option<String>,
        /// Which row is clicked
        #[arg(long)]
        item: Option<String>,
    },
    /// What an external extension shows on the card of this repo
    Card {
        name: String,
        #[arg(long, default_value = ".")]
        dir: PathBuf,
    },
}

fn value(context: &Context, entry: &Entry) -> Value {
    let plugin = entry.plugin;
    let settings: Vec<&str> = SETTINGS.iter().filter(|one| one.plugin == plugin.id).map(|one| one.key).collect();
    json!({ "id": plugin.id, "title": plugin.title.tr(), "description": plugin.description.tr(),
            "tags": entry.tags, "source_bytes": entry.bytes, "settings": settings, "sources": plugin.sources,
            "enabled": enabled(&context.config, plugin.id), "removable": removable(plugin.id), "requires": plugin.requires })
}

/// 內建的與市集裝的，用同一套 tag 篩選與搜尋
fn list(context: &Context, output: Output, tag: Option<&str>, search: Option<&str>, kind: Option<Kind>) {
    let (wanted, search) = (tag.unwrap_or_default(), search.unwrap_or_default());
    let mut found = filtered(wanted, search);
    found.retain(|one| kind.is_none_or(|only| only == Kind::of_builtin(one.plugin.id)));
    let query = search.trim().to_lowercase();
    let external: Vec<installer::Installed> = installer::installed(context)
        .into_iter()
        .filter(|one| {
            let manifest = &one.manifest;
            if kind.is_some_and(|only| only != Kind::of(&manifest.contributes)) {
                return false;
            }
            matches(&[&manifest.name, &manifest.title, &manifest.description], &manifest.tags, wanted, &query)
        })
        .collect();
    let builtin = found.iter().map(|one| {
        let state = if enabled(&context.config, one.plugin.id) { "" } else { tr(" (removed)") };
        let labels = one.tags.join(tr(", "));
        trf!(
            "{id}  {title} ({size} of source) [{labels}]{state}",
            id = one.plugin.id,
            title = one.plugin.title,
            size = size_text(one.bytes),
            labels,
            state
        )
    });
    let added = external.iter().map(|one| {
        let state = if context.config.kept(&one.manifest.name) { "" } else { tr(" (disabled)") };
        trf!(
            "{name}@{marketplace}  {title} (external){state}",
            name = one.manifest.name,
            marketplace = one.marketplace,
            title = one.manifest.title,
            state
        )
    });
    let lines: Vec<String> = builtin.chain(added).collect();
    let values = found.iter().map(|one| value(context, one)).chain(external.iter().map(|one| json!(one))).collect();
    output.emit(&values, &lines);
}

pub fn run(context: &Context, output: Output, action: Plugin) -> Outcome {
    match action {
        Plugin::List { tag, search, kind } => list(context, output, tag.as_deref(), search.as_deref(), kind),
        Plugin::Show { id } => {
            let found = filtered("", "")
                .into_iter()
                .find(|one| one.plugin.id == id)
                .ok_or_else(|| Problem::Refused(trf!("No such extension: {id}", id)))?;
            let shown = value(context, &found);
            let settings =
                SETTINGS.iter().filter(|one| one.plugin == id).map(|one| trf!("setting {key}", key = one.key));
            let lines: Vec<String> = [
                trf!("{title} ({size} of source)", title = found.plugin.title, size = size_text(found.bytes)),
                found.plugin.description.tr().to_owned(),
                trf!("tags: {tags}", tags = found.tags.join(tr(", "))),
            ]
            .into_iter()
            .chain(settings)
            .collect();
            output.emit(&shown, &lines);
        }
        Plugin::Marketplace(action) => return market::marketplace(context, output, action),
        Plugin::Install { spec, yes, grant, trust } => {
            if !grant.is_empty() {
                refuse_agents()?;
            }
            return market::install(context, output, &spec, yes, &Consent { granted: grant, trust });
        }
        Plugin::Grant { name, permission } => {
            refuse_agents()?;
            installer::set_grant(context, &name, &permission, true)?;
        }
        Plugin::Revoke { name, permission } => installer::set_grant(context, &name, &permission, false)?,
        Plugin::Uninstall { names } => installer::uninstall(context, &names)?,
        Plugin::Scan(wanted) => return scan::run(context, output, &wanted),
        Plugin::Language(action) => return language::plugin(context, output, action),
        Plugin::Status { name } => return market::status(context, output, &name),
        Plugin::Action { name, action } => return market::act(context, output, &name, &action),
        Plugin::Card { name, dir } => return market::card(context, output, &name, &dir),
        Plugin::Tab { name, dir, input, item } => return market::tab(context, output, &name, &dir, input, item),
        Plugin::Enable { ids } => plugins::set_enabled(context, &ids, true)?,
        Plugin::Disable { ids } => plugins::set_enabled(context, &ids, false)?,
    }
    Ok(())
}
