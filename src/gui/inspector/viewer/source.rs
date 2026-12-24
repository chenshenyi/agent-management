//! 檔案畫面看的是什麼，與把它讀進來（在背景執行緒做）。

use std::fs;
use std::path::{Path, PathBuf};

use super::super::super::highlight::{Languages, Spans};
use super::picture::{self, Picture};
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
}

impl Source {
    pub const fn version(&self) -> Option<&Version> {
        match self {
            Self::Commit { version, .. } | Self::CommitFile { version, .. } => version.as_ref(),
            Self::File(_) | Self::Diff { .. } => None,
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
}

pub(super) fn read(source: &Source, target: Option<&Target>, languages: &Languages, scratch: &Path) -> Outcome<Loaded> {
    let picture = if let Source::File(file) = source { picture::read(file, scratch)? } else { None };
    if matches!(picture, Some(Picture::Pixels { .. })) {
        return Ok(Loaded { picture, ..Loaded::default() });
    }
    let (lines, info) = content(source, target)?;
    let path = match source {
        Source::File(file) => file.to_string_lossy().into_owned(),
        Source::Diff { path, .. } | Source::CommitFile { path, .. } => path.clone(),
        Source::Commit { .. } => String::new(),
    };
    let colors = languages.lines(&lines, &path);
    Ok(Loaded { lines, colors, info, picture })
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
        Source::CommitFile { hash, path, .. } => {
            let target = target.ok_or_else(|| Problem::Refused(tr("No folder selected").to_owned()))?;
            Ok((inspect::show_file(target, hash, path)?, Some(inspect::commit_info(target, hash)?)))
        }
    }
}
