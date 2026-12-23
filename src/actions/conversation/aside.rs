//! 旁問：用對話的臨時副本問一句，不寫進對話，也不打斷執行中的 agent。

use std::time::Duration;

use super::context::require_conversation;
use super::modes;
use crate::actions::Context;
use crate::actions::session::run;
use crate::model::session::Session;
use crate::model::session::claude;
use crate::system::claude::capture_within;
use am_core::locale::{Msg, msg, tr};
use am_core::problem::{Outcome, Problem};

/// 接續長的對話，加上想的時間
const LIMIT: Duration = Duration::from_mins(5);
/// 問題放在後面，`/` 開頭的就不會被當成指令
const ASK: Msg = msg(
    "This is a side question about our conversation so far. Answer it briefly from what you already know: you have no tools here, and nothing you say changes the task.",
);

/// 問一句並等答案；用一次額度。每次各自獨立，不記得上一次旁問
pub fn ask(context: &Context, session: &Session, question: &str) -> Outcome<String> {
    let question = question.trim();
    if question.is_empty() {
        return Err(Problem::Refused(tr("The question cannot be empty").to_owned()));
    }
    require_conversation(context, session)?;
    session.require_directory().map_err(Problem::Refused)?;
    let mut config = modes::launch(context, session);
    config.extra_args = claude::without_hooks(config.extra_args);
    let mut command = run::command_with(context, session, &config);
    command.args(claude::ASIDE).args(claude::NO_TOOLS).args(["--", &format!("{}\n\n{question}", ASK.tr())]);
    let directory = context.store.cache_directory(&session.id)?;
    let output = capture_within(command, &directory, LIMIT).map_err(Problem::Fatal)?;
    let found = claude::parse_output(&output).filter(|one| !one.reply.trim().is_empty());
    let found = found.ok_or_else(|| Problem::Fatal(tr("claude did not answer").to_owned()))?;
    if found.failed {
        // 失敗時結果就是原因（例：額度用完）
        return Err(Problem::Fatal(found.reply));
    }
    Ok(found.reply)
}
