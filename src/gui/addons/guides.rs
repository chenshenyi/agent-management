//! 資料夾樹的導引線：一份清單的每一列要畫哪幾條。畫法在 `ui/controls/tree/guides.slint`。

use am_explorer::outline::rails;
use am_plugin::TabRow;

/// 資料夾列的圖示名稱
pub(super) const FOLDER: &str = "folder";

/// 畫面最多縮幾層，更深的畫在同一欄
const DEEPEST: u32 = 6;

/// 一列的導引線
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Guide {
    /// 最外層資料夾縮幾格
    pub(super) root: i32,
    /// 在它底下第幾層；0 沒有接到自己的轉角
    pub(super) below: i32,
    /// 哪幾欄有貫穿的直線
    pub(super) mask: i32,
    pub(super) last: bool,
    /// 底下還有列：線從它的圖示往下接
    pub(super) branching: bool,
}

/// 卡片與縮在別的列底下的說明：不是樹的一個項目，線只從旁邊經過
const fn aside(row: &TabRow) -> bool {
    row.card || (row.id.is_empty() && row.icon.is_empty() && row.expanded.is_none() && row.checked.is_none())
}

/// 第 `column` 欄的直線
fn bit(column: usize) -> u32 {
    u32::try_from(column).ok().and_then(|shift| 1_u32.checked_shl(shift)).unwrap_or_default()
}

/// 只有資料夾列底下的才畫；外部 extension 給一樣的縮排、展開與圖示就有
pub(super) fn guides(rows: &[TabRow]) -> Vec<Guide> {
    let mut root = None;
    // 每一列：最外層資料夾縮幾格、在它底下第幾層；線只從旁邊經過的沒有層數
    let placed: Vec<(u32, Option<usize>)> = rows
        .iter()
        .map(|one| {
            let depth = one.depth.min(DEEPEST);
            if root.is_some_and(|outer| depth <= outer) {
                root = None;
            }
            let outer = root.unwrap_or(depth);
            if root.is_none() && one.icon == FOLDER && one.expanded.is_some() {
                root = Some(depth);
            }
            let below = usize::try_from(depth.saturating_sub(outer)).unwrap_or_default();
            (outer, (!aside(one)).then_some(below))
        })
        .collect();
    let depths: Vec<usize> = placed.iter().filter_map(|(_, below)| *below).collect();
    let after = depths.iter().skip(1).copied().chain([0]);
    let mut drawn = rails(&depths).into_iter().zip(depths.iter().copied().zip(after));
    // 上一個項目還往下接的直線：經過夾在中間的卡片與說明
    let mut passing = 0;
    let shown = |mask: u32| i32::try_from(mask).unwrap_or(i32::MAX);
    placed
        .into_iter()
        .map(|(outer, below)| {
            let start = i32::try_from(outer).unwrap_or_default();
            let Some(((mask, last), (below, next))) = below.and_then(|_| drawn.next()) else {
                return Guide { root: start, mask: shown(passing), ..Guide::default() };
            };
            let branching = next > below;
            let own = if below > 0 && !last { bit(below.saturating_sub(1)) } else { 0 };
            passing = mask | own | if branching { bit(below) } else { 0 };
            Guide { root: start, below: i32::try_from(below).unwrap_or_default(), mask: shown(mask), last, branching }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use am_plugin::TabRow;

    use super::{FOLDER, Guide, guides};

    fn folder(depth: u32) -> TabRow {
        TabRow { id: "f".to_owned(), depth, icon: FOLDER.to_owned(), expanded: Some(true), ..TabRow::default() }
    }

    fn file(depth: u32) -> TabRow {
        TabRow { id: "x".to_owned(), depth, icon: "file".to_owned(), ..TabRow::default() }
    }

    #[test]
    fn an_open_folder_with_nothing_inside_has_no_line_below_it() {
        let found = guides(&[folder(0), folder(0), file(1)]);
        assert_eq!(found.iter().map(|one| one.branching).collect::<Vec<_>>(), [false, true, false]);
    }

    #[test]
    fn rows_deeper_than_the_last_indent_are_drawn_as_its_siblings() {
        let rows: Vec<TabRow> = (0..9).map(folder).collect();
        let found = guides(&rows);
        assert_eq!(found.iter().map(|one| one.below).collect::<Vec<_>>(), [0, 1, 2, 3, 4, 5, 6, 6, 6]);
        // 畫在同一欄的資料夾，線不從圖示往下接
        assert_eq!(found.iter().map(|one| one.branching).collect::<Vec<_>>()[5..], [true, false, false, false]);
    }

    #[test]
    fn lines_pass_beside_cards_and_notes_and_end_with_the_last_item() {
        let note = TabRow { depth: 2, ..TabRow::note("why") };
        let card = TabRow { id: "c".to_owned(), depth: 1, card: true, ..TabRow::default() };
        let found = guides(&[folder(0), file(1), note.clone(), card.clone(), file(1), note, card]);
        let beside = Guide { mask: 1, ..Guide::default() };
        assert_eq!((found[2], found[3]), (beside, beside));
        assert!(found[0].branching && !found[1].branching && !found[1].last && found[4].last);
        assert_eq!((found[5], found[6]), (Guide::default(), Guide::default()));
        // 底下只有卡片：沒有線頭
        assert!(!guides(&[folder(0), TabRow { depth: 1, card: true, ..TabRow::default() }])[0].branching);
    }
}
