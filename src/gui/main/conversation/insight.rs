//! 對話目前的狀況：每個 session 在背景跑的任務，與選到的 session 的 context 用量。

use std::collections::{BTreeMap, HashMap};
use std::sync::Mutex;

use jiff::Timestamp;
use slint::ComponentHandle as _;

use crate::actions::conversation::context::{Fill, amount};
use crate::actions::{Context, usage};
use crate::gui::Gui;
use crate::gui::main::view::sync;
use crate::gui::ui::{AppWindow, Insight, TaskRow};
use crate::model::session::store::OUTPUT;
use crate::model::session::{Session, State};
use am_chat::activity::{Activity, Kind, Task};
use am_core::locale::tr;
use am_core::trn;

/// 用到幾成以上換顏色提醒
const HIGH: u64 = 70;

/// session id → 在背景跑的任務；沒有的不列
pub type Background = BTreeMap<String, Vec<Task>>;

/// 執行中的 session 的輸出讀到哪裡；只讀新增的部分
#[derive(Debug, Default)]
pub struct Activities(Mutex<HashMap<String, Activity>>);

impl Activities {
    pub fn read(&self, context: &Context, sessions: &[(Session, State)]) -> Background {
        let Ok(mut held) = self.0.lock() else {
            return Background::new();
        };
        let working = |id: &str| sessions.iter().any(|(one, state)| one.id == id && state.working());
        held.retain(|id, _| working(id));
        let mut found = Background::new();
        for (session, _) in sessions.iter().filter(|(_, state)| state.working()) {
            let activity = held.entry(session.id.clone()).or_default();
            activity.refresh(&context.store.state_directory(&session.id).join(OUTPUT));
            if !activity.tasks().is_empty() {
                found.insert(session.id.clone(), activity.tasks().to_vec());
            }
        }
        found
    }
}

/// 放上選到的 session 的任務與用量
pub fn show(window: &AppWindow, fill: Option<Fill>, tasks: &[Task]) {
    let insight = window.global::<Insight<'_>>();
    let now = Timestamp::now().as_second();
    let rows = tasks.iter().map(|one| TaskRow {
        id: one.id.as_str().into(),
        agent: one.kind == Kind::Agent,
        text: one.description.as_str().into(),
        doing: one.doing.as_str().into(),
        elapsed: usage::span(now.saturating_sub(one.started)).into(),
    });
    sync(&insight.get_tasks(), rows.collect(), PartialEq::eq, |model| insight.set_tasks(model));
    insight.set_tasks_label(
        trn!(n = tasks.len(), "{n} running in the background" | "{n} running in the background").into(),
    );
    let percent = fill.and_then(Fill::percent);
    let label = fill.map_or_default(|one| percent.map_or_else(|| amount(one.used), |share| format!("{share}%")));
    insight.set_context(label.into());
    insight.set_context_high(percent.is_some_and(|share| share >= HIGH));
    insight.set_context_hint(fill.map_or_default(|one| format!("{} · {}", tr("Context usage"), one.label())).into());
}

/// 背景任務的清單展開，或收成一行
pub fn fold(gui: &Gui, folded: bool) {
    if let Some(window) = gui.window.upgrade() {
        window.global::<Insight<'_>>().set_tasks_open(!folded);
    }
}
