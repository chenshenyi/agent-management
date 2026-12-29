//! 等別的 session：它停下來、做完，或在等使用者。每次重讀狀態檔，沒有常駐行程。

use std::thread;
use std::time::{Duration, Instant};

use clap::ValueEnum;

use crate::actions::{Context, approval};
use crate::model::approval::Item;
use crate::model::session::{Session, State};
use am_core::problem::Outcome;

const POLL: Duration = Duration::from_millis(500);

/// 等到什麼時候
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, ValueEnum)]
pub enum Until {
    /// Nothing is running: it finished, failed, or stopped to ask
    #[default]
    Idle,
    /// It finished its work
    Done,
    /// It waits for the user: a permission, a plan, or a card to answer
    NeedsUser,
}

impl Until {
    fn met(self, context: &Context, session: &Session, state: State) -> Outcome<bool> {
        let running = matches!(state, State::Running | State::WaitingLimit | State::InTerminal);
        Ok(match self {
            Self::Idle => !running,
            Self::Done => state == State::Done,
            Self::NeedsUser => {
                matches!(state, State::Asking | State::Planned | State::NeedsApproval)
                    || (!running && has_card(context, session)?)
            }
        })
    }
}

/// 它提出、還在等使用者的卡片
fn has_card(context: &Context, session: &Session) -> Outcome<bool> {
    let own = |one: &Item| one.waiting() && one.session.as_ref() == Some(&session.id);
    Ok(context.enabled("approval") && approval::list(context, None)?.iter().any(own))
}

/// 任一個到了就回傳是哪個與它的狀態；`limit` 內都沒有是 `None`
pub fn wait(context: &Context, all: &[Session], until: Until, limit: Duration) -> Outcome<Option<(Session, State)>> {
    let began = Instant::now();
    loop {
        for one in all {
            // 途中被移除的話就說找不到，不要等到時間到
            let found = context.store.find(&one.id)?;
            let state = context.store.state(&found.id)?;
            if until.met(context, &found, state)? {
                return Ok(Some((found, state)));
            }
        }
        let left = limit.saturating_sub(began.elapsed());
        if left.is_zero() {
            return Ok(None);
        }
        thread::sleep(left.min(POLL));
    }
}
