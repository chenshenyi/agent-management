//! Git、GitHub 與 GitLab 分頁共用的「讓 AI review」：按鈕、挑看什麼與多仔細、進行中與結果的列。
//! 真正的工作在 `actions::remark::ai`，在背景跑。

use jiff::Timestamp;

use crate::actions::inspect::Target;
use crate::actions::remark::ai::{self, Level, Order};
use crate::actions::{Context, remark};
use crate::model::background::{End, State};
use crate::model::remark::{self as model, Topic};
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::{trf, trn};
use am_plugin::{Action, Choice, Choose, Open, Query, TabRow};

const START: &str = "ai:start";
const TOPIC: &str = "ai:topic";
const LEVEL: &str = "ai:level";
const STOP: &str = "ai:stop";
const CLOSE: &str = "ai:close";
/// 點了就打開第一個問題的那一列
const FOUND: &str = "ai:found";
/// 結果顯示多久（秒）；找到的問題一直都在
const SHOWN: i64 = 60 * 60;

/// 按了之後要主程式做的
#[derive(Debug, Default)]
pub(super) struct Next {
    pub(super) choose: Option<Choose>,
    pub(super) open: Option<Open>,
}

#[derive(Debug)]
pub(super) struct Reviewer {
    context: Context,
    /// 看的是 MR；一定要知道它合併進哪裡，不能改看本機的改動
    request: bool,
    /// 使用者收起來的那一次結果（開始時間）
    closed: Option<i64>,
}

fn button(id: &str, title: &str, icon: &str) -> Action {
    Action { id: id.to_owned(), title: title.to_owned(), icon: icon.to_owned(), ..Action::default() }
}

fn topics() -> Choose {
    let detail = |topic: Topic| match topic {
        Topic::Bugs => tr("Wrong results, crashes, missed cases"),
        Topic::Security => tr("Ways the change could be abused"),
        Topic::Cleanup => tr("What could be simpler or reuse existing code"),
    };
    let option = |topic: Topic| Choice {
        id: topic.name().to_owned(),
        text: topic.label().to_owned(),
        detail: detail(topic).to_owned(),
        depth: 0,
    };
    Choose {
        title: tr("What should the AI look for?").to_owned(),
        options: Topic::ALL.map(option).to_vec(),
        action: TOPIC.to_owned(),
        item: String::new(),
    }
}

fn levels(topic: Topic) -> Choose {
    let option = |level: Level| {
        let (text, detail) = match level {
            Level::Low => (tr("Quick"), tr("Uses the least quota")),
            Level::Medium => (tr("Normal"), tr("Uses more quota")),
            Level::High => (tr("Thorough"), tr("Slowest, uses the most quota")),
        };
        Choice { id: level.name().to_owned(), text: text.to_owned(), detail: detail.to_owned(), depth: 0 }
    };
    Choose {
        title: trf!("{topic}: how thorough?", topic = topic.label()),
        options: Level::ALL.map(option).to_vec(),
        action: LEVEL.to_owned(),
        item: topic.name().to_owned(),
    }
}

/// 打開第一個還沒決定的；分頁的資料夾只是 repo 的一部分時，先挑在裡面的
fn first(context: &Context, target: &Target) -> Outcome<Open> {
    let all = remark::list(context, &target.clone().into())?;
    let waiting: Vec<_> = all.iter().filter(|one| one.state == model::State::Suggested).collect();
    let inside = |place: &model::Place| {
        let file = remark::root(target).join(&place.path);
        file.strip_prefix(&target.directory).ok().map(|path| path.to_string_lossy().into_owned())
    };
    if let Some((path, place)) = waiting.iter().find_map(|one| Some((inside(&one.place)?, &one.place))) {
        let line = remark::current(&target.clone().into(), place).unwrap_or(place.line);
        return Ok(Open { path, line: u32::try_from(line).unwrap_or_default() });
    }
    let reason = waiting.first().map_or_else(
        || tr("There are no suggestions to decide on").to_owned(),
        |one| trf!("{path} is outside this folder", path = one.place.path),
    );
    Err(Problem::Refused(reason))
}

