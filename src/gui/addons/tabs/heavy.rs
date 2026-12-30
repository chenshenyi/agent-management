//! 內建的佇列分頁：全部資料夾排隊的吃資源指令，在跑的在最上面、接著等的、最後是做完的；動作呼叫 `actions::heavy`（命令列同一組）。

use std::collections::BTreeSet;

use jiff::Timestamp;

use crate::actions::{Context, approval, heavy, quick};
use crate::model::background::{End, State};
use crate::model::heavy::{Board, Entry, Origin, clock};
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::trf;
use am_plugin::{Action, Field, Method, Plugin, Query, Response, TabRow};

/// 展開時顯示輸出的最後幾行
const TAIL: usize = 15;
/// 一次最多幾個的那一格
const PARALLEL: &str = "parallel";

pub struct Queue {
    context: Context,
    expanded: BTreeSet<String>,
}

const fn order(state: State) -> u8 {
    match state {
        State::Running => 0,
        State::Waiting => 1,
        State::Ended(_) | State::Interrupted => 2,
    }
}

/// 在跑的、照順序等的、做完的（新的在前）
fn sorted(board: &Board) -> Vec<&Entry> {
    let mut found: Vec<&Entry> = board.entries.iter().filter(|one| one.state.active()).collect();
    found.extend(board.entries.iter().rev().filter(|one| !one.state.active()));
    found.sort_by_key(|one| order(one.state));
    found
}

/// 一個指令那一列；`name` 是要顯示的字
fn row(one: &Entry, name: String, open: bool, now: Timestamp) -> TabRow {
    let took = one.ran(now).map(clock);
    // 失敗、逾時、停止的也看得到跑了多久
    let ended = || [Some(one.state.label()), took.clone()].into_iter().flatten().collect::<Vec<_>>().join(" · ");
    let (tone, detail) = match one.state {
        State::Waiting => ("", one.state.label()),
        State::Running => ("accent", took.clone().unwrap_or_default()),
        State::Ended(End::Exit(0)) => ("success", took.clone().unwrap_or_default()),
        State::Ended(End::Stopped) | State::Interrupted => ("muted", ended()),
        State::Ended(End::Exit(_) | End::TimedOut) => ("danger", ended()),
    };
    let running = one.state == State::Running;
    let stop = match one.state {
        State::Ended(_) | State::Interrupted => Vec::new(),
        State::Waiting => vec![Action::new("stop", tr("Take out of the queue")).icon("close")],
        State::Running => vec![Action::new("stop", tr("Stop")).icon("stop")],
    };
    let menu = stop.iter().map(|action| Action { icon: String::new(), ..action.clone() }).collect();
    TabRow {
        refer: format!("queue:{}", one.code),
        id: one.code.clone(),
        text: name,
        detail,
        icon: if running { "spinner".to_owned() } else { String::new() },
        spin: running,
        detail_tone: tone.to_owned(),
        expanded: Some(open),
        buttons: stop,
        menu,
        ..TabRow::default()
    }
}

impl Queue {
    pub const fn new(context: Context) -> Self {
        Self { context, expanded: BTreeSet::new() }
    }

    fn act(&mut self, query: &Query) -> Outcome {
        let item = query.item.as_deref().unwrap_or_default();
        let parallel = |step: fn(usize) -> usize| {
            heavy::set_parallel(&self.context, step(heavy::board(&self.context)?.rules.parallel))
        };
        match query.action.as_deref() {
            None if item.is_empty() => {}
            None => {
                if !self.expanded.remove(item) {
                    self.expanded.insert(item.to_owned());
                }
            }
            Some("stop") => heavy::stop(&self.context, item)?,
            Some("clear") => heavy::clear(&self.context)?,
            Some("pause") => heavy::set_paused(&self.context, true)?,
            Some("resume") => heavy::set_paused(&self.context, false)?,
            Some("fewer") => parallel(|count| count.saturating_sub(1))?,
            Some("more") => parallel(|count| count.saturating_add(1))?,
            Some("submit:parallel") => {
                let input = query.input.as_deref().unwrap_or_default();
                let count = input.trim().parse();
                let count = count.map_err(|_error| Problem::Refused(trf!("Not a number: {input}", input)))?;
                heavy::set_parallel(&self.context, count)?;
            }
            Some(other) => return Err(Problem::Refused(trf!("Unknown action: {action}", action = other))),
        }
        Ok(())
    }

    /// 誰排的
    fn source(&self, origin: &Origin) -> Option<String> {
        match origin {
            Origin::Session(id) => {
                let found = self.context.store.get(id).ok().flatten();
                found.map(|one| trf!("From session “{title}”", title = one.title))
            }
            Origin::Quick(_) => Some(tr("From a quick command").to_owned()),
            Origin::Card(_) => Some(tr("From an acceptance card").to_owned()),
            Origin::Person => None,
        }
    }

