//! 檔案畫面看的是什麼，與把它讀進來（在背景執行緒做）。

use std::fs;
use std::path::PathBuf;

use super::super::super::highlight::{Languages, Spans};
use super::picture::{self, Picture};
use super::preview::{self, Preview};
use super::task::{self, Shown};
use crate::actions::Context;
use crate::actions::inspect::{self, Target};
use crate::model::review::Version;
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_diff::Line;
use am_explorer::git::history::Info;

/// 比這大的檔案不在畫面上讀
const SIZE_LIMIT: u64 = 2 * 1024 * 1024;

#[derive(Debug, Clone)]
pub enum Source {
    File(PathBuf),
    /// 路徑相對 repo 根目錄
    Diff {
        path: String,
        staged: bool,
    },
    Commit {
        hash: String,
        /// 整個 MR 合成的 commit：是哪個 MR
        version: Option<Version>,
    },
    /// 某個 commit 裡單一檔案的改動
    CommitFile {
        hash: String,
        path: String,
        version: Option<Version>,
    },
    /// 一個背景任務；`session` 是哪個 session 的（id）
    Task {
        session: String,
        id: String,
    },
}

impl Source {
    pub const fn version(&self) -> Option<&Version> {
        match self {
            Self::Commit { version, .. } | Self::CommitFile { version, .. } => version.as_ref(),
            Self::File(_) | Self::Diff { .. } | Self::Task { .. } => None,
        }
    }
}

/// 背景讀好的內容
#[derive(Default)]
pub(super) struct Loaded {
    pub lines: Vec<Line>,
    /// 每一行的上色片段
    pub colors: Vec<Spans>,
    /// 看 commit 時的作者、時間、訊息
    pub info: Option<Info>,
    pub picture: Option<Picture>,
    pub task: Option<Shown>,
    /// 排版好的 markdown
    pub preview: Option<Preview>,
}

pub(super) fn read(
    source: &Source,
    target: Option<&Target>,
    languages: &Languages,
    context: &Context,
) -> Outcome<Loaded> {
    if let Source::Task { session, id } = source {
        let (lines, shown) = task::read_task(context, session, id)?;
        return Ok(Loaded { lines, task: Some(shown), ..Loaded::default() });
    }
    let picture =
        if let Source::File(file) = source { picture::read(file, &picture::scratch(&context.local))? } else { None };
    if matches!(picture, Some(Picture::Pixels { .. })) {
        return Ok(Loaded { picture, ..Loaded::default() });
    }
    let (lines, info) = content(source, target)?;
    let path = match source {
        Source::File(file) => file.to_string_lossy().into_owned(),
        Source::Diff { path, .. } | Source::CommitFile { path, .. } => path.clone(),
        Source::Commit { .. } | Source::Task { .. } => String::new(),
    };
    let colors = languages.lines(&lines, &path);
    let preview = match source {
        Source::File(file) => {
            let top = target.map(|one| one.top.as_ref().unwrap_or(&one.directory).as_path());
            let text: Vec<&str> = lines.iter().map(|line| line.text.as_str()).collect();
            preview::read(context, file, top, &text.join("\n"))
        }
        Source::Diff { .. } | Source::Commit { .. } | Source::CommitFile { .. } | Source::Task { .. } => None,
    };
    Ok(Loaded { lines, colors, info, picture, task: None, preview })
}

fn content(source: &Source, target: Option<&Target>) -> Outcome<(Vec<Line>, Option<Info>)> {
    match source {
        Source::File(file) => {
            let size = fs::metadata(file).map_err(|error| Problem::io(tr("read"), file, &error))?.len();
            if size > SIZE_LIMIT {
                return Err(Problem::Refused(tr("The file is too large; open it in an app").to_owned()));
            }
            let bytes = fs::read(file).map_err(|error| Problem::io(tr("read"), file, &error))?;
            Ok((am_diff::contents(&bytes), None))
        }
        Source::Diff { path, staged } => {
            let target = target.ok_or_else(|| Problem::Refused(tr("No folder selected").to_owned()))?;
            Ok((inspect::diff(target, path, *staged)?, None))
        }
        Source::Commit { hash, .. } => {
            let target = target.ok_or_else(|| Problem::Refused(tr("No folder selected").to_owned()))?;
            Ok((inspect::commit_patch(target, hash)?, Some(inspect::commit_info(target, hash)?)))
        }
        // 另外讀（`read`）
        Source::Task { .. } => Ok((Vec::new(), None)),
        Source::CommitFile { hash, path, .. } => {
            let target = target.ok_or_else(|| Problem::Refused(tr("No folder selected").to_owned()))?;
            Ok((inspect::show_file(target, hash, path)?, Some(inspect::commit_info(target, hash)?)))
        }
    }
}
