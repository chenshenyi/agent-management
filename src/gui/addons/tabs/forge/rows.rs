//! GitHub、GitLab 分頁的列：目前分支的 MR，與開啟中的 MR、issue。

use super::button;
use am_core::locale::tr;
use am_core::trf;
use am_forge::board::{Board, Current, Entry};
use am_plugin::TabRow;

/// 留言預覽最多幾個字
const PREVIEW: usize = 400;

fn heading(text: &str) -> TabRow {
    TabRow { text: text.to_owned(), strong: true, ..TabRow::default() }
}

fn muted(text: &str) -> TabRow {
    TabRow { text: text.to_owned(), depth: 1, tone: "muted".to_owned(), ..TabRow::default() }
}

/// 列的代號是網址：點了就打開它
fn entry(one: &Entry, depth: u32) -> TabRow {
    TabRow {
        id: one.url.clone(),
        text: format!("{} {}", one.reference, one.title),
        detail: one.note.clone(),
        tone: one.tone.to_owned(),
        depth,
        ..TabRow::default()
    }
}

/// 在 App 裡 review 的 MR：點了抓下來看，網頁收在右鍵
pub(super) const REVIEW: &str = "review:";

fn request(one: &Entry, depth: u32, reviewed: bool) -> TabRow {
    let row = entry(one, depth);
    if !reviewed {
        return row;
    }
    TabRow { id: format!("{REVIEW}{}", one.url), menu: vec![button("web", tr("Open on the web"), "")], ..row }
}

/// 失敗的檢查與還沒處理的留言：每一個都能單獨交給 agent，標題那一列是全部
fn to_handle(current: &Current) -> Vec<TabRow> {
    let mut found = Vec::new();
    let send = |title: String, id: &str| TabRow {
        text: title,
        depth: 1,
        buttons: vec![button(id, tr("Send all of them to the agent (uses quota)"), "sparkles")],
        ..TabRow::default()
    };
    if !current.failed.is_empty() {
        found.push(send(trf!("Failed checks ({count})", count = current.failed.len()), "checks"));
        found.extend(current.failed.iter().map(|one| TabRow {
            id: one.url.clone(),
            text: one.name.clone(),
            tone: "danger".to_owned(),
            depth: 2,
            buttons: vec![button("checks", tr("Send the log to the agent (uses quota)"), "sparkles")],
            ..TabRow::default()
        }));
    }
    if !current.comments.is_empty() {
        found.push(send(trf!("Comments to handle ({count})", count = current.comments.len()), "comments"));
        found.extend(current.comments.iter().map(|one| {
            let place = one.place();
            let cut = one.body.chars().count() > PREVIEW;
            let preview: String = one.body.chars().take(PREVIEW).collect();
            TabRow {
                id: one.url.clone(),
                card: true,
                label: if place.is_empty() { tr("Comment").to_owned() } else { place },
                detail: one.author.clone(),
                body: if cut { format!("{preview}…") } else { preview },
                more: tr("Open on the web").to_owned(),
                depth: 1,
                buttons: vec![button("comments", tr("Send to the agent"), "")],
                ..TabRow::default()
            }
        }));
    }
    found
}

/// `reviewed`：點 MR 是在 App 裡看，而不是用瀏覽器打開
pub(super) fn rows(board: &Board, reviewed: bool) -> Vec<TabRow> {
    let mut found = vec![heading(&trf!("Current branch: {branch}", branch = board.branch))];
    if let Some(current) = &board.current {
        found.push(request(&current.request, 1, reviewed));
        found.extend(current.facts.iter().map(|one| TabRow {
            id: current.request.url.clone(),
            text: one.text.clone(),
            tone: one.tone.to_owned(),
            depth: 2,
            ..TabRow::default()
        }));
        if !current.closes.is_empty() {
            found.push(TabRow { depth: 2, ..muted(tr("Closed by merging")) });
            found.extend(current.closes.iter().map(|one| entry(one, 2)));
        }
        found.extend(to_handle(current));
    } else {
        found.push(muted(tr("This branch has no MR")));
    }
    let lists = [(tr("Open MRs"), &board.requests, reviewed), (tr("Open issues"), &board.issues, false)];
    for (title, list, inside) in lists {
        found.push(heading(&trf!("{title} ({list})", title, list = list.len())));
        found.extend(list.iter().map(|one| request(one, 1, inside)));
    }
    found
}

#[cfg(test)]
mod tests {
    use am_forge::board::feedback::{Check, Comment};
    use am_forge::board::{Board, Current, Entry, Fact};

    use super::rows;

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
                facts: vec![Fact { text: "Checks: 1 passed".to_owned(), tone: "success" }],
                closes: vec![entry("#2")],
                failed: vec![Check { name: "test".to_owned(), url: "https://x/c".to_owned(), job: "1".to_owned() }],
                comments: vec![Comment { body: "漏".repeat(500), ..Comment::default() }],
            }),
            issues: vec![entry("#2")],
            ..Board::default()
        };
        let shown: Vec<(u32, String)> = rows(&board, false).into_iter().map(|row| (row.depth, row.text)).collect();
        let expected = [
            (0, "Current branch: b"),
            (1, "#1 t"),
            (2, "Checks: 1 passed"),
            (2, "Closed by merging"),
            (2, "#2 t"),
            (1, "Failed checks (1)"),
            (2, "test"),
            (1, "Comments to handle (1)"),
            (1, ""),
            (0, "Open MRs (0)"),
            (0, "Open issues (1)"),
            (1, "#2 t"),
        ];
        let card = rows(&board, false).into_iter().find(|row| row.card).unwrap();
        assert_eq!((card.label.as_str(), card.body.chars().count()), ("Comment", 401));
        assert_eq!(shown, expected.map(|(depth, text)| (depth, text.to_owned())));
        assert!(rows(&Board::default(), false).iter().any(|row| row.text == "This branch has no MR"));
    }
}
