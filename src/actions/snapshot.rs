//! 每次送出訊息前的快照，以及「那一回合改了什麼」。命令列與視窗共用。
//! 快照在 git 裡（見 `system::git::snapshot`）；不是 git repo 的資料夾沒有快照。

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock, PoisonError};

use super::Context;
use crate::model::session::Session;
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_explorer::git::history::Commit;
use am_git::snapshot;

/// 標題最多取這麼多字，完整的任務放在訊息裡
const SUBJECT_CHARS: usize = 80;
const MESSAGE_CHARS: usize = 4000;

/// 一個回合：從送出訊息那一刻到下一則訊息（最後一回合到現在）之間，工作目錄的改動
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Turn {
    /// 第幾份快照（從 1 起），還原時用它指定
    pub number: usize,
    /// 檢視改動用的 commit（用 `show` 看）；這一回合沒有改動時是 `None`
    pub changes: Option<String>,
    /// 標題、完整訊息與送出的相對時間放在這裡（hash 是 `changes` 的）
    pub commit: Commit,
}

/// 送出訊息前存一份快照。盡力而為：存不起來（不是 git repo、git 出錯）不擋送出
pub fn take(context: &Context, session: &Session, prompt: &str) {
    if !context.enabled("snapshots") {
        return;
    }
    let Some(top) = am_git::toplevel(&session.directory) else {
        return;
    };
    let subject: String = prompt.trim().lines().next().unwrap_or_default().chars().take(SUBJECT_CHARS).collect();
    let body: String = prompt.trim().chars().take(MESSAGE_CHARS).collect();
    drop(snapshot::take(&top, &scratch(context), &session.id, &format!("{subject}\n\n{body}")));
}

pub fn scratch(context: &Context) -> PathBuf {
    context.local.cache().join("snapshots")
}

/// 哪個 repo、從哪份快照、到哪棵 tree
type Change = (PathBuf, String, String);

/// 「從這份快照到這棵 tree」的改動 commit：同樣的輸入永遠是同一個 hash，記著就不必每次為每一回合各開一次 git；別的 repo 沒有這個 commit，所以分開記
fn change_of(top: &Path, one: &snapshot::Snapshot, end: &str) -> Outcome<String> {
    static MEMO: OnceLock<Mutex<HashMap<Change, String>>> = OnceLock::new();
    let memo = MEMO.get_or_init(Mutex::default);
    let key = (top.to_path_buf(), one.hash.clone(), end.to_owned());
    let known = memo.lock().unwrap_or_else(PoisonError::into_inner).get(&key).cloned();
    if let Some(found) = known {
        return Ok(found);
    }
    let made = snapshot::change(top, one, end)?;
    memo.lock().unwrap_or_else(PoisonError::into_inner).insert(key, made.clone());
    Ok(made)
}

/// 這個 session 每一回合的改動，新的在前
pub fn turns(context: &Context, session: &Session) -> Outcome<Vec<Turn>> {
    let top = am_git::toplevel(&session.directory)
        .ok_or_else(|| Problem::Refused(tr("This is not a git repo, so there are no snapshots").to_owned()))?;
    let snapshots = snapshot::list(&top, &session.id)?;
    if snapshots.is_empty() {
        return Ok(Vec::new());
    }
    let now = snapshot::working_tree(&top, &scratch(context))?;
    let mut turns = Vec::with_capacity(snapshots.len());
    for (index, one) in snapshots.iter().enumerate() {
        let end = snapshots.get(index + 1).map_or(now.as_str(), |next| next.tree.as_str());
        let changes = if end == one.tree { None } else { Some(change_of(&top, one, end)?) };
        let subject = one.message.lines().next().unwrap_or_default().to_owned();
        let message = one.message.split_once("\n\n").map_or_else(String::new, |(_, rest)| rest.to_owned());
        turns.push(Turn {
            number: index.saturating_add(1),
            commit: Commit {
                hash: changes.clone().unwrap_or_default(),
                short: changes.as_deref().unwrap_or_default().chars().take(7).collect(),
                author: String::new(),
                when: one.when.clone(),
                refs: String::new(),
                subject,
                message,
            },
            changes,
        });
    }
    turns.reverse();
    Ok(turns)
}
