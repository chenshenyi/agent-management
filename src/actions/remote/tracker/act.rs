//! 對一個 MR 做的事，寫成核可卡片的分類與內容。一定帶著是哪個 repo 的：頁面可能是別的 repo 的 MR，
//! 不能送到正在看的資料夾那一個。

use crate::model::approval::edit::Edit;
use crate::model::approval::kind::MergeWay;
use crate::model::approval::{Content, Verdict};
use am_forge::Forge;
use am_forge::address::Address;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Act {
    Comment {
        body: String,
    },
    /// `thread` 是哪一串（`am_forge::pull::talk::Talk::reply`），`about` 是那一串在說什麼，寫在卡片上
    Reply {
        thread: String,
        about: String,
        body: String,
    },
    /// `done` 是假的就是重新打開
    Resolve {
        thread: String,
        about: String,
        done: bool,
    },
    /// 改自己的一則；`before` 是開始改時的內容，網站上不一樣就不送
    Revise {
        note: String,
        before: String,
        body: String,
    },
    /// `body`、`before` 只有換內文時才有：新的與打開時的
    Edit {
        edit: Edit,
        body: String,
        before: String,
    },
    /// 看過的是 `commit` 那一版：之後又推了就不送
    Review {
        verdict: Verdict,
        body: String,
        commit: String,
    },
    Merge {
        commit: String,
        way: MergeWay,
        delete: bool,
    },
    /// 條件都符合之後由網站合併；沒寫的照 repo 的設定
    AutoMerge {
        commit: String,
        way: Option<MergeWay>,
        delete: Option<bool>,
    },
    CancelAutoMerge,
    /// 把目標分支的新 commit 併進來（GitLab 是 rebase）
    Update {
        commit: String,
    },
    Close {
        comment: String,
    },
    Reopen,
}

impl Act {
    /// 核可的分類（不含是哪一家）與內容；`title` 是 MR 的標題，寫在卡片上
    pub(super) fn card(self, address: &Address, title: &str) -> (&'static str, Content) {
        let github = address.forge == Forge::GitHub;
        let named = |for_github: &'static str, for_gitlab: &'static str| if github { for_github } else { for_gitlab };
        let on = Content {
            title: title.lines().next().unwrap_or_default().to_owned(),
            target: address.number.to_string(),
            repository: address.repository(),
            ..Content::default()
        };
        match self {
            Self::Comment { body } => (named("pr-comment", "mr-comment"), Content { body, ..on }),
            Self::Reply { thread, about, body } => ("reply", Content { comment: thread, title: about, body, ..on }),
            Self::Resolve { thread, about, done } => {
                (if done { "resolve" } else { "unresolve" }, Content { comment: thread, title: about, ..on })
            }
            Self::Revise { note, before, body } => ("edit-comment", Content { comment: note, before, body, ..on }),
            Self::Edit { edit, body, before } => {
                (named("pr-edit", "mr-edit"), Content { edit: Some(edit), body, before, ..on })
            }
            Self::Review { verdict, body, commit } => {
                ("submit-review", Content { verdict: Some(verdict), body, commit, ..on })
            }
            Self::Merge { commit, way, delete } => {
                ("merge", Content { commit, method: Some(way), delete_branch: Some(delete), ..on })
            }
            Self::AutoMerge { commit, way, delete } => {
                ("auto-merge", Content { commit, method: way, delete_branch: delete, ..on })
            }
            Self::CancelAutoMerge => ("auto-merge-off", on),
            Self::Update { commit } => ("update-branch", Content { commit, ..on }),
            Self::Close { comment } => (named("pr-close", "mr-close"), Content { body: comment, ..on }),
            Self::Reopen => (named("pr-reopen", "mr-reopen"), on),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Act;
    use crate::model::approval::Verdict;
    use crate::model::approval::edit::Edit;
    use crate::model::approval::kind::{self, MergeWay};
    use am_forge::Forge;
    use am_forge::address::Address;

    #[test]
    fn every_act_is_a_category_of_both_sites_and_names_its_repo() {
        let commit = || "a".repeat(40);
        let text = || "x".to_owned();
        let acts = [
            Act::Comment { body: text() },
            Act::Reply { thread: text(), about: text(), body: text() },
            Act::Resolve { thread: text(), about: text(), done: true },
            Act::Resolve { thread: text(), about: text(), done: false },
            Act::Revise { note: text(), before: text(), body: text() },
            Act::Edit { edit: Edit::default(), body: text(), before: text() },
            Act::Review { verdict: Verdict::Approve, body: text(), commit: commit() },
            Act::Merge { commit: commit(), way: MergeWay::Squash, delete: false },
            Act::AutoMerge { commit: commit(), way: None, delete: None },
            Act::CancelAutoMerge,
            Act::Update { commit: commit() },
            Act::Close { comment: text() },
            Act::Reopen,
        ];
        for (name, service) in [("github.com/o/r#7", Forge::GitHub), ("gitlab.com/g/r!7", Forge::GitLab)] {
            let address = Address::named(name).unwrap();
            for act in &acts {
                let (id, content) = act.clone().card(&address, "t");
                let whole = format!("{}:{id}", if service == Forge::GitHub { "github" } else { "gitlab" });
                assert!(kind::find(&whole).is_some() && kind::names_repository(&whole), "{whole}");
                assert_eq!(
                    (content.target.as_str(), content.repository.as_str()),
                    ("7", address.repository().as_str())
                );
            }
        }
    }
}
