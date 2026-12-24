//! 只規劃：claude 寫好的計畫先給使用者看，按了「照這個做」才離開規劃模式、動手改檔。

use std::fs;
use std::path::PathBuf;

use super::modes::{self, Change};
use crate::actions::refuse_agents;
use crate::actions::session::{self, Launch};
use crate::actions::{Context, config};
use crate::model::session::{Session, State};
use am_core::locale::{Msg, msg, tr};
use am_core::problem::{Outcome, Problem};

/// 最近一份計畫；等著看的時候狀態是 [`State::Planned`]
const PLAN: &str = "plan.md";
/// 權限模式的名稱
pub const MODE: &str = "plan";
const GO: Msg = msg("The plan is approved. Carry it out.");

fn path(context: &Context, id: &str) -> PathBuf {
    context.store.data_directory(id).join(PLAN)
}

pub fn save(context: &Context, id: &str, plan: &str) -> Outcome {
    let file = path(context, id);
    fs::write(&file, plan).map_err(|error| Problem::io(tr("write"), &file, &error))
}

/// 等著使用者看的計畫；`state` 不是等著看時是 `None`
pub fn waiting(context: &Context, id: &str, state: State) -> Option<String> {
    (state == State::Planned).then(|| fs::read_to_string(path(context, id)).ok()).flatten()
}

/// 照計畫做：這個 session 離開規劃模式，再請 claude 動手
pub fn approve(context: &Context, session: &Session) -> Outcome<Launch> {
    refuse_agents()?;
    if waiting(context, &session.id, context.store.state(&session.id)?).is_none() {
        return Err(Problem::Refused(tr("No plan is waiting for you").to_owned()));
    }
    // 設定本身就是只規劃時，清掉還是只規劃
    let inherited = config::config_for(context, &session.directory).claude.permission_mode;
    let mode = if inherited == MODE { "acceptEdits" } else { "" };
    let changed = modes::set(context, session, Change { mode: Some(mode), ..Change::default() })?;
    session::dispatch(context, &changed, GO.tr(), &[]).inspect_err(|_| {
        // 沒送出去：留在規劃模式，之後送的訊息才不會直接動手
        let before = Change { mode: session.permission_mode.as_deref().or(Some("")), ..Change::default() };
        drop(modes::set(context, session, before));
    })
}

#[cfg(test)]
mod tests {
    use super::{save, waiting};
    use crate::actions::{Context, session};
    use crate::model::session::{Exit, State};

    #[test]
    fn a_plan_waits_until_the_next_run() {
        let root = tempfile::tempdir().unwrap();
        let context = Context::at(root.path());
        let made = session::create(&context, root.path(), "", "").unwrap();
        save(&context, &made.id, "# Plan").unwrap();
        let waiting = || waiting(&context, &made.id, context.store.state(&made.id).unwrap());
        assert_eq!(waiting(), None);
        context.store.save_exit(&made.id, &Exit { code: Some(0), planned: true, ..Exit::default() }).unwrap();
        assert_eq!(context.store.state(&made.id).unwrap(), State::Planned);
        assert_eq!(waiting().as_deref(), Some("# Plan"));
        context.store.clear_outcome(&made.id).unwrap();
        assert_eq!(waiting(), None);
    }
}
