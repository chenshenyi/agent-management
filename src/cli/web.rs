//! `web`、`bookmark` 與 `cookies`：視窗中間的網頁、書籤，與匯入 Safari 的 cookie。

use std::env;
use std::path::PathBuf;

use clap::Subcommand;
use serde_json::{Value, json};

use super::output::Output;
use crate::actions::Context;
use crate::actions::web::{self, bookmarks, safari};
use crate::model::bookmark::Bookmark as Saved;
use crate::model::panel::Web as Page;
use am_core::problem::{Outcome, Problem};
use am_core::trf;

#[derive(Debug, Subcommand)]
pub enum Browse {
    /// The web page in the middle of the open window
    #[command(subcommand)]
    Web(Web),
    /// Bookmarks of a folder; folders inside it see them too
    #[command(subcommand)]
    Bookmark(Bookmark),
    /// Cookies of the web page
    #[command(subcommand)]
    Cookies(Cookies),
}

impl Browse {
    pub const fn owner(&self) -> &'static str {
        match self {
            Self::Web(_) => "webview",
            Self::Bookmark(_) => "bookmarks",
            Self::Cookies(_) => "safari-cookies",
        }
    }
}

#[derive(Debug, Subcommand)]
pub enum Web {
    /// Show the web page where you left it
    Show,
    /// Open an address (`example.com`, `localhost:5173`)
    Open {
        address: String,
        /// Use the default browser instead
        #[arg(long)]
        browser: bool,
    },
    /// Go back
    Back,
    /// Go forward
    Forward,
    /// Load the page again
    Reload,
    /// Open the current page in the default browser
    Browser,
    /// Close the page (you stay signed in)
    Close,
    /// Ask in the window whether to delete all website data (cookies, caches); nothing is deleted before you confirm
    Clear,
}

#[derive(Debug, Subcommand)]
pub enum Bookmark {
    /// List the ones a folder can use: its own and those of the folders above it
    List {
        /// List the ones of all folders
        #[arg(long, conflicts_with = "dir")]
        all: bool,
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// Add one to a folder
    Add {
        address: String,
        /// Name; the address when omitted
        #[arg(long, default_value = "")]
        title: String,
        /// The folder it belongs to; the current folder when omitted
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// Change its name or address
    Edit {
        id: String,
        #[arg(long)]
        title: Option<String>,
        #[arg(long)]
        address: Option<String>,
    },
    /// Move it to another folder
    Move { id: String, to: PathBuf },
    /// Remove it
    Rm { id: String },
    /// Open it in the window
    Open {
        id: String,
        /// Use the default browser instead
        #[arg(long)]
        browser: bool,
    },
}

#[derive(Debug, Subcommand)]
pub enum Cookies {
    /// Ask in the window whether to copy cookies from Safari; nothing is read before you confirm there
    Import {
        /// Only these sites (`github.com`); you can still change them in the window
        sites: Vec<String>,
    },
}

fn value(one: &Saved) -> Value {
    json!({ "id": one.id, "title": one.title, "address": one.address, "directory": one.directory })
}

fn line(one: &Saved) -> String {
    [one.id.as_str(), &one.title, &one.address].join("  ")
}

fn page(context: &Context, action: Web) -> Outcome {
    let action = match action {
        Web::Open { address, browser } => return web::open(context, &address, browser),
        Web::Show => Page::Show,
        Web::Back => Page::Back,
        Web::Forward => Page::Forward,
        Web::Reload => Page::Reload,
        Web::Browser => Page::Browser,
        Web::Close => Page::Close,
        Web::Clear => Page::Clear,
    };
    web::send(context, action)
}

fn bookmark(context: &Context, output: Output, action: Bookmark) -> Outcome {
    let current = || {
        env::current_dir().map_err(|error| Problem::Fatal(trf!("Could not read the current folder: {error}", error)))
    };
    let folder = |dir: Option<PathBuf>| dir.map_or_else(current, Ok);
    let told = |one: &Saved| output.emit(&value(one), &[line(one)]);
    match action {
        Bookmark::List { all, dir } => {
            let place = if all { None } else { Some(folder(dir)?) };
            let found = bookmarks::list(context, place.as_deref())?;
            let lines: Vec<String> = found.iter().map(line).collect();
            output.emit(&Value::Array(found.iter().map(value).collect()), &lines);
        }
        Bookmark::Add { address, title, dir } => {
            told(&bookmarks::add(context, &folder(dir)?, &title, &address)?);
        }
        Bookmark::Edit { id, title, address } => {
            told(&bookmarks::edit(context, &id, title.as_deref(), address.as_deref())?);
        }
        Bookmark::Move { id, to } => told(&bookmarks::relocate(context, &id, &to)?),
        Bookmark::Rm { id } => bookmarks::remove(context, &id)?,
        Bookmark::Open { id, browser } => web::open(context, &bookmarks::get(context, &id)?.address, browser)?,
    }
    Ok(())
}

pub fn run(context: &Context, output: Output, action: Browse) -> Outcome {
    match action {
        Browse::Web(action) => page(context, action),
        Browse::Bookmark(action) => bookmark(context, output, action),
        Browse::Cookies(Cookies::Import { sites }) => {
            // 先檢查，寫錯時在這裡就說
            let sites = safari::sites(&sites.join(","))?.join(", ");
            web::send(context, Page::Import { sites })
        }
    }
}
