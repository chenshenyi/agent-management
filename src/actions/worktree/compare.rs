//! worktree 跟父分支比：父分支是誰、從分岔點之後改了什麼。Git 分頁與 `git compare` 共用。

use std::path::Path;

use crate::actions::Context;
use crate::actions::inspect::{self, Target};
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::{trf, trn};
use am_explorer::git::history::FileChange;
use am_git::branches::{self, compare, restack};
use am_git::{changes, sync};

/// 要比的兩端
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Against {
    /// 父分支的名稱
    pub name: String,
    /// 目前分支；detached HEAD 是空的
    pub branch: String,
    /// 父分支與 `HEAD` 現在的 commit
    pub base: String,
    pub head: String,
    /// 自己就在父分支上（沒有指定要比哪個分支時）
    pub own: bool,
}

#[derive(Debug, Clone)]
pub struct Changed {
    pub file: FileChange,
    /// 增加與刪除的行數；二進位檔是 `None`
    pub counts: Option<(u32, u32)>,
}

#[derive(Debug, Clone)]
pub struct Compared {
    /// 代表這些改動的 commit：交給一般的 commit 檢視
    pub change: String,
    pub files: Vec<Changed>,
    /// 合併父分支與目前分支會衝突的檔案；看不出來是 `None`
    pub conflicts: Option<Vec<String>>,
    /// 父分支有幾個 commit 是目前分支沒有的
    pub behind: u32,
}

impl Compared {
    /// 全部檔案增加與刪除的行數（二進位檔不算）
    pub fn totals(&self) -> (u32, u32) {
        let lines = self.files.iter().filter_map(|one| one.counts);
        lines.fold((0, 0), |sum, one| (sum.0.saturating_add(one.0), sum.1.saturating_add(one.1)))
    }
}

/// 合併會不會衝突的那一句
pub fn verdict(conflicts: &[String]) -> String {
    if conflicts.is_empty() {
        return tr("Merging would not conflict").to_owned();
    }
    trn!(count = conflicts.len(), "Merging would conflict in {count} file" | "Merging would conflict in {count} files")
}

/// 把 `name` 合併進目前分支會衝突的檔案，只檢查不合併；看不出來是 `None`
pub fn check_merge(target: &Target, name: &str) -> Outcome<Option<Vec<String>>> {
    let top = target.repository()?;
    let branch = branches::mergeable(top, name)?;
    Ok(am_git::commit_of(top, "HEAD").and_then(|head| compare::conflicts(top, &head, &branch.tip)))
}

/// 側欄掛在同一個 repo 的另一個 worktree 底下時，那個 worktree 的分支
fn parent_branch(context: &Context, top: &Path) -> Option<String> {
    let parent = context.workspace.load().ok()?.parent_of(top)?.to_path_buf();
    // 第一筆是主要的 checkout：掛在它底下就是掛在 repo 底下
    let linked = am_git::worktrees(top).ok()?.into_iter().skip(1);
    let found = linked.into_iter().find(|one| one.path == parent)?;
    Some(found.branch).filter(|branch| !branch.is_empty())
}

/// `with` 是指定要比的分支或 commit；沒給是父 worktree 的分支，再不然是預設分支。
/// 還沒有 commit、或找不到可以比的分支時是 `None`；`with` 不存在是 `Refused`
pub fn against(context: &Context, top: &Path, with: Option<&str>) -> Outcome<Option<Against>> {
    let commit_of = |name: &str| am_git::commit_of(top, name);
    let (name, base) = if let Some(name) = with {
        let missing = || Problem::Refused(trf!("There is no commit {commit}", commit = name));
        (name.to_owned(), commit_of(name).ok_or_else(missing)?)
    } else {
        let found = parent_branch(context, top)
            .and_then(|name| Some((commit_of(&format!("refs/heads/{name}"))?, name)))
            .map(|(base, name)| (name, base))
            .or_else(|| sync::default_branch(top).and_then(|name| Some((name.clone(), commit_of(&name)?))));
        let Some(found) = found else {
            return Ok(None);
        };
        found
    };
    let Some(head) = commit_of("HEAD") else {
        return Ok(None);
    };
    let branch = changes::branch(top);
    let own = with.is_none() && !branch.is_empty() && name.strip_prefix("origin/").unwrap_or(&name) == branch;
    Ok(Some(Against { name, branch, base, head, own }))
}

/// 落後的那一句；沒落後是空的
pub fn lag(behind: u32) -> String {
    if behind == 0 {
        return String::new();
    }
    trn!(count = behind, "behind {count} commit" | "behind {count} commits")
}

/// 要比而沒有東西可比時的原因
pub fn nothing() -> Problem {
    Problem::Refused(tr("There is no commit or parent branch to compare with yet").to_owned())
}

