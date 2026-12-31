//! `approval add` 的參數，換成一張卡片的內容。

use std::env;
use std::fs;
use std::io::{self, Read as _};
use std::path::{Path, PathBuf};
use std::time::Duration;

use clap::Args;

use crate::actions::session::SESSION_ENV;
use crate::actions::{Context, approval};
use crate::cli::folder;
use crate::model::approval::kind::{self, MergeWay};
use crate::model::approval::part::Part;
use crate::model::approval::reply::{CHECKLIST, Link};
use crate::model::approval::{Content, Item, Verdict};
use crate::model::quick::schedule::parse_duration;
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::trf;

#[expect(clippy::struct_excessive_bools, reason = "各自獨立的命令列旗標")]
#[derive(Debug, Args)]
pub struct Given {
    /// Category, such as `github:pr` (`kinds` lists all of them)
    kind: String,
    #[arg(long, default_value = "")]
    title: String,
    /// Contents (markdown)
    #[arg(long, default_value = "")]
    body: String,
    /// Read the contents from a file; `-` is stdin
    #[arg(long, conflicts_with = "body")]
    body_file: Option<PathBuf>,
    /// Number of the MR or issue, Jira key, tag of the release, or how to open it on the phone (`acceptance:real-device`)
    #[arg(long, default_value = "")]
    target: String,
    /// Branch to push or open an MR from; the current one when omitted
    #[arg(long, default_value = "")]
    branch: String,
    /// For an MR: branch to merge into; the default branch of the repo when omitted
    #[arg(long, default_value = "")]
    base: String,
    /// Required for merging and for comments on code; the current commit when omitted for pushes, MRs and releases
    #[arg(long, default_value = "")]
    commit: String,
    /// Jira project key
    #[arg(long, default_value = "")]
    project: String,
    /// Type of the Jira issue, such as Task
    #[arg(long = "type", default_value = "")]
    issue_type: String,
    /// Status to move the Jira issue to
    #[arg(long, default_value = "")]
    status: String,
    /// File to leave the review comment on (with `--line` and `--commit`)
    #[arg(long, default_value = "", requires = "line")]
    file: String,
    #[arg(long, requires = "file")]
    line: Option<u32>,
    /// Open it as a draft
    #[arg(long)]
    draft: bool,
    /// Squash when merging
    #[arg(long, conflicts_with = "merge_method")]
    squash: bool,
    /// How to merge; the repo's usual merge commit when omitted
    #[arg(long, value_enum)]
    merge_method: Option<MergeWay>,
    /// After merging, delete the branch on the website (never a local one, never one on a fork)
    #[arg(long, conflicts_with = "keep_branch")]
    delete_branch: bool,
    /// Keep the branch after merging, where the site allows it; without either the repo's setting applies
    #[arg(long)]
    keep_branch: bool,
    /// Verdict of a whole review (`github:submit-review`)
    #[arg(long, value_enum)]
    verdict: Option<Verdict>,
    /// Image to show on an `acceptance:*` card, such as a screenshot (repeatable, PNG or JPEG)
    #[arg(long)]
    attach: Vec<PathBuf>,
    /// One choice of a `question` (repeatable)
    #[arg(long)]
    option: Vec<String>,
    /// Any number can be chosen
    #[arg(long)]
    multi: bool,
    /// Number of the option you recommend, counting from 1
    #[arg(long)]
    recommend: Option<usize>,
    /// Details of one option: `number=text`, or `number=@file` to read a file (repeatable)
    #[arg(long)]
    option_detail: Vec<String>,
    /// One part of an acceptance, marked passed or not on its own: `title::how to test it`, or `title::@file` (repeatable)
    #[arg(long)]
    check: Vec<String>,
    /// One small question of a `question`: `text::first|second`, or only the text for a written answer. One line of a `checklist` (repeatable)
    #[arg(long)]
    item: Vec<String>,
    /// Web page to open from a question, acceptance or proposal: `text=https://…` (repeatable)
    #[arg(long)]
    link: Vec<String>,
    /// Item that this one replaces; refused, with the answer, when it was already handled
    #[arg(long)]
    replaces: Option<String>,
    /// Command on an `acceptance:*` card; it runs only when the user presses its button, in this folder and through the heavy queue
    #[arg(long, value_name = tr("COMMAND"))]
    run: Option<String>,
    /// Text on that button
    #[arg(long, value_name = tr("TEXT"), requires = "run")]
    run_name: Option<String>,
    /// How long the command may run (`90s`, `30m`, `2h`); 30 minutes when omitted
    #[arg(long, value_name = tr("DURATION"), value_parser = parse_duration, requires = "run")]
    run_timeout: Option<Duration>,
    /// Label of your own on the card (repeatable, at most 5 of 30 characters each)
    #[arg(long)]
    tag: Vec<String>,
    /// Label of the new issue on the website (repeatable)
    #[arg(long)]
    label: Vec<String>,
    /// Name of the milestone of the new issue
    #[arg(long, default_value = "")]
    milestone: String,
    /// Due date of the new milestone, as YYYY-MM-DD
    #[arg(long, default_value = "")]
    due: String,
    /// The current folder when omitted
    #[arg(long)]
    dir: Option<PathBuf>,
}

