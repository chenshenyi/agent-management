//! `review`：在本機看一個 MR，跟右側欄「改動」分頁裡的 MR 同一組動作。寫意見用 `comment … --mr`。

use std::path::PathBuf;

use clap::Subcommand;
use serde_json::{Value, json};

use super::super::approval;
use super::super::remark::open as folder;
use crate::actions::remark::{self, Order, Origin};
use crate::actions::remote::review::{self, Reviewed};
use crate::actions::{
    Context,
    inspect::{self, Target},
};
use crate::cli::output::Output;
use crate::model::approval::Verdict;
use crate::model::review::Request;
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::{trf, trn};

/// `MR` 可以是號碼（`7`）或網址
#[derive(Debug, Subcommand)]
pub enum Review {
    /// Fetch an MR to look at it here, or update it to its latest version; the branch and the files stay as they are
    Open {
        mr: String,
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// List the MRs that are open here
    List {
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// Show the files an MR changes, which ones were viewed and the comments of others
    Show {
        mr: String,
        /// Open its page in the browser instead
        #[arg(long)]
        web: bool,
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// Mark a file as viewed; the mark goes away when the file changes
    Viewed {
        mr: String,
        /// A file, or a folder for every file in it
        file: String,
        #[arg(long)]
        undo: bool,
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// Put all comments that are not sent yet, a verdict and a summary in Approvals as one review
    Submit {
        mr: String,
        #[arg(long, value_enum, default_value_t)]
        verdict: Verdict,
        /// Summary (markdown)
        #[arg(long, default_value = "")]
        body: String,
        /// Read the summary from a file; `-` is stdin
        #[arg(long, conflicts_with = "body")]
        body_file: Option<PathBuf>,
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// Change one of your own comments on the website: the new text goes to Approvals first
    EditComment {
        mr: String,
        /// The id of the comment (`show --json`: `comments[].notes[].id`)
        comment: String,
        /// The whole new text (markdown)
        #[arg(long, default_value = "")]
        body: String,
        /// Read the text from a file; `-` is stdin
        #[arg(long, conflicts_with = "body")]
        body_file: Option<PathBuf>,
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// Close it here; your comments are kept for when it is opened again
    Close {
        mr: String,
        #[arg(long)]
        dir: Option<PathBuf>,
    },
}

fn about(key: &str, one: &Request) -> Value {
    json!({ "mr": key, "title": one.title, "author": one.author, "state": one.state, "url": one.url,
            "branch": one.branch, "base": one.base, "mine": one.mine, "head": one.head, "start": one.start })
}

fn heading(key: &str, one: &Request) -> String {
    let head: String = one.head.chars().take(7).collect();
    format!("{key}  {}  {}  {}  {head}", one.state.label(), one.title, one.author)
}

fn lines(key: &str, one: &Request, files: &[Reviewed]) -> Vec<String> {
    let viewed = files.iter().filter(|file| file.viewed).count();
    let mut found = vec![heading(key, one)];
    found.push(trf!("Viewed {viewed} of {total} files", viewed, total = files.len()));
    found.extend(files.iter().map(|file| {
        let mark = if file.viewed { "✓" } else { " " };
        format!("  {mark} {} {}", file.change.status.letter(), file.change.path)
    }));
    found.extend(one.comments.iter().map(|said| {
        let first = said.body.lines().next().unwrap_or_default();
        format!("  {} {}: {first}  {}", said.place(), said.author, said.url)
    }));
    found
}

fn show(output: Output, target: &Target, (key, one): (&str, &Request)) -> Outcome {
    let files = review::files(target, one)?;
    let mut value = about(key, one);
    if let Some(fields) = value.as_object_mut() {
        let listed = files.iter().map(|file| {
            json!({ "path": file.change.path, "original": file.change.original,
                    "status": file.change.status.letter(), "viewed": file.viewed })
        });
        fields.insert("files".to_owned(), listed.collect());
        fields.insert("comments".to_owned(), json!(one.comments));
    }
    output.emit(&value, &lines(key, one, &files));
    Ok(())
}

pub fn run(context: &Context, output: Output, action: Review) -> Outcome {
    match action {
        Review::Open { mr, dir } => {
            let target = folder(dir)?;
            let key = review::open(context, &target, &mr)?;
            let (key, one) = review::find(context, &target, &key)?;
            output.emit(&about(&key, &one), &[heading(&key, &one)]);
        }
        Review::List { dir } => {
            let found = review::list(context, &folder(dir)?)?;
            let lines: Vec<String> = found.iter().map(|(key, one)| heading(key, one)).collect();
            output.emit(&Value::Array(found.iter().map(|(key, one)| about(key, one)).collect()), &lines);
        }
        Review::Show { mr, web, dir } => {
            let target = folder(dir)?;
            let (key, one) = review::find(context, &target, &mr)?;
            if web {
                return inspect::open_url(&one.url);
            }
            show(output, &target, (&key, &one))?;
        }
        Review::Viewed { mr, file, undo, dir } => {
            let target = folder(dir)?;
            let (key, _) = review::find(context, &target, &mr)?;
            review::mark(context, &target, &key, &file, !undo)?;
        }
        Review::Submit { mr, verdict, body, body_file, dir } => {
            let target = folder(dir)?;
            let (key, one) = review::find(context, &target, &mr)?;
            let origin = Origin { version: Some(one.version(&key)), target };
            let order = Order { verdict, summary: approval::body(&body, body_file.as_deref())? };
            let item = remark::submit(context, &origin, &order, &[])?;
            let count = item.content.comments.len();
            let told = trn!(
                count,
                "The review with {count} comment on the code is waiting in Approvals"
                    | "The review with {count} comments on the code is waiting in Approvals"
            );
            output.emit(&json!({ "id": item.id, "message": told }), &[told]);
        }
        Review::EditComment { mr, comment, body, body_file, dir } => {
            let target = folder(dir)?;
            let (key, one) = review::find(context, &target, &mr)?;
            let note = one.comments.iter().flat_map(|said| &said.notes).find(|note| note.id == comment);
            let note = note.ok_or_else(|| Problem::Refused(trf!("No comment “{comment}” on this MR", comment)))?;
            let body = approval::body(&body, body_file.as_deref())?;
            let item = remark::edit_note(context, &target, &key, note, &body)?;
            let told = tr("The change is waiting in Approvals").to_owned();
            output.emit(&json!({ "id": item.id, "message": told }), &[told]);
        }
        Review::Close { mr, dir } => {
            review::close(context, &folder(dir)?, &mr)?;
            let told = tr("Closed; your comments are kept").to_owned();
            output.emit(&json!({ "message": told }), &[told]);
        }
    }
    Ok(())
}
