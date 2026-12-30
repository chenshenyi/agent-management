//! 對一段對話做的事：背景任務、context 用量與壓縮、匯出、權限模式與計畫、目標、旁問、分支與還原檔案。

pub mod allowed;
pub mod aside;
pub mod branch;
pub mod context;
pub mod export;
pub mod goal;
pub mod modes;
pub mod plan;
pub mod refer;
pub mod restore;
pub mod task;

use crate::actions::Context;
use crate::model::session::claude;
use crate::model::session::store::OUTPUT;
use crate::model::session::{Session, State};
use am_chat::activity::{Activity, Task};
use am_chat::transcripts;
use am_chat::turns::Log;
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};

/// 整份對話紀錄；還沒有對話時是空的
pub fn log(context: &Context, id: &str) -> Log {
    let mut log = Log::default();
    let directory = context.store.get(id).ok().flatten().map(|session| session.directory);
    if let Some(file) = transcripts::find_file(&claude::config_directory(&context.local.home), directory.as_deref(), id)
    {
        log.refresh(&file);
    }
    log
}

/// 還沒說過話的 session 沒有對話可以用
pub fn require_conversation(context: &Context, session: &Session) -> Outcome {
    if claude::conversation_exists(&context.local.home, &session.directory, &session.id) {
        return Ok(());
    }
    Err(Problem::Refused(tr("This session has no conversation yet").to_owned()))
}

/// agent 丟到背景還在跑的；沒在背景執行時一定是空的
pub fn tasks(context: &Context, id: &str) -> Vec<Task> {
    let mut activity = Activity::default();
    if context.store.state(id).is_ok_and(State::working) {
        activity.refresh(&context.store.state_directory(id).join(OUTPUT));
    }
    activity.tasks().to_vec()
}
