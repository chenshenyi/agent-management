//! 內建的佇列分頁：全部資料夾排隊的吃資源指令，在跑的在最上面、接著等的、最後是做完的；動作呼叫 `actions::heavy`（命令列同一組）。

use std::collections::BTreeSet;
use std::path::Path;
use std::time::Duration;

use jiff::Timestamp;

use crate::actions::{Context, heavy, quick};
use crate::model::background::{End, State};
use crate::model::heavy::{Board, Entry, Origin};
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::trf;
use am_plugin::{Action, Method, Plugin, Prompt, Query, Response, TabRow};

const INTERVAL: Duration = Duration::from_secs(5);
/// 展開時顯示輸出的最後幾行
const TAIL: usize = 15;

pub struct Queue {
    context: Context,
    expanded: BTreeSet<String>,
}

fn button(id: &str, title: &str, icon: &str) -> Action {
    Action { id: id.to_owned(), title: title.to_owned(), icon: icon.to_owned(), ..Action::default() }
}

fn line(text: String) -> TabRow {
    TabRow { text, tone: "muted".to_owned(), depth: 1, ..TabRow::default() }
}

/// `75` 寫成 `1:15`
fn elapsed(from: Timestamp, to: Timestamp) -> String {
    let seconds = to.as_second().saturating_sub(from.as_second()).max(0);
    let part = |size: i64, wrap: i64| seconds.div_euclid(size).rem_euclid(wrap);
    if seconds >= 3600 {
        format!("{}:{:02}:{:02}", seconds.div_euclid(3600), part(60, 60), part(1, 60))
    } else {
        format!("{}:{:02}", part(60, 60), part(1, 60))
    }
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
    let took = || elapsed(one.start.unwrap_or(now), one.finish.unwrap_or(now));
    let (tone, detail) = match one.state {
        State::Waiting => ("", one.state.label()),
        State::Running => ("accent", took()),
        State::Ended(End::Exit(0)) => ("success", took()),
        State::Ended(End::Stopped) | State::Interrupted => ("muted", one.state.label()),
        State::Ended(End::Exit(_) | End::TimedOut) => ("danger", one.state.label()),
    };
    let running = one.state == State::Running;
    let stop = match one.state {
        State::Ended(_) | State::Interrupted => Vec::new(),
        State::Waiting => vec![button("stop", tr("Take out of the queue"), "close")],
        State::Running => vec![button("stop", tr("Stop"), "stop")],
    };
    let menu = stop.iter().map(|action| Action { icon: String::new(), ..action.clone() }).collect();
    TabRow {
        id: one.code.clone(),
        text: name,
        detail,
        icon: if running { "spinner".to_owned() } else { String::new() },
        spin: running,
        tone: tone.to_owned(),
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

    fn act(&mut self, directory: Option<&Path>, query: &Query) -> Outcome<Response> {
        let item = query.item.as_deref().unwrap_or_default();
        let input = query.input.as_deref().unwrap_or_default();
        let mut out = Response::default();
        match query.action.as_deref() {
            None if item.is_empty() => {}
            None => {
                if !self.expanded.remove(item) {
                    self.expanded.insert(item.to_owned());
                }
            }
            Some("submit") => {
                let place = directory.ok_or_else(|| Problem::Refused(tr("No folder is selected").to_owned()))?;
                heavy::add(&self.context, place, input, Origin::Person)?;
            }
            Some("stop") => heavy::stop(&self.context, item)?,
            Some("clear") => heavy::clear(&self.context)?,
            Some("pause") => heavy::set_paused(&self.context, true)?,
            Some("resume") => heavy::set_paused(&self.context, false)?,
            Some("parallel") => {
                out.prompt = Some(Prompt {
                    title: tr("How many may run at the same time").to_owned(),
                    value: heavy::board(&self.context)?.rules.parallel.to_string(),
                    action: "set-parallel".to_owned(),
                    ..Prompt::default()
                });
            }
            Some("set-parallel") => {
                let count = input.trim().parse();
                let count = count.map_err(|_error| Problem::Refused(trf!("Not a number: {input}", input)))?;
                heavy::set_parallel(&self.context, count)?;
            }
            Some(other) => return Err(Problem::Refused(trf!("Unknown action: {action}", action = other))),
        }
        Ok(out)
    }

    /// 誰排的
    fn source(&self, origin: &Origin) -> Option<String> {
        match origin {
            Origin::Session(id) => {
                let found = self.context.store.get(id).ok().flatten();
                found.map(|one| trf!("From session “{title}”", title = one.title))
            }
            Origin::Quick(_) => Some(tr("From a quick command").to_owned()),
            Origin::Person => None,
        }
    }

    fn details(&self, one: &Entry) -> Vec<TabRow> {
        // 單行的跟標題一樣；快速指令的標題是名稱，指令另外列
        let titled = !matches!(one.origin, Origin::Quick(_)) && one.command.lines().count() <= 1;
        let mut found: Vec<TabRow> =
            one.command.lines().filter(|_| !titled).map(|text| line(text.to_owned())).collect();
        found.push(line(one.directory.display().to_string()));
        found.extend(self.source(&one.origin).map(line));
        found.extend(heavy::output(one, TAIL).into_iter().map(line));
        found
    }

    fn name(&self, one: &Entry) -> String {
        let quick = match &one.origin {
            Origin::Quick(id) => quick::get(&self.context, id).ok().map(|quick| quick.definition.name),
            Origin::Session(_) | Origin::Person => None,
        };
        quick.unwrap_or_else(|| one.command.lines().next().unwrap_or_default().to_owned())
    }

    fn list(&self, board: &Board, now: Timestamp) -> Response {
        let tasks = sorted(board);
        let rows = tasks.iter().flat_map(|one| {
            let open = self.expanded.contains(&one.code);
            let mut found = vec![row(one, self.name(one), open, now)];
            if open {
                found.extend(self.details(one));
            }
            found
        });
        let state = if board.rules.paused {
            tr("Paused: nothing new starts.").to_owned()
        } else {
            trf!(
                "{running} running, {waiting} waiting; at most {count} at a time",
                running = board.count(State::Running),
                waiting = board.count(State::Waiting),
                count = board.rules.parallel
            )
        };
        let footer =
            if board.rules.paused { button("resume", tr("Resume"), "") } else { button("pause", tr("Pause"), "") };
        let mut more = vec![button("parallel", tr("At a time…"), "")];
        if tasks.iter().any(|one| !one.state.active()) {
            more.push(button("clear", tr("Clear ended"), ""));
        }
        Response { rows: rows.collect(), lines: vec![state], footer: vec![footer], more, ..Response::default() }
    }

    fn show(&self) -> Outcome<Response> {
        let shown = self.list(&heavy::board(&self.context)?, Timestamp::now());
        Ok(Response { placeholder: tr("Heavy command to queue (Enter)").to_owned(), ..shown })
    }
}

impl Plugin for Queue {
    fn interval(&self) -> Duration {
        INTERVAL
    }

    fn call(&mut self, method: Method, query: &Query) -> Result<Response, String> {
        if method != Method::Tab {
            return Ok(Response::default());
        }
        let failed = |problem: Problem| Response { message: problem.to_string(), ..Response::default() };
        let Response { message, prompt, .. } = self.act(query.directory.as_deref(), query).unwrap_or_else(failed);
        let shown = self.show().map_err(|problem| problem.to_string())?;
        Ok(Response { message, prompt, ..shown })
    }
}

#[cfg(test)]
mod tests {
    use jiff::Timestamp;

    use super::Queue;
    use crate::actions::Context;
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
            ("make bad", "Failed (exit code 101)"),
            ("make old", "1:02:05"),
        ];
        assert_eq!(rows, expected);
        assert_eq!(shown.lines, ["1 running, 2 waiting; at most 1 at a time"]);
        let ids = |response: &am_plugin::Response| {
            response.footer.iter().chain(&response.more).map(|one| one.id.clone()).collect::<Vec<_>>()
        };
        assert_eq!(ids(&shown), ["pause", "parallel", "clear"]);
        assert!(shown.rows[0].buttons[0].id == "stop" && shown.rows[5].buttons.is_empty());

        board.rules.paused = true;
        board.entries.clear();
        assert_eq!(ids(&queue.list(&board, at(0))), ["resume", "parallel"]);
    }
}
