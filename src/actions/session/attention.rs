//! 所有在等使用者的事：要回答的、失敗的、做完還沒看的 session，以及等待核可的項目。
//! 總覽頁、側欄的數字與系統通知都用這一份。

use std::collections::HashSet;
use std::iter;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::actions::claude::status;
use crate::actions::{Context, approval as approvals};
use crate::model::approval::{Item, kind};
use crate::model::remark::{self, Remark};
use crate::model::session::{Session, State, marks};
use am_core::locale::tr;
use am_core::problem::Outcome;
use am_core::trn;

use super::approval;

/// 第一次用這個功能的時間：之前就結束的不算「還沒看」
const SINCE: &str = "attention.since";

/// 宣告的順序就是清單的順序
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    /// 停著等使用者回答能不能做
    Asking,
    /// Claude Code 沒登入或快到期：之後的都做不了
    SignIn,
    /// 計畫寫好了，等使用者看
    Planned,
    /// 有動作被拒絕，要在終端機確認
    Denied,
    /// 要送出的事等著核可
    Approval,
    /// AI review 找到的，等使用者決定要不要留
    Suggested,
    Failed,
    Done,
}

impl Kind {
    /// `--json` 裡的名稱
    pub const fn name(self) -> &'static str {
        match self {
            Self::Asking => "asking",
            Self::SignIn => "sign_in",
            Self::Planned => "plan_ready",
            Self::Denied => "needs_approval",
            Self::Approval => "approval",
            Self::Suggested => "ai_review",
            Self::Failed => "failed",
            Self::Done => "done",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Asking => tr("Waiting for your answer"),
            Self::SignIn => tr("Sign in again"),
            Self::Planned => tr("Plan to review"),
            Self::Denied => tr("Needs confirmation in a terminal"),
            Self::Approval => tr("Waiting for approval"),
            Self::Suggested => tr("AI review to look at"),
            Self::Failed => tr("Failed"),
            Self::Done => tr("Finished"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// 這一次的代號：同一個 session 再做完一次是另一件事
    pub event: String,
    pub kind: Kind,
    /// session 或核可項目的 id
    pub id: String,
    pub title: String,
    pub directory: PathBuf,
    /// Unix 秒
    pub at: Option<i64>,
    /// 失敗的看過之後還留在清單上，但不再算進數字
    pub seen: bool,
    /// 使用者關掉了這個 session 的通知
    pub quiet: bool,
}

impl Entry {
    /// 算進數字、也值得通知
    pub const fn counts(&self) -> bool {
        !self.seen && !self.quiet
    }
}

/// 找出要通知的：上次以來才出現的
#[derive(Debug, Default)]
pub struct Watch {
    /// 知道的事（`Entry::event`）；`None` 是還沒看過第一次
    known: Option<HashSet<String>>,
    /// 上一次才第一次看到的：再看到一次才算數，結束後馬上又接著跑的不通知
    fresh: HashSet<String>,
}

impl Watch {
    /// `present` 是使用者正看著視窗：不必通知，但記成知道了
    pub fn news(&mut self, entries: &[Entry], present: bool) -> Vec<Entry> {
        let counted = entries.iter().filter(|one| one.counts());
        let Some(known) = self.known.as_mut() else {
            // 開視窗時就在的不通知
            self.known = Some(counted.map(|one| one.event.clone()).collect());
            return Vec::new();
        };
        if present {
            known.extend(counted.map(|one| one.event.clone()));
            self.fresh.clear();
            return Vec::new();
        }
        let unknown = counted.filter(|one| !known.contains(&one.event));
        let (settled, fresh): (Vec<&Entry>, Vec<&Entry>) = unknown.partition(|one| self.fresh.contains(&one.event));
        known.extend(settled.iter().map(|one| one.event.clone()));
        self.fresh = fresh.into_iter().map(|one| one.event.clone()).collect();
        settled.into_iter().cloned().collect()
    }
}

pub fn count(entries: &[Entry]) -> usize {
    entries.iter().filter(|one| one.counts()).count()
}

fn seconds(time: SystemTime) -> Option<i64> {
    time.duration_since(UNIX_EPOCH).ok().and_then(|one| i64::try_from(one.as_secs()).ok())
}

fn since(context: &Context) -> Outcome<SystemTime> {
    let path = context.local.state().join(SINCE);
    if let Some(found) = marks::modified(&path) {
        return Ok(found);
    }
    marks::touch(&path)?;
    Ok(marks::modified(&path).unwrap_or_else(SystemTime::now))
}

/// 等著使用者的 session
pub fn sessions(context: &Context, all: &[(Session, State)]) -> Outcome<Vec<Entry>> {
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
pub fn sign_in(context: &Context) -> Option<Entry> {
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
    })
}

/// 等待核可的項目
pub fn approvals(items: &[Item]) -> Vec<Entry> {
    let waiting = items.iter().filter(|one| one.state.waiting());
    waiting
        .map(|one| Entry {
            event: format!("approval:{}:{}", one.id, one.changed),
            kind: Kind::Approval,
            id: one.id.clone(),
            title: approval_title(one),
            directory: one.directory.clone(),
            at: Some(one.changed),
            seen: false,
            quiet: false,
        })
        .collect()
}

/// AI review 找到、還沒決定要不要留的，一個 repo 一則；檔案讀不了時當作沒有。
/// 資料夾已經不在的不列：打不開，也就沒辦法決定
pub fn suggested(context: &Context) -> Vec<Entry> {
    if !context.enabled("comments") {
        return Vec::new();
    }
    let folders = context.remarks.load().unwrap_or_default().folders;
    let entry = |(directory, all): (PathBuf, Vec<Remark>)| {
        let waiting: Vec<&Remark> = all.iter().filter(|one| one.state == remark::State::Suggested).collect();
        let at = waiting.iter().map(|one| one.created).max().filter(|_| directory.is_dir())?;
        Some(Entry {
            event: format!("ai-review:{}:{at}", directory.display()),
            kind: Kind::Suggested,
            id: waiting.first()?.id.clone(),
            title: trn!(count = waiting.len(), "The AI found {count} problem" | "The AI found {count} problems"),
            directory,
            at: Some(at),
            seen: false,
            quiet: false,
        })
    };
    folders.into_iter().filter_map(entry).collect()
}

/// 沒看過的在前，再照種類、新的在前
pub fn sort(entries: &mut [Entry]) {
    entries.sort_by(|one, other| {
        let order = |entry: &Entry| (entry.seen, entry.kind, entry.at.map_or(i64::MIN, i64::saturating_neg));
        order(one).cmp(&order(other)).then_with(|| one.title.cmp(&other.title))
    });
}

pub fn list(context: &Context) -> Outcome<Vec<Entry>> {
    let mut all = Vec::new();
    for session in context.store.list()? {
        let state = context.store.state(&session.id)?;
        all.push((session, state));
    }
    let mut found = sessions(context, &all)?;
    found.extend(sign_in(context));
    found.extend(suggested(context));
    if context.enabled("approval") {
        found.extend(approvals(&approvals::list(context, None)?));
    }
    sort(&mut found);
    Ok(found)
}

/// 全部標成看過；要回答的與等待核可的處理了才會消失
pub fn mark_all_seen(context: &Context) -> Outcome<usize> {
    let mut marked = 0_usize;
    for entry in list(context)? {
        if !entry.seen && matches!(entry.kind, Kind::Denied | Kind::Failed | Kind::Done) {
            marks::mark_seen(&context.store, &entry.id)?;
            marked = marked.saturating_add(1);
        }
    }
    Ok(marked)
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::slice;
    use std::thread;
    use std::time::Duration;

    use super::{Entry, Kind, Watch, count, list, mark_all_seen, since};
    use crate::actions::Context;
    use crate::actions::session::create;
    use crate::model::session::{Exit, Session, marks};

    fn finish(context: &Context, session: &Session, exit: &Exit) {
        // 檔案的修改時間要跟前一個記號分得開
        thread::sleep(Duration::from_millis(5));
        fs::create_dir_all(context.store.state_directory(&session.id)).unwrap();
        context.store.save_exit(&session.id, exit).unwrap();
    }

    fn kinds(context: &Context) -> Vec<(Kind, bool)> {
        list(context).unwrap().iter().map(|one| (one.kind, one.seen)).collect()
    }

    #[test]
    fn results_wait_until_they_are_seen_and_come_back_with_the_next_one() {
        let root = tempfile::tempdir().unwrap();
        let context = Context::at(root.path());
        fs::create_dir_all(context.local.state()).unwrap();
        let session = create(&context, root.path(), "one", "").unwrap();
        let done = Exit { code: Some(0), ..Exit::default() };
        finish(&context, &session, &done);
        // 用這個功能之前就做完的不算
        since(&context).unwrap();
        assert_eq!(kinds(&context), []);

        finish(&context, &session, &done);
        let first = list(&context).unwrap();
        assert_eq!((first.len(), count(&first), first[0].kind), (1, 1, Kind::Done));
        thread::sleep(Duration::from_millis(5));
        marks::mark_seen(&context.store, &session.id).unwrap();
        assert_eq!(kinds(&context), []);

        // 再做完一次是另一件事
        finish(&context, &session, &done);
        let second = list(&context).unwrap();
        assert!(second.len() == 1 && second[0].event != first[0].event);

        // 失敗的看過了還留著，但不算進數字
        finish(&context, &session, &Exit { code: Some(1), ..Exit::default() });
        assert_eq!(kinds(&context), [(Kind::Failed, false)]);
        thread::sleep(Duration::from_millis(5));
        assert_eq!(mark_all_seen(&context).unwrap(), 1);
        let after = list(&context).unwrap();
        assert_eq!((after.len(), count(&after)), (1, 0));
    }

    #[test]
    fn a_quiet_session_is_listed_but_not_counted() {
        let root = tempfile::tempdir().unwrap();
        let context = Context::at(root.path());
        fs::create_dir_all(context.local.state()).unwrap();
        since(&context).unwrap();
        let session = create(&context, root.path(), "one", "").unwrap();
        finish(&context, &session, &Exit { denied: vec!["Bash".to_owned()], ..Exit::default() });
        marks::set_quiet(&context.store, &session.id, true).unwrap();
        let found = list(&context).unwrap();
        assert_eq!((found.len(), count(&found), found[0].kind), (1, 0, Kind::Denied));
        marks::set_quiet(&context.store, &session.id, false).unwrap();
        assert_eq!(count(&list(&context).unwrap()), 1);
    }

    fn entry(event: &str) -> Entry {
        Entry {
            event: event.to_owned(),
            kind: Kind::Done,
            id: event.to_owned(),
            title: String::new(),
            directory: "/".into(),
            at: None,
            seen: false,
            quiet: false,
        }
    }

    #[test]
    fn only_things_that_appear_while_away_and_stay_are_news() {
        let mut watch = Watch::default();
        let news = |state: &mut Watch, all: &[Entry], present| {
            state.news(all, present).into_iter().map(|one| one.event).collect::<Vec<_>>()
        };
        let [old, blink, stays, muted] = ["old", "blink", "stays", "muted"].map(entry);
        let muted = Entry { quiet: true, ..muted };
        assert_eq!(news(&mut watch, slice::from_ref(&old), false).len(), 0);
        assert_eq!(news(&mut watch, &[old.clone(), blink], false).len(), 0);
        assert_eq!(news(&mut watch, &[old.clone(), stays.clone(), muted.clone()], false).len(), 0);
        let all = [old, stays, muted, entry("seen on screen")];
        assert_eq!(news(&mut watch, &all[..3], false), ["stays"]);
        assert_eq!(news(&mut watch, &all[..3], false).len(), 0);
        // 看著視窗時出現的，切走之後也不再通知
        assert_eq!(news(&mut watch, &all, true).len(), 0);
        assert_eq!(news(&mut watch, &all, false).len(), 0);
        assert_eq!(news(&mut watch, &all, false).len(), 0);
    }
}
