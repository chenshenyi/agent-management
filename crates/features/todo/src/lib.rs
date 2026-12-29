//! 每個資料夾的待辦清單，存在 `todos.json`（XDG data）。

mod wait;

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use am_core::file;
use am_core::id::unique;
use am_core::locale::tr;
use am_core::trf;

pub use wait::{Change, Owner, Step, Wait, Waits, is_web};

/// 檔案格式版本（docs/formats.md）
pub const VERSION: u32 = 4;

/// 這一項停在哪裡；完成與否另外記在 `done`
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    #[default]
    Todo,
    /// 等使用者決定
    Decision,
    /// 等其他人 code review
    Review,
    /// AI 正在做
    Running,
}

impl Kind {
    pub const ALL: [Self; 4] = [Self::Todo, Self::Decision, Self::Review, Self::Running];

    /// 命令列與 `todos.json` 裡的名稱
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Todo => "todo",
            Self::Decision => "decision",
            Self::Review => "review",
            Self::Running => "running",
        }
    }

    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Todo => tr("To-do"),
            Self::Decision => tr("Needs your decision"),
            Self::Review => tr("Waiting for review"),
            Self::Running => tr("AI working"),
        }
    }

    /// # Errors
    ///
    /// 沒有這個類型。
    pub fn parse(name: &str) -> Result<Self, String> {
        let known = Self::ALL.map(Self::name).join(tr(", "));
        Self::ALL
            .into_iter()
            .find(|one| one.name() == name)
            .ok_or_else(|| trf!("No such type: {name} (available: {known})", name, known))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Item {
    /// 短代號，命令列用它指定
    pub id: String,
    pub text: String,
    pub done: bool,
    /// RFC 3339
    pub created_at: String,
    #[serde(default)]
    pub kind: Kind,
    /// 上一層的代號；沒有是最上層
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
    /// 記下它的 session；使用者自己加的沒有
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
    /// 停著等誰、等什麼；沒有是沒在等
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wait: Option<Wait>,
    #[serde(default, skip_serializing_if = "Owner::is_agent")]
    pub owner: Owner,
}

/// 資料夾（正規化過的路徑）→ 它的待辦，新的在後面
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Todos {
    pub version: u32,
    pub lists: BTreeMap<PathBuf, Vec<Item>>,
}

impl Todos {
    /// 有還沒完成的待辦的資料夾；`kind` 不給是不分類型
    #[must_use]
    pub fn open_in(&self, kind: Option<Kind>) -> BTreeSet<PathBuf> {
        let open = |item: &&Item| !item.done && kind.is_none_or(|wanted| item.kind == wanted);
        let found = self.lists.iter().filter(|(_, items)| items.iter().any(|item| open(&item)));
        found.map(|(directory, _)| directory.clone()).collect()
    }

    pub fn of(&self, directory: &Path) -> &[Item] {
        self.lists.get(directory).map_or(&[], Vec::as_slice)
    }

    /// 清單空了就整個拿掉，檔案才不會越積越多
    pub fn items(&mut self, directory: &Path) -> &mut Vec<Item> {
        self.lists.entry(directory.to_path_buf()).or_default()
    }

    /// 有項目在等核可卡片
    #[must_use]
    pub fn waits_for_cards(&self) -> bool {
        let waits = |item: &Item| item.wait.as_ref().is_some_and(|one| !one.cards.is_empty());
        self.lists.values().flatten().any(waits)
    }

    /// 等的卡片全部回答了，就不等了
    pub fn release(&mut self, answered: impl Fn(&str) -> bool) {
        for item in self.lists.values_mut().flatten() {
            let over = |one: &Wait| !one.cards.is_empty() && one.cards.iter().all(|id| answered(id));
            if item.wait.as_ref().is_some_and(over) {
                item.wait = None;
            }
        }
    }
}

/// 待辦的篩選：類型、等誰（各自選了幾個是任一個）與完成與否（不指定是都要）
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct View {
    pub kinds: Vec<Kind>,
    pub waits: Vec<Waits>,
    pub done: Option<bool>,
}

impl View {
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.kinds.is_empty() && self.waits.is_empty() && self.done.is_none()
    }

    /// 代號：`open`、`done`、`kind:<類型>`、`waiting:<等誰>`；同時選 `open` 與 `done` 等於沒限制
    ///
    /// # Errors
    ///
    /// 不認得的代號或類型。
    pub fn parse<'key>(keys: impl IntoIterator<Item = &'key str>) -> Result<Self, String> {
        let (mut open, mut done) = (false, false);
        let (mut kinds, mut waits) = (Vec::new(), Vec::new());
        for key in keys {
            match key {
                "open" => open = true,
                "done" => done = true,
                other => match other.split_once(':') {
                    Some(("kind", name)) => kinds.push(Kind::parse(name)?),
                    Some(("waiting", name)) => waits.push(Waits::parse(name)?),
                    _ => return Err(trf!("Unknown to-do filter: {other}", other)),
                },
            }
        }
        Ok(Self { kinds, waits, done: if open == done { None } else { Some(done) } })
    }

    fn matches(&self, item: &Item) -> bool {
        self.done.is_none_or(|done| item.done == done)
            && (self.kinds.is_empty() || self.kinds.contains(&item.kind))
            && (self.waits.is_empty() || item.waiting().is_some_and(|one| self.waits.contains(&one)))
    }
}

