//! 把檔案還原到某一問送出之前。只換檔案：對話、分支與 index 都不動；還原前先存一份快照，還可以再還原回來。

use std::path::{Path, PathBuf};

use crate::actions::Context;
use crate::actions::snapshot::scratch;
use crate::model::session::Session;
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::{trf, trn};
use am_git::restore::{self, Kind};
use am_git::snapshot::{self, Snapshot};

/// 確認時最多列幾個檔案
const LISTED: usize = 15;

/// 還原前要給使用者看的
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Preview {
    /// 那一問的標題
    pub title: String,
    /// 看的時候的工作目錄；真的還原時要還是這一棵
    pub current: String,
    pub files: Vec<(Kind, String)>,
}

impl Preview {
    /// 一個檔案一行，太多就只寫還有幾個
    pub fn lines(&self) -> Vec<String> {
        let line = |(kind, path): &(Kind, String)| match kind {
            Kind::Changed => trf!("Change back: {path}", path),
            Kind::Returned => trf!("Bring back: {path}", path),
            Kind::Deleted => trf!("Delete (added since): {path}", path),
        };
        let mut lines: Vec<String> = self.files.iter().take(LISTED).map(line).collect();
        let more = self.files.len().saturating_sub(LISTED);
        if more > 0 {
            lines.push(trn!(n = more, "and {n} more file" | "and {n} more files"));
        }
        lines
    }
}

/// 第幾份快照（從 1 起，舊的在前），與 repo 的根目錄
fn find(session: &Session, number: usize) -> Outcome<(PathBuf, Snapshot)> {
    let top = am_git::toplevel(&session.directory)
        .ok_or_else(|| Problem::Refused(tr("This is not a git repo, so there are no snapshots").to_owned()))?;
    let mut all = snapshot::list(&top, &session.id)?;
    let index = number.checked_sub(1).filter(|index| *index < all.len());
    let index = index.ok_or_else(|| Problem::Refused(trf!("There is no snapshot {number}", number)))?;
    Ok((top, all.swap_remove(index)))
}

/// 同一個工作目錄裡有 session 在用（背景或終端機）就不能換檔案
fn require_idle(context: &Context, top: &Path) -> Outcome {
    for one in context.store.list()? {
        if context.store.holder(&one.id)?.is_some() && am_git::toplevel(&one.directory).as_deref() == Some(top) {
            return Err(Problem::Refused(trf!(
                "“{title}” is working in this folder; wait for it or stop it first",
                title = one.title
            )));
        }
    }
    Ok(())
}

pub fn preview(context: &Context, session: &Session, number: usize) -> Outcome<Preview> {
    let (top, target) = find(session, number)?;
    require_idle(context, &top)?;
    let found = restore::preview(&top, &scratch(context), &target)?;
    if found.files.is_empty() {
        return Err(Problem::Refused(tr("The files are already as they were then").to_owned()));
    }
    let title = target.message.lines().next().unwrap_or_default().to_owned();
    Ok(Preview { title, current: found.current, files: found.files })
}

/// 還原；`expected` 是預覽時的工作目錄
pub fn apply(context: &Context, session: &Session, number: usize, expected: &str) -> Outcome {
    let (top, target) = find(session, number)?;
    require_idle(context, &top)?;
    let title = target.message.lines().next().unwrap_or_default();
    let message = trf!("Before restoring the files to “{title}”", title);
    restore::apply(&top, &scratch(context), (&session.id, &message), expected, &target)
}
