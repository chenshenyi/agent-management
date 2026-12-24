//! 找出用不到的 worktree：已經合併、沒有未 commit 的改動、一段時間沒動過。只列出來，要移除哪些由使用者選。

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use super::{Known, Removal, main_checkout, remove_known, snapshot};
use crate::actions::Context;
use crate::model::session::{Session, marks};
use crate::model::workspace::tree::Snapshot;
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::trf;
use am_git::Worktree;

/// 預設多久沒動過才列
pub const DAYS: u32 = 14;
const DAY: Duration = Duration::from_hours(24);

/// 一個可以清掉的 worktree
#[derive(Debug)]
pub struct Unused {
    pub path: PathBuf,
    pub branch: String,
    /// 合併進了哪個分支
    pub into: String,
    /// 最後一次有動靜（Unix 秒）
    pub active: i64,
    /// 移除時會一起發生的事，跟單獨移除的預覽同一份
    pub preview: Vec<String>,
}

/// linked worktree 在主 repo 裡的管理資料夾（`.git/worktrees/<名稱>`）
fn admin(worktree: &Path) -> Option<PathBuf> {
    let pointer = fs::read_to_string(worktree.join(".git")).ok()?;
    Some(worktree.join(pointer.trim().strip_prefix("gitdir: ")?))
}

/// 最後一次有動靜：分支上的操作（reflog），或裡面的 session 開始、結束。讀不到就當作剛動過
fn active(context: &Context, sessions: &[Session], worktree: &Path, admin: &Path) -> SystemTime {
    let head = marks::modified(&admin.join("logs").join("HEAD")).unwrap_or_else(SystemTime::now);
    let mut latest = head;
    for session in sessions.iter().filter(|one| one.directory.starts_with(worktree)) {
        let created = marks::modified(&context.store.data_directory(&session.id));
        let ended = context.store.ended(&session.id);
        latest = [created, ended].into_iter().flatten().fold(latest, SystemTime::max);
    }
    latest
}

/// 能不能清：不能時是 `None`
fn examine(
    context: &Context,
    repository: &Path,
    one: &Worktree,
    known: Known<'_>,
    before: SystemTime,
) -> Outcome<Option<Unused>> {
    let Some(admin) = admin(&one.path) else {
        return Ok(None);
    };
    // 使用者用 `git worktree lock` 留著的、沒有分支的（內容可能只在這裡）都不碰
    if one.branch.is_empty() || admin.join("locked").exists() {
        return Ok(None);
    }
    let active = active(context, known.1, &one.path, &admin);
    if active > before {
        return Ok(None);
    }
    let Some(into) = am_git::merged_into(repository, &one.branch) else {
        return Ok(None);
    };
    // 有子 worktree、session 在用、指令在跑的會被拒絕，就不列
    let removal = match remove_known(context, &one.path, known, false, false) {
        Ok(removal) if !removal.dirty => removal,
        Ok(_) | Err(Problem::Refused(_)) => return Ok(None),
        Err(problem) => return Err(problem),
    };
    let seconds = active.duration_since(UNIX_EPOCH).unwrap_or_default().as_secs();
    Ok(Some(Unused {
        path: one.path.clone(),
        branch: one.branch.clone(),
        into,
        active: i64::try_from(seconds).unwrap_or(i64::MAX),
        // 第一行是「移除哪一個」，清單自己有寫
        preview: removal.lines.into_iter().skip(1).collect(),
    }))
}

fn threshold(days: u32) -> SystemTime {
    SystemTime::now().checked_sub(DAY.saturating_mul(days)).unwrap_or(UNIX_EPOCH)
}

/// `folder` 底下的 repo（`None` 是全部）裡，`days` 天沒動過而且已經合併的，最久沒動的在前
pub fn find(context: &Context, folder: Option<&Path>, days: u32) -> Outcome<Vec<Unused>> {
    let before = threshold(days);
    let (known, sessions) = (snapshot(context)?, context.store.list()?);
    let mut found = Vec::new();
    let wanted = known.worktrees.iter().filter(|(repository, _)| folder.is_none_or(|one| repository.starts_with(one)));
    for (repository, all) in wanted {
        for one in all.iter().filter(|one| one.path != *repository) {
            found.extend(examine(context, repository, one, (&known, &sessions), before)?);
        }
    }
    found.sort_by_key(|one| one.active);
    Ok(found)
}