/// 符合 `view` 的項目，加上它們的每一層上層（不符合也留著，階層才看得懂）；順序不變
#[must_use]
pub fn visible(items: &[Item], view: &View) -> Vec<Item> {
    if view.is_empty() {
        return items.to_vec();
    }
    let mut keep: BTreeSet<&str> =
        items.iter().filter(|item| view.matches(item)).map(|item| item.id.as_str()).collect();
    loop {
        let parents: Vec<&str> = items
            .iter()
            .filter(|item| keep.contains(item.id.as_str()))
            .filter_map(|item| item.parent.as_deref())
            .filter(|id| !keep.contains(id))
            .collect();
        if parents.is_empty() {
            break;
        }
        keep.extend(parents);
    }
    items.iter().filter(|item| keep.contains(item.id.as_str())).cloned().collect()
}

/// 照巢狀順序排好，附上深度；上一層不在清單裡的當最上層
#[must_use]
pub fn outline(items: &[Item]) -> Vec<(usize, &Item)> {
    let known: BTreeSet<&str> = items.iter().map(|item| item.id.as_str()).collect();
    let parent = |item: &Item| item.parent.clone().filter(|id| known.contains(id.as_str()));
    let mut ordered = Vec::with_capacity(items.len());
    // 後進先出：倒著放，取出來才是原本的順序
    let mut pending: Vec<(usize, &Item)> =
        items.iter().rev().filter(|item| parent(item).is_none()).map(|item| (0, item)).collect();
    while let Some((depth, item)) = pending.pop() {
        ordered.push((depth, item));
        let children = items.iter().rev().filter(|child| parent(child).as_deref() == Some(item.id.as_str()));
        pending.extend(children.map(|child| (depth.saturating_add(1), child)));
    }
    ordered
}

/// 移除符合的項目；它們的子項目往上接到還在的那一層
pub fn remove_where(items: &mut Vec<Item>, gone: impl Fn(&Item) -> bool) -> usize {
    let before = items.len();
    while let Some(index) = items.iter().position(&gone) {
        let removed = items.remove(index);
        for child in items.iter_mut().filter(|child| child.parent.as_ref() == Some(&removed.id)) {
            child.parent.clone_from(&removed.parent);
        }
    }
    before - items.len()
}

/// 用代號（或它的開頭）找一項；不唯一或找不到都是錯誤
///
/// # Errors
///
/// 找不到，或開頭對到不只一項。
pub fn find<'items>(items: &'items mut [Item], prefix: &str) -> Result<&'items mut Item, String> {
    unique(items, prefix, |item| &item.id, || trf!("No to-do {prefix}", prefix))
}

impl file::Content for Todos {
    fn settle(&mut self) {
        self.version = VERSION;
        self.lists.retain(|_, items| !items.is_empty());
    }
}

