//! 每次送出訊息前的快照，以及「那一回合改了什麼」。命令列與視窗共用。
//! 快照在 git 裡（見 `system::git::snapshot`）；不是 git repo 的資料夾沒有快照。

use std::path::PathBuf;

use super::Context;
use crate::model::inspect::git::history::Commit;
use crate::model::session::Session;
use crate::system::git::{self, snapshot};
use crate::system::problem::{Outcome, Problem};

/// 標題最多取這麼多字，完整的任務放在訊息裡
const SUBJECT_CHARS: usize = 80;
const MESSAGE_CHARS: usize = 4000;

/// 一個回合：從送出訊息那一刻到下一則訊息（最後一回合到現在）之間，工作目錄的改動
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Turn {
    /// 檢視改動用的 commit（用 `show` 看）；這一回合沒有改動時是 `None`
    pub changes: Option<String>,
    /// 標題、完整訊息與送出的相對時間放在這裡（hash 是 `changes` 的）
    pub commit: Commit,
}

/// 送出訊息前存一份快照。盡力而為：存不起來（不是 git repo、git 出錯）不擋送出
pub fn take(context: &Context, session: &Session, prompt: &str) {
    if !context.config.enabled("snapshots") {
        return;
    }
    let Some(top) = git::toplevel(&session.directory) else {
        return;
    };
    let subject: String = prompt.trim().lines().next().unwrap_or_default().chars().take(SUBJECT_CHARS).collect();
    let body: String = prompt.trim().chars().take(MESSAGE_CHARS).collect();
    drop(snapshot::take(&top, &scratch(context), &session.id, &format!("{subject}\n\n{body}")));
}

fn scratch(context: &Context) -> PathBuf {
    context.local.cache().join("snapshots")
}

/// 這個 session 每一回合的改動，新的在前
pub fn turns(context: &Context, session: &Session) -> Outcome<Vec<Turn>> {
    let top =
        git::toplevel(&session.directory).ok_or_else(|| Problem::Refused("這裡不是 git repo，沒有快照".to_owned()))?;
    let snapshots = snapshot::list(&top, &session.id)?;
    if snapshots.is_empty() {
        return Ok(Vec::new());
    }
    let now = snapshot::working_tree(&top, &scratch(context))?;
    let mut turns = Vec::with_capacity(snapshots.len());
    for (index, one) in snapshots.iter().enumerate() {
        let end = snapshots.get(index + 1).map_or(now.as_str(), |next| next.tree.as_str());
        let changes = if end == one.tree { None } else { Some(snapshot::change(&top, one, end)?) };
        let subject = one.message.lines().next().unwrap_or_default().to_owned();
        let message = one.message.split_once("\n\n").map_or_else(String::new, |(_, rest)| rest.to_owned());
        turns.push(Turn {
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
