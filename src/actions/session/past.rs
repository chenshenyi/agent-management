//! Claude Code 的歷史對話：列出某個資料夾做過的，挑一段納入管理後接續。

use std::fs;
use std::path::Path;
use std::time::SystemTime;

use jiff::{Timestamp, tz::TimeZone};
use serde_json::Value;
use uuid::Uuid;

use crate::actions::{Context, config, fileops};
use crate::model::session::FORMAT_VERSION;
use crate::model::session::Session;
use crate::model::session::claude;
use am_chat::transcripts::{self, Past};
use am_core::locale::tr;
use am_core::paths;
use am_core::problem::{Outcome, Problem};

/// 驗證要接管的對話是不是真的在這個資料夾時，最多往前找幾段
const SEARCH_LIMIT: usize = 500;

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

/// 現在有哪些對話正在 Claude Code 裡開著（終端機、背景）；問 `directory` 用的那支 claude。查不到時當作沒有
fn active_ids(context: &Context, directory: &Path) -> Vec<String> {
    let program = config::config_for(context, directory).claude.program;
    let output = paths::command(&program).args(["agents", "--json"]).output();
    let Ok(output) = output else {
        return Vec::new();
    };
    let listed: Value = serde_json::from_slice(&output.stdout).unwrap_or_default();
    let sessions = listed.as_array().map_or_default(Vec::as_slice);
    sessions.iter().filter_map(|one| one.get("sessionId")?.as_str().map(str::to_owned)).collect()
}

/// `directory` 的某一段對話是不是正開在 Claude Code 裡（含不在側欄裡的）
pub fn any_open(context: &Context, directory: &Path) -> bool {
    let active = active_ids(context, directory);
    let config = claude::config_directory(&context.local.home);
    !active.is_empty()
        && transcripts::list(&config, directory, SEARCH_LIMIT).iter().any(|one| active.contains(&one.id))
}

/// `directory` 的對話正開在別處時拒絕：同時寫同一段對話會壞掉
pub fn ensure_idle(context: &Context, directory: &Path, id: &str) -> Outcome {
    if active_ids(context, directory).iter().any(|active| active == id) {
        return Err(Problem::Refused(tr("This conversation is open in Claude Code (in a terminal or in the background); end it there before resuming it").to_owned()));
    }
    Ok(())
}

/// 把 `directory` 的一段歷史對話的紀錄移到垃圾桶（可以拿回來）。
/// 這也會讓它從 Claude Code 自己的 resume 清單消失。在側欄裡、或正開在別處的不動
pub fn forget(context: &Context, directory: &Path, id: &str) -> Outcome {
    if Uuid::parse_str(id).is_err() {
        return Err(Problem::Refused(tr("Not a valid conversation id").to_owned()));
    }
    let directory = fs::canonicalize(directory).map_err(|error| Problem::io(tr("open"), directory, &error))?;
    let config = claude::config_directory(&context.local.home);
    if !transcripts::list(&config, &directory, SEARCH_LIMIT).iter().any(|one| one.id == id) {
        return Err(Problem::Refused(tr("The history of this folder does not have this conversation").to_owned()));
    }
    if context.store.get(id)?.is_some() {
        return Err(Problem::Refused(tr("This conversation is in the sidebar; remove it from there first").to_owned()));
    }
    ensure_idle(context, &directory, id)?;
    let file = transcripts::find_file(&config, Some(&directory), id)
        .ok_or_else(|| Problem::Refused(tr("Could not find the record of this conversation").to_owned()))?;
    // 同名的資料夾放這段對話的附屬資料（子 agent 等），一起移走
    let companion = file.with_extension("");
    fileops::move_to_trash(&file)?;
    if companion.is_dir() {
        fileops::move_to_trash(&companion)?;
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
    let found = transcripts::list(&claude::config_directory(&context.local.home), &directory, SEARCH_LIMIT);
    let past = found
        .into_iter()
        .find(|one| one.id == id)
        .ok_or_else(|| Problem::Refused(tr("The history of this folder does not have this conversation").to_owned()))?;
    ensure_idle(context, &directory, id)?;
    let created_at = Timestamp::try_from(past.modified).unwrap_or_else(|_| Timestamp::now()).to_string();
    let title = title.map(str::trim).filter(|one| !one.is_empty()).map_or(past.title, str::to_owned);
    let session =
        Session { version: FORMAT_VERSION, id: id.to_owned(), title, directory, created_at, ..Session::default() };
    context.store.save(&session)?;
    Ok(session)
}
