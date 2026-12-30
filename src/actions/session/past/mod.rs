//! Claude Code 的歷史對話：列出某個資料夾做過的，挑一段納入管理後接續；刪除在 [`delete`]。

pub mod delete;
mod running;

use std::fs;
use std::path::Path;
use std::time::SystemTime;

use jiff::{Timestamp, tz::TimeZone};
use serde_json::Value;
use uuid::Uuid;

use crate::actions::{Context, config};
use crate::model::session::FORMAT_VERSION;
use crate::model::session::Session;
use crate::model::session::claude;
use am_chat::transcripts::{self, Past};
use am_core::locale::tr;
use am_core::paths;
use am_core::problem::{Outcome, Problem};

/// 歷史裡的一段對話
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub past: Past,
    /// 已經在側欄裡了
    pub managed: bool,
}

impl Entry {
    pub fn modified_label(&self) -> String {
        modified_label(self.past.modified)
    }
}

/// 最後一次改動的本地時間，例：`2026-12-17 10:02`
pub fn modified_label(modified: SystemTime) -> String {
    Timestamp::try_from(modified).map_or_else(
        |_| String::new(),
        |stamp| stamp.to_zoned_datetime(TimeZone::system()).strftime("%Y-%m-%d %H:%M").to_string(),
    )
}

pub fn history(context: &Context, directory: &Path, limit: usize) -> Outcome<Vec<Entry>> {
    let directory = fs::canonicalize(directory).map_err(|error| Problem::io(tr("open"), directory, &error))?;
    let found = transcripts::list(&claude::config_directory(&context.local.home), &directory, limit);
    let mut entries = Vec::with_capacity(found.len());
    for past in found {
        let managed = context.store.get(&past.id)?.is_some();
        entries.push(Entry { past, managed });
    }
    Ok(entries)
}

/// Claude Code 裡開著的一段對話
#[derive(Debug, Clone, PartialEq, Eq)]
struct Active {
    session: String,
    pid: Option<u32>,
}

/// 現在有哪些對話正在 Claude Code 裡開著（終端機、背景）；問 `directory` 用的那支 claude。問不到是 `None`
fn listed(context: &Context, directory: &Path) -> Option<Vec<Active>> {
    let program = config::config_for(context, directory).claude.program;
    let output = paths::command(&program).args(["agents", "--json"]).output().ok()?;
    let listed: Value = serde_json::from_slice(&output.stdout).ok()?;
    let active = |one: &Value| {
        let session = one.get("sessionId")?.as_str()?.to_owned();
        let pid = one.get("pid").and_then(Value::as_u64).and_then(|pid| u32::try_from(pid).ok());
        Some(Active { session, pid })
    };
    Some(listed.as_array()?.iter().filter_map(active).collect())
}

/// `directory` 的某一段對話是不是正開在 Claude Code 裡（含不在側欄裡的）
pub fn any_open(context: &Context, directory: &Path) -> bool {
    let active = active_ids(context, directory);
    let config = claude::config_directory(&context.local.home);
    !active.is_empty() && transcripts::list(&config, directory, SEARCH_LIMIT).iter().any(|one| active.contains(&one.id))
}

/// `directory` 的對話正開在別處時拒絕：同時寫同一段對話會壞掉
pub fn ensure_idle(context: &Context, directory: &Path, id: &str) -> Outcome {
    if listed(context, directory).unwrap_or_default().iter().any(|active| active.session == id) {
        return Err(Problem::Refused(tr("This conversation is open in Claude Code (in a terminal or in the background); end it there before resuming it").to_owned()));
    }
    Ok(())
}

/// 把 `directory` 的一段歷史對話納入管理（已經在管理中就直接回傳）。標題省略時用對話的第一句
pub fn adopt(context: &Context, directory: &Path, id: &str, title: Option<&str>) -> Outcome<Session> {
    if Uuid::parse_str(id).is_err() {
        return Err(Problem::Refused(tr("Not a valid conversation id").to_owned()));
    }
    if let Some(existing) = context.store.get(id)? {
        return Ok(existing);
    }
    let directory = fs::canonicalize(directory).map_err(|error| Problem::io(tr("open"), directory, &error))?;
    let past = transcripts::one(&claude::config_directory(&context.local.home), &directory, id)
        .ok_or_else(|| Problem::Refused(tr("The history of this folder does not have this conversation").to_owned()))?;
    ensure_idle(context, &directory, id)?;
    let created_at = Timestamp::try_from(past.modified).unwrap_or_else(|_| Timestamp::now()).to_string();
    let title = title.map(str::trim).filter(|one| !one.is_empty()).map_or(past.title, str::to_owned);
    let session =
        Session { version: FORMAT_VERSION, id: id.to_owned(), title, directory, created_at, ..Session::default() };
    context.store.save(&session)?;
    Ok(session)
}
