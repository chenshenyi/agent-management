//! 核可項目的分類：兩層，先是送到哪裡，再是做什麼。視窗的篩選、命令列與檢查都從這份清單來。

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
    Project,
    IssueType,
    Status,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Kind {
    /// 存檔與命令列用的名稱
    pub id: &'static str,
    pub label: &'static str,
    pub needs: &'static [Need],
    /// 難以收回，核可時再問一次
    pub grave: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Service {
    pub id: &'static str,
    pub label: &'static str,
    pub kinds: &'static [Kind],
}

const fn kind(id: &'static str, label: &'static str, needs: &'static [Need]) -> Kind {
    Kind { id, label, needs, grave: false }
}

const fn grave(id: &'static str, label: &'static str, needs: &'static [Need]) -> Kind {
    Kind { id, label, needs, grave: true }
}

pub const SERVICES: [Service; 6] = [
    Service {
        id: "github",
        label: "GitHub",
        kinds: &[
            kind("pr", "開 PR", &[Need::Title, Need::Branch]),
            kind("pr-comment", "PR 留言", &[Need::Target, Need::Body]),
            kind("review", "Review 留言", &[Need::Target, Need::Body]),
            kind("approve", "核准 PR", &[Need::Target]),
            kind("request-changes", "要求修改", &[Need::Target, Need::Body]),
            grave("merge", "合併 PR", &[Need::Target, Need::Commit]),
            grave("pr-close", "關閉 PR", &[Need::Target]),
            kind("issue", "開 issue", &[Need::Title, Need::Body]),
            kind("issue-comment", "issue 留言", &[Need::Target, Need::Body]),
            kind("issue-close", "關閉 issue", &[Need::Target]),
            grave("release", "發 release", &[Need::Title, Need::Tag, Need::Body]),
        ],
    },
    Service {
        id: "gitlab",
        label: "GitLab",
        kinds: &[
            kind("mr", "開 MR", &[Need::Title, Need::Branch]),
            kind("mr-comment", "MR 留言", &[Need::Target, Need::Body]),
            kind("approve", "核准 MR", &[Need::Target]),
            grave("merge", "合併 MR", &[Need::Target, Need::Commit]),
            grave("mr-close", "關閉 MR", &[Need::Target]),
            kind("issue", "開 issue", &[Need::Title, Need::Body]),
            kind("issue-comment", "issue 留言", &[Need::Target, Need::Body]),
            kind("issue-close", "關閉 issue", &[Need::Target]),
        ],
    },
    Service {
        id: "jira",
        label: "Jira",
        kinds: &[
            kind("issue", "開單", &[Need::Title, Need::Project, Need::IssueType]),
            kind("comment", "留言", &[Need::Target, Need::Body]),
            kind("transition", "改狀態", &[Need::Target, Need::Status]),
        ],
    },
    Service { id: "git", label: "Git", kinds: &[kind("push", "推送分支", &[Need::Branch])] },
    Service {
        id: "acceptance",
        label: "驗收",
        kinds: &[
            kind("android", "Android", &[Need::Title, Need::Body]),
            kind("ios", "iOS", &[Need::Title, Need::Body]),
            kind("web", "Web", &[Need::Title, Need::Body]),
            kind("desktop", "桌面", &[Need::Title, Need::Body]),
            kind("other", "其他", &[Need::Title, Need::Body]),
        ],
    },
    Service {
        id: "proposal",
        label: "提案",
        kinds: &[
            kind("feature", "新功能", &[Need::Title, Need::Body]),
            kind("improvement", "改善", &[Need::Title, Need::Body]),
            kind("plan", "計畫", &[Need::Title, Need::Body]),
        ],
    },
];

/// `github:pr` 這樣的全名
pub fn find(name: &str) -> Option<(&'static Service, &'static Kind)> {
    let (service, kind) = name.split_once(':')?;
    let service = SERVICES.iter().find(|one| one.id == service)?;
    Some((service, service.kinds.iter().find(|one| one.id == kind)?))
}
