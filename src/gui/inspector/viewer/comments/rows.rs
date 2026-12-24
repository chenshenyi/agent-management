//! 意見卡片在檔案畫面裡的位置：哪一列是哪一行、卡片插在哪裡。

use crate::gui::ui::ViewRow;
use crate::model::remark::{Remark, State as Progress};
use am_diff::{Kind, Line, note, wrap};
use am_forge::board::feedback::Comment;

/// 卡片一行放得下的寬度（以程式碼的欄計）與最多幾行
const CARD_COLUMNS: usize = 52;
const CARD_LINES: usize = 12;
const FILE_ROW: i32 = 4;
const CARD_ROW: i32 = 6;

/// `path` 在 `lines` 裡、改動之後（或被刪掉）的行
pub fn side<'lines>(
    lines: &'lines [Line],
    single: Option<&str>,
    path: &str,
    removed: bool,
) -> Vec<(usize, &'lines str)> {
    let mut current = single;
    let mut found = Vec::new();
    for line in lines {
        if line.kind == Kind::File {
            current = Some(&line.text);
        }
        let number = if removed { line.old.filter(|_| line.kind == Kind::Removed) } else { line.new };
        if current == Some(path)
            && let Some(number) = number
        {
            found.push((number, line.text.as_str()));
        }
    }
    found
}

/// 一則意見的列。跟程式碼一樣一行一列：高度不同的話，清單估的位置不準，增減時畫面會跳
pub fn card(one: &Remark) -> Vec<ViewRow> {
    let base = ViewRow {
        path: one.id.as_str().into(),
        open: one.state == Progress::Sent,
        suggested: one.state == Progress::Suggested,
        ..ViewRow::default()
    };
    laid(&one.body, &base)
}

/// 別人在網站上的一則留言
pub fn said(one: &Comment) -> Vec<ViewRow> {
    let base = ViewRow { path: one.url.as_str().into(), other: true, ..ViewRow::default() };
    laid(&format!("{}: {}", one.author, one.body), &base)
}

fn laid(body: &str, base: &ViewRow) -> Vec<ViewRow> {
    let lines: Vec<Line> = body.lines().map(note).collect();
    let mut lines = wrap(&lines.iter().collect::<Vec<_>>(), CARD_COLUMNS);
    if lines.len() > CARD_LINES {
        lines.truncate(CARD_LINES);
        lines.extend([note("…")]);
    }
    let last = lines.len().saturating_sub(1);
    let row = |(index, line): (usize, Line)| ViewRow {
        kind: CARD_ROW,
        edge: i32::from(index == 0) + 2 * i32::from(index == last),
        text: line.text.into(),
        ..base.clone()
    };
    lines.into_iter().enumerate().map(row).collect()
}

/// 在畫面上的一行：哪個檔案、是不是被刪掉的、行號
pub type Spot = (String, bool, usize);

/// 每一列是哪一行；折行的後半段跟著前一列，不是程式碼的列是 `None`
pub fn spots(rows: &[ViewRow], single: Option<&str>) -> Vec<Option<Spot>> {
    let mut path = single.map(str::to_owned);
    let mut last: Option<Spot> = None;
    rows.iter()
        .map(|row| {
            if row.kind == FILE_ROW {
                path = Some(row.path.to_string());
            }
            if row.kind > 2 {
                last = None;
                return None;
            }
            let removed = row.kind == 2;
            let number = if removed { &row.old } else { &row.new };
            if let Ok(number) = number.parse() {
                last = path.clone().map(|path| (path, removed, number));
            }
            last.clone()
        })
        .collect()
}

/// 把卡片插到各自那一行底下；`at` 是要捲到的列，跟著往下移
pub fn insert(
    rows: Vec<ViewRow>,
    single: Option<&str>,
    cards: &[(Spot, Vec<ViewRow>)],
    at: Option<usize>,
) -> (Vec<ViewRow>, Option<usize>) {
    if cards.is_empty() {
        return (rows, at);
    }
    let spots = spots(&rows, single);
    let mut placed = Vec::with_capacity(rows.len().saturating_add(cards.len()));
    let mut moved = at;
    for (index, row) in rows.into_iter().enumerate() {
        if at == Some(index) {
            moved = Some(placed.len());
        }
        placed.push(row);
        let here = spots.get(index).and_then(Option::as_ref);
        let ends = spots.get(index.saturating_add(1)).and_then(Option::as_ref) != here;
        if let Some(spot) = here.filter(|_| ends) {
            placed.extend(cards.iter().filter(|(wanted, _)| wanted == spot).flat_map(|(_, card)| card.iter().cloned()));
        }
    }
    (placed, moved)
}

#[cfg(test)]
mod tests {
    use super::{CARD_ROW, ViewRow, card, insert, side};
    use crate::model::remark::{Place, Remark};
    use am_diff::parse;

    fn row(old: &str, new: &str, kind: i32) -> ViewRow {
        ViewRow { old: old.into(), new: new.into(), kind, ..ViewRow::default() }
    }

    #[test]
    fn a_card_goes_below_the_last_piece_of_its_line() {
        let rows =
            vec![row("", "", 3), row("1", "1", 0), row("2", "", 2), row("", "2", 1), row("", "", 1), row("3", "3", 0)];
        let card = |id: &str| vec![ViewRow { kind: CARD_ROW, path: id.into(), ..ViewRow::default() }];
        let at = |removed: bool| ("a.rs".to_owned(), removed, 2);
        let cards = [(at(false), card("new")), (at(true), card("old"))];
        let (placed, moved) = insert(rows, Some("a.rs"), &cards, Some(5));
        let shown: Vec<&str> = placed.iter().map(|one| one.path.as_str()).collect();
        assert_eq!(shown, ["", "", "", "old", "", "", "new", ""]);
        assert_eq!(moved, Some(7));
    }

    #[test]
    fn a_range_takes_the_code_of_one_side_only() {
        let lines = parse("@@ -1,3 +1,3 @@\n a\n-b\n+B\n c\n@@ -9 +9 @@\n z\n");
        let code = |removed: bool, range: (usize, usize)| {
            let place = Place::take(&side(&lines, Some("f"), "f", removed), "f", removed, range);
            place.map(|place| place.code.join(","))
        };
        assert_eq!(code(false, (1, 3)).as_deref(), Some("a,B,c"));
        assert_eq!(code(true, (2, 2)).as_deref(), Some("b"));
        // 中間有沒顯示的行
        assert_eq!(code(false, (3, 9)), None);
    }

    #[test]
    fn a_card_has_one_row_per_line_up_to_a_limit() {
        let edges = |body: &str| {
            let one = Remark { body: body.to_owned(), ..Remark::default() };
            card(&one).iter().map(|row| row.edge).collect::<Vec<_>>()
        };
        assert_eq!(edges("a"), [3]);
        assert_eq!(edges("a\n\nb"), [1, 0, 2]);
        assert_eq!(edges(&"字".repeat(31)).len(), 2);
        assert_eq!(edges(&"x\n".repeat(50)).len(), 13);
    }
}
