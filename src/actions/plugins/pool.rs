//! 常駐的 plugin 行程：每個 plugin 一個，一直開著；壞了或逾時就收掉，隔一陣子再開（間隔倍增，最多 30 秒）。
//! 授權、commit 或匯入的資料夾變了就重開，因為沙箱規則是起行程時定的。

use std::collections::HashMap;
use std::mem;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::run::{open_session, request_bytes, response, workspace};
use super::store::Installed;
use crate::actions::Context;
use am_core::locale::tr;
use am_core::trf;
use am_market::session::Session;
use am_plugin::{Method, Query, Response};
use serde_json::Value;

const MAX_WAIT: Duration = Duration::from_secs(30);

/// 一個 plugin 的連線：行程與一個「還有請求沒處理完」的旗標。旗標不在鎖裡，
/// 因為回答交給畫面之後才放下，更新要等那之後才交出去，順序才對
#[derive(Debug, Default)]
struct Entry {
    slot: Mutex<Slot>,
    inflight: AtomicBool,
}

#[derive(Debug, Default)]
struct Slot {
    /// 開這個行程時的授權、commit 與資料夾；變了就重開
    key: String,
    session: Option<Session>,
    folder: PathBuf,
    failures: u32,
    retry_at: Option<Instant>,
    /// 等回答時就收到、但不是被那個回答取代的更新（別種畫面的）
    kept: Vec<String>,
}

#[derive(Debug, Default)]
pub struct Pool(Mutex<HashMap<String, Arc<Entry>>>);

fn key_of(context: &Context, plugin: &Installed) -> String {
    let mut granted = plugin.granted.clone();
    granted.sort();
    format!("{}|{granted:?}|{:?}", plugin.commit, workspace(context))
}

impl Slot {
    fn fail(&mut self) {
        self.session = None;
        self.failures = self.failures.saturating_add(1);
        let wait = Duration::from_secs(1u64 << self.failures.min(5)).min(MAX_WAIT);
        self.retry_at = Some(Instant::now() + wait);
    }
}

impl Pool {
    fn entry(&self, name: &str) -> Option<Arc<Entry>> {
        let mut all = self.0.lock().ok()?;
        Some(Arc::clone(all.entry(name.to_owned()).or_default()))
    }

    /// 問一件事；行程還沒開就開，開了又壞就回報錯誤（下次重開）
    pub fn ask(&self, context: &Context, plugin: &Installed, method: &str, query: &Query) -> Result<Response, String> {
        let name = plugin.manifest.name.as_str();
        let entry = self.entry(name).ok_or_else(|| tr("The extension connection table is broken").to_owned())?;
        entry.inflight.store(true, Ordering::Release);
        let mut held = entry
            .slot
            .lock()
            .map_err(|_poisoned| tr("The extension connection is broken; reopen the window and try again").to_owned())?;
        let key = key_of(context, plugin);
        if held.key != key {
            *held = Slot { key, ..Slot::default() };
        }
        if held.session.as_mut().is_some_and(|one| !one.alive()) {
            held.fail();
        }
        if held.session.is_none() {
            if held.retry_at.is_some_and(|at| Instant::now() < at) {
                return Err(trf!("{name} just broke; it will restart by itself in a moment", name));
            }
            match open_session(context, plugin) {
                Ok((opened, folder)) => {
                    held.session = Some(opened);
                    held.folder = folder;
                }
                Err(problem) => {
                    held.fail();
                    return Err(problem);
                }
            }
        }
        let folder = held.folder.clone();
        let outcome = held
            .session
            .as_mut()
            .ok_or_else(|| tr("The extension did not start").to_owned())
            .and_then(|one| one.request(|id| request_bytes(plugin, &folder, method, query, Some(id))));
        // 等回答時收到的更新：同一種畫面的被這個回答取代了，其他的留著
        let before: Vec<String> = held.session.as_mut().map_or_default(Session::take_early);
        held.kept.extend(before.into_iter().filter(|line| update_of(line).is_none_or(|one| one.name() != method)));
        let result = match outcome.and_then(|text| response(name, &text)) {
            Ok(found) => {
                held.failures = 0;
                held.retry_at = None;
                Ok(found)
            }
            Err(problem) => {
                held.fail();
                Err(problem)
            }
        };
        drop(held);
        result
    }

    /// 這個 plugin 的回答已經交給畫面了：之後推來的更新才交得出去
    pub fn finish(&self, name: &str) {
        if let Some(entry) = self.entry(name) {
            entry.inflight.store(false, Ordering::Release);
        }
    }

    /// 不在用的 plugin（停用、解除安裝）的行程收掉
    pub fn keep_only(&self, names: &[String]) {
        if let Ok(mut all) = self.0.lock() {
            all.retain(|name, _| names.contains(name));
        }
    }

    /// plugin 主動推來的更新：（plugin 名稱、哪種畫面、內容）。正在回答請求的先跳過
    pub fn updates(&self) -> Vec<(String, Method, Response)> {
        let Ok(all) = self.0.lock() else {
            return Vec::new();
        };
        let mut found = Vec::new();
        for (name, entry) in all.iter() {
            if entry.inflight.load(Ordering::Acquire) {
                continue;
            }
            let Ok(mut held) = entry.slot.try_lock() else {
                continue;
            };
            let mut lines = mem::take(&mut held.kept);
            if let Some(session) = held.session.as_mut() {
                lines.extend(session.take_updates());
            }
            for line in lines {
                if let (Some(method), Ok(answer)) = (update_of(&line), response(name, &line)) {
                    found.push((name.clone(), method, answer));
                }
            }
        }
        found
    }
}

/// 更新那一行指的是哪種畫面
fn update_of(line: &str) -> Option<Method> {
    let value: Value = serde_json::from_str(line).ok()?;
    let name = value.get("update")?.as_str()?;
    [Method::Statusbar, Method::Card, Method::Tab, Method::Filter].into_iter().find(|one| one.name() == name)
}
