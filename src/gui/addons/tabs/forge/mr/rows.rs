//! MR 分頁的列：目前分支的 MR、要處理的與其他開啟中的。

use super::super::{entry, heading, referred};
use super::CHANGES;
use super::acting::{ASK_PICK, ASK_REVERT};
use super::desk::{ASK_CLOSE, EDIT, OPEN_MERGE, OPEN_REVIEW};
use super::facts::{CHECK, FIELD, check, checks_summary, fields, standing};
use crate::gui::addons::tabs::{THREAD, said};
use am_core::locale::tr;
use am_core::trf;
use am_forge::board::{Board, Current, Entry, Fact};
use am_forge::pull::detail::Detail;
use am_plugin::{Action, TabRow};

/// 一個 MR：點了在中間欄看它的全部，網頁收在右鍵
pub(super) const REVIEW: &str = "review:";
/// 最近合併的那個標題，點了展開
pub(super) const RECENT: &str = "recent";
/// 每一個檢查，點了展開
pub(super) const CHECKS: &str = "checks-fold";
/// 把網站上的未讀標成已讀
pub(super) const READ: &str = "read";

/// 使用者展開了哪些
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Shown {
    pub recent: bool,
    pub checks: bool,
    /// 改動可以抓下來在 App 裡看
    pub changes: bool,
}

pub(super) fn request(one: &Entry, depth: u32, shown: Shown) -> TabRow {
    let changes = shown.changes.then(|| Action::new(CHANGES, tr("View changes")));
    TabRow {
        id: format!("{REVIEW}{}", one.url),
        menu: changes.into_iter().chain([Action::new("web", tr("Open on the web"))]).collect(),
        ..entry(one, depth)
    }
}

/// 開啟中的 MR 右鍵能做的
pub(super) fn open_request(one: &Entry, depth: u32, shown: Shown) -> TabRow {
    let mut row = request(one, depth, shown);
    row.menu.extend([
        Action::new(OPEN_MERGE, tr("Merge…")),
        Action::new(OPEN_REVIEW, tr("Review…")),
        Action::new(EDIT, tr("Edit labels, people and milestone")),
        Action::new(ASK_CLOSE, tr("Close MR…")),
    ]);
    row
}

/// 合併過的 MR 右鍵能做的
pub(super) fn landed(one: &Entry, depth: u32, shown: Shown) -> TabRow {
    let mut row = request(one, depth, shown);
    row.menu.extend([
        Action::new(ASK_PICK, tr("Cherry-pick onto the current branch…")),
        Action::new(ASK_REVERT, tr("Revert on the current branch…")),
    ]);
    row
}

/// 要處理的一個 MR：每個原因是一個標籤，寫在右邊
pub(super) fn pending(one: &Entry, shown: Shown) -> TabRow {
    let row = open_request(one, 1, shown);
    let mut menu = row.menu.clone();
    menu.extend((!one.unread.is_empty()).then(|| Action::new(READ, tr("Mark as read on the website"))));
    TabRow {
        detail: one.reasons.iter().map(|reason| reason.label()).collect::<Vec<_>>().join(tr(", ")),
        detail_tone: one.reasons.first().map_or(one.tone, |reason| reason.tone()).to_owned(),
        menu,
        ..row
    }
}

/// 誰 review、標籤、指派與里程碑，點了就改；每一個檢查收在一列裡
fn of_detail(one: &Detail, unfolded: bool) -> Vec<TabRow> {
    let mut found = fields(one);
    if !one.checks.is_empty() {
        let (detail, tone) = checks_summary(&one.checks);
        found.push(TabRow {
            id: CHECKS.to_owned(),
            text: tr("Checks").to_owned(),
            detail,
            detail_tone: tone.to_owned(),
            expanded: Some(unfolded),
            depth: 1,
            ..TabRow::default()
        });
        found.extend(one.checks.iter().filter(|_| unfolded).map(|job| check(job, 2)));
    }
    found
}

