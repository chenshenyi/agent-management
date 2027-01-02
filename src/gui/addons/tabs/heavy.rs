//! 內建的佇列分頁：全部資料夾排隊的吃資源指令，分成在跑的、在等的與做完的；動作呼叫 `actions::heavy`（命令列同一組）。

use std::collections::BTreeSet;

use jiff::Timestamp;

use crate::actions::{Context, approval, heavy, quick};
use crate::model::background::{End, State};
use crate::model::heavy::{Board, Entry, Origin, clock};
use am_core::locale::{Msg, msg, tr};
use am_core::problem::{Outcome, Problem};
use am_core::trf;
use am_plugin::{Action, Field, Kind, Method, Plugin, Query, Response, TabRow};

/// 展開時顯示輸出的最後幾行
const TAIL: usize = 15;
/// 一次最多幾個的那一格
const PARALLEL: &str = "parallel";

pub struct Queue {
    context: Context,
    /// 展開的指令，與收起來的段落
    expanded: BTreeSet<String>,
}

/// 清單分成三段，各自可以收起來
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Part {
    Running,
    Waiting,
    Ended,
}

impl Part {
    const ALL: [Self; 3] = [Self::Running, Self::Waiting, Self::Ended];

    const fn of(state: State) -> Self {
        match state {
            State::Running => Self::Running,
            State::Waiting => Self::Waiting,
            State::Ended(_) | State::Interrupted => Self::Ended,
        }
    }

    /// 標題那一列的代號
    const fn id(self) -> &'static str {
        match self {
            Self::Running => "part:running",
            Self::Waiting => "part:waiting",
            Self::Ended => "part:ended",
        }
    }

    const fn title(self) -> Msg {
        match self {
            Self::Running => msg("Running"),
            Self::Waiting => msg("Waiting"),
            Self::Ended => msg("Ended"),
        }
    }

    /// 在跑的與等的照順序，做完的新的在前
    fn entries(self, board: &Board) -> Vec<&Entry> {
        let mut found: Vec<&Entry> = board.entries.iter().filter(|one| Self::of(one.state) == self).collect();
        if self == Self::Ended {
            found.reverse();
        }
        found
    }
}

