//! 對已經有的 release 做的事，寫成核可卡片的分類與內容。

use crate::model::approval::Content;
use crate::model::approval::attached::Attached;
use crate::model::approval::edit::Edit;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Onto {
    /// `body`、`before` 只有換說明時才有：新的與打開時的
    Edit { edit: Box<Edit>, body: String, before: String },
    /// 把草稿發出去；`notes` 是使用者看到的說明，網站上不一樣就不發
    Publish { notes: String },
    /// 已經認過是哪一份的，送出前換過就不送
    Upload { files: Vec<Attached> },
    /// 標籤留著
    Delete,
}

impl Onto {
    /// 核可的分類（不含是哪一家）與內容；`title` 是它現在的標題，寫在卡片上
    pub(super) fn card(self, tag: String, title: String) -> (&'static str, Content) {
        let on = Content { title, target: tag, ..Content::default() };
        match self {
            Self::Edit { edit, body, before } => ("release-edit", Content { edit: Some(*edit), body, before, ..on }),
            Self::Publish { notes } => ("release-publish", Content { body: notes, ..on }),
            Self::Upload { files } => ("release-upload", Content { files, ..on }),
            Self::Delete => ("release-delete", on),
        }
    }
}
