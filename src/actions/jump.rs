//! 快速跳轉：從側欄全部的列（收合的也算）與資料夾裡的檔案挑一個。視窗的 Cmd+K、Cmd+P 與命令列共用。

use std::collections::BTreeSet;
use std::path::Path;

use super::inspect::{self, Target, View};
use super::{Context, worktree};
use crate::actions::web;
use crate::model::workspace::tree::{self, Item, Kin, Line, OTHERS, Snapshot};
use am_core::problem::Outcome;
use am_explorer::files;

/// 清單最多列幾個
pub const LIMIT: usize = 200;

/// 側欄的一列
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    pub key: String,
    /// `folder`、`repository`、`worktree`、`session`、`page`、`terminal`
    pub kind: &'static str,
    pub title: String,
    /// 上層的名稱，由外往內
    pub detail: String,
}

/// 全部的列，照側欄的順序
pub fn places(lines: &[Line]) -> Vec<Place> {
    let mut above: Vec<&str> = Vec::new();
    let mut found = Vec::new();
    for line in lines {
        above.truncate(line.depth);
        let kind = match &line.item {
            Item::Folder { .. } => "folder",
            Item::Repository { .. } => "repository",
            Item::Worktree { .. } => "worktree",
            Item::Session { .. } => "session",
            Item::Opened { kin: Kin::Page, .. } => "page",
            Item::Opened { kin: Kin::Terminal, .. } => "terminal",
            Item::Others => OTHERS,
        };
        if kind != OTHERS {
            let place = Place {
                key: line.item.key(),
                kind,
                title: line.label.clone(),
                detail: above.iter().filter(|name| !name.is_empty()).copied().collect::<Vec<_>>().join(" › "),
            };
            found.push(place);
        }
        above.resize(line.depth, "");
        above.push(&line.label);
    }
    found
}

/// 側欄現在的樣子裡全部的列，不管收合
pub fn known(context: &Context, snapshot: &Snapshot) -> Outcome<Vec<Place>> {
    let workspace = context.workspace.load()?;
    let mut sessions = Vec::new();
    for one in context.store.list()? {
        let state = context.store.state(&one.id)?;
        sessions.push((one, state));
    }
    Ok(places(&tree::lines(snapshot, &workspace, &sessions, &web::opened(context)?, &BTreeSet::new())))
}

/// 重新掃描一次再列（命令列用）
pub fn scan(context: &Context) -> Outcome<Vec<Place>> {
    known(context, &worktree::snapshot(context)?)
}

/// 每個字都要出現（不分大小寫）。`texts` 給名稱與其他算進去的字，都是小寫：名稱以查詢開頭的最前面，
/// 再來是名稱裡有的，其餘照原本的順序
fn rank<'all, T>(all: &'all [T], query: &str, texts: impl Fn(&T) -> (String, String)) -> Vec<&'all T> {
    let whole = query.trim().to_lowercase();
    let words: Vec<&str> = whole.split_whitespace().collect();
    let order = |one: &T| {
        let (title, other) = texts(one);
        if words.iter().all(|word| title.contains(word)) {
            Some(u8::from(!title.starts_with(&whole)))
        } else {
            words.iter().all(|word| title.contains(word) || other.contains(word)).then_some(2)
        }
    };
    let mut found: Vec<(u8, &T)> = all.iter().filter_map(|one| Some((order(one)?, one))).collect();
    found.sort_by_key(|(place, _)| *place);
    found.into_iter().map(|(_, one)| one).take(LIMIT).collect()
}

pub fn matching(all: &[Place], query: &str) -> Vec<Place> {
    let found = rank(all, query, |one| (one.title.to_lowercase(), one.detail.to_lowercase()));
    found.into_iter().cloned().collect()
}

/// `all` 裡符合的，檔名比資料夾重要；查詢裡有 `/` 時整個路徑都算名稱
pub fn matching_files(all: &[String], query: &str) -> Vec<String> {
    let whole = query.contains('/');
    let found = rank(all, query, |path| {
        let path = path.to_lowercase();
        let name = if whole { &path } else { path.rsplit_once('/').map_or(path.as_str(), |(_, name)| name) };
        (name.to_owned(), path)
    });
    found.into_iter().cloned().collect()
}

/// 資料夾裡全部的檔案，相對路徑、照名稱排；有改動的在最前面，還沒打字時最可能要看的就是它們
pub fn list_files(directory: &Path) -> Outcome<Vec<String>> {
    let target = Target::open(directory)?;
    let (mut all, _) = files::all(&target.directory);
    all.sort_unstable();
    if target.top.is_some() {
        let (changed, _) = inspect::files(&target, &View { changed_only: true, ..View::default() })?;
        let changed: BTreeSet<String> = changed.into_iter().filter(|one| !one.directory).map(|one| one.path).collect();
        all.sort_by_key(|path| !changed.contains(path));
    }
    Ok(all)
}

#[cfg(test)]
mod tests {
    use super::{Place, matching, matching_files};

    fn place(title: &str, detail: &str) -> Place {
        Place { key: title.to_owned(), kind: "folder", title: title.to_owned(), detail: detail.to_owned() }
    }

    #[test]
    fn names_come_before_the_folders_they_are_in() {
        let all = [place("cart", "shop › web"), place("web", "shop"), place("old web", ""), place("api", "shop")];
        let found = |query: &str| matching(&all, query).into_iter().map(|one| one.title).collect::<Vec<_>>();
        assert_eq!(found("WEB"), ["web", "old web", "cart"]);
        assert_eq!(found("web ca"), ["cart"]);
        assert_eq!(found("").len(), 4);
        assert_eq!(found("x"), Vec::<String>::new());
    }

    #[test]
    fn files_match_by_name_first_and_by_path_with_a_slash() {
        let all = ["main/a.rs", "src/domain.rs", "src/main.rs"].map(str::to_owned);
        assert_eq!(matching_files(&all, "main"), ["src/main.rs", "src/domain.rs", "main/a.rs"]);
        assert_eq!(matching_files(&all, "src/ma"), ["src/main.rs"]);
    }
}
