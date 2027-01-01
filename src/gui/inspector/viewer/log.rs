//! 在中間欄看一個 CI 工作的 log：唯讀，打開時捲到失敗的地方，可以找字。GitLab 還在跑的工作定時重讀。

use std::path::Path;
use std::rc::Rc;
use std::time::{Duration, Instant};

use slint::ComponentHandle as _;

use super::find::{Seek, matches};
use super::source::Source;
use super::{fetch, render};
use crate::gui::Gui;
use crate::gui::inspector::{PAGE_VIEWER, with_window};
use crate::gui::ui::{AppWindow, Inspector};
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::{trf, trn};
use am_diff::{Kind, Line, note};
use am_forge::Forge;
use am_forge::runs::{self, log, took};

/// 還在跑的工作多久重讀一次
const AGAIN: Duration = Duration::from_secs(10);

/// 內容之外要顯示的
#[derive(Debug)]
pub(super) struct Shown {
    title: String,
    note: String,
    running: bool,
    /// 打開時要捲到第幾行（0 是不捲）
    target: i32,
}

/// 要連網；工作本身查得到而 log 還拿不到時（GitHub 要等它跑完）寫出原因，不算打不開
pub(super) fn read_log(repository: &Path, forge: Forge, job: u64) -> Outcome<(Vec<Line>, Shown)> {
    let found = runs::job(repository, forge, job).map_err(Problem::Fatal)?;
    let running = found.job.status.active();
    let facts = [found.job.state.clone(), found.job.seconds.map_or_default(took), found.run.label()];
    let facts: Vec<String> = facts.into_iter().filter(|one| !one.is_empty()).collect();
    let mut shown = Shown { title: found.job.name, note: facts.join(" · "), running, target: 0 };
    let read = match log::fetch(repository, forge, job) {
        Ok(read) => read,
        Err(problem) if running => {
            let why = tr("GitHub only has the log after the job has finished");
            let line = if forge == Forge::GitHub { why.to_owned() } else { problem };
            return Ok((vec![note(&line)], shown));
        }
        Err(problem) => return Err(Problem::Fatal(problem)),
    };
    let omitted = Some(read.omitted).filter(|&count| count > 0);
    let omitted = omitted.map(|count| {
        note(&trn!(count = count, "({count} earlier line is left out)" | "({count} earlier lines are left out)"))
    });
    // 沒有看得出的錯誤就看結尾
    let target = read.error.unwrap_or(read.lines.len());
    shown.target = i32::try_from(target).unwrap_or_default();
    let numbered = (1_usize..).zip(read.lines);
    let lines = numbered.map(|(number, text)| Line { old: None, new: Some(number), kind: Kind::Context, text });
    Ok((omitted.into_iter().chain(lines).collect(), shown))
}

/// 放上讀到的內容；重讀時捲動位置照舊
pub(super) fn put(gui: &Gui, lines: Vec<Line>, shown: Shown, fresh: bool) {
    {
        let mut state = gui.inspector.borrow_mut();
        state.view.live = shown.running;
        state.view.read = Some(Instant::now());
        state.view.lines = lines;
        state.view.colors.clear();
        if fresh {
            state.view.target = shown.target;
        }
    }
    with_window(gui, |_, inspector| {
        inspector.set_view_title(shown.title.as_str().into());
        inspector.set_view_path(shown.title.into());
        inspector.set_view_note(shown.note.into());
    });
    render(gui);
    if fresh {
        scroll(gui);
    }
}

fn scroll(gui: &Gui) {
    with_window(gui, |_, page| page.set_view_loaded(page.get_view_loaded().wrapping_add(1)));
}

/// 定時：看著的工作還在跑就重讀
pub fn follow(gui: &Gui) {
    let shown = gui.window.upgrade().is_some_and(|window| window.get_page() == PAGE_VIEWER);
    let source = {
        let mut state = gui.inspector.borrow_mut();
        let due = state.view.live && state.view.read.is_some_and(|at| at.elapsed() >= AGAIN);
        if !shown || !due || !matches!(state.viewing, Some(Source::Log { .. })) {
            return;
        }
        state.view.read = None;
        state.viewing.clone()
    };
    let Some(source) = source else {
        return;
    };
    fetch(gui, source, |done, outcome| match outcome {
        Ok(loaded) => super::show_loaded(done, loaded, false),
        Err(problem) => {
            done.inspector.borrow_mut().view.read = Some(Instant::now());
            with_window(done, |_, inspector| inspector.set_view_note(problem.to_string().into()));
        }
    });
}