/// 失敗的檢查與還沒處理的留言：每一個都能單獨交給 agent，標題那一列是全部
fn to_handle(current: &Current) -> Vec<TabRow> {
    let mut found = Vec::new();
    let send = |title: &str, count: usize, id: &str| TabRow {
        buttons: vec![Action::new(id, tr("Send all of them to the agent (uses quota)")).icon("sparkles")],
        ..heading(title, count)
    };
    if !current.failed.is_empty() {
        found.push(send(tr("Failed checks"), current.failed.len(), "checks"));
        found.extend(current.failed.iter().map(|one| TabRow {
            id: one.url.clone(),
            text: one.name.clone(),
            tone: "danger".to_owned(),
            depth: 1,
            buttons: vec![Action::new("checks", tr("Send the log to the agent (uses quota)")).icon("sparkles")],
            menu: vec![Action::new("web", tr("Open on the web"))],
            ..TabRow::default()
        }));
    }
    if !current.comments.is_empty() {
        found.push(send(tr("Comments to handle"), current.comments.len(), "comments"));
        found.extend(current.comments.iter().map(|one| TabRow {
            depth: 1,
            buttons: vec![Action::new("comments", tr("Send to the agent"))],
            ..said(one)
        }));
    }
    found
}

/// 一列的代號拆成開頭（[`REVIEW`]、[`THREAD`]、[`CHECK`]、[`FIELD`]，其他是空的）與後面的網址
pub(super) fn target(item: &str) -> (&'static str, &str) {
    let known = [REVIEW, THREAD, CHECK, FIELD].into_iter().find_map(|kind| Some((kind, item.strip_prefix(kind)?)));
    known.unwrap_or(("", item))
}

/// 目前分支的 MR 有新消息時要不要告訴選到的 session
pub(super) const FOLLOW: &str = "follow";

/// 目前分支的 MR 排最前面（分支名稱寫在清單上面那一行）。`follow` 是選到的 session 有沒有在盯目前分支的 MR；沒選 session 是 `None`。
/// `detail` 是目前分支那個 MR 的全部，還沒查到就先不列它的標籤、人與檢查
pub(super) fn rows(board: &Board, detail: Option<&Detail>, follow: Option<bool>, shown: Shown) -> Vec<TabRow> {
    let mut found = Vec::new();
    if let Some(current) = &board.current {
        let made = if current.open {
            open_request(&current.request, 0, shown)
        } else if current.merged.is_empty() {
            request(&current.request, 0, shown)
        } else {
            landed(&current.request, 0, shown)
        };
        let row = TabRow { strong: true, ..made };
        found.push(referred("mr", &current.request, row));
        let detail = detail.filter(|one| one.url == current.request.url);
        // 查到它的全部之後用那一份：檢查另有一列，會關掉的 issue 有標題
        let closes = detail.map_or(&current.closes, |one| &one.closes);
        let plain = |one: &Fact| TabRow { text: one.text.clone(), tone: one.tone.to_owned(), ..TabRow::default() };
        let facts = detail.map_or_else(|| current.facts.iter().map(plain).collect(), standing);
        let id = format!("{REVIEW}{}", current.request.url);
        found.extend(facts.into_iter().map(|fact| TabRow { id: id.clone(), depth: 1, ..fact }));
        if let Some(detail) = detail {
            found.extend(of_detail(detail, shown.checks));
        }
        found.extend(follow.filter(|_| current.open).map(|on| TabRow {
            id: FOLLOW.to_owned(),
            text: tr("Tell this session about news on the MR (uses quota)").to_owned(),
            checked: Some(on),
            depth: 1,
            ..TabRow::default()
        }));
        if !closes.is_empty() {
            found.push(TabRow::note(tr("Closed by merging")));
            found.extend(closes.iter().map(|one| {
                let menu = vec![Action::new("web", tr("Open on the web"))];
                referred("issue", one, TabRow { menu, ..entry(one, 1) })
            }));
        }
        found.extend(to_handle(current));
    } else {
        found.push(TabRow { depth: 0, ..TabRow::note(tr("This branch has no MR")) });
    }
    if !board.pending.is_empty() {
        found.push(heading(tr("To handle"), board.pending.len()));
        found.extend(board.pending.iter().map(|one| referred("mr", one, pending(one, shown))));
    }
    let rest: Vec<&Entry> = board.rest().collect();
    let others = if board.pending.is_empty() { tr("Open MRs") } else { tr("Other open MRs") };
    found.push(heading(others, rest.len()));
    found.extend(rest.into_iter().map(|one| referred("mr", one, open_request(one, 1, shown))));
    if !board.merged.is_empty() {
        let title = trf!("Recently merged into {branch}", branch = board.branch);
        let head =
            TabRow { id: RECENT.to_owned(), expanded: Some(shown.recent), ..heading(&title, board.merged.len()) };
        found.push(head);
        let listed = board.merged.iter().filter(|_| shown.recent);
        found.extend(listed.map(|one| referred("mr", one, landed(one, 1, shown))));
    }
    found
}

