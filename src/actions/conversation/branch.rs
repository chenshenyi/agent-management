//! 分支：從對話的最新處複製出另一段，成為新的 session；原本的不動。

use std::path::{Path, PathBuf};

use jiff::Timestamp;
use uuid::Uuid;

use super::require_conversation;
use crate::actions::Context;
use crate::actions::session::run;
use crate::actions::worktree::{self, NewWorktree};
use crate::model::session::Session;
use crate::model::session::claude;
use crate::system::claude::capture;
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::trf;
use am_git::snapshot::{self, Uncommitted};

/// 沒給標題時用的
pub fn title(session: &Session) -> String {
    trf!("{title} (branch)", title = session.title)
}

/// 分出來的 session，與新 worktree 的準備步驟沒做到的事
#[derive(Debug)]
pub struct Branched {
    pub session: Session,
    pub notes: Vec<String>,
}

/// 新 worktree 裡對應的資料夾；session 開在 repo 的子資料夾時也在同一個位置
fn moved(top: &Path, directory: &Path, added: &Path) -> PathBuf {
    // 接上空的路徑會多一個結尾的斜線，所以在根目錄時不接
    let inside = directory.strip_prefix(top).ok().filter(|rest| !rest.as_os_str().is_empty());
    inside.map(|rest| added.join(rest)).filter(|path| path.is_dir()).unwrap_or_else(|| added.to_path_buf())
}

fn top_of(session: &Session) -> Outcome<PathBuf> {
    am_git::toplevel(&session.directory).ok_or_else(|| Problem::Refused(tr("This is not a git repo").to_owned()))
}

/// session 所在的 worktree 裡未 commit 的改動；只讀
pub fn uncommitted(context: &Context, session: &Session) -> Outcome<Uncommitted> {
    snapshot::uncommitted(&top_of(session)?, &context.store.cache_directory(&session.id)?)
}

/// 開 worktree：從 session 所在的分支開，掛在它底下
fn new_worktree(context: &Context, session: &Session, branch: &str, carry: bool) -> Outcome<(PathBuf, Vec<String>)> {
    let top = top_of(session)?;
    let main = worktree::main_checkout(&top)?;
    let parent = (main != top).then_some(top.as_path());
    // 已經存在的分支停在別的 commit，改動不能硬套上去
    if carry && am_git::branch_exists(&main, branch.trim()) {
        return Err(Problem::Refused(trf!(
            "Branch {branch} already exists, so the new worktree would not start where this session is; uncommitted changes can only go to a new branch",
            branch = branch.trim()
        )));
    }
    let changes = carry.then(|| uncommitted(context, session)).transpose()?;
    let base = changes.as_ref().map_or("", |one| one.head.as_str());
    let new = NewWorktree { branch, base, parent, changes: changes.as_ref() };
    let mut added = worktree::add(context, &main, new)?;
    for path in changes.iter().flat_map(|one| &one.nested) {
        added.notes.push(trf!("The contents of {path} were not copied: it is a git repo of its own", path));
    }
    Ok((moved(&top, &session.directory, &added.path), added.notes))
}

/// 複製整段對話成新的 session；不呼叫模型。`branch` 有給就順便開 worktree，新的 session 在那裡做事；
/// `carry` 是把原本 worktree 未 commit 的改動也放過去（要開新分支才行，原本的不動）
pub fn create(
    context: &Context,
    session: &Session,
    name: &str,
    branch: Option<&str>,
    carry: bool,
) -> Outcome<Branched> {
    require_conversation(context, session)?;
    session.require_directory().map_err(Problem::Refused)?;
    let (directory, notes) = match branch {
        Some(branch) => new_worktree(context, session, branch, carry)?,
        None if carry => {
            return Err(Problem::Refused(tr("Uncommitted changes can only be copied into a new worktree").to_owned()));
        }
        None => (session.directory.clone(), Vec::new()),
    };
    let id = Uuid::new_v4().to_string();
    let mut command = run::command(context, session);
    // 要給一句話才會存下副本；查用量不呼叫模型，也不顯示在對話裡
    command.args(["--fork-session", "--session-id", &id]).args(claude::NO_TOOLS).args(["--", "/context"]);
    capture(command, &context.store.cache_directory(&session.id)?).map_err(Problem::Fatal)?;
    if !claude::conversation_exists(&context.local.home, &directory, &id) {
        return Err(Problem::Fatal(tr("claude did not copy the conversation").to_owned()));
    }
    let title = match name.trim() {
        "" => title(session),
        given => given.to_owned(),
    };
    let created = Session { id, title, directory, created_at: Timestamp::now().to_string(), ..session.clone() };
    context.store.save(&created)?;
    Ok(Branched { session: created, notes })
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;

    use super::moved;

    #[test]
    fn the_branch_works_in_the_same_place_inside_the_repo() {
        let root = tempfile::tempdir().unwrap();
        fs::create_dir_all(root.path().join("web")).unwrap();
        let top = Path::new("/repo");
        assert_eq!(moved(top, &top.join("web"), root.path()), root.path().join("web"));
        // 還沒 commit 的子資料夾在新的 worktree 裡沒有
        assert_eq!(moved(top, &top.join("new"), root.path()), root.path());
        assert_eq!(moved(top, top, root.path()).as_os_str(), root.path().as_os_str());
    }
}
