//! 內建的 Pueue 分頁：全部資料夾排進 pueue 的指令，在跑的在最上面、接著等的、最後是做完的；動作呼叫 `actions::pueue`（命令列同一組）。

use std::collections::BTreeSet;
use std::path::Path;
use std::time::Duration;

use jiff::Timestamp;

use crate::actions::background;
use crate::actions::pueue::{self, Look};
use crate::actions::{Context, quick};
use crate::model::pueue::{Board, End, Origin, Phase, Task};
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

const fn order(phase: &Phase) -> u8 {
    match phase {
        Phase::Running { .. } => 0,
        Phase::Waiting => 1,
        Phase::Ended { .. } => 2,
    }
}

/// 在跑的、照順序等的、做完的（新的在前）
fn sorted(board: &Board) -> Vec<&Task> {
    let mut found: Vec<&Task> = board.tasks.iter().filter(|one| !one.phase.ended()).collect();
    found.extend(board.tasks.iter().rev().filter(|one| one.phase.ended()));
    found.sort_by_key(|one| order(&one.phase));
    found
}

/// 一個指令那一列；`name` 是要顯示的字
fn row(one: &Task, name: String, open: bool, now: Timestamp) -> TabRow {
    let (tone, detail) = match &one.phase {
        Phase::Waiting => ("", one.phase.label()),
        Phase::Running { start } => ("accent", elapsed(*start, now)),
        Phase::Ended { start, finish, end: End::Exit(0) } => ("success", elapsed(*start, *finish)),
        Phase::Ended { end: End::Killed, .. } => ("muted", one.phase.label()),
        Phase::Ended { .. } => ("danger", one.phase.label()),
    };
    let running = matches!(one.phase, Phase::Running { .. });
    let stop = match one.phase {
        Phase::Ended { .. } => Vec::new(),
        Phase::Waiting => vec![button("stop", tr("Take out of the queue"), "close")],
        Phase::Running { .. } => vec![button("stop", tr("Stop"), "stop")],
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

/// 沒辦法列清單時說明怎麼辦
fn notice(text: String) -> Response {
    Response { lines: vec![text], ..Response::default() }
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
                pueue::add(place, input, &Origin::Person)?;
            }
            Some("stop") => pueue::stop(item)?,
            Some("clear") => pueue::clear()?,
            Some("pause") => pueue::set_paused(true)?,
            Some("resume") => pueue::set_paused(false)?,
            Some("parallel") => {
                out.prompt = Some(Prompt {
                    title: tr("How many may run at the same time").to_owned(),
                    value: pueue::board()?.parallel.to_string(),
                    action: "set-parallel".to_owned(),
                    ..Prompt::default()
                });
            }
            Some("set-parallel") => {
                let count = input.trim().parse();
                let count = count.map_err(|_error| Problem::Refused(trf!("Not a number: {input}", input)))?;
                pueue::set_parallel(count)?;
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

    /// `latest`：是同一個快速指令最近的那一筆
    fn details(&self, one: &Task, latest: bool) -> Vec<TabRow> {
        // 單行的跟標題一樣；快速指令的是包過的，不必給人看
        let whole = !matches!(one.origin, Origin::Quick(_));
        let text = Some(&one.command).filter(|text| whole && text.lines().count() > 1);
        let mut found: Vec<TabRow> =
            text.into_iter().flat_map(|text| text.lines()).map(|text| line(text.to_owned())).collect();
        found.push(line(one.directory.clone()));
        found.extend(self.source(&one.origin).map(line));
        let output = match &one.origin {
            // 快速指令的輸出寫在它自己的記錄裡，這裡只有最近一次的
            Origin::Quick(_) if !latest => None,
            Origin::Quick(id) => {
                background::latest(&self.context, id, None).map(|run| background::tail(&run.log, TAIL))
            }
            Origin::Session(_) | Origin::Person => pueue::output(one, TAIL).ok(),
        };
        found.extend(output.into_iter().flatten().map(line));
        found
    }

    fn name(&self, one: &Task) -> String {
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
                let latest = board.tasks.iter().rev().find(|other| other.origin == one.origin);
                found.extend(self.details(one, latest == Some(*one)));
            }
            found
        });
        let state = if board.paused {
            tr("Paused: nothing new starts.").to_owned()
        } else {
            trf!(
                "{running} running, {waiting} waiting; at most {count} at a time",
                running = board.count("running"),
                waiting = board.count("waiting"),
                count = board.parallel
            )
        };
        let footer = if board.paused { button("resume", tr("Resume"), "") } else { button("pause", tr("Pause"), "") };
        let mut more = vec![button("parallel", tr("At a time…"), "")];
        if tasks.iter().any(|one| one.phase.ended()) {
            more.push(button("clear", tr("Clear ended"), ""));
        }
        Response { rows: rows.collect(), lines: vec![state], footer: vec![footer], more, ..Response::default() }
    }

    fn show(&self) -> Outcome<Response> {
        let shown = match pueue::look()? {
            Look::Missing => return Ok(notice(pueue::missing_text().to_owned())),
            Look::Asleep(_) => notice(tr("pueue is not running yet; it starts with the first command.").to_owned()),
            Look::Ready(board) => self.list(&board, Timestamp::now()),
        };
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
    use crate::model::pueue::{Board, End, Origin, Phase, Task};

    fn at(second: i64) -> Timestamp {
        Timestamp::from_second(second).unwrap()
    }

    fn task(code: &str, phase: Phase) -> Task {
        Task {
            code: code.to_owned(),
            number: 0,
            command: format!("make {code}\nsecond"),
            directory: "/repo".to_owned(),
            origin: Origin::Person,
            phase,
        }
    }

    #[test]
    fn what_runs_comes_first_and_ended_ones_last() {
        let root = tempfile::tempdir().unwrap();
        let queue = Queue::new(Context::at(root.path()));
        let ended = |end: End| Phase::Ended { start: at(0), finish: at(3725), end };
        let mut board = Board {
            fresh: false,
            paused: false,
            parallel: 1,
            tasks: vec![
                task("old", ended(End::Exit(0))),
                task("bad", ended(End::Exit(101))),
                task("first", Phase::Waiting),
                task("now", Phase::Running { start: at(1000) }),
                task("second", Phase::Waiting),
            ],
        };
        let shown = queue.list(&board, at(1075));
        let rows: Vec<_> = shown.rows.iter().map(|one| (one.text.as_str(), one.detail.as_str())).collect();
        let expected = [
            ("make now", "1:15"),
            ("make first", "Waiting its turn"),
            ("make second", "Waiting its turn"),
            ("make bad", "Failed (exit code 101)"),
            ("make old", "1:02:05"),
        ];
        assert_eq!(rows, expected);
        assert_eq!(shown.lines, ["1 running, 2 waiting; at most 1 at a time"]);
        let ids = |response: &am_plugin::Response| {
            response.footer.iter().chain(&response.more).map(|one| one.id.clone()).collect::<Vec<_>>()
        };
        assert_eq!(ids(&shown), ["pause", "parallel", "clear"]);
        assert!(shown.rows[0].buttons[0].id == "stop" && shown.rows[4].buttons.is_empty());

        board.paused = true;
        board.tasks.clear();
        assert_eq!(ids(&queue.list(&board, at(0))), ["resume", "parallel"]);
    }
}