#[cfg(test)]
mod tests {
    use am_forge::board::feedback::{Check, Comment};
    use am_forge::board::pending::Reason;
    use am_forge::board::{Board, Current, Entry, Fact};
    use am_forge::pull::detail::Detail;

    use super::{FOLLOW, Shown, rows};
    use crate::gui::addons::tabs::forge::mr::page::tests::example;

    #[test]
    fn lays_out_the_current_branch_then_the_open_lists() {
        let entry = |reference: &str| Entry {
            reference: reference.to_owned(),
            title: "t".to_owned(),
            url: format!("https://x/{reference}"),
            ..Entry::default()
        };
        let board = Board {
            branch: "b".to_owned(),
            current: Some(Current {
                request: entry("#1"),
                open: true,
                base: "main".to_owned(),
                merged: String::new(),
                head: String::new(),
                facts: vec![Fact { text: "Checks: 1 passed".to_owned(), tone: "success" }],
                closes: vec![entry("#2")],
                failed: vec![Check { name: "test".to_owned(), url: "https://x/c".to_owned(), job: "1".to_owned() }],
                comments: vec![Comment { body: "漏".repeat(500), ..Comment::default() }],
            }),
            pending: vec![Entry { reasons: vec![Reason::ReviewRequested, Reason::Unread], ..entry("#3") }],
            ..Board::default()
        };
        let shown: Vec<(u32, String)> =
            rows(&board, None, None, Shown::default()).into_iter().map(|row| (row.depth, row.text)).collect();
        let expected = [
            (0, "#1 t"),
            (1, "Checks: 1 passed"),
            (1, "Closed by merging"),
            (1, "#2 t"),
            (0, "Failed checks"),
            (1, "test"),
            (0, "Comments to handle"),
            (1, ""),
            (0, "To handle"),
            (1, "#3 t"),
            (0, "Other open MRs"),
        ];
        let card = rows(&board, None, None, Shown::default()).into_iter().find(|row| row.card).unwrap();
        assert_eq!((card.label.as_str(), card.body.chars().count()), ("Comment", 401));
        assert_eq!(shown, expected.map(|(depth, text)| (depth, text.to_owned())));
        let found = rows(&board, None, None, Shown::default()).into_iter().filter(|row| !row.refer.is_empty());
        let referred: Vec<String> = found.map(|row| row.refer).collect();
        let wanted = ["mr:https://x/#1", "issue:https://x/#2", "mr:https://x/#3"];
        assert_eq!(referred, wanted);
        let asked =
            rows(&board, None, Some(true), Shown::default()).into_iter().find(|row| row.text == "#3 t").unwrap();
        assert_eq!((asked.detail.as_str(), asked.detail_tone.as_str()), ("Waiting for your review, Unread", "warning"));
        let followed =
            rows(&board, None, Some(true), Shown::default()).into_iter().find(|row| row.id == FOLLOW).unwrap();
        assert_eq!(followed.checked, Some(true));
        let empty = rows(&Board::default(), None, None, Shown::default());
        assert!(empty.iter().any(|row| row.text == "This branch has no MR"));
        // 查到它的全部之後多出標籤、人與檢查；別的 MR 的不列
        let all = Detail { url: "https://x/#1".to_owned(), ..example() };
        let listed = |one: &Detail, checks| rows(&board, Some(one), None, Shown { checks, ..Shown::default() }).len();
        assert_eq!(listed(&all, false), 11 + 5);
        assert_eq!(listed(&all, true), 11 + 5 + all.checks.len());
        assert_eq!(listed(&example(), true), 11);
    }
}
