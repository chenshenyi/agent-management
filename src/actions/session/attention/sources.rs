//! 待處理的來源，一種一個函式，登記在 [`SOURCES`]。只讀本機、不執行別的程式：視窗每次重讀狀態都會叫。

use std::collections::BTreeMap;
use std::iter;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use super::super::approval;
use super::{Entry, Kind, Open};
use crate::actions::claude::{self, status};
use crate::actions::remote::requested::{self, Asked};
use crate::actions::remote::review;
use crate::actions::{Context, approval as approvals, todo};
use crate::model::approval::{Item, kind};
use crate::model::remark::{self, Remark};
use crate::model::session::{Session, State, marks};
use crate::model::settings::CLAUDE_VERSION;
use am_core::problem::Outcome;
use am_core::trn;
use am_todo::Item as Task;
use jiff::Timestamp;

/// 全部的 session 由呼叫的人讀好，不用每個來源各讀一次
type Collect = fn(&Context, &[(Session, State)]) -> Outcome<Vec<Entry>>;

/// 一種來源
pub struct Source {
    /// 屬於哪個 extension：沒在用就不收；總覽自己的是空的
    pub extension: &'static str,
    pub collect: Collect,
}

pub const SOURCES: [Source; 6] = [
    Source { extension: "", collect: sessions },
    Source { extension: claude::PLUGIN, collect: |context, _| Ok(sign_in(context).into_iter().collect()) },
    Source { extension: "approval", collect: |context, _| approvals(context) },
    Source { extension: "todo", collect: |context, _| todos(context) },
    Source { extension: review::PLUGIN, collect: |context, _| review_requests(context) },
    Source { extension: "comments", collect: |context, _| suggested(context) },
];

/// 第一次用這個功能的時間：之前就結束的不算「還沒看」
const SINCE: &str = "attention.since";

fn seconds(time: SystemTime) -> Option<i64> {
    time.duration_since(UNIX_EPOCH).ok().and_then(|one| i64::try_from(one.as_secs()).ok())
}

pub(super) fn since(context: &Context) -> Outcome<SystemTime> {
    let path = context.local.state().join(SINCE);
    if let Some(found) = marks::modified(&path) {
        return Ok(found);
    }
    marks::touch(&path)?;
    Ok(marks::modified(&path).unwrap_or_else(SystemTime::now))
}

/// 等著使用者的 session
fn sessions(context: &Context, all: &[(Session, State)]) -> Outcome<Vec<Entry>> {
    let store = &context.store;
    let since = since(context)?;
    let mut found = Vec::new();
    for (session, state) in all {
        let kind = match state {
            State::Asking => Kind::Asking,
            State::Planned => Kind::Planned,
            State::NeedsApproval => Kind::Denied,
            State::Failed => Kind::Failed,
            State::Done => Kind::Done,
            // 使用者自己停的、會自己接著做的都不用處理
            State::Running | State::WaitingLimit | State::InTerminal | State::Interrupted | State::Idle => continue,
        };
        let (event, at, seen) = if kind == Kind::Asking {
            let request = approval::pending(context, &session.id).map_or_default(|one| one.id);
            (request, None, false)
        } else {
            let ended = store.ended(&session.id);
            let seen = ended.is_none_or(|ended| {
                ended <= since || marks::seen(store, &session.id).is_some_and(|looked| looked >= ended)
            });
            let stamp = ended.and_then(|one| one.duration_since(UNIX_EPOCH).ok()).unwrap_or_default();
            (stamp.as_nanos().to_string(), ended.and_then(seconds), seen)
        };
        if kind == Kind::Done && seen {
            continue;
        }
        found.push(Entry {
            event: format!("{}:{}:{event}", session.id, kind.name()),
            kind,
            id: session.id.clone(),
            title: session.title.clone(),
            directory: session.directory.clone(),
            at,
            seen,
            quiet: marks::quiet(store, &session.id),
            open: Open::Session,
        });
    }
    Ok(found)
}

/// 留言這類沒有標題的用內文第一行，再沒有就用分類的名稱
fn approval_title(item: &Item) -> String {
    let lines = iter::once(item.content.title.as_str()).chain(item.content.body.lines());
    let text = lines.map(str::trim).find(|line| !line.is_empty()).map(str::to_owned);
    text.unwrap_or_else(|| kind::find(&item.kind).map_or_default(|(_, one)| one.label.tr().to_owned()))
}

