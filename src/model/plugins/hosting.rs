// 目錄裡跟代管 repo 的網站有關的 plugin：連線的兩家、各自的分頁與 MR review；`catalog.rs` 用 `include!` 併進去（單檔太長）。

const GITHUB: Plugin = plugin(
    "github",
    fixed("GitHub"),
    msg(
        "Connects repos on GitHub with your signed-in gh: MRs on sidebar cards, and what the MR, issue, pipeline and milestone tabs show",
    ),
    &[msg("Left sidebar"), fixed("git"), msg("Network")],
    &[
        "crates/features/forge/src/github.rs",
        "crates/features/forge/src/board/github.rs",
    ],
);

const GITLAB: Plugin = plugin(
    "gitlab",
    fixed("GitLab"),
    msg(
        "Connects repos on GitLab with your signed-in glab: MRs on sidebar cards, and what the MR, issue, pipeline and milestone tabs show",
    ),
    &[msg("Left sidebar"), fixed("git"), msg("Network")],
    &[
        "crates/features/forge/src/gitlab.rs",
        "crates/features/forge/src/board/gitlab/mod.rs",
        "crates/features/forge/src/board/gitlab/opinions.rs",
    ],
);

const MR: Plugin = plugin(
    "mr",
    msg("Merge requests"),
    msg("The MR of the current branch with its checks and comments, the MRs that need you, and the other open ones, on GitHub or GitLab"),
    &[msg("Right sidebar"), fixed("git"), msg("Network")],
    &[
        "src/gui/addons/tabs/forge/mr/mod.rs",
        "src/gui/addons/tabs/forge/mr/rows.rs",
        "src/gui/addons/tabs/forge/mr/facts.rs",
        "src/gui/addons/tabs/forge/mr/links.rs",
        "src/gui/addons/tabs/forge/mr/listing.rs",
        "src/gui/addons/tabs/forge/mr/watching.rs",
        "src/gui/addons/tabs/forge/mr/desk/mod.rs",
        "src/gui/addons/tabs/forge/mr/desk/panel.rs",
        "src/gui/addons/tabs/forge/mr/page/mod.rs",
        "src/gui/addons/tabs/forge/mr/page/new.rs",
        "src/gui/addons/tabs/forge/mr/page/side.rs",
        "src/gui/addons/tabs/forge/mr/page/talks.rs",
        "src/gui/addons/tabs/forge/mr/acting/mod.rs",
        "src/gui/addons/tabs/forge/mr/acting/tests.rs",
        "src/actions/remote/apply.rs",
        "src/actions/remote/tracker/act.rs",
        "src/cli/work/forge/request.rs",
    ],
);

const ISSUE: Plugin = plugin(
    "issue",
    msg("Issues"),
    msg("Issues of the repo, on GitHub or GitLab: read, comment, label, assign, close, reopen, open new ones and hand them to an agent"),
    &[msg("Right sidebar"), fixed("git"), msg("Network")],
    &["src/cli/work/forge/issue.rs", "src/gui/addons/tabs/forge/issue/mod.rs",
        "src/gui/addons/tabs/forge/issue/view.rs",
        "src/gui/addons/tabs/forge/issue/edit.rs",
        "src/gui/addons/tabs/forge/issue/page/mod.rs",
        "crates/features/forge/src/tracker/issue.rs"],
);

const PIPELINE: Plugin = plugin(
    "pipeline",
    msg("Pipelines"),
    msg("Pipelines on GitLab and workflow runs on GitHub: their jobs and logs, rerun and cancel"),
    &[msg("Right sidebar"), fixed("git"), msg("Network")],
    &[
        "src/cli/work/forge/pipeline.rs",
        "src/gui/addons/tabs/forge/pipeline/mod.rs",
        "src/gui/addons/tabs/forge/pipeline/rows.rs",
        "src/gui/inspector/viewer/log.rs",
        "src/actions/remote/pipeline.rs",
        "src/actions/approval/send/run.rs",
        "crates/features/forge/src/runs/mod.rs",
        "crates/features/forge/src/runs/github.rs",
        "crates/features/forge/src/runs/gitlab.rs",
        "crates/features/forge/src/runs/log.rs",
    ],
);

const MILESTONE: Plugin = plugin(
    "milestone",
    msg("Milestones"),
    msg("Milestones of the repo with their due dates and progress, on GitHub or GitLab; create, close and reopen them"),
    &[msg("Right sidebar"), fixed("git"), msg("Network")],
    &["src/cli/work/forge/milestone.rs", "src/gui/addons/tabs/forge/milestone.rs",
        "crates/features/forge/src/tracker/milestone.rs"],
);

const RELEASE: Plugin = plugin(
    "release",
    msg("Releases"),
    msg("Releases of the repo with their notes and files, on GitHub or GitLab; write a new one, change one or add files to it"),
    &[msg("Right sidebar"), msg("Main area"), fixed("git"), msg("Network")],
    &[
        "src/cli/work/forge/release.rs",
        "src/gui/addons/tabs/forge/release/mod.rs",
        "src/gui/addons/tabs/forge/release/page/mod.rs",
        "src/gui/addons/tabs/forge/release/page/one.rs",
        "src/actions/remote/release.rs",
        "src/actions/remote/tracker/release.rs",
        "crates/features/forge/src/tracker/release.rs",
    ],
);

const INBOX: Plugin = plugin(
    "inbox",
    msg("Inbox"),
    msg(
        "Unread notifications on GitHub and pending to-dos on GitLab, of every repo on the sites your imported repos use: open them here and mark them as read",
    ),
    &[msg("Right sidebar"), msg("Network")],
    &[
        "crates/features/forge/src/inbox/mod.rs",
        "crates/features/forge/src/inbox/github.rs",
        "crates/features/forge/src/inbox/gitlab.rs",
        "src/actions/remote/inbox.rs",
        "src/cli/work/forge/inbox.rs",
        "src/gui/addons/tabs/forge/inbox/mod.rs",
        "src/gui/addons/tabs/forge/inbox/rows.rs",
    ],
);

const TAG: Plugin = plugin(
    "tag",
    msg("Tags"),
    msg("Tags of the git repo"),
    &[msg("Right sidebar"), fixed("git")],
    &["src/actions/remote/tag.rs",
        "src/cli/work/forge/tag.rs", "src/gui/addons/tabs/forge/tag.rs", "crates/features/git/src/tags.rs"],
);

const REVIEW: Plugin = Plugin {
    requires: &["folder-tree"],
    ..plugin(
        "review",
        msg("MR review"),
        msg(
            "Open any MR on GitHub or GitLab in the Changes tab without switching branches: read the diff, tick files off, comment on lines and submit everything as one review",
        ),
        &[msg("Right sidebar"), fixed("git"), msg("Network")],
        &[
            "crates/features/git/src/request.rs",
            "src/model/review.rs",
            "src/actions/remote/request.rs",
            "src/actions/remote/requested.rs",
            "src/actions/remote/review.rs",
            "src/cli/work/forge/review.rs",
            "src/gui/addons/tabs/changes/request.rs",
            "src/actions/remark/note.rs",
        ],
)
};
