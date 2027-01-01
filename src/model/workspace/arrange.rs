//! 側欄列的整理：搜尋篩選、左邊的導引線、選取的底色。吃的都是 `tree::lines` 攤平好的列（DFS 順序）。

/// 側欄每一列左邊的導引線：跟資料夾樹同一套算法
pub use am_explorer::outline::rails;

/// 這一列底下的範圍到哪裡結束（不含）：後面第一個不比它深的列
fn subtree_end(depths: &[usize], start: usize) -> usize {
    let depth = depths.get(start).copied().unwrap_or_default();
    depths
        .iter()
        .enumerate()
        .skip(start.saturating_add(1))
        .find(|&(_, &next)| next <= depth)
        .map_or(depths.len(), |(index, _)| index)
}

/// 上一層：前面第一個比它淺的列
pub fn parent_of(depths: &[usize], index: usize) -> Option<usize> {
    let depth = depths.get(index).copied()?;
    depths.iter().enumerate().take(index).rev().find(|&(_, &before)| before < depth).map(|(found, _)| found)
}

/// 選到的那一列和它的每一層上層（由下往上）；上層的深度剛好是 0、1、2…
fn chain(depths: &[usize], selected: usize) -> Vec<usize> {
    let mut found = vec![selected];
    let mut depth = depths.get(selected).copied().unwrap_or_default();
    for (index, &before) in depths.iter().enumerate().take(selected).rev() {
        if before < depth {
            found.push(index);
            depth = before;
        }
    }
    found
}

/// 選到的那一列與它的每一層上層，各自畫一層底色蓋住自己底下的所有列：回傳每列疊了幾層。
/// 第 j 層的左緣就是第 j 欄
pub fn shades(depths: &[usize], selected: Option<usize>) -> Vec<usize> {
    let mut layers = vec![0_usize; depths.len()];
    let Some(selected) = selected else {
        return layers;
    };
    for start in chain(depths, selected) {
        for layer in layers.iter_mut().take(subtree_end(depths, start)).skip(start) {
            *layer += 1;
        }
    }
    layers
}

/// 沒有任何一層在這一列結束
pub const NO_END: usize = usize::MAX;

/// 每一列：在這一列結束（子樹到這裡為止）的底色，最外面那一層是第幾層；沒有就是 [`NO_END`]。
/// 在同一列結束的各層，裡面的要比外面的早 padding 結束，上下才分得出層次
pub fn shade_ends(depths: &[usize], selected: Option<usize>) -> Vec<usize> {
    let mut ends = vec![NO_END; depths.len()];
    let Some(selected) = selected else {
        return ends;
    };
    for start in chain(depths, selected) {
        let depth = depths.get(start).copied().unwrap_or_default();
        if let Some(slot) = subtree_end(depths, start).checked_sub(1).and_then(|last| ends.get_mut(last)) {
            *slot = (*slot).min(depth);
        }
    }
    ends
}

#[cfg(test)]
mod tests {
    use super::{NO_END, rails, shade_ends, shades};

    #[test]
    fn rails_and_shades_follow_the_depth_order() {
        // a ─ b ─ c
        //   └ d
        // e
        let depths = [0, 1, 2, 1, 0];
        let found = rails(&depths);
        assert_eq!(found, [(0, false), (0, false), (0b1, true), (0, true), (0, true)]);
        // 選 c：a、b、c 各一層，d 只在 a 底下，e 沒有
        assert_eq!(shades(&depths, Some(2)), [1, 2, 3, 1, 0]);
        assert_eq!(shades(&depths, None), [0; 5]);
        // b、c 都在第 2 列結束（最外面的是第 1 層），a 在第 3 列結束
        assert_eq!(shade_ends(&depths, Some(2)), [NO_END, NO_END, 1, 0, NO_END]);
    }
}
