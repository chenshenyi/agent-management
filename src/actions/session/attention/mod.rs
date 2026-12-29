//! 所有在等使用者的事。總覽頁、側欄的數字、系統通知與命令列 `waiting` 都用這一份；
//! 從哪裡來登記在 [`sources::SOURCES`]，新增一種不用改這裡。

mod sources;
mod watch;

use std::path::{Path, PathBuf};

use crate::actions::Context;
use crate::model::session::{Session, State, marks};
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};

pub use watch::Watch;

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
    /// 待辦裡只有使用者能做、或在等使用者的
    Todo,
    /// 有人請你 review 一個 MR
    Requested,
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
            Self::Todo => "todo",
            Self::Requested => "review_requested",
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
            Self::Todo => tr("For you to do"),
            Self::Requested => tr("Review requested"),
            Self::Suggested => tr("AI review to look at"),
            Self::Failed => tr("Failed"),
            Self::Done => tr("Finished"),
        }
    }
}

/// 點了打開哪裡
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Open {
    /// `Entry::id` 那個 session
    Session,
    /// 它的資料夾與核可分頁
    Approval,
    /// 它的資料夾與待辦分頁
    Todo,
    /// 它的資料夾裡 `Entry::id` 那則意見
    Comment,
    /// 它的資料夾與「改動」分頁裡這個打開著的 MR
    Opened(String),
    /// 抓下這個網址的 MR，打開它的資料夾與「改動」分頁
    Review(String),
    /// 設定頁的這一項；不屬於哪個資料夾
    Settings(&'static str),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// 這一次的代號：同一個 session 再做完一次是另一件事
    pub event: String,
    pub kind: Kind,
    /// session、核可項目或意見的 id，MR 是網址
    pub id: String,
    pub title: String,
    pub directory: PathBuf,
    /// Unix 秒
    pub at: Option<i64>,
    /// 失敗的看過之後還留在清單上，但不再算進數字
    pub seen: bool,
    /// 使用者關掉了這個 session 的通知
    pub quiet: bool,
    pub open: Open,
}

impl Entry {
    /// 算進數字、也值得通知
    pub const fn counts(&self) -> bool {
        !self.seen && !self.quiet
    }

    /// 能標成看過的是 session 的結果；其他的處理了才會消失
    pub fn dismissible(&self) -> bool {
        self.open == Open::Session && self.kind != Kind::Asking
    }

    /// 屬於哪個資料夾
    pub fn place(&self) -> Option<&Path> {
        (!matches!(self.open, Open::Settings(_))).then_some(&*self.directory)
    }
}

/// 收集到的；一種來源讀不了不影響其他的
#[derive(Debug, Default)]
pub struct Found {
    pub entries: Vec<Entry>,
    /// 第一個讀不了的原因
    pub problem: Option<Problem>,
}

pub fn count(entries: &[Entry]) -> usize {
    entries.iter().filter(|one| one.counts()).count()
}

/// 沒看過的在前，再照種類、新的在前
pub fn sort(entries: &mut [Entry]) {
    entries.sort_by(|one, other| {
        let order = |entry: &Entry| (entry.seen, entry.kind, entry.at.map_or(i64::MIN, i64::saturating_neg));
        order(one).cmp(&order(other)).then_with(|| one.title.cmp(&other.title))
    });
}

/// 照來源的表收集，還沒排序
pub fn collect(context: &Context, sessions: &[(Session, State)]) -> Found {
    let mut found = Found::default();
    for source in sources::SOURCES {
        if !source.extension.is_empty() && !context.enabled(source.extension) {
            continue;
        }
        match (source.collect)(context, sessions) {
            Ok(entries) => found.entries.extend(entries),
            Err(problem) => found.problem = found.problem.or(Some(problem)),
        }
    }
    found
}

pub fn list(context: &Context) -> Outcome<Found> {
    let mut all = Vec::new();
    for session in context.store.list()? {
        let state = context.store.state(&session.id)?;
        all.push((session, state));
    }
    let mut found = collect(context, &all);
    sort(&mut found.entries);
    Ok(found)
}

/// session 的結果全部標成看過；還要看的計畫留著
pub fn mark_all_seen(context: &Context) -> Outcome<usize> {
    let mut marked = 0_usize;
    for entry in list(context)?.entries {
        if !entry.seen && entry.dismissible() && entry.kind != Kind::Planned {
            marks::mark_seen(&context.store, &entry.id)?;
            marked = marked.saturating_add(1);
        }
    }
    Ok(marked)
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::thread;
    use std::time::Duration;

    use super::sources::since;
    use super::{Entry, Kind, count, mark_all_seen};
    use crate::actions::Context;
    use crate::actions::session::create;
    use crate::model::session::{Exit, Session, marks};

    fn finish(context: &Context, session: &Session, exit: &Exit) {
        // 檔案的修改時間要跟前一個記號分得開
        thread::sleep(Duration::from_millis(5));
        fs::create_dir_all(context.store.state_directory(&session.id)).unwrap();
        context.store.save_exit(&session.id, exit).unwrap();
    }

    fn list(context: &Context) -> Vec<Entry> {
        let found = super::list(context).unwrap();
        assert!(found.problem.is_none());
        found.entries
    }

    fn kinds(context: &Context) -> Vec<(Kind, bool)> {
        list(context).iter().map(|one| (one.kind, one.seen)).collect()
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
        let first = list(&context);
        assert_eq!((first.len(), count(&first), first[0].kind), (1, 1, Kind::Done));
        thread::sleep(Duration::from_millis(5));
        marks::mark_seen(&context.store, &session.id).unwrap();
        assert_eq!(kinds(&context), []);

        // 再做完一次是另一件事
        finish(&context, &session, &done);
        let second = list(&context);
        assert!(second.len() == 1 && second[0].event != first[0].event);

        // 失敗的看過了還留著，但不算進數字
        finish(&context, &session, &Exit { code: Some(1), ..Exit::default() });
        assert_eq!(kinds(&context), [(Kind::Failed, false)]);
        thread::sleep(Duration::from_millis(5));
        assert_eq!(mark_all_seen(&context).unwrap(), 1);
        let after = list(&context);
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
        let found = list(&context);
        assert_eq!((found.len(), count(&found), found[0].kind), (1, 0, Kind::Denied));
        marks::set_quiet(&context.store, &session.id, false).unwrap();
        assert_eq!(count(&list(&context)), 1);
    }
}
