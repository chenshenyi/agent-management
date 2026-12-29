//! worktree（或 repo）上的一行備註與自訂狀態：腳本、定時工作與使用者留的，側欄的卡片上看得到。

use std::path::{Path, PathBuf};

use super::{canonical, containing};
use crate::actions::Context;
use crate::actions::config::config_for;
use crate::model::workspace::Note;
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::trf;

/// `path` 所在的 worktree 或 repo
fn checkout(path: &Path) -> Outcome<PathBuf> {
    containing(&canonical(path)?).ok_or_else(|| Problem::Refused(tr("This folder is not in a git repo").to_owned()))
}

pub fn note(context: &Context, path: &Path) -> Outcome<Option<Note>> {
    Ok(context.workspace.load()?.notes.get(&checkout(path)?).cloned())
}

/// 寫一行備註，換掉原本的；空的是清掉。換行與連續的空白併成一個空白
pub fn write(context: &Context, path: &Path, text: &str, unread: bool) -> Outcome {
    let path = checkout(path)?;
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    context.workspace.update(|workspace| {
        if text.is_empty() {
            workspace.notes.remove(&path);
        } else {
            workspace.notes.insert(path, Note { text, unread });
        }
        Ok(())
    })
}

/// 標成未讀或已讀
pub fn mark(context: &Context, path: &Path, unread: bool) -> Outcome {
    let path = checkout(path)?;
    context.workspace.update(|workspace| {
        let note = workspace.notes.get_mut(&path);
        note.ok_or_else(|| Problem::Refused(tr("There is no note here").to_owned()))?.unread = unread;
        Ok(())
    })
}

/// 這個資料夾可以選的狀態（設定 `worktree.statuses`）
pub fn statuses(context: &Context, path: &Path) -> Vec<String> {
    config_for(context, path).worktree.statuses
}

pub fn status(context: &Context, path: &Path) -> Outcome<Option<String>> {
    Ok(context.workspace.load()?.statuses.get(&checkout(path)?).cloned())
}

/// 換狀態；`None` 是清掉。只能用設定裡列的，打錯字才不會多出一種
pub fn set_status(context: &Context, path: &Path, name: Option<&str>) -> Outcome {
    let path = checkout(path)?;
    if let Some(name) = name {
        let known = statuses(context, &path);
        if known.is_empty() {
            return Err(Problem::Refused(tr("List the statuses in the setting worktree.statuses first").to_owned()));
        }
        if !known.iter().any(|one| one == name) {
            let known = known.join(tr(", "));
            return Err(Problem::Refused(trf!("There is no status “{name}” (available: {known})", name, known)));
        }
    }
    context.workspace.update(|workspace| {
        match name {
            Some(name) => drop(workspace.statuses.insert(path, name.to_owned())),
            None => drop(workspace.statuses.remove(&path)),
        }
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::{mark, note, set_status, status, write};
    use crate::actions::Context;
    use crate::model::workspace::Note;

    #[test]
    fn a_note_is_one_line_and_belongs_to_the_checkout() {
        let root = tempfile::tempdir().unwrap();
        let context = Context::at(root.path());
        let (repo, outside) = (root.path().join("repo"), root.path().join("other"));
        for folder in [repo.join(".git"), repo.join("src"), outside.clone()] {
            fs::create_dir_all(folder).unwrap();
        }
        mark(&context, &repo, true).unwrap_err();
        // 從裡面的資料夾寫，也是記在整個 worktree 上
        write(&context, &repo.join("src"), " tests\n passed ", true).unwrap();
        assert_eq!(note(&context, &repo).unwrap(), Some(Note { text: "tests passed".to_owned(), unread: true }));
        mark(&context, &repo, false).unwrap();
        assert!(!note(&context, &repo).unwrap().unwrap().unread);
        write(&context, &repo, " ", true).unwrap();
        assert_eq!(note(&context, &repo).unwrap(), None);
        write(&context, &outside, "x", false).unwrap_err();
    }

    #[test]
    fn only_listed_statuses_can_be_used() {
        let root = tempfile::tempdir().unwrap();
        let context = Context::at(root.path());
        let repo = root.path().join("repo");
        fs::create_dir_all(repo.join(".git")).unwrap();
        let refused = set_status(&context, &repo, Some("merged")).unwrap_err().to_string();
        assert!(refused.contains("worktree.statuses"), "{refused}");

        let settings = context.local.config_file();
        fs::create_dir_all(settings.parent().unwrap()).unwrap();
        fs::write(settings, "[worktree]\nstatuses = [\"in review\", \"merged\"]\n").unwrap();
        let unknown = set_status(&context, &repo, Some("done")).unwrap_err().to_string();
        assert!(unknown.contains("in review, merged"), "{unknown}");
        set_status(&context, &repo, Some("merged")).unwrap();
        assert_eq!(status(&context, &repo).unwrap().as_deref(), Some("merged"));
        set_status(&context, &repo, None).unwrap();
        assert_eq!(status(&context, &repo).unwrap(), None);
    }
}