/// 從分岔點到 `HEAD` 的改動；父分支之後的新 commit 不算
pub fn compare(top: &Path, against: &Against) -> Outcome<Compared> {
    let message = format!("{}...{}", against.name, against.branch);
    let change = compare::change(top, &against.base, &against.head, &message)?;
    let target = Target { directory: top.to_path_buf(), top: Some(top.to_path_buf()) };
    let counts = compare::counts(top, &change)?;
    let files = inspect::commit_files(&target, &change)?
        .into_iter()
        .map(|file| Changed { counts: counts.get(&file.path).copied().flatten(), file })
        .collect();
    let conflicts = compare::conflicts(top, &against.base, &against.head);
    let behind = restack::behind(top, &against.base)?;
    Ok(Compared { change, files, conflicts, behind })
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::process::Command;

    use super::{against, check_merge, compare};
    use crate::actions::Context;
    use crate::actions::inspect::Target;

    fn git(place: &Path, arguments: &[&str]) {
        let mut command = Command::new("git");
        command.args(["-c", "user.name=t", "-c", "user.email=t@example.com"]).args(arguments).current_dir(place);
        assert!(command.status().unwrap().success(), "{arguments:?}");
    }

    fn save(place: &Path, file: &str, text: &str) {
        fs::write(place.join(file), text).unwrap();
        git(place, &["add", "."]);
        git(place, &["commit", "-qm", file]);
    }

    fn repository(base: &Path, name: &str) -> PathBuf {
        let folder = base.join(name);
        fs::create_dir_all(&folder).unwrap();
        git(&folder, &["init", "-q", "-b", "main"]);
        git(&folder, &["config", "commit.gpgsign", "false"]);
        save(&folder, "a.txt", "one\n");
        folder
    }

    fn place(context: &Context, child: &Path, parent: &Path) {
        let placed = context.workspace.update(|workspace| {
            workspace.parents.insert(child.to_path_buf(), parent.to_path_buf());
            Ok(())
        });
        placed.unwrap();
    }

    #[test]
    fn the_parent_is_the_worktree_above_or_the_default_branch() {
        let root = tempfile::tempdir().unwrap();
        let base = fs::canonicalize(root.path()).unwrap();
        let context = Context::at(&base);
        let top = repository(&base, "repo");
        let elsewhere = repository(&base, "elsewhere");
        let named = |place: &Path| against(&context, place, None).unwrap().map(|one| (one.name, one.own));
        assert_eq!(named(&top), Some(("main".to_owned(), true)));

        git(&top, &["worktree", "add", "-q", "-b", "parent", "../parent"]);
        let parent = base.join("parent");
        save(&parent, "parent.txt", "parent\n");
        git(&parent, &["worktree", "add", "-q", "-b", "child", "../child"]);
        let child = base.join("child");
        save(&child, "child.txt", "child\n");
        assert_eq!(named(&child), Some(("main".to_owned(), false)), "under the repo itself");
        place(&context, &child, &elsewhere);
        assert_eq!(named(&child), Some(("main".to_owned(), false)), "another repo cannot be compared with");
        place(&context, &child, &top);
        assert_eq!(named(&child), Some(("main".to_owned(), false)));
        place(&context, &child, &parent);
        assert_eq!(named(&child), Some(("parent".to_owned(), false)));

        // 父分支之後的新 commit 不算進來
        save(&parent, "later.txt", "later\n");
        let ends = against(&context, &child, None).unwrap().unwrap();
        let found = compare(&child, &ends).unwrap();
        assert_eq!(found.conflicts, Some(Vec::new()));
        let files: Vec<_> = found.files.iter().map(|one| (one.file.path.as_str(), one.counts)).collect();
        assert_eq!(files, [("child.txt", Some((1, 0)))]);
        assert_eq!(found.totals(), (1, 0));
        assert_eq!(compare(&child, &ends).unwrap().change, found.change, "the same ends make the same commit");

        // 指定要比的分支：不因為自己就在上面而略過；不存在的拒絕
        let chosen = against(&context, &child, Some("child")).unwrap().unwrap();
        assert!(!chosen.own && compare(&child, &chosen).unwrap().files.is_empty());
        assert!(against(&context, &child, Some("nope")).unwrap_err().to_string().contains("no commit"));

        // 父分支改了同一個檔案：只檢查，什麼都不動
        save(&child, "a.txt", "child\n");
        save(&parent, "a.txt", "parent\n");
        let clashing = against(&context, &child, None).unwrap().unwrap();
        assert_eq!(compare(&child, &clashing).unwrap().conflicts, Some(vec!["a.txt".to_owned()]));
        let target = Target::open(&child).unwrap();
        assert_eq!(check_merge(&target, "parent").unwrap(), Some(vec!["a.txt".to_owned()]));
        assert!(check_merge(&target, "child").unwrap_err().to_string().contains("current"));
        assert_eq!(fs::read_to_string(child.join("a.txt")).unwrap(), "child\n");

        git(&child, &["checkout", "-q", "--orphan", "alone"]);
        git(&child, &["commit", "-qm", "alone"]);
        let unrelated = against(&context, &child, None).unwrap().unwrap();
        assert!(compare(&child, &unrelated).unwrap_err().to_string().contains("no commit in common"));
    }
}
