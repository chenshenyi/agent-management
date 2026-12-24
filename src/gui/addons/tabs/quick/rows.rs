//! 快速指令清單的列：每個指令一列（展開看內容與輸出），最下面是近期刪除。

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

use jiff::tz::TimeZone;
use jiff::{Timestamp, ZonedDateTime};

use super::button;
use crate::actions::background;
use crate::actions::{Context, quick};
use crate::model::background::{End, State};
use crate::model::quick::{Deleted, Quick};
use crate::system::clock::clock as unix_clock;
use am_core::locale::tr;
use am_core::problem::Outcome;
use am_core::{trf, trn};
use am_plugin::{Action, TabRow};

/// 「近期刪除」那一列的代號
const DELETED: &str = "deleted";
/// 展開時顯示輸出的最後幾行
const TAIL: usize = 15;

fn line(text: String, tone: &str) -> TabRow {
    TabRow { text, tone: tone.to_owned(), depth: 1, ..TabRow::default() }
}

fn folder(path: &Path) -> String {
    path.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

fn clock(moment: &ZonedDateTime) -> String {
    moment.strftime("%m/%d %H:%M").to_string()
}

const fn tone(state: State) -> &'static str {
    match state {
        State::Running => "accent",
        State::Ended(End::Exit(0)) => "success",
        State::Waiting | State::Ended(End::Stopped) => "muted",
        State::Ended(End::Exit(_) | End::TimedOut) | State::Interrupted => "danger",
    }
}

fn menu(one: &Quick) -> Vec<Action> {
    let mut found =
        vec![button("run", tr("Run"), ""), button("edit", tr("Edit…"), ""), button("copy", tr("Copy to…"), "")];
    if one.definition.schedule.is_some() {
        let (id, title) = if one.paused { ("resume", tr("Resume schedule")) } else { ("pause", tr("Pause schedule")) };
        found.push(button(id, title, ""));
    }
    found.push(button("remove", tr("Delete"), ""));
    found
}

fn details(one: &Quick, latest: Option<&background::Run>, now: &ZonedDateTime, here: Option<&Path>) -> Vec<TabRow> {
    let job = &one.definition.job;
    let mut found: Vec<TabRow> = job.text().lines().map(|text| line(text.to_owned(), "")).collect();
    let place = &one.definition.directory;
    if here != Some(place.as_path()) {
        found.push(line(trf!("From {folder}", folder = folder(place)), "muted"));
    }
    if let Some(schedule) = &one.definition.schedule {
        let next =
            one.next(now).map_or_else(|| tr("Paused").to_owned(), |next| trf!("Next: {clock}", clock = clock(&next)));
        found.push(line(trf!("{schedule}, {next}", schedule = schedule.label(), next), "muted"));
    }
    if !one.definition.only_if.is_empty() {
        found.push(line(trf!("Only if this succeeds: {command}", command = one.definition.only_if), "muted"));
    }
    if let Some(skipped) = one.skipped {
        let text = quick::due::skipped_text(skipped.code);
        found.push(line(format!("{}  {text}", unix_clock(skipped.at)), "muted"));
    }
    if !one.problem.is_empty() {
        found.push(line(trf!("The last scheduled run did not happen: {problem}", problem = one.problem), "danger"));
    }
    if let Some(run) = latest {
        let started = unix_clock(run.started);
        found.push(line(trf!("started {started}, {state}", started, state = run.state.label()), tone(run.state)));
        if here != Some(run.directory.as_path()) {
            found.push(line(trf!("Running in {folder}", folder = folder(&run.directory)), "muted"));
        }
        found.extend(background::tail(&run.log, TAIL).into_iter().map(|text| line(text, "muted")));
    }
    found
}

/// 一個指令：一列，展開時下面多幾列
fn command(context: &Context, one: &Quick, open: bool, now: &ZonedDateTime, here: Option<&Path>) -> Vec<TabRow> {
    let latest = background::latest(context, &one.id, here);
    let state = latest.as_ref().map(|run| run.state);
    let running = state.is_some_and(State::active);
    // 後面有一排按鈕，只放得下一件事：最近一次的結果，沒跑過的寫下一次、來自哪個上層或種類
    let place = &one.definition.directory;
    let detail = state
        .map(State::label)
        .or_else(|| one.next(now).map(|next| clock(&next)))
        .or_else(|| (here != Some(place.as_path())).then(|| folder(place)))
        .unwrap_or_else(|| one.definition.job.label().to_owned());
    let mut buttons = vec![
        button("run", tr("Run"), "play"),
        button("copy", tr("Copy to…"), "copy"),
        button("remove", tr("Delete"), "close"),
    ];
    if running {
        buttons.insert(0, button("stop", tr("Stop"), "stop"));
    }
    let mut found = vec![TabRow {
        id: one.id.clone(),
        text: one.definition.name.clone(),
        detail,
        icon: if running { "spinner".to_owned() } else { String::new() },
        spin: state == Some(State::Running),
        tone: if one.problem.is_empty() { String::new() } else { "danger".to_owned() },
        expanded: Some(open),
        buttons,
        menu: menu(one),
        ..TabRow::default()
    }];
    if open {
        found.extend(details(one, latest.as_ref(), now, here));
    }
    found
}

/// 近期刪除：收著只有一列，展開才列出來
fn deleted(all: &[Deleted], open: bool, now: Timestamp) -> Vec<TabRow> {
    if all.is_empty() {
        return Vec::new();
    }
    let mut found = vec![TabRow {
        id: DELETED.to_owned(),
        text: trf!("Recently deleted ({count})", count = all.len()),
        tone: "muted".to_owned(),
        expanded: Some(open),
        ..TabRow::default()
    }];
    let row = |one: &Deleted| {
        let days = one.days_left(now).unwrap_or_default();
        TabRow {
            id: one.quick.id.clone(),
            detail: trn!(days, "{days} day left" | "{days} days left"),
            buttons: vec![button("restore", tr("Restore"), "undo")],
            menu: vec![button("restore", tr("Restore"), ""), button("purge", tr("Delete for good…"), "")],
            ..line(one.quick.definition.name.clone(), "muted")
        }
    };
    found.extend(all.iter().filter(|_| open).map(row));
    found
}

/// 這個資料夾看得到的指令；`expanded` 是展開著的列
pub fn list(context: &Context, directory: &Path, expanded: &BTreeSet<String>) -> Outcome<Vec<TabRow>> {
    let now = Timestamp::now();
    let zoned = now.to_zoned_datetime(TimeZone::system());
    let here = fs::canonicalize(directory).ok();
    let commands = quick::list(context, Some(directory))?;
    let mut found: Vec<TabRow> = commands
        .iter()
        .flat_map(|one| command(context, one, expanded.contains(&one.id), &zoned, here.as_deref()))
        .collect();
    found.extend(deleted(&quick::deleted(context, Some(directory))?, expanded.contains(DELETED), now));
    Ok(found)
}
