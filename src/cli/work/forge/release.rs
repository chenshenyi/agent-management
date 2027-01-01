//! release 的命令，跟右側欄的 Releases 分頁同一份資料。發 release 只提出核可卡片：agent 也能跑這些命令。

use std::env;
use std::path::PathBuf;

use clap::Subcommand;
use serde_json::json;

use super::place::{Place, proposed};
use crate::actions::Context;
use crate::actions::remote::release as notes;
use crate::actions::remote::tracker::{self, Change};
use crate::actions::session::SESSION_ENV;
use crate::cli::output::Output;
use crate::cli::work::approval::body;
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_forge::Forge;
use am_forge::tracker::release::{self, Release as Found};

#[derive(Debug, Subcommand)]
pub enum Release {
    /// Releases of the repo, newest first
    List {
        #[command(flatten)]
        place: Place,
    },
    /// The notes and files of a release
    View {
        tag: String,
        #[command(flatten)]
        place: Place,
    },
    /// The commits since the previous tag, one per line, to start the notes of a release from
    Notes {
        /// The tag of the release; it does not have to exist yet
        tag: String,
        #[command(flatten)]
        place: Place,
    },
    /// Propose a release; it is published only after the user approves it in Approvals
    Create {
        /// The tag; the site makes it on the commit when it is not there yet
        tag: String,
        /// Title; the tag when omitted
        #[arg(long, default_value = "")]
        title: String,
        /// Notes (markdown)
        #[arg(long, default_value = "")]
        body: String,
        /// Read the notes from a file; `-` is stdin
        #[arg(long, conflicts_with = "body")]
        body_file: Option<PathBuf>,
        /// Keep it as a draft that only people who can write to the repo see (GitHub only)
        #[arg(long)]
        draft: bool,
        #[command(flatten)]
        place: Place,
    },
}

impl Release {
    /// 會改網站的：只提出核可卡片
    pub const fn proposes(&self) -> bool {
        matches!(self, Self::Create { .. })
    }
}

fn row(one: &Found) -> String {
    format!("  {} {}  {}  {}", one.tag, one.title, one.at, one.url)
}

fn whole(one: &Found) -> Vec<String> {
    let files = one.assets.iter().map(|file| format!("  {}  {}", file.name, file.url));
    [format!("{} {}", one.tag, one.title), one.url.clone(), one.body.clone()].into_iter().chain(files).collect()
}

pub fn run(context: &Context, output: Output, action: Release) -> Outcome {
    match action {
        Release::List { place } => {
            let (top, forge) = place.open(context)?;
            let found = release::list(&top, forge).map_err(Problem::Refused)?;
            output.emit(&json!(found), &found.iter().map(row).collect::<Vec<_>>());
        }
        Release::View { tag, place } => {
            let (top, forge) = place.open(context)?;
            let found = release::one(&top, forge, &tag).map_err(Problem::Refused)?;
            output.emit(&json!(found), &whole(&found));
        }
        Release::Notes { tag, place } => {
            let (top, _) = place.open(context)?;
            let (since, text) = notes::notes(&top, &tag)?;
            output.emit(&json!({ "since": since, "notes": text }), &[text]);
        }
        Release::Create { tag, title, body: given, body_file, draft, place } => {
            let (top, forge) = place.open(context)?;
            if draft && forge == Forge::GitLab {
                return Err(Problem::Refused(tr("GitLab has no draft releases").to_owned()));
            }
            let change = Change::release(&tag, &title, body(&given, body_file.as_deref())?, draft, String::new());
            let session = env::var(SESSION_ENV).ok();
            let card = tracker::propose(context, &top, forge, change, session.as_deref())?;
            proposed(output, &card);
        }
    }
    Ok(())
}