pub fn body(given: &str, file: Option<&Path>) -> Outcome<String> {
    match file {
        None => Ok(given.to_owned()),
        Some(path) if path == Path::new("-") => {
            let mut text = String::new();
            io::stdin()
                .read_to_string(&mut text)
                .map_err(|error| Problem::Fatal(trf!("Could not read stdin: {error}", error)))?;
            Ok(text)
        }
        Some(path) => fs::read_to_string(path).map_err(|error| Problem::io(tr("read"), path, &error)),
    }
}

/// `@檔案` 換成檔案的內容，其他照原文
fn written(text: &str) -> Outcome<String> {
    text.strip_prefix('@').map_or_else(|| Ok(text.to_owned()), |file| body("", Some(Path::new(file))))
}

/// `標題::怎麼試`
fn described(text: &str) -> Outcome<Part> {
    let (title, rest) = text.split_once("::").unwrap_or((text, ""));
    Ok(Part { title: title.to_owned(), body: written(rest.trim())?, options: Vec::new() })
}

/// `題目::選項|選項`；沒有選項的用寫的
fn asked(text: &str) -> Part {
    let (title, rest) = text.split_once("::").unwrap_or((text, ""));
    let options = rest.split('|').map(str::trim).filter(|one| !one.is_empty()).map(str::to_owned).collect();
    Part { title: title.to_owned(), body: String::new(), options }
}

/// `2=說明`
fn detail(text: &str) -> Outcome<(usize, String)> {
    let parsed = text.split_once('=').and_then(|(number, rest)| Some((number.trim().parse().ok()?, rest)));
    let Some((number, rest)) = parsed else {
        return Err(Problem::Refused(
            tr("Write the details of an option as `number=text` (--option-detail)").to_owned(),
        ));
    };
    Ok((number, written(rest.trim())?))
}

pub(super) fn add(context: &Context, given: Given) -> Outcome<Item> {
    let checklist = kind::full_name(&given.kind) == CHECKLIST;
    let mut parts = given.check.iter().map(|one| described(one)).collect::<Outcome<Vec<_>>>()?;
    let mut options = given.option;
    if checklist {
        options.extend(given.item);
    } else {
        parts.extend(given.item.iter().map(|one| asked(one)));
    }
    let wording = Content {
        body: body(&given.body, given.body_file.as_deref())?,
        title: given.title,
        target: given.target,
        branch: given.branch,
        base: given.base,
        commit: given.commit,
        project: given.project,
        issue_type: given.issue_type,
        status: given.status,
        file: given.file,
        line: given.line,
        draft: given.draft,
        squash: given.squash,
        method: given.merge_method,
        delete_branch: (given.delete_branch || given.keep_branch).then_some(given.delete_branch),
        verdict: given.verdict,
        options,
        details: given.option_detail.iter().map(|one| detail(one)).collect::<Outcome<_>>()?,
        parts,
        multi: given.multi,
        recommend: given.recommend,
        links: given.link.iter().map(|one| Link::parse(one)).collect(),
        images: given.attach.iter().map(|one| one.to_string_lossy().into_owned()).collect(),
        run: given.run.unwrap_or_default(),
        run_name: given.run_name.unwrap_or_default(),
        run_timeout: given.run_timeout.map(|one| one.as_secs()),
        tags: given.tag,
        labels: given.label,
        milestone: given.milestone,
        due: given.due,
        ..Content::default()
    };
    let session = env::var(SESSION_ENV).ok();
    let (directory, replaces) = (folder(given.dir)?, given.replaces.as_deref());
    approval::add_replacing(context, &directory, &given.kind, wording, session.as_deref(), replaces)
}