pub type TodoFile = file::Stored<Todos>;

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::path::Path;

    use super::{Item, Kind, Owner, TodoFile, View, find, outline, remove_where, visible};

    fn item(id: &str) -> Item {
        Item {
            id: id.to_owned(),
            text: id.to_owned(),
            done: false,
            created_at: String::new(),
            kind: Kind::Todo,
            parent: None,
            session: None,
            wait: None,
            owner: Owner::Agent,
        }
    }

    fn child(id: &str, parent: &str) -> Item {
        Item { parent: Some(parent.to_owned()), ..item(id) }
    }

    fn shape(items: &[Item]) -> Vec<(usize, &str)> {
        outline(items).into_iter().map(|(depth, one)| (depth, one.id.as_str())).collect()
    }

    #[test]
    fn open_in_counts_only_unfinished_items_of_the_kind() {
        use super::Todos;
        let mut done = item("d");
        done.done = true;
        let mut decision = item("e");
        decision.kind = Kind::Decision;
        let mut todos = Todos::default();
        todos.lists.insert("/a".into(), vec![done.clone()]);
        todos.lists.insert("/b".into(), vec![item("b")]);
        todos.lists.insert("/c".into(), vec![done, decision]);
        let names = |kind| todos.open_in(kind).into_iter().map(|path| path.display().to_string()).collect::<Vec<_>>();
        assert_eq!(names(None), ["/b", "/c"]);
        assert_eq!(names(Some(Kind::Decision)), ["/c"]);
        assert_eq!(names(Some(Kind::Review)), Vec::<String>::new());
    }

    #[test]
    fn kinds_have_distinct_labels_and_an_empty_view_is_empty() {
        let labels: BTreeSet<&str> = Kind::ALL.iter().map(|kind| kind.label()).collect();
        assert_eq!(labels.len(), Kind::ALL.len());
        assert!(labels.iter().all(|label| !label.is_empty()));
        assert!(View::default().is_empty());
        assert!(!View::parse(["done"]).unwrap().is_empty() && !View::parse(["kind:todo"]).unwrap().is_empty());
        let mut items = vec![item("a"), item("b"), item("c")];
        assert_eq!(remove_where(&mut items, |one| one.id != "b"), 2);
    }

    #[test]
    fn a_view_keeps_matches_and_their_ancestors() {
        let mut items = vec![item("a"), child("a1", "a"), child("a11", "a1"), item("b"), item("c")];
        items[2].kind = Kind::Decision;
        items[4].done = true;
        let ids = |view: &View| visible(&items, view).into_iter().map(|one| one.id).collect::<Vec<_>>();
        assert_eq!(ids(&View::default()), ["a", "a1", "a11", "b", "c"]);
        assert_eq!(ids(&View::parse(["kind:decision"]).unwrap()), ["a", "a1", "a11"]);
        assert_eq!(ids(&View::parse(["done"]).unwrap()), ["c"]);
        assert_eq!(ids(&View::parse(["open", "kind:decision", "kind:review"]).unwrap()), ["a", "a1", "a11"]);
        assert_eq!(ids(&View::parse(["open", "done"]).unwrap()), ["a", "a1", "a11", "b", "c"]);
        assert!(View::parse(["kind:nope"]).is_err() && View::parse(["wat"]).is_err());
    }

    #[test]
    fn outline_nests_and_removal_promotes_children() {
        let mut items = vec![item("a"), item("b"), child("a1", "a"), child("a11", "a1"), child("lost", "nope")];
        assert_eq!(shape(&items), [(0, "a"), (1, "a1"), (2, "a11"), (0, "b"), (0, "lost")]);
        assert_eq!(remove_where(&mut items, |one| one.id == "a1"), 1);
        assert_eq!(shape(&items), [(0, "a"), (1, "a11"), (0, "b"), (0, "lost")]);
    }

    #[test]
    fn version_one_files_still_load() {
        let text = r#"{"id":"x","text":"t","done":false,"created_at":""}"#;
        let old: Item = serde_json::from_str(text).unwrap();
        assert_eq!((old.kind, old.parent, old.wait, old.owner), (Kind::Todo, None, None, Owner::Agent));
        assert!(Kind::parse("later").unwrap_err().contains("decision"));
    }

    #[test]
    fn ids_match_by_unique_prefix() {
        let mut items = [item("ab12"), item("ab34"), item("cd56")];
        assert_eq!(find(&mut items, "cd").unwrap().id, "cd56");
        assert!(find(&mut items, "ab").unwrap_err().contains("more than one"));
        assert!(find(&mut items, "zz").unwrap_err().contains("No to-do"));
        assert!(find(&mut items, "").is_err());
    }

    #[test]
    fn empty_lists_are_dropped_when_saving() {
        let root = tempfile::tempdir().unwrap();
        let file = TodoFile::new(root.path().join("todos.json"), root.path().join("todos.lock"));
        let directory = Path::new("/work/a");
        file.update(|todos| {
            todos.items(directory).push(item("x1"));
            todos.items(Path::new("/work/empty"));
            Ok(())
        })
        .unwrap();
        assert_eq!(file.load().unwrap().lists.keys().collect::<Vec<_>>(), [&directory.to_path_buf()]);
        file.update(|todos| {
            todos.items(directory).clear();
            Ok(())
        })
        .unwrap();
        assert!(file.load().unwrap().lists.is_empty());
    }
}