impl Reviewer {
    pub(super) const fn new(context: Context, request: bool) -> Self {
        Self { context, request, closed: None }
    }

    /// 用得了才有按鈕
    pub(super) fn toggle(&self, target: &Target) -> Option<Action> {
        if !self.context.enabled(ai::PLUGIN) {
            return None;
        }
        let running = ai::latest(&self.context, target).is_some_and(|(run, _)| run.state.active());
        let title = tr("Let the AI review the changes (uses quota)");
        Some(Action { checked: running, disabled: running, ..button(START, title, "eye") })
    }

    /// 是這裡的動作才做；`base` 是 MR 要合併進的分支
    pub(super) fn act(&mut self, target: &Target, query: &Query, base: Option<&str>) -> Option<Outcome<Next>> {
        let item = query.item.as_deref().unwrap_or_default();
        let action = query.action.as_deref().unwrap_or(item);
        let mut next = Next::default();
        let outcome = match action {
            START => {
                next.choose = Some(topics());
                Ok(())
            }
            TOPIC => {
                let chosen = query.input.as_deref().unwrap_or_default();
                next.choose = Topic::ALL.into_iter().find(|one| one.name() == chosen).map(levels);
                Ok(())
            }
            LEVEL => {
                let topic = Topic::ALL.into_iter().find(|one| one.name() == item)?;
                let level = Level::ALL.into_iter().find(|one| Some(one.name()) == query.input.as_deref())?;
                if self.request && base.is_none() {
                    let reason = tr("The MR of this branch is not known right now; refresh and try again");
                    return Some(Err(Problem::Refused(reason.to_owned())));
                }
                ai::start(&self.context, target, &Order { topic, level, base: base.map(str::to_owned) })
            }
            STOP => ai::stop(&self.context, target),
            CLOSE => {
                self.closed = ai::latest(&self.context, target).map(|(run, _)| run.started);
                Ok(())
            }
            FOUND => first(&self.context, target).map(|open| next.open = Some(open)),
            _ => return None,
        };
        Some(outcome.map(|()| next))
    }

    /// 進行中、結果與還沒決定的問題，放在分頁最上面
    pub(super) fn rows(&self, target: &Target) -> Vec<TabRow> {
        if !self.context.enabled(ai::PLUGIN) {
            return Vec::new();
        }
        let mut rows = Vec::new();
        if let Some((run, said)) = ai::latest(&self.context, target) {
            let recent = Timestamp::now().as_second().saturating_sub(run.started) < SHOWN;
            let mut said = said.into_iter();
            if run.state.active() {
                rows.push(TabRow {
                    text: tr("The AI is reviewing…").to_owned(),
                    icon: "spinner".to_owned(),
                    spin: true,
                    buttons: vec![button(STOP, tr("Stop the review"), "stop")],
                    ..TabRow::default()
                });
            } else if recent && self.closed != Some(run.started) && run.state != State::Ended(End::Stopped) {
                let succeeded = matches!(run.state, State::Ended(end) if end.succeeded());
                rows.push(TabRow {
                    text: said.next().unwrap_or_else(|| trf!("AI review: {state}", state = run.state.label())),
                    tone: if succeeded { "" } else { "danger" }.to_owned(),
                    buttons: vec![button(CLOSE, tr("Hide this result"), "close")],
                    ..TabRow::default()
                });
                rows.extend(said.map(|text| TabRow { text, depth: 1, tone: "muted".to_owned(), ..TabRow::default() }));
            }
        }
        let all = remark::list(&self.context, &target.clone().into()).unwrap_or_default();
        let waiting = all.iter().filter(|one| one.state == model::State::Suggested).count();
        if waiting > 0 {
            rows.push(TabRow {
                id: FOUND.to_owned(),
                text: trn!(count = waiting, "{count} AI suggestion to look at" | "{count} AI suggestions to look at"),
                tone: "accent".to_owned(),
                strong: true,
                ..TabRow::default()
            });
        }
        rows
    }
}
