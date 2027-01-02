//! release 的命令，跟右側欄的 Releases 分頁同一份資料。發、改、刪與上傳都只提出核可卡片：agent 也能跑這些命令。

use std::env;
use std::path::{self, PathBuf};

use clap::Subcommand;
use serde_json::json;

use super::place::{Place, proposed};
use crate::actions::Context;
use crate::actions::approval::attach_files;
use crate::actions::remote::release as notes;
use crate::actions::remote::tracker::{self, Change, Onto};
use crate::actions::session::SESSION_ENV;
use crate::cli::output::Output;
use crate::cli::work::approval::body;
use crate::model::approval::attached::Attached;
use crate::model::approval::edit::Edit;
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::trf;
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
    /// Propose a new title or new notes for a release; it is changed only after the user approves it in Approvals
    Edit {
        tag: String,
        /// The new title
        #[arg(long)]
        title: Option<String>,
        /// The new notes (markdown), instead of the old ones
        #[arg(long)]
        body: Option<String>,
        /// Read the new notes from a file; `-` is stdin
        #[arg(long, conflicts_with = "body")]
        body_file: Option<PathBuf>,
        #[command(flatten)]
        place: Place,
    },
    /// Propose publishing a draft release (GitHub only); it is published only after the user approves it in Approvals
    Publish {
        tag: String,
        #[command(flatten)]
        place: Place,
    },
    /// Propose uploading files to a release; they are sent only after the user approves it in Approvals
    Upload {
        tag: String,
        /// The files; they are not sent when they changed in the meantime
        #[arg(required = true)]
        files: Vec<PathBuf>,
        #[command(flatten)]
        place: Place,
    },
    /// Propose deleting a release and its files; the tag stays. It is deleted only after the user approves it in Approvals
    Delete {
        tag: String,
        #[command(flatten)]
        place: Place,
    },
}

impl Release {
    /// 會改網站的：只提出核可卡片
    pub const fn proposes(&self) -> bool {
        matches!(
            self,
            Self::Create { .. } | Self::Edit { .. } | Self::Publish { .. } | Self::Upload { .. } | Self::Delete { .. }
        )
    }
}

fn row(one: &Found) -> String {
    format!("  {} {}  {}  {}", one.tag, one.title, one.at, one.url)
}

fn whole(one: &Found) -> Vec<String> {
    let files = one.assets.iter().map(|file| format!("  {}  {}", file.name, file.url));
    [format!("{} {}", one.tag, one.title), one.url.clone(), one.body.clone()].into_iter().chain(files).collect()
}

/// 對已經有的一個提出一件事
fn on(
    context: &Context,
    output: Output,
    (tag, place): (&str, Place),
    act: impl FnOnce(&Found) -> Outcome<Onto>,
) -> Outcome {
    let (top, forge) = place.open(context)?;
    let session = env::var(SESSION_ENV).ok();
    proposed(output, &tracker::on_release(context, (&top, forge), tag, act, session.as_deref())?);
    Ok(())
}

/// 換掉的標題與說明；卡片記著現在網站上的說明，核可時已經不一樣就不送
fn reword(now: &Found, title: Option<String>, body: Option<String>) -> Outcome<Onto> {
    let refused = |reason: &str| Err(Problem::Refused(reason.to_owned()));
    if body.as_ref().is_some_and(|text| text.trim().is_empty()) {
        return refused(tr("Write the notes first"));
    }
    let title = title.filter(|title| title.trim() != now.title);
    let body = body.filter(|text| text.trim() != now.body.trim());
    if title.is_none() && body.is_none() {
        return refused(tr("Nothing changed"));
    }
    let edit = Edit { title, describe: body.is_some(), ..Edit::default() };
    let before = if edit.describe { now.body.clone() } else { String::new() };
    Ok(Onto::Edit { edit: Box::new(edit), body: body.unwrap_or_default(), before })
}

fn publish(now: &Found) -> Outcome<Onto> {
    if now.draft {
        return Ok(Onto::Publish { notes: now.body.clone() });
    }
    Err(Problem::Refused(trf!("{tag} is not a draft", tag = now.tag)))
}

/// 相對的路徑從現在的資料夾算起，不是 repo 的根目錄
fn here(files: &[PathBuf]) -> Outcome<Vec<Attached>> {
    let absolute = |one: &PathBuf| path::absolute(one).map_err(|error| Problem::io(tr("open"), one, &error));
    attach_files(&files.iter().map(absolute).collect::<Outcome<Vec<_>>>()?)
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
        Release::Edit { tag, title, body: given, body_file, place } => {
            let describe = given.is_some() || body_file.is_some();
            let text = body(given.as_deref().unwrap_or_default(), body_file.as_deref())?;
            return on(context, output, (&tag, place), |now| reword(now, title, describe.then_some(text)));
        }
        Release::Publish { tag, place } => return on(context, output, (&tag, place), publish),
        Release::Upload { tag, files, place } => {
            let files = here(&files)?;
            return on(context, output, (&tag, place), |_| Ok(Onto::Upload { files }));
        }
        Release::Delete { tag, place } => return on(context, output, (&tag, place), |_| Ok(Onto::Delete)),
    }
    Ok(())
}
