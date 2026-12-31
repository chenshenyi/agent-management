// 目錄裡右側欄分頁與快速跳轉的 plugin；`catalog.rs` 用 `include!` 併進去（單檔太長）。

const SEARCH: Plugin = plugin(
    "search",
    msg("Search and replace"),
    msg("Search file contents in the folder, and replace after a preview"),
    &[msg("Right sidebar"), msg("Files")],
    &[
        "crates/features/explorer/src/search.rs",
        "crates/features/explorer/src/replace.rs",
        "crates/features/explorer/src/template.rs",
        "crates/features/explorer/src/results.rs",
        "src/gui/addons/tabs/search/mod.rs",
        "src/gui/addons/tabs/search/view.rs",
    ],
);

const GIT: Plugin = plugin(
    "git",
    fixed("Git"),
    msg("Changes, staging, commits, push, pull, branches, stashes and history"),
    &[msg("Right sidebar"), fixed("git")],
    &[
        "crates/features/git/src/branches/compare.rs",
        "crates/features/git/src/branches/mod.rs",
        "crates/features/git/src/branches/restack.rs",
        "crates/features/git/src/changes/hunks/mod.rs",
        "crates/features/git/src/changes/mod.rs",
        "crates/features/git/src/history.rs",
        "crates/features/git/src/rewrite.rs",
        "crates/features/git/src/stash.rs",
        "crates/features/git/src/sync.rs",
        "crates/features/explorer/src/git/changes.rs",
        "crates/features/explorer/src/git/graph.rs",
        "crates/features/explorer/src/git/history.rs",
        "crates/features/explorer/src/git/staging.rs",
        "src/actions/remote/mod.rs",
        "src/actions/worktree/compare.rs",
        "src/actions/worktree/discard.rs",
        "src/actions/worktree/hunks/mod.rs",
        "src/actions/worktree/repository.rs",
        "src/actions/worktree/restack/mod.rs",
        "src/cli/work/git/compare.rs",
        "src/cli/work/git/local.rs",
        "src/cli/work/git/mod.rs",
        "src/cli/work/git/restack.rs",
        "src/gui/addons/tabs/git/buttons.rs",
        "src/gui/addons/tabs/git/compare.rs",
        "src/gui/addons/tabs/git/history.rs",
        "src/gui/addons/tabs/git/manage.rs",
        "src/gui/addons/tabs/git/mod.rs",
        "src/gui/addons/tabs/git/rows.rs",
        "src/gui/addons/tabs/git/shares.rs",
        "ui/pages/inspector/graph.slint",
    ],
);

const BLAME: Plugin = plugin(
    "blame",
    msg("Line blame and file history"),
    msg("Show who last changed each line of a file, and the commits that touched one file"),
    &[msg("Main area"), fixed("git")],
    &[
        "crates/features/explorer/src/git/blame.rs",
        "src/actions/worktree/blame.rs",
        "src/cli/work/git/blame.rs",
        "src/gui/addons/tabs/history/mod.rs",
        "src/gui/inspector/viewer/blame/mod.rs",
        "ui/pages/viewer/blame.slint",
    ],
);

const AI_COMMIT: Plugin = plugin(
    "ai-commit",
    fixed("AI commit message"),
    msg("Write commit messages from the diff with claude"),
    &[fixed("git"), fixed("claude")],
    &["crates/features/explorer/src/git/prompt.rs"],
);

const SNAPSHOTS: Plugin = plugin(
    "snapshots",
    msg("Change snapshots"),
    msg("Save a snapshot before each message to see what every round changed and to put the files back"),
    &[msg("Right sidebar"), fixed("git")],
    &[
        "crates/features/git/src/snapshot.rs",
        "crates/features/git/src/restore.rs",
        "src/actions/snapshot.rs",
        "src/actions/conversation/restore.rs",
        "src/gui/addons/tabs/changes/turns.rs",
    ],
);

const TODO: Plugin = plugin(
    "todo",
    msg("To-do"),
    msg("A nested to-do list for each folder; agents can add to it too"),
    &[msg("Right sidebar"), msg("Planning")],
    &[
        "crates/features/todo/src/lib.rs",
        "crates/features/todo/src/wait.rs",
        "src/actions/todo.rs",
        "src/cli/work/todo.rs",
        "src/gui/addons/tabs/todo/mod.rs",
        "src/gui/addons/tabs/todo/rows.rs",
    ],
);

const QUICK: Plugin = plugin(
    "quick",
    msg("Quick commands"),
    msg("Saved terminal commands, background commands and agent prompts; run them with a click or on a schedule"),
    &[msg("Right sidebar"), msg("Automation"), fixed("claude")],
    &[
        "src/model/quick/mod.rs",
        "src/model/quick/cron.rs",
        "src/model/quick/schedule.rs",
        "src/actions/quick/mod.rs",
        "src/actions/quick/due.rs",
        "src/actions/quick/launch.rs",
        "src/cli/work/quick.rs",
        "src/gui/addons/tabs/quick/mod.rs",
        "src/gui/addons/tabs/quick/form.rs",
        "src/gui/addons/tabs/quick/rows.rs",
    ],
);

