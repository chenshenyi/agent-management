//! 工作區：匯入的根資料夾、worktree 之間的父子關係與順序。
//! worktree 本身以 git 為準，這裡只記 git 沒有的事。

pub mod arrange;
pub mod filter;
pub mod scan;
pub mod tree;

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use am_core::file;
use am_core::locale::tr;

const VERSION: u32 = 3;

/// 留在 worktree 或 repo 上的一行字
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Note {
    pub text: String,
    /// 使用者還沒看過
    pub unread: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Workspace {
    pub version: u32,
    pub roots: BTreeSet<PathBuf>,
    /// 子 worktree → 父 worktree（可以分屬不同 repo）
    pub parents: BTreeMap<PathBuf, PathBuf>,
    /// 使用者排過的順序：同一層的 worktree 照它排，沒列到的照原順序接在後面。只有同層之間的先後有意義
    pub order: Vec<PathBuf>,
    /// worktree 或 repo → 上面的備註
    pub notes: BTreeMap<PathBuf, Note>,
    /// worktree 或 repo → 自訂的狀態
    pub statuses: BTreeMap<PathBuf, String>,
}

impl Workspace {
    /// 往上追父節點；繞成環時當作沒有父節點
    pub fn parent_of(&self, child: &Path) -> Option<&Path> {
        let parent = self.parents.get(child)?;
        let mut seen = BTreeSet::from([child]);
        let mut current = Some(parent);
        while let Some(path) = current {
            if !seen.insert(path) {
                return None;
            }
            current = self.parents.get(path);
        }
        Some(parent)
    }

    /// `ancestor` 是不是 `path` 本身或它的祖先
    pub fn descends_from(&self, path: &Path, ancestor: &Path) -> bool {
        let mut seen = BTreeSet::new();
        let mut current = Some(path);
        while let Some(one) = current {
            if one == ancestor {
                return true;
            }
            if !seen.insert(one) {
                break;
            }
            current = self.parents.get(one).map(PathBuf::as_path);
        }
        false
    }

    /// 改掛到 `parent` 底下（`None` 是回到自己的 repo 底下）
    pub fn set_parent(&mut self, child: &Path, parent: Option<&Path>) -> Result<(), String> {
        let Some(parent) = parent else {
            self.parents.remove(child);
            return Ok(());
        };
        if self.descends_from(parent, child) {
            return Err(tr("A worktree cannot be moved under itself or its own children").to_owned());
        }
        self.parents.insert(child.to_path_buf(), parent.to_path_buf());
        Ok(())
    }

    /// 改掛並排在 `siblings`（那一層現在的順序，不含 `child`）的第 `at` 個；超過就是最後
    pub fn place(&mut self, child: &Path, parent: Option<&Path>, siblings: &[&Path], at: usize) -> Result<(), String> {
        self.set_parent(child, parent)?;
        let (before, after) = siblings.split_at(at.min(siblings.len()));
        let level: Vec<PathBuf> = before.iter().chain([&child]).chain(after).map(|one| one.to_path_buf()).collect();
        self.order.retain(|one| !level.contains(one));
        self.order.extend(level);
        Ok(())
    }

    /// worktree 不在了：它的位置、備註與狀態一起忘掉
    pub fn forget(&mut self, path: &Path) {
        self.parents.remove(path);
        self.order.retain(|one| one != path);
        self.notes.remove(path);
        self.statuses.remove(path);
    }
}

impl file::Content for Workspace {
    fn settle(&mut self) {
        self.version = VERSION;
    }
}

pub type WorkspaceFile = file::Stored<Workspace>;

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::{Note, Workspace};

    #[test]
    fn parent_cycles_are_refused() {
        let [a, b, c] = ["/a", "/b", "/c"].map(Path::new);
        let mut workspace = Workspace::default();
        workspace.set_parent(b, Some(a)).unwrap();
        workspace.set_parent(c, Some(b)).unwrap();
        for child in [a, b] {
            let error = workspace.set_parent(child, Some(c)).unwrap_err();
            assert!(error.contains("its own children"), "{child:?} {error}");
        }
        // 手改檔案造成的環不能讓追父節點停不下來
        workspace.parents.insert(a.to_path_buf(), c.to_path_buf());
        assert_eq!(workspace.parent_of(a), None);
    }

    #[test]
    fn placing_keeps_the_rest_of_the_level_in_order() {
        let [a, b, c, other] = ["/a", "/b", "/c", "/other"].map(Path::new);
        let mut workspace = Workspace { order: vec![other.to_path_buf()], ..Workspace::default() };
        workspace.place(c, None, &[a, b], 1).unwrap();
        assert_eq!(workspace.order, [other, a, c, b]);
        // 超過就是最後；換到別的節點底下，原本那一層不動
        workspace.place(a, None, &[c, b], 99).unwrap();
        assert_eq!(workspace.order, [other, c, b, a]);
        workspace.place(b, Some(c), &[], 0).unwrap();
        assert_eq!(workspace.parent_of(b), Some(c));
        assert_eq!(workspace.order, [other, c, a, b]);

        // 被拒絕時什麼都不改
        let before = workspace.clone();
        workspace.place(c, Some(b), &[], 0).unwrap_err();
        assert_eq!(workspace, before);

        workspace.notes.insert(b.to_path_buf(), Note::default());
        workspace.statuses.insert(b.to_path_buf(), "merged".to_owned());
        workspace.forget(b);
        assert_eq!((workspace.parent_of(b), workspace.order.contains(&b.to_path_buf())), (None, false));
        assert!(workspace.notes.is_empty() && workspace.statuses.is_empty());
    }
}
