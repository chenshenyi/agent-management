//! 快速指令清單的列：每個指令一列（展開看內容與輸出），最下面是近期刪除。

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

use jiff::tz::TimeZone;
use jiff::{Timestamp, ZonedDateTime};

use crate::actions::background;
use crate::actions::quick::launch::{self, Standing};
use crate::actions::{Context, quick};
use crate::gui::addons::tabs::{folder, opens_menu};
use crate::gui::main::view::short;
use crate::model::approval::Item;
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

fn menu(one: &Quick, standing: Option<Standing>, running: bool) -> Vec<Action> {
    let mut found =
        vec![Action::new("run", tr("Run")), Action::new("edit", tr("Edit…")), Action::new("copy", tr("Copy to…"))];
    if running {
        found.insert(0, Action::new("stop", tr("Stop")));
    }
    if one.definition.schedule.is_some() {
        let (id, title) = if one.paused { ("resume", tr("Resume schedule")) } else { ("pause", tr("Pause schedule")) };
        found.push(Action::new(id, title));
        found.extend(standing.map(|now| match now {
            Standing::Off | Standing::Stale => Action::new("launch", tr("Also run while the window is closed…")),
            Standing::Waiting | Standing::On => Action::new("launch-off", tr("Only run while the window is open")),
        }));
    }
    found.push(Action::new("remove", tr("Delete")));
    found
}

fn details(
    one: &Quick,
    standing: Option<Standing>,
    latest: Option<&background::Run>,
    now: &ZonedDateTime,
    here: Option<&Path>,
) -> Vec<TabRow> {
    let job = &one.definition.job;
    let mut found: Vec<TabRow> = job.text().lines().map(|text| line(text.to_owned(), "")).collect();
    let place = &one.definition.directory;
    if here != Some(place.as_path()) {
        found.push(TabRow::note(trf!("From {folder}", folder = folder(place))));
    }
    if let Some(schedule) = &one.definition.schedule {
        let next =
            one.next(now).map_or_else(|| tr("Paused").to_owned(), |next| trf!("Next: {clock}", clock = clock(&next)));
        found.push(TabRow::note(trf!("{schedule}, {next}", schedule = schedule.label(), next)));
    }
    if let Some(text) = standing.and_then(Standing::label) {
        found.push(line(text.to_owned(), if standing == Some(Standing::Stale) { "warning" } else { "muted" }));
    }
    if !one.definition.only_if.is_empty() {
        found.push(TabRow::note(trf!("Only if this succeeds: {command}", command = one.definition.only_if)));
    }
    if let Some(skipped) = one.skipped {
        let text = quick::due::skipped_text(skipped.code);
        found.push(TabRow::note(format!("{}  {text}", unix_clock(skipped.at))));
    }
    if !one.problem.is_empty() {
        found.push(line(trf!("The last scheduled run did not happen: {problem}", problem = one.problem), "danger"));
    }
    if let Some(run) = latest {
        let started = unix_clock(run.started);
        found.push(line(trf!("started {started}, {state}", started, state = run.state.label()), tone(run.state)));
        if here != Some(run.directory.as_path()) {
            found.push(TabRow::note(trf!("Running in {folder}", folder = folder(&run.directory))));
        }
        found.extend(background::tail(&run.log, TAIL).into_iter().map(TabRow::note));
    }
    found
}

/// 一個指令：一列，展開時下面多幾列
fn command(
    context: &Context,
    one: &Quick,
    (open, cards): (bool, Option<&[Item]>),
    now: &ZonedDateTime,
    here: Option<&Path>,
) -> Vec<TabRow> {
    let standing = cards.map(|cards| launch::standing(context, cards, one));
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
    let main =
        if running { Action::new("stop", tr("Stop")).icon("stop") } else { Action::new("run", tr("Run")).icon("play") };
    let buttons = vec![main, opens_menu()];
    let mut found = vec![TabRow {
        refer: format!("quick:{}", one.id),
        id: one.id.clone(),
        text: one.definition.name.clone(),
        detail,
        icon: if running { "spinner".to_owned() } else { String::new() },
        spin: state == Some(State::Running),
        detail_tone: if one.problem.is_empty() { String::new() } else { "danger".to_owned() },
        expanded: Some(open),
        buttons,
        menu: menu(one, standing, running),
        ..TabRow::default()
    }];
    if open {
        found.extend(details(one, standing, latest.as_ref(), now, here));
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
        text: tr("Recently deleted").to_owned(),
        detail: all.len().to_string(),
        tone: "muted".to_owned(),
        expanded: Some(open),
        // 有字的，不必猜圖示、也不必展開才找得到
        buttons: vec![Action { switch: true, ..Action::new("empty", tr("Empty…")) }],
        menu: vec![Action::new("empty", tr("Empty…"))],
        ..TabRow::default()
    }];
    let row = |one: &Deleted| {
        let days = one.days_left(now).unwrap_or_default();
        TabRow {
            id: one.quick.id.clone(),
            detail: trn!(days, "{days} day left" | "{days} days left"),
            buttons: vec![Action::new("restore", tr("Restore")).icon("undo")],
            menu: vec![Action::new("restore", tr("Restore")), Action::new("purge", tr("Delete for good…"))],
            ..TabRow::note(one.quick.definition.name.clone())
        }
    };
    found.extend(all.iter().filter(|_| open).map(row));
    found
}

/// 這個資料夾看得到的指令；沒給資料夾是全部，一個資料夾一組。`expanded` 是展開著的列
pub fn list(context: &Context, directory: Option<&Path>, expanded: &BTreeSet<String>) -> Outcome<Vec<TabRow>> {
    let now = Timestamp::now();
    let zoned = now.to_zoned_datetime(TimeZone::system());
    let here = directory.and_then(|one| fs::canonicalize(one).ok());
    let mut commands = quick::list(context, directory)?;
    if directory.is_none() {
        commands.sort_by(|one, other| one.definition.directory.cmp(&other.definition.directory));
    }
    // 沒有核可這個功能時不能放，也就不列
    let cards = context.enabled("approval").then(|| launch::cards(context)).transpose()?;
    let mut found = Vec::new();
    let mut group = None;
    for one in &commands {
        let place = &one.definition.directory;
        if directory.is_none() && group.replace(place) != Some(place) {
            found.push(TabRow { depth: 0, strong: true, ..TabRow::note(short(context, place)) });
        }
        found.extend(command(context, one, (expanded.contains(&one.id), cards.as_deref()), &zoned, here.as_deref()));
    }
    found.extend(deleted(&quick::deleted(context, directory)?, expanded.contains(DELETED), now));
    Ok(found)
}
