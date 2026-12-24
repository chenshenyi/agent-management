//! 目標：給一個完成條件，agent 每次要停下來時檢查，沒達成就繼續做（Claude Code 的 `/goal`）。

use std::path::PathBuf;

use super::{log, modes, plan};
use crate::actions::Context;
use crate::actions::session::{self, Launch, open, past, run};
use crate::model::session::claude;
use crate::model::session::queue;
use crate::model::session::{Mode, Session};
use crate::system::claude::capture;
use am_chat::goal::{CLEAR, GOAL, Goal};
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::trn;

/// 條件只有這些字時 Claude Code 當成清掉
const WORDS: [&str; 6] = [CLEAR, "stop", "off", "reset", "none", "cancel"];

/// 目前的目標；剛達成的留到下一問
pub fn current(context: &Context, id: &str) -> Option<Goal> {
    log(context, id).goal().cloned()
}

/// 給人看的進度：做了幾輪，與上一次檢查的說法
pub fn progress(goal: &Goal) -> String {
    let rounds = goal.rounds;
    let rounds = match (goal.met, rounds) {
        (_, 0) => tr("Not checked yet").to_owned(),
        (true, _) => trn!(n = rounds, "Reached after {n} round" | "Reached after {n} rounds"),
        (false, _) => trn!(n = rounds, "{n} round so far" | "{n} rounds so far"),
    };
    if goal.reason.is_empty() { rounds } else { format!("{rounds} · {}", goal.reason) }
}

/// 設定目標並開始做；執行中就排隊。`message` 有內容時先送它，做完那一輪再開始追
pub fn set(
    context: &Context,
    session: &Session,
    condition: &str,
    message: &str,
    attachments: &[PathBuf],
) -> Outcome<Launch> {
    let refuse = |text: &str| Err(Problem::Refused(text.to_owned()));
    let condition = condition.split_whitespace().collect::<Vec<_>>().join(" ");
    if condition.is_empty() || WORDS.contains(&condition.to_lowercase().as_str()) {
        return refuse(tr("Say what has to be true when the work is done"));
    }
    // 只規劃時停在計畫上，條件永遠不會成立
    if modes::launch(context, session).permission_mode == plan::MODE {
        return refuse(tr("This session only plans; choose another permission mode before setting a goal"));
    }
    if !message.trim().is_empty() || !attachments.is_empty() {
        // 兩則要一前一後在背景送
        if !session::trusted(context, &session.directory) {
            return refuse(tr("This folder is not trusted in Claude Code yet; send a message without a goal first"));
        }
        if queue::held(&context.store, &session.id) {
            return refuse(tr("The queued messages are on hold; confirm their order first"));
        }
        session::dispatch(context, session, message, attachments)?;
    }
    session::dispatch(context, session, &format!("{GOAL} {condition}"), &[])
}

/// 清掉目標；還在執行就先停下來。不呼叫模型
pub fn clear(context: &Context, session: &Session) -> Outcome {
    if current(context, &session.id).is_none_or(|one| one.met) {
        return Err(Problem::Refused(tr("This session has no goal").to_owned()));
    }
    session.require_directory().map_err(Problem::Refused)?;
    open::stop(context, session)?;
    // 清的時候也會寫進對話，不能有別人在用
    let _lease = context.store.acquire(&session.id, Mode::Headless)?;
    past::ensure_idle(context, &session.directory, &session.id)?;
    let mut command = run::command(context, session);
    command.args(claude::NO_TOOLS).args(["--", &format!("{GOAL} {CLEAR}")]);
    capture(command, &context.store.cache_directory(&session.id)?).map_err(Problem::Fatal)?;
    if current(context, &session.id).is_some_and(|one| !one.met) {
        return Err(Problem::Fatal(tr("claude did not clear the goal").to_owned()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{clear, set};
    use crate::actions::conversation::modes::{Change, set as choose};
    use crate::actions::{Context, session};

    #[test]
    fn a_goal_needs_a_condition_and_a_session_that_can_work() {
        let root = tempfile::tempdir().unwrap();
        let context = Context::at(root.path());
        let made = session::create(&context, root.path(), "", "").unwrap();
        for condition in ["", " \n", "clear", "Stop"] {
            assert!(set(&context, &made, condition, "", &[]).is_err(), "{condition:?}");
        }
        assert!(clear(&context, &made).unwrap_err().to_string().contains("no goal"));
        if let Ok(planning) = choose(&context, &made, Change { mode: Some("plan"), ..Change::default() }) {
            assert!(set(&context, &planning, "tests pass", "", &[]).unwrap_err().to_string().contains("only plans"));
        }
    }
}
