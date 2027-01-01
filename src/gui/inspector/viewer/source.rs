//! 檔案畫面看的是什麼，與把它讀進來（在背景執行緒做）。

use std::fs;
use std::path::PathBuf;

use slint::SharedString;

use super::super::super::Gui;
use super::super::super::highlight::{Languages, Spans};
use super::super::super::main::view::short;
use super::log;
use super::picture::{self, Picture};
use super::preview::{self, Preview};
use super::table;
use super::task::{self, Shown};
use crate::actions::Context;
use crate::actions::inspect::{self, Target};
use crate::model::review::Version;
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::trf;
use am_diff::Line;
use am_explorer::git::history::Info;
use am_forge::Forge;
use am_git::branches::compare;
use am_git::changes::hunks;
use am_plugin::thread::Thread;

/// 比這大的檔案不在畫面上讀
const SIZE_LIMIT: u64 = 2 * 1024 * 1024;

/// 標題旁拷貝得到的完整位置：檔案的絕對路徑、commit 的 hash、留言的網址；工作的輸出沒有
pub(super) fn address(source: &Source, top: Option<PathBuf>) -> SharedString {
    match source {
        Source::File(file) => file.to_string_lossy().as_ref().into(),
        Source::Diff { path, .. } => {
            top.map_or_else(|| path.clone(), |top| top.join(path).to_string_lossy().into_owned()).into()
        }
        Source::Commit { hash, .. } => SharedString::from(hash.as_str()),
        Source::CommitFile { path, .. } => SharedString::from(path.as_str()),
        Source::Task { .. } | Source::Log { .. } | Source::Page(_) => SharedString::new(),
        Source::Thread(thread) => SharedString::from(thread.comment.url.as_str()),
    }
}

/// 畫面上面的標題
pub(super) fn title(gui: &Gui, source: &Source) -> SharedString {
    let directory = gui.inspector.borrow().target.as_ref().map(|one| one.directory.clone());
    match source {
        // 目前資料夾裡的檔案只寫相對路徑；完整路徑用旁邊的圖示拷貝
        Source::File(file) => directory.as_deref().and_then(|top| file.strip_prefix(top).ok()).map_or_else(
            || short(&gui.context.borrow(), file),
            |relative| SharedString::from(relative.to_string_lossy().as_ref()),
        ),
        Source::Diff { path, staged } => trf!(
            "{path} ({staged})",
            path,
            staged = if *staged { tr("staged changes") } else { tr("unstaged changes") }
        )
        .into(),
        // commit 的 hash 在上面的標籤裡，標題不重複；commit 讀好後標題換成訊息的第一行
        Source::Commit { .. } => SharedString::from("commit"),
        Source::CommitFile { path, .. } => SharedString::from(path.as_str()),
        // 讀好後換成工作的說明或名稱；頁的標題是功能交的
        Source::Task { .. } | Source::Log { .. } | Source::Page(_) => SharedString::new(),
        Source::Thread(thread) => {
            let place = thread.comment.place();
            if place.is_empty() { tr("Comment").into() } else { place.into() }
        }
    }
}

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
    /// MR 上的一串留言
    Thread(Thread),
    /// 一個內建功能交的頁（它的代號），例如一個 MR 的全部；內容在 `Inspector.page`
    Page(String),
    /// 一個 CI 工作的 log
    Log {
        repository: PathBuf,
        forge: Forge,
        job: u64,
    },
}