    fn details(&self, one: &Entry, now: Timestamp) -> Vec<TabRow> {
        // 標題就是整個指令時不重複；標題是誰排的（或只有第一行）時，指令列在最前面
        let titled = self.name(one) == one.command;
        let mut found: Vec<TabRow> =
            one.command.lines().filter(|_| !titled).map(|text| TabRow::note(text.to_owned())).collect();
        found.push(TabRow::note(one.directory.display().to_string()));
        found.extend(self.source(&one.origin).map(TabRow::note));
        let waited = |seconds| TabRow::note(trf!("Waited in line {time}", time = clock(seconds)));
        found.extend(one.waited(now).map(waited));
        found.extend(heavy::output(one, TAIL).into_iter().map(TabRow::note));
        found
    }

    /// 標題是誰排的：同時有好幾個 session 在排時，看指令分不出是哪一個的。
    /// 自己排的、排它的 session 已經刪掉的才用指令
    fn name(&self, one: &Entry) -> String {
        let named = match &one.origin {
            Origin::Quick(id) => quick::get(&self.context, id).ok().map(|quick| quick.definition.name),
            Origin::Card(id) => approval::get(&self.context, id).ok().map(|item| item.content.title),
            Origin::Session(id) => self.context.store.get(id).ok().flatten().map(|session| session.title),
            Origin::Person => None,
        };
        named.unwrap_or_else(|| one.command.lines().next().unwrap_or_default().to_owned())
    }

    fn list(&self, board: &Board, now: Timestamp) -> Response {
        let tasks = sorted(board);
        let rows = tasks.iter().flat_map(|one| {
            let open = self.expanded.contains(&one.code);
            let mut found = vec![row(one, self.name(one), open, now)];
            if open {
                found.extend(self.details(one, now));
            }
            found
        });
        let (running, waiting) = (board.count(State::Running), board.count(State::Waiting));
        let count = (running + waiting > 0).then(|| trf!("{running} running, {waiting} waiting", running, waiting));
        let (state, pause) = if board.rules.paused {
            let state = count.map_or_else(|| tr("Paused").to_owned(), |count| trf!("Paused · {count}", count));
            (Some(state), Action::new("resume", tr("Resume")))
        } else {
            let empty = || tasks.is_empty().then(|| tr("Nothing is queued.").to_owned());
            (count.or_else(empty), Action::new("pause", tr("Pause")))
        };
        // 沒有可清的時候變灰，不拿掉：旁邊的按鈕才不會移位
        let clear = Action::new("clear", tr("Clear ended")).disabled(tasks.iter().all(|one| one.state.active()));
        let parallel = board.rules.parallel;
        let steps = [
            Action::new("fewer", tr("One fewer")).icon("minus").disabled(parallel <= 1),
            Action::new("more", tr("One more")).icon("plus"),
        ];
        let field = Field {
            narrow: true,
            replace: true,
            inner: steps.into(),
            ..Field::text(PARALLEL, tr("At most this many at a time"), &parallel.to_string())
        };
        Response {
            rows: rows.collect(),
            lines: state.into_iter().collect(),
            footer: vec![pause, clear],
            fields: vec![field],
            ..Response::default()
        }
    }
}

impl Plugin for Queue {
    fn call(&mut self, method: Method, query: &Query) -> Result<Response, String> {
        if method != Method::Tab {
            return Ok(Response::default());
        }
        let message = self.act(query).map_or_else(|problem| problem.to_string(), |()| String::new());
        let board = heavy::board(&self.context).map_err(|problem| problem.to_string())?;
        Ok(Response { message, ..self.list(&board, Timestamp::now()) })
    }
}

#[cfg(test)]
mod tests {
    use jiff::Timestamp;

    use am_plugin::{Method, Plugin as _, Query, Response};

    use super::Queue;
    use crate::actions::{Context, session};
    use crate::model::background::{End, State};
    use crate::model::heavy::{Board, Entry, Origin, Rules};

    fn at(second: i64) -> Timestamp {
        Timestamp::from_second(second).unwrap()
    }

    fn entry(code: &str, state: State, start: Option<i64>, finish: Option<i64>) -> Entry {
        Entry {
            code: code.to_owned(),
            command: format!("make {code}\nsecond"),
            directory: "/repo".into(),
            origin: Origin::Person,
            state,
            start: start.map(at),
            finish: finish.map(at),
            log: "/nowhere".into(),
            added: Some(at(0)),
            limit: None,
        }
    }

