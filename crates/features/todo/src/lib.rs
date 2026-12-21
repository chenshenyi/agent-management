//! 每個資料夾的待辦清單，存在 `todos.json`（XDG data）。

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use am_core::problem::{Outcome, Problem};

/// 檔案格式版本（docs/formats.md）
pub const VERSION: u32 = 2;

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
    pub const fn label(self) -> &'static str {
        match self {
            Self::Todo => "待辦",
            Self::Decision => "等你決定",
            Self::Review => "等 review",
            Self::Running => "AI 進行中",
        }
    }

    /// # Errors
    ///
    /// 沒有這個類型。
    pub fn parse(name: &str) -> Result<Self, String> {
        let known = Self::ALL.map(Self::name).join("、");
        Self::ALL.into_iter().find(|one| one.name() == name).ok_or_else(|| format!("沒有類型 {name}（可用：{known}）"))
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

    pub fn tidy(&mut self) {
        self.lists.retain(|_, items| !items.is_empty());
    }
}

/// 待辦的篩選：類型（選了幾個是任一個）與完成與否（不指定是都要）
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct View {
    pub kinds: Vec<Kind>,
    pub done: Option<bool>,
}

impl View {
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.kinds.is_empty() && self.done.is_none()
    }

    /// 代號：`open`、`done`、`kind:<類型>`；同時選 `open` 與 `done` 等於沒限制
    ///
    /// # Errors
    ///
    /// 不認得的代號或類型。
    pub fn parse<'key>(keys: impl IntoIterator<Item = &'key str>) -> Result<Self, String> {
        let (mut open, mut done) = (false, false);
        let mut kinds = Vec::new();
        for key in keys {
            match key {
                "open" => open = true,
                "done" => done = true,
                other => match other.strip_prefix("kind:") {
                    Some(name) => kinds.push(Kind::parse(name)?),
                    None => return Err(format!("不認得的待辦篩選：{other}")),
                },
            }
        }
        Ok(Self { kinds, done: if open == done { None } else { Some(done) } })
    }

    fn matches(&self, item: &Item) -> bool {
        self.done.is_none_or(|done| item.done == done) && (self.kinds.is_empty() || self.kinds.contains(&item.kind))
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
    let mut matching = items.iter_mut().filter(|item| !prefix.is_empty() && item.id.starts_with(prefix));
    match (matching.next(), matching.next()) {
        (Some(item), None) => Ok(item),
        (None, _) => Err(format!("找不到待辦 {prefix}")),
        (Some(_), Some(_)) => Err(format!("{prefix} 對到不只一項，給長一點")),
    }
}

/// `todos.json`
#[derive(Debug, Clone)]
pub struct TodoFile {
    path: PathBuf,
    lock: PathBuf,
}

impl TodoFile {
    #[must_use]
    pub const fn new(path: PathBuf, lock: PathBuf) -> Self {
        Self { path, lock }
    }

    /// # Errors
    ///
    /// 讀不到或解析不了待辦檔。
    pub fn load(&self) -> Outcome<Todos> {
        match fs::read(&self.path) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(|error| Problem::io("解析", &self.path, &error)),
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(Todos::default()),
            Err(error) => Err(Problem::io("讀取", &self.path, &error)),
        }
    }

    /// 讀、改、寫整段持有鎖，視窗與命令列同時改不會互相蓋掉
    ///
    /// # Errors
    ///
    /// 上鎖、讀寫待辦檔失敗，或 `change` 回傳錯誤。
    pub fn update(&self, change: impl FnOnce(&mut Todos) -> Outcome) -> Outcome {
        let failed = |error| Problem::io("寫入", &self.path, &error);
        for file in [&self.path, &self.lock] {
            if let Some(parent) = file.parent() {
                fs::create_dir_all(parent).map_err(failed)?;
            }
        }
        let lock = File::options().create(true).truncate(false).write(true).open(&self.lock).map_err(failed)?;
        lock.lock().map_err(failed)?;
        let mut todos = self.load()?;
        change(&mut todos)?;
        todos.tidy();
        todos.version = VERSION;
        let bytes = serde_json::to_vec_pretty(&todos).map_err(|error| Problem::io("序列化", &self.path, &error))?;
        let temporary = self.path.with_extension("partial");
        fs::write(&temporary, bytes).map_err(failed)?;
        fs::rename(&temporary, &self.path).map_err(failed)
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::path::Path;

    use super::{Item, Kind, TodoFile, View, find, outline, remove_where, visible};

    fn item(id: &str) -> Item {
        Item {
            id: id.to_owned(),
            text: id.to_owned(),
            done: false,
            created_at: String::new(),
            kind: Kind::Todo,
            parent: None,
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
        assert_eq!((old.kind, old.parent), (Kind::Todo, None));
        assert!(Kind::parse("later").unwrap_err().contains("decision"));
    }

    #[test]
    fn ids_match_by_unique_prefix() {
        let mut items = [item("ab12"), item("ab34"), item("cd56")];
        assert_eq!(find(&mut items, "cd").unwrap().id, "cd56");
        assert!(find(&mut items, "ab").unwrap_err().contains("不只一項"));
        assert!(find(&mut items, "zz").unwrap_err().contains("找不到"));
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