impl Source {
    pub const fn version(&self) -> Option<&Version> {
        match self {
            Self::Commit { version, .. } | Self::CommitFile { version, .. } => version.as_ref(),
            Self::File(_)
            | Self::Diff { .. }
            | Self::Task { .. }
            | Self::Thread(_)
            | Self::Page(_)
            | Self::Log { .. } => None,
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
    /// CSV 或資料庫的表格
    pub table: Option<table::State>,
    /// 讀之前表格檔案的樣子
    pub stamp: Option<table::Stamp>,
    /// 沒辦法照平常的樣子顯示的原因
    pub problem: Option<String>,
    /// 工作目錄的 diff：每一段的原文
    pub hunks: Vec<Vec<u8>>,
    /// 兩端比較的合成 commit：幾個檔案、增加與刪除幾行
    pub compared: Option<(usize, u32, u32)>,
    pub log: Option<log::Shown>,
}

pub(super) fn read(
    source: &Source,
    target: Option<&Target>,
    languages: &Languages,
    context: &Context,
    request: &table::Request,
) -> Outcome<Loaded> {
    if let Source::Task { session, id } = source {
        let (lines, shown) = task::read_task(context, session, id)?;
        return Ok(Loaded { lines, task: Some(shown), ..Loaded::default() });
    }
    if let Source::Log { repository, forge, job } = source {
        let (lines, shown) = log::read_log(repository, *forge, *job)?;
        return Ok(Loaded { lines, log: Some(shown), ..Loaded::default() });
    }
    let picture =
        if let Source::File(file) = source { picture::read(file, &picture::scratch(&context.local))? } else { None };
    if matches!(picture, Some(Picture::Pixels { .. })) {
        return Ok(Loaded { picture, ..Loaded::default() });
    }
    let (found, stamp) = if let Source::File(file) = source {
        let stamp = table::stamp(file);
        let found = table::read(context, file, request);
        let stamp = found.is_some().then_some(stamp);
        (found, stamp)
    } else {
        (None, None)
    };
    let (table, problem) = match found {
        // 資料庫沒有原始碼可看，讀不了就是讀不了
        Some((am_table::Kind::Database, outcome)) => {
            return outcome.map(|table| Loaded { table: Some(table), stamp, ..Loaded::default() });
        }
        Some((am_table::Kind::Csv, Ok(table))) => (Some(table), None),
        Some((am_table::Kind::Csv, Err(problem))) => (None, Some(problem.to_string())),
        None => (None, None),
    };
    let (lines, info, hunks) = match content(source, target) {
        // 表格讀得比原始碼長：原始碼太大時只給表格
        Err(_) if table.is_some() => (Vec::new(), None, Vec::new()),
        read => read?,
    };
    let compared = info.as_ref().and_then(|one| compared(one, target));
    let path = match source {
        Source::File(file) => file.to_string_lossy().into_owned(),
        Source::Diff { path, .. } | Source::CommitFile { path, .. } => path.clone(),
        Source::Commit { .. } | Source::Task { .. } | Source::Thread(_) | Source::Page(_) | Source::Log { .. } => {
            String::new()
        }
    };
    let colors = languages.lines(&lines, &path);
    let preview = match source {
        Source::File(file) => {
            let top = target.map(|one| one.top.as_ref().unwrap_or(&one.directory).as_path());
            let text: Vec<&str> = lines.iter().map(|line| line.text.as_str()).collect();
            preview::read(context, file, top, &text.join("\n"))
        }
        Source::Diff { .. }
        | Source::Commit { .. }
        | Source::CommitFile { .. }
        | Source::Task { .. }
        | Source::Thread(_)
        | Source::Page(_)
        | Source::Log { .. } => None,
    };
    Ok(Loaded { lines, colors, info, picture, task: None, preview, table, stamp, problem, hunks, compared, log: None })
}

/// 打開的是「兩端比較」的合成 commit（由寫它的那一方記在訊息裡）時，它改了多少
fn compared(info: &Info, target: Option<&Target>) -> Option<(usize, u32, u32)> {
    let top = target?.top.as_ref()?;
    info.message.trim_end().ends_with(compare::MARK).then_some(())?;
    let counts = compare::counts(top, &info.hash).ok()?;
    let totals = counts
        .values()
        .flatten()
        .fold((0_u32, 0_u32), |sum, one| (sum.0.saturating_add(one.0), sum.1.saturating_add(one.1)));
    Some((counts.len(), totals.0, totals.1))
}

type Content = (Vec<Line>, Option<Info>, Vec<Vec<u8>>);

fn content(source: &Source, target: Option<&Target>) -> Outcome<Content> {
    match source {
        Source::File(file) => {
            let size = fs::metadata(file).map_err(|error| Problem::io(tr("read"), file, &error))?.len();
            if size > SIZE_LIMIT {
                return Err(Problem::Refused(tr("The file is too large; open it in an app").to_owned()));
            }
            let bytes = fs::read(file).map_err(|error| Problem::io(tr("read"), file, &error))?;
            Ok((am_diff::contents(&bytes), None, Vec::new()))
        }
        Source::Diff { path, staged } => {
            let target = target.ok_or_else(|| Problem::Refused(tr("No folder selected").to_owned()))?;
            // 畫面上的行與切段用同一份輸出
            let bytes = inspect::diff_bytes(target, path, *staged)?;
            let found = hunks::split(&bytes).map_or_else(Vec::new, |one| one.hunks);
            Ok((am_diff::parse(&String::from_utf8_lossy(&bytes)), None, found))
        }
        Source::Commit { hash, .. } => {
            let target = target.ok_or_else(|| Problem::Refused(tr("No folder selected").to_owned()))?;
            Ok((inspect::commit_patch(target, hash)?, Some(inspect::commit_info(target, hash)?), Vec::new()))
        }
        // 另外讀（`read`），或內容已經在手上
        Source::Task { .. } | Source::Thread(_) | Source::Page(_) | Source::Log { .. } => {
            Ok((Vec::new(), None, Vec::new()))
        }
        Source::CommitFile { hash, path, .. } => {
            let target = target.ok_or_else(|| Problem::Refused(tr("No folder selected").to_owned()))?;
            Ok((inspect::show_file(target, hash, path)?, Some(inspect::commit_info(target, hash)?), Vec::new()))
        }
    }
}
