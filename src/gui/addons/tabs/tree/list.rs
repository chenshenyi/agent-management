//! 一個 commit 或 MR 動到的檔案怎麼列：平行，或照資料夾列成可以收合的樹。Git 分頁的歷史也用它。

use std::collections::{BTreeMap, BTreeSet};

use am_explorer::outline::{Line, outline};
use am_plugin::TabRow;

/// 資料夾列的代號開頭；後面是哪個 commit 或 MR、分隔字元、資料夾
const FOLDER: &str = "dir:";
/// 不會出現在 commit、MR 的名稱與路徑裡
const SEPARATOR: char = '\u{1f}';

#[derive(Clone, Copy)]
pub(in super::super) struct Shape<'all> {
    pub(in super::super) tree: bool,
    /// 收合中的資料夾列（代號）
    pub(in super::super) closed: &'all BTreeSet<String>,
    /// 最外層縮幾格
    pub(in super::super) depth: u32,
}

/// 點的是資料夾列：展開或收合。不是就回傳 `false`
pub(in super::super) fn fold(closed: &mut BTreeSet<String>, item: &str) -> bool {
    if !item.starts_with(FOLDER) {
        return false;
    }
    if !closed.remove(item) {
        closed.insert(item.to_owned());
    }
    true
}

/// `scope` 那一份的資料夾列是哪個資料夾
pub(in super::super) fn folder_of<'item>(item: &'item str, scope: &str) -> Option<&'item str> {
    item.strip_prefix(FOLDER)?.strip_prefix(scope)?.strip_prefix(SEPARATOR)
}

/// `path` 是不是在 `folder` 裡面
pub(in super::super) fn within(path: &str, folder: &str) -> bool {
    path.strip_prefix(folder).is_some_and(|rest| rest.starts_with('/'))
}

/// `file` 畫一個檔案、`folder` 畫一個資料夾；代號、名稱、縮排、箭頭與圖示由這裡填
pub(in super::super) fn list<T>(
    Shape { tree, closed, depth: base }: Shape<'_>,
    scope: &str,
    all: &[(String, T)],
    file: impl Fn(&str, &T) -> TabRow,
    folder: impl Fn(&str) -> TabRow,
) -> Vec<TabRow> {
    if !tree {
        let flat = |(path, one): &(String, T)| TabRow { depth: base, ..super::file(file(path, one), path, None) };
        return all.iter().map(flat).collect();
    }
    let known: BTreeMap<&str, &T> = all.iter().map(|(path, one)| (path.as_str(), one)).collect();
    let id = |path: &str| format!("{FOLDER}{scope}{SEPARATOR}{path}");
    let lines = outline(known.keys().copied(), |path| closed.contains(&id(path)));
    let row = |Line { path, name, depth, open }: Line| {
        let drawn = match open {
            Some(open) => super::folder(TabRow { id: id(&path), ..folder(&path) }, name, open),
            None => super::file(file(&path, known.get(path.as_str())?), &path, Some(&name)),
        };
        Some(TabRow { depth: base.saturating_add(u32::try_from(depth).unwrap_or_default()), ..drawn })
    };
    lines.into_iter().filter_map(row).collect()
}