/// 下一個要標的行：`all` 是找到的行號（由小到大），`now` 是現在標著的
fn choose(all: &[i32], now: i32, seek: Seek) -> Option<usize> {
    let last = all.len().checked_sub(1)?;
    Some(match seek {
        Seek::Here => all.iter().position(|&line| line >= now).unwrap_or(0),
        Seek::Next => all.iter().position(|&line| line > now).unwrap_or(0),
        Seek::Previous => all.iter().rposition(|&line| line < now).unwrap_or(last),
    })
}

/// 中間正在看的是不是 log
pub(super) fn shown(gui: &Gui) -> bool {
    let front = gui.window.upgrade().is_some_and(|window| window.get_page() == PAGE_VIEWER);
    front && matches!(gui.inspector.borrow().viewing, Some(Source::Log { .. }))
}

/// 打開尋找欄；給了 `text` 就找它，跟現在找的一樣就跳到下一處
pub(super) fn open(gui: &Gui, text: Option<&str>) {
    let mut query = String::new();
    let mut way = Seek::Here;
    with_window(gui, |_, inspector| {
        query = inspector.get_view_query().into();
        if let Some(text) = text {
            way = if query == text { Seek::Next } else { Seek::Here };
            text.clone_into(&mut query);
            inspector.set_view_query(text.into());
        }
        inspector.set_view_finding(true);
        inspector.set_view_asked(inspector.get_view_asked().wrapping_add(1));
    });
    seek(gui, &query, way);
}

/// 找到的那一行標起來捲過去，寫出是第幾個
fn seek(gui: &Gui, query: &str, seek: Seek) {
    let all: Vec<i32> = {
        let state = gui.inspector.borrow();
        let found = state.view.lines.iter().filter(|one| !matches(&one.text, query).is_empty());
        found.filter_map(|one| one.new.and_then(|number| i32::try_from(number).ok())).collect()
    };
    let chosen = choose(&all, gui.inspector.borrow().view.target, seek);
    let place = chosen.and_then(|index| all.get(index).map(|&line| (index.saturating_add(1), line)));
    let said = match place {
        Some((index, _)) => trf!("{index} of {total}", index, total = all.len()),
        None if query.is_empty() => String::new(),
        None => tr("No matches").to_owned(),
    };
    with_window(gui, |_, inspector| inspector.set_view_found(said.into()));
    if let Some((_, line)) = place {
        gui.inspector.borrow_mut().view.target = line;
        render(gui);
        scroll(gui);
    }
}

pub fn bind(window: &AppWindow, gui: &Rc<Gui>) {
    let found = Rc::clone(gui);
    window.global::<Inspector<'_>>().on_view_seek(move |query, way| {
        let way = match way {
            0 => Seek::Here,
            1 => Seek::Next,
            _ => Seek::Previous,
        };
        seek(&found, &query, way);
    });
}

/// 測試用：中間放著一份 log，不連網
#[cfg(test)]
pub fn example(gui: &Gui, lines: &[&str]) {
    let source = Source::Log { repository: "/nowhere".into(), forge: Forge::GitHub, job: 1 };
    gui.inspector.borrow_mut().viewing = Some(source);
    with_window(gui, |window, inspector| {
        inspector.set_view_log(true);
        window.set_page(PAGE_VIEWER);
    });
    let line = |(number, text): (usize, &&str)| Line {
        old: None,
        new: Some(number),
        kind: Kind::Context,
        text: (*text).to_owned(),
    };
    let shown = Shown { title: "test".to_owned(), note: String::new(), running: false, target: 0 };
    put(gui, (1_usize..).zip(lines).map(line).collect(), shown, true);
}

#[cfg(test)]
mod tests {
    use super::{Seek, choose};

    #[test]
    fn the_next_match_wraps_around() {
        let all = [3, 8, 20];
        for (now, seek, expected) in [
            (8, Seek::Here, Some(1)),
            (8, Seek::Next, Some(2)),
            (20, Seek::Next, Some(0)),
            (3, Seek::Previous, Some(2)),
            (9, Seek::Previous, Some(1)),
        ] {
            assert_eq!(choose(&all, now, seek), expected, "{now} {seek:?}");
        }
        assert_eq!(choose(&[], 1, Seek::Next), None);
    }
}
