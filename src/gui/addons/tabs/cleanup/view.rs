//! 清理分頁畫的東西：範圍、每一處與裡面的項目、選了多少。

use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use super::{Cleanup, Place};
use crate::actions::Context;
use crate::actions::cleanup::{Group, explain};
use crate::gui::addons::tabs::folder;
use crate::model::plugins::size_text;
use am_clean::Item;
use am_core::locale::tr;
use am_core::time::ago;
use am_core::{trf, trn};
use am_plugin::{Action, Response, TabRow};

/// 項目那一列的代號開頭，後面是完整路徑；一處那一列是 [`key`]
pub(super) const ITEM: &str = "item:";

/// 家目錄底下的寫成 `~/…`
pub(super) fn short(context: &Context, path: &Path) -> String {
    let inside = path.strip_prefix(&context.local.home);
    inside.map_or_else(|_| path.display().to_string(), |rest| format!("~/{}", rest.display()))
}

/// 一處的代號：checkout 的路徑，用戶資料夾是固定的字
pub(super) fn key(group: &Group) -> String {
    group.checkout.as_ref().map_or_else(|| "home".to_owned(), |one| one.path.display().to_string())
}

/// 佔 `most` 的百分之幾
fn share(bytes: u64, most: u64) -> Option<u8> {
    u8::try_from(bytes.saturating_mul(100).checked_div(most)?).ok()
}

fn used(item: &Item) -> String {
    let seconds = item.used.and_then(|at| at.duration_since(UNIX_EPOCH).ok()).map(|age| age.as_secs());
    seconds.and_then(|at| i64::try_from(at).ok()).map_or_else(String::new, ago)
}

/// 展開後的說明：憑什麼清、完整的位置、要小心什麼
fn notes(context: &Context, item: &Item, now: SystemTime) -> Vec<TabRow> {
    let warn = |text: String| TabRow { tone: "warning".to_owned(), ..TabRow::note(text) };
    let mut found = vec![TabRow::note(explain(item.origin))];
    if item.repository {
        found.push(warn(tr("There is a git repo or worktree inside, so it cannot be cleaned here").to_owned()));
    }
    if item.shared > 0 {
        found.push(warn(trn!(
            count = item.shared,
            "{count} worktree uses it through a link" | "{count} worktrees use it through a link"
        )));
    }
    if item.recent(now) {
        found.push(TabRow::note(tr("Changed in the last 7 days, so it was not selected for you")));
    } else if item.in_use(now) {
        found.push(TabRow::note(tr("Its project was worked on in the last 7 days, so it was not selected for you")));
    }
    found.push(TabRow::note(format!("{} · {}", short(context, &item.path), used(item))));
    found.into_iter().map(|row| TabRow { depth: 2, ..row }).collect()
}

/// `most` 是這個範圍裡最大的那一個，長條照它的比例
fn item_rows(tab: &Cleanup, group: &Group, (item, most): (&Item, u64), now: SystemTime) -> Vec<TabRow> {
    let id = format!("{ITEM}{}", item.path.display());
    let name = group
        .checkout
        .as_ref()
        .and_then(|one| item.path.strip_prefix(&one.path).ok())
        .map_or_else(|| short(&tab.context, &item.path), |inside| inside.display().to_string());
    let open = tab.opened.contains(&id);
    let mut rows = vec![TabRow {
        text: name,
        // 時間寫在展開的說明裡：側欄最窄時兩個都放會把名稱擠斷
        detail: size_text(item.bytes),
        meter: share(item.bytes, most),
        depth: 1,
        checked: group.offered(item).then(|| tab.checked(group, item, now)),
        icon: if item.origin.safe() { String::new() } else { "question".to_owned() },
        expanded: Some(open),
        menu: vec![Action::new("reveal", tr("Show in Finder")), Action::new("copy", tr("Copy path"))],
        id,
        ..TabRow::default()
    }];
    if open {
        rows.extend(notes(&tab.context, item, now));
    }
    rows
}

fn group_rows(tab: &Cleanup, group: &Group, most: u64, now: SystemTime) -> Vec<TabRow> {
    let id = key(group);
    let open = !tab.folded.contains(&id);
    let total: u64 = group.items.iter().map(|one| one.bytes).sum();
    let name = group.checkout.as_ref().map_or_else(
        || tr("User folder").to_owned(),
        |one| match one.branch.as_str() {
            "" => folder(&one.path),
            branch => format!("{} · {branch}", folder(&one.path)),
        },
    );
    // 認得的都選了才算勾著；沒有認得的不給勾
    let mut known = group.items.iter().filter(|item| group.offered(item) && item.origin.safe()).peekable();
    let checked = known.peek().is_some().then(|| known.all(|item| tab.checked(group, item, now)));
    let mut rows = vec![TabRow {
        id,
        text: name,
        detail: size_text(total),
        checked,
        expanded: Some(open),
        strong: true,
        menu: vec![
            Action::new("all", tr("Select everything recognized")),
            Action::new("none", tr("Select nothing here")),
            Action::new("reveal", tr("Show in Finder")).disabled(group.checkout.is_none()),
        ],
        ..TabRow::default()
    }];
    if open {
        let working = group.working.then(|| tr("An agent is working here, so nothing can be cleaned now").to_owned());
        rows.extend(working.into_iter().chain(group.problem.clone()).map(TabRow::note));
        rows.extend(group.items.iter().flat_map(|item| item_rows(tab, group, (item, most), now)));
        if group.small > 0 {
            rows.push(TabRow::note(trf!("Smaller than 1 MB, not listed: {count}", count = group.small)));
        }
    }
    rows
}

pub(super) fn show(tab: &Cleanup) -> Response {
    let now = SystemTime::now();
    let (groups, busy, moving, said) = tab.seen();
    // 什麼都沒有的不佔一列，除非有話要說
    let worth = |group: &&Group| !group.items.is_empty() || group.problem.is_some();
    let most = groups.iter().flat_map(|group| &group.items).map(|one| one.bytes).max().unwrap_or_default();
    let rows: Vec<_> = groups.iter().filter(worth).flat_map(|group| group_rows(tab, group, most, now)).collect();
    let selected = tab.selected(&groups, now);
    let size = |items: &[&Item]| size_text(items.iter().map(|one| one.bytes).sum());
    let all: Vec<&Item> = groups.iter().flat_map(|group| &group.items).collect();
    let state = match (moving, busy) {
        (true, _) => tr("Moving to the Trash…").to_owned(),
        (_, true) => trf!("Analyzing… {size} so far", size = size(&all)),
        _ if all.is_empty() => tr("Nothing to clean here").to_owned(),
        _ => trf!("{selected} of {total} selected", selected = size(&selected), total = size(&all)),
    };
    let filter =
        |id, title, place| Action { section: "where".to_owned(), ..Action::new(id, title).checked(tab.place == place) };
    let clean = Action::new("clean", tr("Move to Trash…")).checked(true).disabled(busy || selected.is_empty());
    Response {
        filters: vec![
            filter("folder", tr("This folder"), Place::Folder),
            filter("everything", tr("All repos"), Place::All),
            filter("home", tr("User folder"), Place::Home),
        ],
        corner: vec![Action::new("again", tr("Analyze again")).icon("refresh").disabled(busy)],
        // 跟「選了多少」同一行；沒有東西可清時不畫
        footer: (!all.is_empty()).then_some(clean).into_iter().collect(),
        lines: said.into_iter().chain([state]).collect(),
        rows,
        pending: busy,
        ..Response::default()
    }
}
