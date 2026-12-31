//! 使用者自己在視窗裡做的：看過內容、按了確認，提出、核可、送出一次做完。
//! 走跟卡片一樣的檢查與送法，紀錄也留在「核可」。

use std::path::Path;

use super::{finish, prepared};
use crate::actions::Context;
use crate::model::approval::{Content, Item, State};
use am_core::problem::{Outcome, Problem};

/// 只給視窗叫：命令列 agent 也能跑，那邊只能提出卡片（`approval add`）。
/// 沒送成的不留在「核可」等人再按一次：原因當場就看得到，使用者改好會再做一次。要連網，在背景執行緒叫
#[cfg_attr(not(test), expect(dead_code, reason = "MR、issue 與 pipeline 分頁的操作接著用"))]
pub fn send_now(context: &Context, directory: &Path, name: &str, wording: Content) -> Outcome<Item> {
    let mut item = prepared(context, directory, name, wording, None)?;
    item.state = State::Sending;
    context.approvals.update(|all| {
        all.items.push(item.clone());
        Ok(())
    })?;
    let done = finish(context, &item)?;
    if done.state != State::Failed {
        return Ok(done);
    }
    context.approvals.update(|all| {
        all.items.retain(|one| one.id != done.id);
        Ok(())
    })?;
    Err(Problem::Fatal(done.note))
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::process::Command;

    use super::send_now;
    use crate::actions::Context;
    use crate::model::approval::{Content, State};

    fn git(directory: &Path, arguments: &[&str]) {
        let mut command = Command::new("git");
        command.args(["-c", "user.name=t", "-c", "user.email=t@example.com", "-c", "commit.gpgsign=false"]);
        assert!(command.args(arguments).current_dir(directory).status().unwrap().success(), "{arguments:?}");
    }

    #[test]
    fn what_was_sent_is_kept_and_what_was_not_is_only_reported() {
        let root = tempfile::tempdir().unwrap();
        let context = Context::at(root.path());
        let (remote, work) = (root.path().join("remote.git"), root.path().join("work"));
        git(root.path(), &["init", "--quiet", "--bare", remote.to_str().unwrap()]);
        git(root.path(), &["init", "--quiet", "-b", "main", work.to_str().unwrap()]);
        git(&work, &["commit", "--quiet", "--allow-empty", "--no-verify", "-m", "first"]);
        let push = || {
            let wording = Content { title: "push".to_owned(), branch: "main".to_owned(), ..Content::default() };
            send_now(&context, &work, "git:push", wording)
        };
        assert!(push().is_err(), "no remote yet");
        assert_eq!(context.approvals.load().unwrap().items.len(), 0);
        git(&work, &["remote", "add", "origin", remote.to_str().unwrap()]);
        assert_eq!(push().unwrap().state, State::Done);
        assert_eq!(context.approvals.load().unwrap().items.len(), 1);
        assert_eq!(am_git::commit_of(&remote, "main"), am_git::commit_of(&work, "HEAD"));
    }
}