/// Claude Code 的登入要處理；看上次查到的，不執行 claude
fn sign_in(context: &Context) -> Option<Entry> {
    let (event, title) = status::reminder(context, seconds(SystemTime::now())?)?;
    Some(Entry {
        event,
        kind: Kind::SignIn,
        id: String::new(),
        title: format!("Claude Code · {title}"),
        directory: context.local.home.clone(),
        at: None,
        seen: false,
        quiet: false,
        open: Open::Settings(CLAUDE_VERSION),
    })
}

/// 等待核可的項目
fn approvals(context: &Context) -> Outcome<Vec<Entry>> {
    let items = approvals::list(context, None)?;
    let waiting = items.iter().filter(|one| one.waiting());
    let entry = |one: &Item| Entry {
        event: format!("approval:{}:{}", one.id, one.changed),
        kind: Kind::Approval,
        id: one.id.clone(),
        title: approval_title(one),
        directory: one.directory.clone(),
        at: Some(one.changed),
        seen: false,
        quiet: false,
        open: Open::Approval,
    };
    Ok(waiting.map(entry).collect())
}

/// 待辦裡要使用者做的；資料夾已經不在的打不開，不列
fn todos(context: &Context) -> Outcome<Vec<Entry>> {
    let entry = |directory: &PathBuf, one: &Task| {
        let wait = one.wait.as_ref();
        let what = wait.map_or_default(|wait| wait.what.as_str());
        Entry {
            event: format!("todo:{}:{what}", one.id),
            kind: Kind::Todo,
            id: one.id.clone(),
            title: if what.is_empty() { one.text.clone() } else { format!("{} · {what}", one.text) },
            directory: directory.clone(),
            at: one.created_at.parse().ok().map(Timestamp::as_second),
            seen: false,
            // 等的是核可卡片：卡片自己已經算一件
            quiet: wait.is_some_and(|wait| !wait.cards.is_empty()),
            open: Open::Todo,
        }
    };
    let mut lists = todo::load(context)?.lists;
    lists.retain(|_, items| items.iter().any(Task::asks_user));
    let folders = lists.iter().filter(|(directory, _)| directory.is_dir());
    Ok(folders.flat_map(|(at, items)| items.iter().filter(|one| one.asks_user()).map(|one| entry(at, one))).collect())
}

/// 請你 review 的 MR；看背景上次查到的
fn review_requests(context: &Context) -> Outcome<Vec<Entry>> {
    let entry = |(key, one): (String, Asked)| Entry {
        event: format!("review:{key}:{}", one.since),
        kind: Kind::Requested,
        id: one.url.clone(),
        title: one.title,
        directory: one.directory,
        at: Some(one.since),
        seen: false,
        quiet: false,
        open: Open::Review(one.url),
    };
    Ok(requested::list(context)?.into_iter().map(entry).collect())
}

/// AI review 找到、還沒決定要不要留的，一個 repo、一個 MR 各一則。資料夾已經不在、MR 已經關掉的不列：打不開，也就沒辦法決定
fn suggested(context: &Context) -> Outcome<Vec<Entry>> {
    let mut remarks = context.remarks.load()?;
    let undecided = |one: &Remark| one.state == remark::State::Suggested;
    remarks.requests.retain(|_, all| all.iter().any(undecided));
    // 平常沒有，不必每次重讀狀態都多讀一個檔案
    let mut opened = if remarks.requests.is_empty() || !context.enabled(review::PLUGIN) {
        BTreeMap::new()
    } else {
        context.reviews.load()?.requests
    };
    let folders = remarks.folders.into_iter().map(|(folder, all)| (folder.display().to_string(), folder, all, None));
    let requests = remarks.requests.into_iter().filter_map(|(key, all)| {
        let folder = opened.remove(&key)?.folders.into_iter().find(|one| one.is_dir())?;
        Some((key.clone(), folder, all, Some(key)))
    });
    let entry = |(place, directory, all, request): (String, PathBuf, Vec<Remark>, Option<String>)| {
        let waiting: Vec<&Remark> = all.iter().filter(|one| undecided(one)).collect();
        let at = waiting.iter().map(|one| one.created).max().filter(|_| directory.is_dir())?;
        Some(Entry {
            event: format!("ai-review:{place}:{at}"),
            kind: Kind::Suggested,
            id: waiting.first()?.id.clone(),
            title: trn!(count = waiting.len(), "The AI found {count} problem" | "The AI found {count} problems"),
            directory,
            at: Some(at),
            seen: false,
            quiet: false,
            open: request.map_or(Open::Comment, Open::Opened),
        })
    };
    Ok(folders.chain(requests).filter_map(entry).collect())
}
