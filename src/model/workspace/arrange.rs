//! 側欄列的整理：搜尋篩選、左邊的導引線、選取的底色。吃的都是 `tree::lines` 攤平好的列（DFS 順序）。

use super::tree::{Item, Line, name};

/// 這一列的搜尋範圍：名稱、標籤、分支、資料夾名稱，session 另外有 id
fn searchable(line: &Line) -> String {
    let folder = match &line.item {
        Item::Folder { path, .. } | Item::Repository { path } | Item::Worktree { path, .. } => name(path),
        Item::Session { id, .. } => id.clone(),
        Item::Others => String::new(),
    };
    format!("{}\n{}\n{}\n{folder}", line.label, line.tag, line.branch).to_lowercase()
}

/// 側欄每一列左邊的導引線：`mask` 的第 c 位是「第 c 欄還有下一個兄弟，要畫貫穿的直線」，
/// `last` 是這一列自己在它的上層裡最後一個（連接線只畫到中間）。`depths` 是 DFS 順序的深度
pub fn rails(depths: &[usize]) -> Vec<(u32, bool)> {
    // 由後往前：每一層「後面還有同層的列」
    let mut later = vec![false; depths.len()];
    let mut seen: Vec<bool> = Vec::new();
    for (index, &depth) in depths.iter().enumerate().rev() {
        seen.truncate(depth.saturating_add(1));
        seen.resize(depth.saturating_add(1), false);
        if let (Some(slot), Some(out)) = (seen.get_mut(depth), later.get_mut(index)) {
            *out = *slot;
            *slot = true;
        }
    }
    let mut ancestors: Vec<bool> = Vec::new();
    let mut found = Vec::with_capacity(depths.len());
    for (&depth, &has_later) in depths.iter().zip(&later) {
        ancestors.truncate(depth);
        let mut mask = 0_u32;
        for column in 0..depth.saturating_sub(1) {
            if ancestors.get(column.saturating_add(1)).copied().unwrap_or(false) && column < 31 {
                mask |= 1 << column;
            }
        }
        ancestors.push(has_later);
        found.push((mask, !has_later));
    }
    found
}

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

/// 只留下名稱（或標籤）含 `query` 的列與它們的上層，不分大小寫；`query` 空白時原樣回傳。
/// 傳進來的列要是全部展開的；留下的列都不再能收合
pub fn filter(lines: Vec<Line>, query: &str) -> Vec<Line> {
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        return lines;
    }
    // 每一列的上一層：由深度用堆疊求出，符合的列沿著它往上標記，標過的就停，整體只走一遍
    let mut parents: Vec<Option<usize>> = Vec::with_capacity(lines.len());
    let mut stack: Vec<(usize, usize)> = Vec::new();
    for (index, line) in lines.iter().enumerate() {
        while stack.last().is_some_and(|&(_, depth)| depth >= line.depth) {
            stack.pop();
        }
        parents.push(stack.last().map(|&(parent, _)| parent));
        stack.push((index, line.depth));
    }
    let mut keep = vec![false; lines.len()];
    for (index, line) in lines.iter().enumerate() {
        if searchable(line).contains(&query) {
            let mut current = Some(index);
            while let Some(at) = current {
                match keep.get_mut(at) {
                    Some(marked) if !*marked => *marked = true,
                    _ => break,
                }
                current = parents.get(at).copied().flatten();
            }
        }
    }
    lines
        .into_iter()
        .zip(keep)
        .filter_map(|(line, kept)| kept.then_some(Line { expandable: false, expanded: true, ..line }))
        .collect()
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::{Item, Line, NO_END, filter, rails, shade_ends, shades};

    #[test]
    fn filter_keeps_matches_with_their_ancestors() {
        let line = |label: &str, depth: usize| Line {
            item: Item::Others,
            label: label.to_owned(),
            tag: String::new(),
            depth,
            expandable: true,
            expanded: false,
            branch: String::new(),
            running: 0,
            attention: 0,
        };
        let lines = vec![line("root", 0), line("alpha", 1), line("deep", 2), line("beta", 1), line("other", 0)];
        let names = |found: Vec<Line>| found.into_iter().map(|one| one.label).collect::<Vec<_>>();
        assert_eq!(names(filter(lines.clone(), "DEEP")), ["root", "alpha", "deep"]);
        assert_eq!(names(filter(lines.clone(), "ta")), ["root", "beta"]);
        assert_eq!(names(filter(lines.clone(), "  ")).len(), 5);
        assert_eq!(filter(lines, "zzz"), []);
    }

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

    #[test]
    fn filter_also_looks_at_branches_and_folder_names() {
        let line = |label: &str, branch: &str, path: &str| Line {
            item: Item::Repository { path: PathBuf::from(path) },
            label: label.to_owned(),
            tag: String::new(),
            depth: 0,
            expandable: false,
            expanded: false,
            branch: branch.to_owned(),
            running: 0,
            attention: 0,
        };
        let lines = vec![line("alpha", "feature/x", "/w/one"), line("beta", "main", "/w/two-dir")];
        let names = |found: Vec<Line>| found.into_iter().map(|one| one.label).collect::<Vec<_>>();
        assert_eq!(names(filter(lines.clone(), "FEATURE")), ["alpha"]);
        assert_eq!(names(filter(lines, "two-dir")), ["beta"]);
    }
}
