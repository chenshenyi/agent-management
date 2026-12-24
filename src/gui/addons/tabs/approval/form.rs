//! 核可分頁上開著的表單：改字、退回、排入實機驗收。

use std::path::PathBuf;

use super::button;
use crate::actions::{Context, approval};
use crate::model::approval::Content;
use am_core::locale::tr;
use am_core::problem::Outcome;
use am_core::trf;
use am_plugin::{Field, Response};

pub(super) enum Form {
    Edit {
        id: String,
        title: String,
        body: String,
        /// 驗收不會送出任何東西，說法不一樣
        acceptance: bool,
    },
    Reject {
        id: String,
        title: String,
        reason: String,
        /// 有提出它的 session 可以交代原因
        proposed: bool,
    },
    /// 排入實機驗收；資料夾在打開表單時就記下，之後換看別的資料夾也不會排錯
    Queue { directory: PathBuf, title: String, body: String, how: String },
}

impl Form {
    /// 表單裡的一格打了字
    pub(super) fn fill(&mut self, field: &str, input: String) {
        let found = match (self, field) {
            (Self::Edit { title, .. } | Self::Queue { title, .. }, "title") => title,
            (Self::Edit { body, .. } | Self::Queue { body, .. }, "body") => body,
            (Self::Reject { reason, .. }, "reason") => reason,
            (Self::Queue { how, .. }, "how") => how,
            _ => return,
        };
        *found = input;
    }

    /// 照填的內容做事；回傳要顯示的字
    pub(super) fn submit(&self, context: &Context) -> Outcome<String> {
        match self {
            Self::Edit { id, title, body, .. } => {
                approval::edit(context, id, Some(title), Some(body))?;
                Ok(String::new())
            }
            Self::Reject { id, reason, .. } => approval::reject(context, id, reason),
            Self::Queue { directory, title, body, how } => {
                let wording =
                    Content { title: title.clone(), body: body.clone(), target: how.clone(), ..Content::default() };
                approval::add(context, directory, approval::REAL_DEVICE, wording, None)?;
                Ok(tr("Added to the list").to_owned())
            }
        }
    }

    pub(super) fn response(&self, message: String) -> Response {
        let field = |id: &str, placeholder: &str, value: &str, tall| Field {
            id: id.to_owned(),
            placeholder: placeholder.to_owned(),
            value: value.to_owned(),
            multiline: tall,
            tall,
            ..Field::default()
        };
        let (heading, submit, fields) = match self {
            Self::Edit { title, body, acceptance, .. } => (
                if *acceptance {
                    tr("Edit the text; it stays on the list until you mark it passed or send it back.")
                } else {
                    tr("Edit the text before approving; after saving, it is still sent only when you press Approve.")
                }
                .to_owned(),
                tr("Save"),
                vec![field("title", tr("Title"), title, false), field("body", tr("Content"), body, true)],
            ),
            Self::Reject { title, reason, proposed, .. } => (
                if *proposed {
                    trf!(
                        "Send back “{title}”. If you give a reason, it goes to the session that proposed this, which then revises it; leave it empty to just drop the item.",
                        title
                    )
                } else {
                    trf!("Send back “{title}”. No session proposed it, so a reason is only kept on the card.", title)
                },
                tr("Send back"),
                vec![field("reason", tr("Reason (optional)"), reason, true)],
            ),
            Self::Queue { directory, title, body, how } => (
                trf!(
                    "Queue a test on a real device for {folder}. Nothing is installed for you; try it yourself, then mark it passed or send it back.",
                    folder = directory.file_name().unwrap_or(directory.as_os_str()).to_string_lossy()
                ),
                tr("Add to the list"),
                vec![
                    field("title", tr("Title"), title, false),
                    field("body", tr("What to try and what to expect"), body, true),
                    field("how", tr("How to open it on the device"), how, false),
                ],
            ),
        };
        Response {
            lines: vec![heading],
            fields,
            commands: vec![button("submit-form", submit)],
            footer: vec![button("cancel", tr("Cancel"))],
            message,
            ..Response::default()
        }
    }
}