const HEAVY: Plugin = plugin(
    "heavy",
    msg("Command queue"),
    msg(
        "Heavy commands (builds, whole test suites) wait in line instead of all running at once, so the CPU and memory are not overloaded; agents queue theirs too",
    ),
    &[msg("Right sidebar"), msg("Automation"), fixed("claude"), msg("System")],
    &[
        "src/cli/app/heavy.rs",
        "src/gui/addons/tabs/heavy.rs",
    ],
);

const APPROVAL: Plugin = plugin(
    "approval",
    msg("Approvals"),
    msg(
        "What agents want to send out (pushes, MRs, comments, merges, Jira…) is listed as cards first, and this app sends it only after you approve; also for proposals",
    ),
    &[msg("Right sidebar"), msg("Left sidebar"), fixed("claude"), msg("Network")],
    &[
        "src/model/approval/mod.rs",
        "src/model/approval/kind.rs",
        "src/model/approval/reply.rs",
        "src/model/approval/part.rs",
        "src/actions/approval/mod.rs",
        "src/actions/approval/check.rs",
        "src/actions/approval/parts.rs",
        "src/actions/approval/reply.rs",
        "src/actions/approval/send/mod.rs",
        "src/actions/approval/send/gate.rs",
        "src/actions/approval/send/gitlab.rs",
        "src/actions/approval/send/comment.rs",
        "src/cli/work/approval/mod.rs",
        "src/cli/work/approval/given.rs",
        "src/gui/addons/tabs/approval/mod.rs",
        "src/gui/addons/tabs/approval/card.rs",
        "src/gui/addons/tabs/approval/parts.rs",
        "src/gui/addons/tabs/approval/filter.rs",
        "src/gui/addons/tabs/approval/ready.rs",
        "src/gui/main/monitors/approval.rs",
        "ui/pages/inspector/card.slint",
    ],
);

const ACCEPTANCE: Plugin = Plugin {
    requires: &["approval"],
    ..plugin(
        "acceptance",
        msg("Acceptance"),
        msg("Agents ask you to test something, also on a real device, with screenshots on the card; you mark it passed or send it back"),
        &[msg("Right sidebar"), fixed("claude")],
        &["src/actions/approval/acceptance.rs", "src/actions/approval/run.rs"],
    )
};

const GITHUB: Plugin = plugin(
    "github",
    fixed("GitHub"),
    msg(
        "Look up pull requests and issues with your signed-in gh: MRs on sidebar cards and the GitHub tab in the right sidebar",
    ),
    &[msg("Left sidebar"), msg("Right sidebar"), fixed("git"), msg("Network")],
    &[
        "crates/features/forge/src/github.rs",
        "crates/features/forge/src/board/github.rs",
    ],
);

const GITLAB: Plugin = plugin(
    "gitlab",
    fixed("GitLab"),
    msg(
        "Look up merge requests and issues with your signed-in glab: MRs on sidebar cards and the GitLab tab in the right sidebar",
    ),
    &[msg("Left sidebar"), msg("Right sidebar"), fixed("git"), msg("Network")],
    &[
        "crates/features/forge/src/gitlab.rs",
        "crates/features/forge/src/board/gitlab/mod.rs",
        "crates/features/forge/src/board/gitlab/opinions.rs",
    ],
);

const JUMP: Plugin = plugin(
    "jump",
    msg("Quick jump"),
    msg("Cmd+K finds a folder, repo, worktree or session; Cmd+P finds a file in the selected folder"),
    &[msg("Main area")],
    &["src/actions/jump.rs", "src/cli/work/jump.rs", "src/gui/dialogs/jump.rs", "ui/dialogs/jump.slint"],
);

const CHATS: Plugin = plugin(
    "chats",
    msg("Conversation search"),
    msg("Shift+Cmd+F searches what you and the agent said in all Claude Code conversations on this computer and goes to that turn"),
    &[fixed("claude"), msg("Main area")],
    &["crates/features/chat/src/search.rs", "src/actions/session/search.rs"],
);

const COMMENTS: Plugin = plugin(
    "comments",
    msg("Line comments"),
    msg(
        "Click a line number in a file or diff to comment on it, then send all comments to the agent at once or as review comments",
    ),
    &[msg("Main area"), fixed("git"), fixed("claude")],
    &[
        "src/model/remark.rs",
        "src/actions/remark/mod.rs",
        "src/actions/remark/submit.rs",
        "src/cli/work/remark.rs",
        "src/gui/inspector/viewer/comments/mod.rs",
        "src/gui/inspector/viewer/comments/rows.rs",
        "ui/pages/viewer/comments.slint",
    ],
);

