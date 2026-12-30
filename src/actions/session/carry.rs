//! 上一輪被切斷（按了停止，或終端機關掉）時，在背景接著做。

use std::fs;

use super::queue::{begin, hand_over};
use super::{Launch, access, run, trusted};
use crate::actions::{Context, snapshot};
use crate::model::session::queue::Queued;
use crate::model::session::store::PROMPT;
use crate::model::session::{Session, State, claude};
use am_chat::transcripts;
use am_chat::turns::Log;
use am_core::locale::{Msg, msg, tr};
use am_core::problem::{Outcome, Problem};

const CARRY_ON: Msg = msg("You were cut off before you finished. Please finish what is left.");

/// 對話裡最後一問；對話還沒建立是空的
fn last_question(context: &Context, session: &Session) -> String {
    let config = claude::config_directory(&context.local.home);
    let mut log = Log::default();
    if let Some(path) = transcripts::find_file(&config, Some(&session.directory), &session.id) {
        log.refresh(&path);
    }
    log.turns().last().map_or_default(|one| one.question.trim().to_owned())
}

/// 要說的話：claude 已經看過任務就請它接著做；剛送出就被停掉、還沒寫進對話的，重送原本的任務
fn words(context: &Context, session: &Session) -> Outcome<String> {
    let in_terminal = context.store.exit(&session.id)?.is_some_and(|one| one.cut);
    let original = fs::read_to_string(context.store.data_directory(&session.id).join(PROMPT)).unwrap_or_default();
    let known = in_terminal || original.trim().is_empty() || last_question(context, session) == original.trim();
    Ok(if known { CARRY_ON.tr().to_owned() } else { original })
}

/// 排隊中的訊息留著，這一輪成功後會自己接著送（在終端機接手過的先暫停，等使用者確認）。附件的權限與標題都照舊，所以不走一般的送出
pub fn on(context: &Context, session: &Session) -> Outcome<Launch> {
    access::require(context, session)?;
    let (lock, queue) = begin(&context.store, &session.id)?;
    if context.store.state(&session.id)? != State::Interrupted {
        return Err(Problem::Refused(tr("The last turn was not cut off; send a message instead").to_owned()));
    }
    let words = words(context, session)?;
    if !trusted(context, &session.directory) {
        hand_over(context, session, lock, queue, Queued::new(words, Vec::new()))?;
        return Ok(Launch::Untrusted);
    }
    run::ready(context, session)?;
    snapshot::take(context, session, &words);
    run::start(context, session, &words)?;
    Ok(Launch::Background)
}
