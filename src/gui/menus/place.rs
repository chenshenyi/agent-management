//! 選單開在哪裡：放不下時翻到另一邊；放得下的位置裡挑不壓到網頁與終端機的。

use crate::gui::ui::{MenuRect, MenuSpot};

/// 離視窗邊緣至少多遠
const EDGE: f32 = 4.0;

/// 選單最高多高
pub const fn limit(window: f32) -> f32 {
    EDGE.mul_add(-2.0, window)
}

#[derive(Debug, Clone, Copy)]
pub struct Area {
    x: f32,
    y: f32,
    width: f32,
    height: f32,
}

impl Area {
    pub const fn new(x: f32, y: f32, width: f32, height: f32) -> Self {
        Self { x, y, width, height }
    }

    fn overlaps(&self, x: f32, y: f32, (width, height): (f32, f32)) -> bool {
        x < self.x + self.width && self.x < x + width && y < self.y + self.height && self.y < y + height
    }
}

/// 一個方向上的兩個選擇：`first` 放得下就用它（除非只有它壓到、另一邊沒壓到），不然用 `second`
fn pick(first: f32, second: f32, size: f32, bound: f32, covers: impl Fn(f32) -> bool) -> f32 {
    let fits = |at: f32| at >= EDGE && at + size <= bound - EDGE;
    let chosen = match (fits(first), fits(second)) {
        (true, true) if covers(first) && !covers(second) => second,
        (false, true) => second,
        _ => first,
    };
    chosen.min(bound - EDGE - size).max(EDGE)
}

/// 右鍵（`anchor` 沒有大小）開在指標右下，按鈕開在下面、靠左對齊；放不下時往左、往上
pub fn open(anchor: &MenuRect, size: (f32, f32), bounds: (f32, f32), avoid: &[Area]) -> MenuSpot {
    let covers = |x: f32, y: f32| avoid.iter().any(|area| area.overlaps(x, y, size));
    let below = anchor.y + anchor.height;
    let above = anchor.y - size.1;
    let right = anchor.x + anchor.width - size.0;
    let x = pick(anchor.x, right, size.0, bounds.0, |x| covers(x, below));
    let y = pick(below, above, size.1, bounds.1, |y| covers(x, y));
    MenuSpot { x, y }
}

/// 子選單：貼著母選單右邊，放不下時左邊；上緣對齊那一列
pub fn beside(parent: &MenuRect, row: f32, size: (f32, f32), bounds: (f32, f32), avoid: &[Area]) -> MenuSpot {
    let covers = |x: f32, y: f32| avoid.iter().any(|area| area.overlaps(x, y, size));
    let top = row - EDGE;
    let x = pick(parent.x + parent.width - EDGE, parent.x + EDGE - size.0, size.0, bounds.0, |x| covers(x, top));
    let y = top.min(bounds.1 - EDGE - size.1).max(EDGE);
    MenuSpot { x, y }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WINDOW: (f32, f32) = (1000.0, 700.0);
    const SIZE: (f32, f32) = (200.0, 300.0);

    fn at(x: f32, y: f32) -> MenuRect {
        MenuRect { x, y, width: 0.0, height: 0.0 }
    }

    fn spot(found: &MenuSpot) -> (f32, f32) {
        (found.x, found.y)
    }

    #[test]
    fn a_menu_near_the_right_or_bottom_edge_turns_the_other_way() {
        for (anchor, expected) in [
            (at(100.0, 100.0), (100.0, 100.0)),
            (at(900.0, 100.0), (700.0, 100.0)),
            (at(100.0, 600.0), (100.0, 300.0)),
            (at(990.0, 690.0), (790.0, 390.0)),
        ] {
            assert_eq!(spot(&open(&anchor, SIZE, WINDOW, &[])), expected, "{:?}", (anchor.x, anchor.y));
        }
        // 上下都放不下：貼著邊
        assert_eq!(spot(&open(&at(10.0, 350.0), (200.0, 500.0), WINDOW, &[])), (10.0, 196.0));
    }

    #[test]
    fn a_button_menu_hangs_below_it_and_lines_up_with_its_right_edge_when_needed() {
        let button = MenuRect { x: 960.0, y: 10.0, width: 24.0, height: 24.0 };
        assert_eq!(spot(&open(&button, SIZE, WINDOW, &[])), (784.0, 34.0));
    }

    #[test]
    fn it_opens_away_from_a_web_page_when_there_is_room() {
        let page = [Area::new(300.0, 0.0, 700.0, 700.0)];
        assert_eq!(spot(&open(&at(280.0, 100.0), SIZE, WINDOW, &page)), (80.0, 100.0));
        // 兩邊都壓到就照平常的
        assert_eq!(spot(&open(&at(600.0, 100.0), SIZE, WINDOW, &page)), (600.0, 100.0));
    }

    #[test]
    fn a_submenu_goes_left_when_the_right_side_is_full() {
        let parent = MenuRect { x: 790.0, y: 100.0, width: 200.0, height: 300.0 };
        assert_eq!(spot(&beside(&parent, 160.0, (180.0, 100.0), WINDOW, &[])), (614.0, 156.0));
        let parent = MenuRect { x: 100.0, ..parent };
        assert_eq!(spot(&beside(&parent, 660.0, (180.0, 100.0), WINDOW, &[])), (296.0, 596.0));
    }
}
