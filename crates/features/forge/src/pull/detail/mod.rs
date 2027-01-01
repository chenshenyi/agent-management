//! 一個 MR 的全部：內文、標籤、指派給誰、誰 review 了、每一個檢查、整串對話，與離合併還差什麼。
//! 中間欄的 MR 頁與 `mr view` 用；總覽（`board`）只問清單要的，不問這些。

mod github;
mod gitlab;

use std::path::Path;

use serde::Serialize;

use super::talk::Talk;
use crate::address::Address;
use crate::board::{Entry, Fact, signed_in};
use crate::runs::Job;
use crate::{Forge, MrState};
use am_core::locale::{tr, tr_in};

/// 一個人對這個 MR 的意見
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Opinion {
    /// 請了，還沒看
    #[default]
    Asked,
    /// 看過，只留言
    Commented,
    Approved,
    ChangesRequested,
}

impl Opinion {
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Asked => tr("Waiting"),
            Self::Commented => tr("Commented"),
            Self::Approved => tr_in("review", "Approved"),
            Self::ChangesRequested => tr("Changes requested"),
        }
    }

    /// 語意色
    #[must_use]
    pub const fn tone(self) -> &'static str {
        match self {
            Self::Asked => "warning",
            Self::Commented => "muted",
            Self::Approved => "success",
            Self::ChangesRequested => "danger",
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Reviewer {
    pub name: String,
    pub opinion: Opinion,
    /// 可以從 reviewer 拿掉；GitHub 上看過的人拿不掉
    pub removable: bool,
}

#[expect(clippy::struct_excessive_bools, reason = "網站上各自獨立的狀態")]
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Detail {
    #[serde(serialize_with = "named")]
    pub address: Address,
    pub url: String,
    pub title: String,
    pub body: String,
    pub author: String,
    /// 登入的人自己開的：不能核准自己的
    pub mine: bool,
    pub state: MrState,
    pub branch: String,
    pub base: String,
    /// 分支最新的 commit
    pub head: String,
    pub fork: bool,
    /// 最後更新（RFC 3339）
    pub updated: String,
    /// 改了幾個檔案；沒問到是 0
    pub files: u64,
    pub labels: Vec<String>,
    pub assignees: Vec<String>,
    /// 空的是沒有
    pub milestone: String,
    pub reviewers: Vec<Reviewer>,
    /// 離合併還差什麼，或已經可以合併
    pub facts: Vec<Fact>,
    /// 目標分支有新的 commit，可以更新這個分支
    pub behind: bool,
    /// 設定了條件都符合就由網站自己合併
    pub auto_merge: bool,
    pub checks: Vec<Job>,
    pub closes: Vec<Entry>,
    /// 照時間先後
    pub talks: Vec<Talk>,
    /// 有一部分查不到的原因
    pub problems: Vec<String>,
}

fn named<S: serde::Serializer>(address: &Address, out: S) -> Result<S::Ok, S::Error> {
    out.collect_str(address)
}

impl Detail {
    /// 落後目標分支時說的話；更新分支的按鈕跟它放在一起，所以不混在 `facts` 裡
    #[must_use]
    pub fn lag(&self) -> Option<&'static str> {
        self.behind.then(|| tr("The target branch has new commits"))
    }

    /// 設定了自動合併時說的話；取消的按鈕跟它放在一起
    #[must_use]
    pub fn waiting(&self) -> Option<&'static str> {
        self.auto_merge.then(|| tr("Merges by itself once everything it waits for has passed"))
    }

    /// `#12`、`!12`
    #[must_use]
    pub fn reference(&self) -> String {
        format!("{}{}", self.address.forge.sigil(), self.address.number)
    }

    /// 還沒解決的討論有幾串
    #[must_use]
    pub fn unresolved(&self) -> usize {
        self.talks.iter().filter(|one| !one.thread.is_empty() && !one.resolved).count()
    }

    /// 還有檢查在跑：要更常重查
    #[must_use]
    pub fn running(&self) -> bool {
        self.checks.iter().any(|one| one.status.active())
    }
}

/// 第 `address` 個 MR；`directory` 只是在哪裡執行
///
/// # Errors
///
/// 工具沒安裝、沒登入、沒有這個 MR 或連不上。
pub fn detail(directory: &Path, address: &Address) -> Result<Detail, String> {
    let found = match address.forge {
        Forge::GitHub => github::detail(directory, address),
        Forge::GitLab => gitlab::detail(directory, address),
    };
    let mut found = found.map_err(|problem| signed_in(&problem, address.forge))?;
    // 兩家都是 RFC 3339、同一個時區的寫法，照字排就是照時間
    found.talks.sort_by(|left, right| first_said(left).cmp(first_said(right)));
    Ok(found)
}

fn first_said(talk: &Talk) -> &str {
    talk.comment.notes.first().map_or("", |one| one.at.as_str())
}