/// 移除選到的；看過清單之後可能又變了，每一個都重新檢查一次。做不到的說明原因，其他的照做
pub fn remove(context: &Context, chosen: &BTreeSet<PathBuf>, days: u32) -> Outcome<(usize, Vec<String>)> {
    let before = threshold(days);
    let known = snapshot(context)?;
    let mut removed = 0_usize;
    let mut problems = Vec::new();
    for path in chosen {
        let one = || -> Outcome<Removal> {
            let repository = main_checkout(path)?;
            let still = am_git::worktrees(&repository)?.into_iter().find(|one| one.path == *path);
            let sessions = context.store.list()?;
            let look = |one| examine(context, &repository, &one, (&known, &sessions), before);
            let fine = still.map(look).transpose()?.flatten();
            if fine.is_none() {
                return Err(Problem::Refused(tr("it is in use or has changed since it was listed").to_owned()));
            }
            remove_known(context, path, (&known, &context.store.list()?), true, false)
        };
        match one() {
            Ok(_) => removed = removed.saturating_add(1),
            Err(problem) => problems.push(trf!("{path}: {problem}", path = path.display(), problem)),
        }
    }
    Ok((removed, problems))
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::process::Command;

    use super::{find, remove};
    use crate::actions::Context;
    use crate::actions::background::folder_key;
    use crate::actions::worktree::{NewWorktree, add, add_root, remove as remove_one};

    fn git(directory: &Path, arguments: &[&str]) {
        let mut command = Command::new("git");
        command.arg("-C").arg(directory).args(["-c", "user.name=t", "-c", "user.email=t@t"]).args(arguments);
        assert!(command.output().unwrap().status.success(), "{arguments:?}");
    }

    fn write(directory: &Path, name: &str) {
        fs::write(directory.join(name), name).unwrap();
        git(directory, &["add", name]);
        git(directory, &["commit", "-qm", name]);
    }

    #[test]
    fn only_merged_clean_and_idle_worktrees_are_offered() {
        let root = tempfile::tempdir().unwrap();
        let context = Context::at(&root.path().join("home"));
        for directory in [context.local.data(), context.local.state()] {
            fs::create_dir_all(directory).unwrap();
        }
        let repository = root.path().join("work/api");
        fs::create_dir_all(&repository).unwrap();
        git(&repository, &["init", "-q", "-b", "main"]);
        fs::write(repository.join(".gitignore"), ".env\n").unwrap();
        git(&repository, &["add", "."]);
        git(&repository, &["commit", "-qm", "first"]);
        add_root(&context, &root.path().join("work")).unwrap();
        let open = |branch: &str| {
            let path = add(&context, &repository, NewWorktree { branch, ..NewWorktree::default() }).unwrap().path;
            write(&path, branch);
            path
        };
        let [merged, squashed, pending, dirty, locked] = ["merged", "squashed", "pending", "dirty", "locked"].map(open);
        for branch in ["merged", "dirty", "locked"] {
            git(&repository, &["merge", "-q", "--no-ff", "-m", "merge", branch]);
        }
        git(&repository, &["merge", "-q", "--squash", "squashed"]);
        git(&repository, &["commit", "-qm", "squashed (#1)"]);
        fs::write(merged.join(".env"), "KEY").unwrap();
        fs::write(dirty.join("more"), "x").unwrap();
        git(&repository, &["worktree", "lock", locked.to_str().unwrap()]);

        // 剛動過的不列
        assert_eq!(find(&context, None, 1).unwrap().len(), 0);
        let found = find(&context, None, 0).unwrap();
        let paths: BTreeSet<PathBuf> = found.iter().map(|one| one.path.clone()).collect();
        assert_eq!(paths, BTreeSet::from([merged.clone(), squashed]));
        let shown = found.iter().find(|one| one.path == merged).unwrap();
        assert!(shown.into == "main" && shown.preview.iter().any(|line| line.contains(".env")), "{shown:?}");

        // AI review 還在那裡跑：不列，單獨移除也拒絕
        let run = context.local.state().join("quick").join(folder_key("ai-review", &merged)).join("1");
        fs::create_dir_all(&run).unwrap();
        fs::write(run.join("job.json"), "{}").unwrap();
        let lock = fs::File::create(run.join("run.lock")).unwrap();
        lock.lock().unwrap();
        assert_eq!(find(&context, None, 0).unwrap().len(), 1);
        assert!(remove_one(&context, &merged, true, false).unwrap_err().to_string().contains("AI review"));
        lock.unlock().unwrap();

        // 列出之後又改過的不移除
        fs::write(merged.join("late"), "x").unwrap();
        let (removed, problems) = remove(&context, &paths, 0).unwrap();
        assert_eq!((removed, problems.len(), merged.exists(), pending.exists()), (1, 1, true, true));
        assert!(run.exists());
        remove_one(&context, &merged, true, true).unwrap();
        assert!(!run.exists(), "記錄一起清掉");
    }
}
