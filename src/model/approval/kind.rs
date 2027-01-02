//! 核可項目的分類：先是送到哪裡，再是做什麼；項目多的服務中間再分一組（PR、issue）。視窗的篩選、命令列與檢查都從這份清單來。

use clap::ValueEnum;
use serde::{Deserialize, Serialize};

use super::reply::{CHECKLIST, QUESTION};
use am_core::locale::{Msg, fixed, msg, tr};
use am_forge::Forge;

/// 合併 MR 的方式。GitLab 只分要不要 squash，其餘照專案的設定
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ValueEnum)]
#[serde(rename_all = "lowercase")]
pub enum MergeWay {
    /// A merge commit (on GitLab: the way the project is set up)
    Merge,
    Squash,
    /// GitHub only
    Rebase,
}

impl MergeWay {
    /// 存檔與命令列用的名稱
    pub const fn name(self) -> &'static str {
        match self {
            Self::Merge => "merge",
            Self::Squash => "squash",
            Self::Rebase => "rebase",
        }
    }

    /// 卡片與確認框上寫的
    pub fn label(self) -> &'static str {
        match self {
            Self::Merge => tr("merge commit"),
            Self::Squash => tr("squash"),
            Self::Rebase => tr("rebase"),
        }
    }
}

/// 除了標題與內容之外的欄位
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Need {
    Title,
    Body,
    /// 哪一個 MR 或 issue（號碼），Jira 是單號
    Target,
    /// 送出的分支與它現在的 commit（省略時用目前的）
    Branch,
    /// 只在 MR 還停在這個 commit 時才做
    Commit,
    /// release 的 tag
    Tag,
    /// 已經有的 release：只看標籤的名稱，跟本機的 commit 無關
    Release,
    /// 要上傳的檔案
    Files,
    Project,
    IssueType,
    Status,
    /// 一份 review 的結論
    Verdict,
    /// 網站上哪一則留言，與開始編輯時它的內容
    Comment,
    /// 對 issue 或 MR 改什麼
    Edit,
    /// MR 上的哪一串留言
    Thread,
    /// 哪個快速指令的排程，與提出時的內容
    Quick,
    /// 在裝置上怎麼打開，一行
    HowToOpen,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Kind {
    /// 存檔與命令列用的名稱
    pub id: &'static str,
    pub label: Msg,
    pub needs: &'static [Need],
    /// 難以收回，核可時再問一次
    pub grave: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Group {
    /// 不分組的服務只有一組，`id` 是空的
    pub id: &'static str,
    pub label: Msg,
    pub kinds: &'static [Kind],
}

#[derive(Debug, PartialEq, Eq)]
pub struct Service {
    pub id: &'static str,
    pub label: Msg,
    pub groups: &'static [Group],
}

impl Service {
    pub fn kinds(&self) -> impl Iterator<Item = (&'static Group, &'static Kind)> + use<> {
        self.groups.iter().flat_map(|group| group.kinds.iter().map(move |kind| (group, kind)))
    }
}

const fn kind(id: &'static str, label: Msg, needs: &'static [Need]) -> Kind {
    Kind { id, label, needs, grave: false }
}

const fn grave(id: &'static str, label: Msg, needs: &'static [Need]) -> Kind {
    Kind { id, label, needs, grave: true }
}

const fn group(id: &'static str, label: &'static str, kinds: &'static [Kind]) -> Group {
    Group { id, label: fixed(label), kinds }
}

/// 兩家的里程碑一樣；關閉與重開的標題是那個里程碑的名稱，卡片上看得出是哪一個
const MILESTONES: &[Kind] = &[
    kind("milestone", msg("New milestone"), &[Need::Title]),
    kind("milestone-close", msg("Close milestone"), &[Need::Title, Need::Target]),
    kind("milestone-reopen", msg("Reopen milestone"), &[Need::Title, Need::Target]),
];

/// 兩家一樣；目標是標籤的名稱
const RELEASE: Kind = grave("release", msg("Publish release"), &[Need::Title, Need::Tag, Need::Body]);
const RELEASE_EDIT: Kind = kind("release-edit", msg("Edit release"), &[Need::Release, Need::Edit]);
const RELEASE_DELETE: Kind = grave("release-delete", msg("Delete release"), &[Need::Release]);
/// 公開的 repo 上，傳出去就可能有人下載了
const RELEASE_UPLOAD: Kind = grave("release-upload", msg("Upload files to a release"), &[Need::Release, Need::Files]);
/// 只有 GitHub 有草稿
const RELEASE_PUBLISH: Kind = grave("release-publish", msg("Publish the draft release"), &[Need::Release, Need::Body]);

pub static SERVICES: [Service; 8] = [
    Service {
        id: "question",
        label: msg("Question"),
        groups: &[group(
            "",
            "",
            &[kind("ask", msg("Question"), &[Need::Title]), kind("checklist", msg("Checklist"), &[Need::Title])],
        )],
    },
    Service {
        id: "github",
        label: fixed("GitHub"),
        groups: &[
            group(
                "pr",
                "PR",
                &[
                    kind("pr", msg("Open PR"), &[Need::Title, Need::Branch]),
                    kind("pr-comment", msg("PR comment"), &[Need::Target, Need::Body]),
                    kind("review", msg("Review comment"), &[Need::Target, Need::Body]),
                    kind("submit-review", msg("Submit review"), &[Need::Target, Need::Commit, Need::Verdict]),
                    kind("edit-comment", msg("Edit comment"), &[Need::Target, Need::Comment, Need::Body]),
                    kind("reply", msg("Reply to a comment"), &[Need::Target, Need::Thread, Need::Body]),
                    kind("resolve", msg("Resolve conversation"), &[Need::Target, Need::Thread]),
                    kind("unresolve", msg("Reopen conversation"), &[Need::Target, Need::Thread]),
                    kind("approve", msg("Approve PR"), &[Need::Target]),
                    kind("request-changes", msg("Request changes"), &[Need::Target, Need::Body]),
                    grave("merge", msg("Merge PR"), &[Need::Target, Need::Commit]),
                    grave("auto-merge", msg("Merge PR when ready"), &[Need::Target, Need::Commit]),
                    kind("auto-merge-off", msg("Cancel auto-merge"), &[Need::Target]),
                    kind("pr-edit", msg("Edit PR"), &[Need::Target, Need::Edit]),
                    kind("update-branch", msg("Update the branch"), &[Need::Target, Need::Commit]),
                    grave("pr-close", msg("Close PR"), &[Need::Target]),
                    kind("pr-reopen", msg("Reopen PR"), &[Need::Target]),
                ],
            ),
            group(
                "issue",
                "Issue",
                &[
                    kind("issue", msg("Open issue"), &[Need::Title, Need::Body]),
                    kind("issue-comment", msg("Issue comment"), &[Need::Target, Need::Body]),
                    kind("issue-comment-edit", msg("Edit issue comment"), &[Need::Target, Need::Comment, Need::Body]),
                    kind("issue-edit", msg("Edit issue"), &[Need::Target, Need::Edit]),
                    kind("issue-close", msg("Close issue"), &[Need::Target]),
                    kind("issue-reopen", msg("Reopen issue"), &[Need::Target]),
                ],
            ),
            group("milestone", "Milestone", MILESTONES),
            group(
                "run",
                "Pipeline",
                &[
                    kind("run-rerun", msg("Rerun pipeline"), &[Need::Target]),
                    kind("run-rerun-failed", msg("Rerun failed jobs"), &[Need::Target]),
                    kind("job-rerun", msg("Rerun job"), &[Need::Target]),
                    kind("run-cancel", msg("Cancel pipeline"), &[Need::Target]),
                ],
            ),
            group("release", "Release", &[RELEASE, RELEASE_EDIT, RELEASE_PUBLISH, RELEASE_UPLOAD, RELEASE_DELETE]),
        ],
    },
    Service {
        id: "gitlab",
        label: fixed("GitLab"),
        groups: &[
            group(
                "mr",
                "MR",
                &[
                    kind("mr", msg("Open MR"), &[Need::Title, Need::Branch]),
                    kind("mr-comment", msg("MR comment"), &[Need::Target, Need::Body]),
                    kind("submit-review", msg("Submit review"), &[Need::Target, Need::Commit, Need::Verdict]),
                    kind("edit-comment", msg("Edit comment"), &[Need::Target, Need::Comment, Need::Body]),
                    kind("reply", msg("Reply to a comment"), &[Need::Target, Need::Thread, Need::Body]),
                    kind("resolve", msg("Resolve conversation"), &[Need::Target, Need::Thread]),
                    kind("unresolve", msg("Reopen conversation"), &[Need::Target, Need::Thread]),
                    kind("approve", msg("Approve MR"), &[Need::Target]),
                    grave("merge", msg("Merge MR"), &[Need::Target, Need::Commit]),
                    grave("auto-merge", msg("Merge MR when ready"), &[Need::Target, Need::Commit]),
                    kind("auto-merge-off", msg("Cancel auto-merge"), &[Need::Target]),
                    kind("mr-edit", msg("Edit MR"), &[Need::Target, Need::Edit]),
                    kind("update-branch", msg("Rebase the branch"), &[Need::Target, Need::Commit]),
                    grave("mr-close", msg("Close MR"), &[Need::Target]),
                    kind("mr-reopen", msg("Reopen MR"), &[Need::Target]),
                ],
            ),
            group(
                "issue",
                "Issue",
                &[
                    kind("issue", msg("Open issue"), &[Need::Title, Need::Body]),
                    kind("issue-comment", msg("Issue comment"), &[Need::Target, Need::Body]),
                    kind("issue-comment-edit", msg("Edit issue comment"), &[Need::Target, Need::Comment, Need::Body]),
                    kind("issue-edit", msg("Edit issue"), &[Need::Target, Need::Edit]),
                    kind("issue-close", msg("Close issue"), &[Need::Target]),
                    kind("issue-reopen", msg("Reopen issue"), &[Need::Target]),
                ],
            ),
            group("milestone", "Milestone", MILESTONES),
            group(
                "run",
                "Pipeline",
                &[
                    kind("run-retry", msg("Rerun failed jobs"), &[Need::Target]),
                    kind("job-retry", msg("Rerun job"), &[Need::Target]),
                    // 手動的工作常常是部署
                    grave("job-play", msg("Start manual job"), &[Need::Target]),
                    kind("run-cancel", msg("Cancel pipeline"), &[Need::Target]),
                ],
            ),
            group("release", "Release", &[RELEASE, RELEASE_EDIT, RELEASE_UPLOAD, RELEASE_DELETE]),
        ],
    },
    Service {
        id: "jira",
        label: fixed("Jira"),
        groups: &[group(
            "",
            "",
            &[
                kind("issue", msg("Create issue"), &[Need::Title, Need::Project, Need::IssueType]),
                kind("comment", msg("Comment"), &[Need::Target, Need::Body]),
                kind("transition", msg("Change status"), &[Need::Target, Need::Status]),
            ],
        )],
    },
    Service {
        id: "git",
        label: fixed("Git"),
        groups: &[group("", "", &[kind("push", msg("Push branch"), &[Need::Branch])])],
    },
    Service {
        id: "schedule",
        label: msg("Schedule"),
        groups: &[group("", "", &[kind("launch", msg("Run while the window is closed"), &[Need::Quick])])],
    },
    Service {
        id: "acceptance",
        label: msg("Acceptance"),
        groups: &[group(
            "",
            "",
            &[
                kind("android", fixed("Android"), &[Need::Title, Need::Body]),
                kind("ios", fixed("iOS"), &[Need::Title, Need::Body]),
                kind("web", fixed("Web"), &[Need::Title, Need::Body]),
                kind("desktop", msg("Desktop"), &[Need::Title, Need::Body]),
                kind("real-device", msg("Real device"), &[Need::Title, Need::Body, Need::HowToOpen]),
                kind("other", msg("Other"), &[Need::Title, Need::Body]),
            ],
        )],
    },
    Service {
        id: "proposal",
        label: msg("Proposal"),
        groups: &[group(
            "",
            "",
            &[
                kind("feature", msg("New feature"), &[Need::Title, Need::Body]),
                kind("improvement", msg("Improvement"), &[Need::Title, Need::Body]),
                kind("plan", msg("Plan"), &[Need::Title, Need::Body]),
            ],
        )],
    },
];

/// `github:pr` 這樣的全名
pub fn find(name: &str) -> Option<(&'static Service, &'static Kind)> {
    place(name).map(|(service, _, kind)| (service, kind))
}

/// 會合併 MR 的：現在就合併，或條件都符合之後由網站合併
pub fn merges(name: &str) -> bool {
    name.ends_with(":merge") || merges_later(name)
}

/// 條件都符合之後由網站合併
pub fn merges_later(name: &str) -> bool {
    name.ends_with(":auto-merge")
}

/// 是不是動 pipeline 的（重跑、取消、啟動）：代號是 pipeline 或工作的，送法也不同
pub fn is_pipeline(name: &str) -> bool {
    place(name).is_some_and(|(_, group, _)| group.id == "run")
}

/// 改、刪已經有的 release，或上傳檔案給它
pub fn changes_release(name: &str) -> bool {
    place(name).is_some_and(|(_, _, kind)| kind.needs.contains(&Need::Release))
}

/// MR 與 issue 的：能指定是哪個 repo 的，不一定是資料夾的那一個
pub fn names_repository(name: &str) -> bool {
    place(name).is_some_and(|(_, group, _)| ["pr", "mr", "issue"].contains(&group.id))
}

/// 送到哪一家；不是送到 GitHub 或 GitLab 的是 `None`
pub fn forge(name: &str) -> Option<Forge> {
    match name.split_once(':')?.0 {
        "github" => Some(Forge::GitHub),
        "gitlab" => Some(Forge::GitLab),
        _ => None,
    }
}

/// 只有一種的服務可以只寫服務的名稱；提問與檢查清單也各有短的寫法
pub fn full_name(name: &str) -> String {
    match name {
        "question" => return QUESTION.to_owned(),
        "checklist" => return CHECKLIST.to_owned(),
        _ => {}
    }
    let service = SERVICES.iter().find(|one| one.id == name);
    match service.map(|one| one.kinds().map(|(_, kind)| kind.id).collect::<Vec<_>>()).as_deref() {
        Some([only]) => format!("{name}:{only}"),
        _ => name.to_owned(),
    }
}

/// 全名在哪個服務的哪一組
pub fn place(name: &str) -> Option<(&'static Service, &'static Group, &'static Kind)> {
    let (service, wanted) = name.split_once(':')?;
    let service = SERVICES.iter().find(|one| one.id == service)?;
    let (group, kind) = service.kinds().find(|(_, one)| one.id == wanted)?;
    Some((service, group, kind))
}

/// 篩選用的名稱有沒有包含這個分類：服務 `github`、組 `github/pr` 或全名 `github:pr`
pub fn covers(wanted: &str, name: &str) -> bool {
    if wanted == name {
        return true;
    }
    let service = name.split_once(':').map_or(name, |(service, _)| service);
    match wanted.split_once('/') {
        None => wanted == service,
        Some((of, wanted)) => of == service && place(name).is_some_and(|(_, group, _)| group.id == wanted),
    }
}