const REVIEW: Plugin = plugin(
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
);

const AI_REVIEW: Plugin = Plugin {
    requires: &["comments"],
    ..plugin(
        "ai-review",
        fixed("AI review"),
        msg(
            "Let claude look for bugs, security problems or things to tidy up in your changes or the MR; keep what you agree with and send it on",
        ),
        &[msg("Right sidebar"), fixed("git"), fixed("claude")],
        &[
            "src/actions/remark/ai/mod.rs",
            "src/actions/remark/ai/prompt.rs",
            "src/actions/remark/ai/scope.rs",
            "src/gui/addons/tabs/review.rs",
        ],
    )
};

const CLEANUP: Plugin = plugin(
    "cleanup",
    msg("Cleanup"),
    msg(
        "Find what development tools left behind: build results git ignores in your repos, and caches in the user folder. See how big they are and move the ones you pick to the Trash",
    ),
    &[msg("Right sidebar"), msg("Files")],
    &[
        "crates/features/clean/src/home.rs",
        "crates/features/clean/src/lib.rs",
        "crates/features/clean/src/measure.rs",
        "crates/features/clean/src/project.rs",
        "crates/features/git/src/ignored.rs",
        "src/actions/cleanup.rs",
        "src/cli/work/cleanup.rs",
        "src/gui/addons/tabs/cleanup/mod.rs",
        "src/gui/addons/tabs/cleanup/view.rs",
    ],
);

const BOOKMARKS: Plugin = plugin(
    "bookmarks",
    msg("Bookmarks"),
    msg(
        "Web pages saved for each folder; folders inside it see them too. Opens them in the built-in web page, or in your browser when that extension is removed",
    ),
    &[msg("Right sidebar"), msg("Web")],
    &["src/model/web/bookmark.rs", "src/actions/web/bookmarks.rs", "src/gui/addons/tabs/bookmarks.rs"],
);

const MEMORY: Plugin = plugin(
    "memory",
    msg("CLAUDE.md and memory"),
    msg("See and edit the instruction files agents read in a folder and what Claude Code remembered, and have an agent write a CLAUDE.md"),
    &[msg("Right sidebar"), fixed("claude")],
    &["src/actions/claude/memory.rs", "src/gui/addons/tabs/memory.rs", "src/cli/memory.rs"],
);

const WEBVIEW: Plugin = plugin(
    "webview",
    msg("Web page"),
    msg("Look at web pages in the middle of the window, such as the site you are working on"),
    &[msg("Main area"), msg("Web"), msg("Network")],
    &[
        "crates/webview/src/delegate.rs",
        "src/actions/web/pages.rs",
        "src/model/web/page.rs",
        "src/cli/web.rs",
        "src/gui/web/mod.rs",
        "ui/pages/opened/web.slint",
    ],
);

const TERMINAL: Plugin = plugin(
    "terminal",
    msg("Terminal"),
    msg("Terminals in the middle of the window, listed in the left sidebar next to the sessions of their folder"),
    &[msg("Main area"), msg("Left sidebar")],
    &[
        "crates/features/terminal/src/lib.rs",
        "crates/webview/src/console.rs",
        "src/actions/web/terminals.rs",
        "src/model/web/terminal.rs",
        "src/cli/shell.rs",
        "src/gui/terminal/mod.rs",
        "src/gui/terminal/live.rs",
        "ui/pages/opened/terminal.slint",
    ],
);

const SAFARI_COOKIES: Plugin = Plugin {
    requires: &["webview"],
    ..plugin(
        "safari-cookies",
        msg("Safari cookies"),
        msg("Copy cookies from Safari into the built-in web page, so you are signed in there too; only when you ask, for the sites you choose"),
        &[msg("Main area"), msg("Web")],
        &[
            "crates/webview/src/cookies.rs",
            "src/model/web/safari.rs",
            "src/actions/web/safari.rs",
            "src/gui/web/cookies.rs",
            "ui/dialogs/cookies.slint",
        ],
    )
};

const IOS_SIMULATOR: Plugin = plugin(
    "ios-simulator",
    msg("iOS simulator"),
    msg(
        "One iOS simulator for each worktree: agents build, install and screenshot there, and you open it from the Devices tab or an acceptance card. Needs Xcode",
    ),
    &[msg("Right sidebar"), msg("Mobile"), fixed("claude")],
    &[
        "crates/features/device/src/ios.rs",
    ],
);

const ANDROID_EMULATOR: Plugin = plugin(
    "android-emulator",
    msg("Android emulator"),
    msg(
        "One Android emulator for each worktree: agents build, install and screenshot there, and you open it from the Devices tab or an acceptance card. Needs the Android SDK",
    ),
    &[msg("Right sidebar"), msg("Mobile"), fixed("claude")],
    &[
        "crates/features/device/src/android.rs",
    ],
);
