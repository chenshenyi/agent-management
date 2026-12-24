//! 每個 session 在背景跑的任務，與選到的 session 的清單。

use std::collections::{BTreeMap, HashMap};
use std::sync::Mutex;

use jiff::Timestamp;
use slint::ComponentHandle as _;

use crate::actions::{Context, usage};
use crate::gui::Gui;
use crate::gui::main::view::sync;
use crate::gui::ui::{AppWindow, BackgroundTasks, TaskRow};
use crate::model::session::store::OUTPUT;
use crate::model::session::{Session, State};
use am_chat::activity::{Activity, Kind, Task};
use am_core::trn;

/// 這些功能屬於哪個 extension
pub const PLUGIN: &str = "tasks";

/// 執行中的 session 的輸出讀到哪裡；只讀新增的部分
#[derive(Debug, Default)]
pub struct Activities(Mutex<HashMap<String, Activity>>);

impl Activities {
    /// session id → 在背景跑的任務；沒有的不列。extension 移除時不讀任何輸出檔
    pub fn read(&self, context: &Context, sessions: &[(Session, State)]) -> BTreeMap<String, Vec<Task>> {
        let Ok(mut held) = self.0.lock() else {
            return BTreeMap::new();
        };
        if !context.enabled(PLUGIN) {
            held.clear();
            return BTreeMap::new();
        }
        let working = |id: &str| sessions.iter().any(|(one, state)| one.id == id && state.working());
        held.retain(|id, _| working(id));
        let mut found = BTreeMap::new();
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

/// 放上選到的 session 的任務
pub fn show(window: &AppWindow, tasks: &[Task]) {
    let shown = window.global::<BackgroundTasks<'_>>();
    let now = Timestamp::now().as_second();
    let rows = tasks.iter().map(|one| TaskRow {
        id: one.id.as_str().into(),
        agent: one.kind == Kind::Agent,
        text: one.description.as_str().into(),
        doing: one.doing.as_str().into(),
        elapsed: usage::span(now.saturating_sub(one.started)).into(),
    });
    sync(&shown.get_rows(), rows.collect(), PartialEq::eq, |model| shown.set_rows(model));
    shown.set_label(trn!(n = tasks.len(), "{n} running in the background" | "{n} running in the background").into());
}

/// 清單展開，或收成一行
pub fn fold(gui: &Gui, folded: bool) {
    if let Some(window) = gui.window.upgrade() {
        window.global::<BackgroundTasks<'_>>().set_expanded(!folded);
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::{Activities, PLUGIN};
    use crate::actions::{Context, session};
    use crate::model::session::State;
    use crate::model::session::store::OUTPUT;

    #[test]
    fn a_removed_extension_reads_no_output() {
        let root = tempfile::tempdir().unwrap();
        let mut context = Context::at(root.path());
        let made = session::create(&context, root.path(), "t", "").unwrap();
        let id = made.id.clone();
        let line = r#"{"type":"system","subtype":"background_tasks_changed","tasks":[{"task_id":"b1","task_type":"local_bash","description":"Run tests"}]}"#;
        fs::write(context.store.state_directory(&id).join(OUTPUT), format!("{line}\n")).unwrap();
        let (sessions, activities) = ([(made, State::Running)], Activities::default());
        assert_eq!(activities.read(&context, &sessions)[&id].len(), 1);
        context.config.plugins.disabled.push(PLUGIN.to_owned());
        assert!(activities.read(&context, &sessions).is_empty());
        assert!(activities.0.lock().unwrap().is_empty(), "讀到哪裡也不留");
    }
}