    #[test]
    fn what_runs_comes_first_and_ended_ones_last() {
        let root = tempfile::tempdir().unwrap();
        let queue = Queue::new(Context::at(root.path()));
        let ended = |code, end| entry(code, State::Ended(end), Some(0), Some(3725));
        let mut board = Board {
            rules: Rules::default(),
            entries: vec![
                ended("old", End::Exit(0)),
                entry("slow", State::Ended(End::TimedOut), Some(1), Some(10)),
                ended("bad", End::Exit(101)),
                entry("lost", State::Interrupted, None, None),
                entry("first", State::Waiting, None, None),
                entry("now", State::Running, Some(1000), None),
                entry("second", State::Waiting, None, None),
            ],
        };
        let shown = queue.list(&board, at(1075));
        let rows: Vec<_> = shown.rows.iter().map(|one| (one.text.as_str(), one.detail.as_str())).collect();
        let expected = [
            ("make now", "1:15"),
            ("make first", "Waiting its turn"),
            ("make second", "Waiting its turn"),
            ("make lost", "Interrupted"),
            ("make bad", "Failed (exit code 101) · 1:02:05"),
            ("make slow", "Timed out · 0:09"),
            ("make old", "1:02:05"),
        ];
        assert_eq!(rows, expected);
        assert_eq!(shown.rows[0].refer, "queue:now");
        assert_eq!(shown.lines, ["1 running, 2 waiting"]);
        let ids =
            |response: &Response| response.footer.iter().map(|one| (one.id.clone(), one.disabled)).collect::<Vec<_>>();
        let button = |id: &str, disabled| (id.to_owned(), disabled);
        assert_eq!(ids(&shown), [button("pause", false), button("clear", false)]);
        assert!(shown.rows[0].buttons[0].id == "stop" && shown.rows[6].buttons.is_empty());

        // 等了多久寫在展開的部分
        board.entries = vec![entry("late", State::Ended(End::Exit(0)), Some(75), Some(80))];
        let mut open = Queue::new(Context::at(root.path()));
        open.expanded.insert("late".to_owned());
        assert!(open.list(&board, at(90)).rows.iter().any(|one| one.text == "Waited in line 1:15"));

        board.entries.clear();
        assert_eq!(queue.list(&board, at(0)).lines, ["Nothing is queued."]);
        board.rules.paused = true;
        let paused = queue.list(&board, at(0));
        assert_eq!(ids(&paused), [button("resume", false), button("clear", true)]);
        assert_eq!(paused.lines, ["Paused"]);
    }

    #[test]
    fn a_row_is_named_after_its_session_and_the_command_is_inside() {
        let root = tempfile::tempdir().unwrap();
        let context = Context::at(root.path());
        let session = session::create(&context, root.path(), "Fix the build", "go").unwrap();
        let mut queue = Queue::new(context);
        let from = |code, id: &str| Entry {
            command: format!("make {code}"),
            origin: Origin::Session(id.to_owned()),
            ..entry(code, State::Waiting, None, None)
        };
        let board =
            Board { rules: Rules::default(), entries: vec![from("here", &session.id), from("gone", "deleted")] };
        let texts = |tab: &Queue| tab.list(&board, at(0)).rows.into_iter().map(|one| one.text).collect::<Vec<_>>();
        assert_eq!(texts(&queue), ["Fix the build", "make gone"]);

        queue.expanded.extend(["here".to_owned(), "gone".to_owned()]);
        let shown = texts(&queue);
        assert_eq!(shown[..3], ["Fix the build", "make here", "/repo"]);
        // 標題已經是指令的不再列一次
        assert_eq!(shown.iter().filter(|text| *text == "make gone").count(), 1);
    }

    #[test]
    fn how_many_at_a_time_is_changed_in_place() {
        let root = tempfile::tempdir().unwrap();
        let mut queue = Queue::new(Context::at(root.path()));
        let mut ask = |action: &str, input: &str| {
            let query = Query { action: Some(action.to_owned()), input: Some(input.to_owned()), ..Query::default() };
            let found = queue.call(Method::Tab, &query).unwrap();
            (found.fields[0].value.clone(), found.message, found.fields[0].inner[0].disabled)
        };
        assert_eq!(ask("more", ""), ("2".to_owned(), String::new(), false));
        assert_eq!(ask("submit:parallel", " 12 ").0, "12");
        assert_eq!(ask("fewer", "").0, "11");
        // 看不懂的不改，畫面照原本的
        let unread = ask("submit:parallel", "many");
        assert!(unread.0 == "11" && unread.1.contains("many"));
        assert_eq!(ask("submit:parallel", "1"), ("1".to_owned(), String::new(), true));
        let none = ask("submit:parallel", "0");
        assert!(none.0 == "1" && !none.1.is_empty());
    }
}
