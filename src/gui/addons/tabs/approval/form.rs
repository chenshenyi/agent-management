//! 核可分頁上開著的表單：改字、退回、排入實機驗收。

use std::path::PathBuf;

use crate::actions::{Context, approval};
use crate::model::approval::Content;
use am_core::locale::tr;
use am_core::problem::Outcome;
use am_core::trf;
use am_plugin::{Action, Field, Kind, Response};

pub(super) enum Form {
    Edit {
        id: String,
        title: String,
        body: String,
        /// 驗收與提問不會送出去，說法不一樣
        inward: bool,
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
            Self::Reject { id, reason, .. } => approval::reject(context, id, reason, false),
            Self::Queue { directory, title, body, how } => {
                let wording =
                    Content { title: title.clone(), body: body.clone(), target: how.clone(), ..Content::default() };
                approval::add(context, directory, approval::REAL_DEVICE, wording, None)?;
                Ok(tr("Added to the list").to_owned())
            }
        }
    }

    pub(super) fn response(&self, message: String) -> Response {
        let field = |id: &str, label: &str, value: &str, tall| Field {
            multiline: tall,
            tall,
            ..Field::named(Kind::Text, id, label, value)
        };
        let (heading, submit, fields) = match self {
            Self::Edit { title, body, inward, .. } => (
                if *inward { "" } else { tr("It is still sent only when you press Approve.") }.to_owned(),
                tr("Save"),
                vec![field("title", tr("Title"), title, false), field("body", tr("Content"), body, true)],
            ),
            Self::Reject { title, reason, proposed, .. } => (
                if *proposed {
                    trf!("Send back “{title}”. A reason goes to the session that proposed it.", title)
                } else {
                    trf!("Send back “{title}”. A reason is only kept on the card.", title)
                },
                tr("Send back"),
                vec![field("reason", tr("Reason"), reason, true).optional()],
            ),
            Self::Queue { directory, title, body, how } => (
                trf!(
                    "Test {folder} on a real device. Nothing is installed for you.",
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
            lines: Some(heading).filter(|text| !text.is_empty()).into_iter().collect(),
            fields,
            commands: vec![Action::new("submit-form", submit), Action::new("cancel", tr("Cancel"))],
            message,
            ..Response::default()
        }
    }
}