/// 一個指令那一列；`name` 是要顯示的字
fn row(one: &Entry, name: String, open: bool, now: Timestamp) -> TabRow {
    let took = one.ran(now).map(clock);
    // 失敗、逾時、停止的也看得到跑了多久
    let ended = || [Some(one.state.label()), took.clone()].into_iter().flatten().collect::<Vec<_>>().join(" · ");
    let time = || took.clone().unwrap_or_default();
    let (icon, tone, detail) = match one.state {
        State::Waiting => ("clock", "muted", one.waited(now).map_or_default(clock)),
        State::Running => ("spinner", "accent", time()),
        State::Ended(End::Exit(0)) => ("check", "success", time()),
        State::Ended(End::Stopped) | State::Interrupted => ("minus", "muted", ended()),
        // 結束碼在展開的第一行，這裡放不下
        State::Ended(End::Exit(_)) => ("close", "danger", time()),
        State::Ended(End::TimedOut) => ("close", "danger", ended()),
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
        icon: icon.to_owned(),
        depth: 1,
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
        match query.action.as_deref() {
            None if item.is_empty() => {}
            // 段落的標題也在裡面：在的是收起來的
            None => {
                if !self.expanded.remove(item) {
                    self.expanded.insert(item.to_owned());
                }
            }
            Some("stop") => heavy::stop(&self.context, item)?,
            Some("clear") => heavy::clear(&self.context)?,
            Some("pause") => heavy::set_paused(&self.context, true)?,
            Some("resume") => heavy::set_paused(&self.context, false)?,
            Some("set:parallel") => {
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
        if let State::Ended(End::Exit(code)) = one.state
            && code != 0
        {
            found.insert(0, TabRow { tone: "danger".to_owned(), ..TabRow::note(one.state.label()) });
        }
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

    /// 一段：標題與底下的；沒有東西的不列
    fn part(&self, part: Part, board: &Board, now: Timestamp) -> Vec<TabRow> {
        let entries = part.entries(board);
        if entries.is_empty() {
            return Vec::new();
        }
        let open = !self.expanded.contains(part.id());
        let clear = (part == Part::Ended).then(|| Action::new("clear", tr("Clear ended")).icon("trash"));
        let mut found = vec![TabRow {
            id: part.id().to_owned(),
            text: part.title().tr().to_owned(),
            detail: entries.len().to_string(),
            strong: true,
            expanded: Some(open),
            buttons: clear.into_iter().collect(),
            ..TabRow::default()
        }];
        for one in entries.into_iter().filter(|_| open) {
            let shown = self.expanded.contains(&one.code);
            found.push(row(one, self.name(one), shown, now));
            if shown {
                found.extend(self.details(one, now).into_iter().map(|note| TabRow { depth: 2, ..note }));
            }
        }
        found
    }

    fn list(&self, board: &Board, now: Timestamp) -> Response {
        let rows = Part::ALL.into_iter().flat_map(|part| self.part(part, board, now));
        let idle = board.entries.is_empty();
        // 幾個在跑、幾個在等寫在各段的標題；暫停時才說，旁邊就是接續
        let (line, footer, corner) = if board.rules.paused {
            (Some(tr("Paused")), vec![Action::new("resume", tr("Resume")).checked(true)], Vec::new())
        } else {
            (idle.then(|| tr("Nothing is queued.")), Vec::new(), vec![Action::new("pause", tr("Pause")).icon("pause")])
        };
        let parallel = board.rules.parallel.to_string();
        let field = Field {
            replace: true,
            min: Some(1),
            ..Field::named(Kind::Number, PARALLEL, tr("At most this many at a time"), &parallel)
        };
        Response {
            rows: rows.collect(),
            lines: line.into_iter().map(str::to_owned).collect(),
            footer,
            corner,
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

    use am_plugin::{Action, Method, Plugin as _, Query};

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
            ("Running", "1"),
            ("make now", "1:15"),
            ("Waiting", "2"),
            ("make first", "17:55"),
            ("make second", "17:55"),
            ("Ended", "4"),
            ("make lost", "Interrupted"),
            ("make bad", "1:02:05"),
            ("make slow", "Timed out · 0:09"),
            ("make old", "1:02:05"),
        ];
        assert_eq!(rows, expected);
        assert_eq!(shown.rows[1].refer, "queue:now");
        assert_eq!(shown.lines, Vec::<String>::new());
        let ids = |buttons: &[Action]| buttons.iter().map(|one| one.id.clone()).collect::<Vec<_>>();
        assert_eq!((ids(&shown.corner), shown.footer.len()), (vec!["pause".to_owned()], 0));
        // 為什麼失敗寫在展開的第一行
        let mut failed = Queue::new(Context::at(root.path()));
        failed.expanded.insert("bad".to_owned());
        let inside = failed.list(&board, at(1075)).rows.into_iter().skip_while(|one| one.id != "bad").nth(1).unwrap();
        assert_eq!((inside.text.as_str(), inside.tone.as_str()), ("Failed (exit code 101)", "danger"));
        assert!(shown.rows[1].buttons[0].id == "stop" && shown.rows[9].buttons.is_empty());
        assert_eq!((shown.rows[5].buttons[0].id.as_str(), shown.rows[0].buttons.len()), ("clear", 0));
        // 收起來的只剩標題
        let mut folded = Queue::new(Context::at(root.path()));
        folded.expanded.insert("part:ended".to_owned());
        assert_eq!(folded.list(&board, at(1075)).rows.len(), 6);

        // 等了多久寫在展開的部分
        board.entries = vec![entry("late", State::Ended(End::Exit(0)), Some(75), Some(80))];
        let mut open = Queue::new(Context::at(root.path()));
        open.expanded.insert("late".to_owned());
        assert!(open.list(&board, at(90)).rows.iter().any(|one| one.text == "Waited in line 1:15"));

        board.entries.clear();
        assert_eq!(queue.list(&board, at(0)).lines, ["Nothing is queued."]);
        board.rules.paused = true;
        let paused = queue.list(&board, at(0));
        assert_eq!((ids(&paused.footer), paused.corner.len()), (vec!["resume".to_owned()], 0));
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
        assert_eq!(texts(&queue), ["Waiting", "Fix the build", "make gone"]);

        queue.expanded.extend(["here".to_owned(), "gone".to_owned()]);
        let shown = texts(&queue);
        assert_eq!(shown[1..4], ["Fix the build", "make here", "/repo"]);
        // 標題已經是指令的不再列一次
        assert_eq!(shown.iter().filter(|text| *text == "make gone").count(), 1);
    }

    #[test]
    fn how_many_at_a_time_is_changed_in_place() {
        let root = tempfile::tempdir().unwrap();
        let mut queue = Queue::new(Context::at(root.path()));
        let mut ask = |input: &str| {
            let action = Some("set:parallel".to_owned());
            let found = queue.call(Method::Tab, &Query { action, input: Some(input.to_owned()), ..Query::default() });
            let found = found.unwrap();
            (found.fields[0].value.clone(), found.message)
        };
        assert_eq!(ask("2"), ("2".to_owned(), String::new()));
        assert_eq!(ask(" 12 ").0, "12");
        // 看不懂的、少於一個的不改，畫面照原本的
        for odd in ["many", "0"] {
            let refused = ask(odd);
            assert!(refused.0 == "12" && !refused.1.is_empty(), "{refused:?}");
        }
    }
}
