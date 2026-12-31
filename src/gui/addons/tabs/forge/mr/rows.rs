//! MR 分頁的列：目前分支的 MR、要處理的與其他開啟中的。

use super::super::{entry, heading, referred};
use super::acting::{ASK_CLOSE, ASK_PICK, ASK_REVERT, OPEN_MERGE, OPEN_REVIEW};
use crate::gui::addons::tabs::{THREAD, said};
use am_core::locale::tr;
use am_core::trf;
use am_forge::board::{Board, Current, Entry};
use am_plugin::{Action, TabRow};

/// 在 App 裡 review 的 MR：點了抓下來看，網頁收在右鍵
pub(super) const REVIEW: &str = "review:";
/// 最近合併的那個標題，點了展開
pub(super) const RECENT: &str = "recent";
/// 把網站上的未讀標成已讀
pub(super) const READ: &str = "read";

fn request(one: &Entry, depth: u32, reviewed: bool) -> TabRow {
    let row = entry(one, depth);
    if !reviewed {
        return row;
    }
    TabRow { id: format!("{REVIEW}{}", one.url), menu: vec![Action::new("web", tr("Open on the web"))], ..row }
}

/// 開啟中的 MR 右鍵能做的
fn open_request(one: &Entry, depth: u32, reviewed: bool) -> TabRow {
    let mut row = request(one, depth, reviewed);
    row.menu.extend([
        Action::new(OPEN_MERGE, tr("Merge…")),
        Action::new(OPEN_REVIEW, tr("Review…")),
        Action::new(ASK_CLOSE, tr("Close MR…")),
    ]);
    row
}

/// 合併過的 MR 右鍵能做的
fn landed(one: &Entry, depth: u32, reviewed: bool) -> TabRow {
    let mut row = request(one, depth, reviewed);
    row.menu.extend([
        Action::new(ASK_PICK, tr("Cherry-pick onto the current branch…")),
        Action::new(ASK_REVERT, tr("Revert on the current branch…")),
    ]);
    row
}

/// 要處理的一個 MR：每個原因是一個標籤，寫在右邊
fn pending(one: &Entry, reviewed: bool) -> TabRow {
    let row = open_request(one, 1, reviewed);
    let mut menu = row.menu.clone();
    menu.extend((!one.unread.is_empty()).then(|| Action::new(READ, tr("Mark as read on the website"))));
    TabRow {
        detail: one.reasons.iter().map(|reason| reason.label()).collect::<Vec<_>>().join(tr(", ")),
        detail_tone: one.reasons.first().map_or(one.tone, |reason| reason.tone()).to_owned(),
        menu,
        ..row
    }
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

/// 一列的代號拆成開頭（[`REVIEW`]、[`THREAD`]，其他是空的）與網址
pub(super) fn target(item: &str) -> (&'static str, &str) {
    let known = [REVIEW, THREAD].into_iter().find_map(|kind| Some((kind, item.strip_prefix(kind)?)));
    known.unwrap_or(("", item))
}

/// 目前分支的 MR 有新消息時要不要告訴選到的 session
pub(super) const FOLLOW: &str = "follow";

/// 目前分支的 MR 排最前面（分支名稱寫在清單上面那一行）。`follow` 是選到的 session 有沒有在盯目前分支的 MR；沒選 session 是 `None`。
/// `reviewed`：點 MR 是在 App 裡看，而不是用瀏覽器打開
pub(super) fn rows(board: &Board, reviewed: bool, follow: Option<bool>, recent: bool) -> Vec<TabRow> {
    let mut found = Vec::new();
    if let Some(current) = &board.current {
        let made = if current.open {
            open_request(&current.request, 0, reviewed)
        } else if current.merged.is_empty() {
            request(&current.request, 0, reviewed)
        } else {
            landed(&current.request, 0, reviewed)
        };
        let row = TabRow { strong: true, ..made };
        found.push(referred("mr", &current.request, row));
        found.extend(current.facts.iter().map(|one| TabRow {
            id: current.request.url.clone(),
            text: one.text.clone(),
            tone: one.tone.to_owned(),
            depth: 1,
            ..TabRow::default()
        }));
        found.extend(follow.filter(|_| current.open).map(|on| TabRow {
            id: FOLLOW.to_owned(),
            text: tr("Tell this session about news on the MR (uses quota)").to_owned(),
            checked: Some(on),
            depth: 1,
            ..TabRow::default()
        }));
        if !current.closes.is_empty() {
            found.push(TabRow::note(tr("Closed by merging")));
            found.extend(current.closes.iter().map(|one| {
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
        found.extend(board.pending.iter().map(|one| referred("mr", one, pending(one, reviewed))));
    }
    let rest: Vec<&Entry> = board.rest().collect();
    let others = if board.pending.is_empty() { tr("Open MRs") } else { tr("Other open MRs") };
    found.push(heading(others, rest.len()));
    found.extend(rest.into_iter().map(|one| referred("mr", one, open_request(one, 1, reviewed))));
    if !board.merged.is_empty() {
        let title = trf!("Recently merged into {branch}", branch = board.branch);
        let head = TabRow { id: RECENT.to_owned(), expanded: Some(recent), ..heading(&title, board.merged.len()) };
        found.push(head);
        let shown = board.merged.iter().filter(|_| recent);
        found.extend(shown.map(|one| referred("mr", one, landed(one, 1, reviewed))));
    }
    found
}

#[cfg(test)]
mod tests {
    use am_forge::board::feedback::{Check, Comment};
    use am_forge::board::pending::Reason;
    use am_forge::board::{Board, Current, Entry, Fact};

    use super::{FOLLOW, rows};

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
            rows(&board, false, None, false).into_iter().map(|row| (row.depth, row.text)).collect();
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
        let card = rows(&board, false, None, false).into_iter().find(|row| row.card).unwrap();
        assert_eq!((card.label.as_str(), card.body.chars().count()), ("Comment", 401));
        assert_eq!(shown, expected.map(|(depth, text)| (depth, text.to_owned())));
        let found = rows(&board, true, None, false).into_iter().filter(|row| !row.refer.is_empty());
        let referred: Vec<String> = found.map(|row| row.refer).collect();
        let wanted = ["mr:https://x/#1", "issue:https://x/#2", "mr:https://x/#3"];
        assert_eq!(referred, wanted);
        let asked = rows(&board, true, Some(true), false).into_iter().find(|row| row.text == "#3 t").unwrap();
        assert_eq!((asked.detail.as_str(), asked.detail_tone.as_str()), ("Waiting for your review, Unread", "warning"));
        let followed = rows(&board, true, Some(true), false).into_iter().find(|row| row.id == FOLLOW).unwrap();
        assert_eq!(followed.checked, Some(true));
        assert!(rows(&Board::default(), false, None, false).iter().any(|row| row.text == "This branch has no MR"));
    }
}
