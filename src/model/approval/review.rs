//! 一份 review 的結論與留在程式碼上的意見。

use clap::ValueEnum;
use serde::{Deserialize, Serialize};

use am_core::locale::tr;

/// 一份 review 的結論
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, ValueEnum)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    /// Only leave comments
    #[default]
    Comment,
    Approve,
    /// It should not be merged before the changes are made
    RequestChanges,
}

impl Verdict {
    pub const ALL: [Self; 3] = [Self::Comment, Self::Approve, Self::RequestChanges];

    /// 存檔與命令列用的名稱
    pub const fn name(self) -> &'static str {
        match self {
            Self::Comment => "comment",
            Self::Approve => "approve",
            Self::RequestChanges => "request-changes",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Comment => tr("Only comment"),
            Self::Approve => tr("Approve the MR"),
            Self::RequestChanges => tr("Request changes"),
        }
    }
}

/// 一份 review 裡留在程式碼上的一則
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Inline {
    pub path: String,
    /// 最後一行；只有一行時沒有 `start`
    pub line: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub start: Option<u32>,
    /// 被刪掉的行，行號是改之前的
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub removed: bool,
    /// 沒改過的行在改之前是第幾行；GitLab 兩個都要
    #[serde(skip_serializing_if = "Option::is_none")]
    pub other: Option<u32>,
    /// 改名前的路徑；沒改名是空的
    #[serde(skip_serializing_if = "String::is_empty")]
    pub old_path: String,
    pub body: String,
}

impl Inline {
    /// `src/a.rs:12-14`
    pub fn label(&self) -> String {
        let first = self.start.map_or_else(String::new, |start| format!("{start}-"));
        let removed = if self.removed { tr(" (removed)") } else { "" };
        format!("{}:{first}{}{removed}", self.path, self.line)
    }
}
