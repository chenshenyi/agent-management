//! 資料夾樹的模型，畫資料夾樹的功能共用：檔案清單照資料夾列成一列一列，資料夾在前、可以收合；
//! 裡面只有一個資料夾的併成 `a/b` 一列。平行列出時怎麼拆名稱、左邊的導引線怎麼連也在這裡。

use std::collections::BTreeMap;

use crate::files::{self, Entry};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    /// 檔案給進來時的路徑；併起來的資料夾是最裡面那一個
    pub path: String,
    pub name: String,
    pub depth: usize,
    /// 資料夾展開了沒有；檔案是 `None`
    pub open: Option<bool>,
}

/// 平行列出時的兩段：檔名，與它所在的資料夾（在根目錄是空字串）。
/// 結尾帶 `/` 的（未追蹤的巢狀 repo）跟著檔名
#[must_use]
pub fn split(path: &str) -> (&str, &str) {
    let whole = path.strip_suffix('/').unwrap_or(path);
    let at = whole.rfind('/');
    at.and_then(|at| Some((path.get(at.saturating_add(1)..)?, path.get(..at)?))).unwrap_or((path, ""))
}

/// 每一列左邊的導引線：第一個值的第 c 位是「第 c 欄還有下一個兄弟，要畫貫穿的直線」，
/// 第二個是這一列自己在它的上層裡最後一個（連接線只畫到中間）。`depths` 是 DFS 順序的深度
#[must_use]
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
        for column in 0..depth.saturating_sub(1).min(31) {
            if ancestors.get(column.saturating_add(1)).copied().unwrap_or(false) {
                mask |= 1 << column;
            }
        }
        ancestors.push(has_later);
        found.push((mask, !has_later));
    }
    found
}

/// `closed` 說一個資料夾是不是收合著；收合的底下都不列
#[must_use]
pub fn outline<'path>(paths: impl IntoIterator<Item = &'path str>, closed: impl Fn(&str) -> bool) -> Vec<Line> {
    // 未追蹤的巢狀 repo 路徑以 `/` 結尾，當成一個檔案
    let given: BTreeMap<&str, &str> = paths.into_iter().map(|path| (path.trim_end_matches('/'), path)).collect();
    let entries = files::from_paths(given.keys().copied(), &BTreeMap::new());
    let mut lines = Vec::new();
    // 外層各資料夾：在樹裡多深、併起來之後的底下畫在多深
    let mut parents: Vec<(usize, usize)> = Vec::new();
    let mut hidden: Option<usize> = None;
    let mut prefix = String::new();
    for (index, entry) in entries.iter().enumerate() {
        if hidden.is_some_and(|depth| entry.depth > depth) {
            continue;
        }
        hidden = None;
        let name = format!("{prefix}{}", entry.name);
        // 同一個路徑又是檔案又是資料夾：刪掉檔案 `a`、新增 `a/b`
        let also_file = entry.directory && given.contains_key(entry.path.as_str());
        if entry.directory && !also_file && only_folder(&entries, index) {
            prefix = format!("{name}/");
            continue;
        }
        prefix.clear();
        // 併起來的從最外面那一層算起
        let outer = entry.depth.saturating_sub(name.matches('/').count());
        while parents.last().is_some_and(|(level, _)| *level >= outer) {
            parents.pop();
        }
        let depth = parents.last().map_or(0, |(_, below)| *below);
        if also_file && let Some(original) = given.get(entry.path.as_str()) {
            lines.push(Line { path: (*original).to_owned(), name: name.clone(), depth, open: None });
        }
        let path = given.get(entry.path.as_str()).map_or(entry.path.as_str(), |original| *original).to_owned();
        let open = entry.directory.then(|| !closed(&path));
        if entry.directory {
            parents.push((outer, depth.saturating_add(1)));
        }
        if open == Some(false) {
            hidden = Some(entry.depth);
        }
        lines.push(Line { path, name, depth, open });
    }
    lines
}

/// 底下正好一個項目，而且是資料夾
fn only_folder(entries: &[Entry], index: usize) -> bool {
    let Some(depth) = entries.get(index).map(|one| one.depth) else {
        return false;
    };
    let below = entries.iter().skip(index.saturating_add(1)).take_while(|one| one.depth > depth);
    let mut children = below.filter(|one| one.depth == depth.saturating_add(1));
    matches!((children.next(), children.next()), (Some(only), None) if only.directory)
}

#[cfg(test)]
mod tests {
    use super::{outline, split};

    #[test]
    fn a_flat_row_is_the_name_and_where_it_is() {
        let cases = [("a", ("a", "")), ("src/deep/a.rs", ("a.rs", "src/deep")), ("x/nested/", ("nested/", "x"))];
        for (path, parts) in cases {
            assert_eq!(split(path), parts, "{path}");
        }
    }

    #[test]
    fn a_file_replaced_by_a_folder_of_the_same_name_keeps_its_row() {
        assert_eq!(drawn(&["a", "a/b"], &[]), ["a", "a/", "  b"]);
    }

    fn drawn(paths: &[&str], closed: &[&str]) -> Vec<String> {
        outline(paths.iter().copied(), |path| closed.contains(&path))
            .iter()
            .map(|one| format!("{}{}{}", "  ".repeat(one.depth), one.name, if one.open.is_some() { "/" } else { "" }))
            .collect()
    }

    #[test]
    fn folders_with_a_single_folder_inside_share_a_line() {
        let paths = ["a/b/c/one", "a/b/c/two", "a/b/d/e/three", "nested/", "top", "x/y/four"];
        let all = ["a/b/", "  c/", "    one", "    two", "  d/e/", "    three", "x/y/", "  four", "nested", "top"];
        assert_eq!(drawn(&paths, &[]), all);
        assert_eq!(drawn(&paths, &["a/b/c", "x/y"]), ["a/b/", "  c/", "  d/e/", "    three", "x/y/", "nested", "top"]);
        assert_eq!(drawn(&paths, &["a/b"]), ["a/b/", "x/y/", "  four", "nested", "top"]);
        assert_eq!(outline(["nested/"], |_| false)[0].path, "nested/", "the path is the one that was given");
    }
}
