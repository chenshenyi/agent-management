// 對話頁上與側欄選單裡可以移除的功能；由 `catalog.rs` 與 `build.rs` 引入。

const CONTEXT: Plugin = plugin(
    "context",
    msg("Context usage"),
    msg("See how much of its context a conversation uses and what takes up the space, and compact it when you want to"),
    &[msg("Main area"), fixed("claude")],
    &[
        "crates/features/chat/src/context.rs",
        "src/actions/conversation/context.rs",
        "src/gui/dialogs/conversation/context.rs",
        "src/gui/main/conversation/context.rs",
        "ui/pages/conversation/context.slint",
        "ui/dialogs/conversation/context.slint",
    ],
);
const COMMIT_TRACE: Plugin = plugin(
    "commit-trace",
    msg("Commit to conversation"),
    msg("Show in which session and turn a commit was made, and open the conversation there"),
    &[msg("Main area"), fixed("git"), fixed("claude")],
    &[
        "crates/features/git/src/trace.rs",
        "src/actions/worktree/trace.rs",
        "src/gui/inspector/viewer/blame/trace.rs",
        "ui/pages/viewer/trace.slint",
    ],
);
const JJ: Plugin = plugin(
    "jj",
    fixed("Jujutsu"),
    msg("Show the bookmark and change id of repos managed with jj, and find their MRs by bookmark"),
    &[msg("Right sidebar"), fixed("git")],
    &["crates/features/git/src/jj/mod.rs", "src/actions/worktree/jj.rs"],
);
const GOAL: Plugin = plugin(
    "goal",
    msg("Goals"),
    msg("Give the agent a condition to meet: it keeps working until it is true, and you can drop it at any time"),
    &[msg("Main area"), fixed("claude")],
    &[
        "crates/features/chat/src/goal.rs",
        "src/actions/conversation/goal.rs",
        "src/gui/main/conversation/goal.rs",
        "ui/pages/conversation/goal.slint",
    ],
);
const ASIDE: Plugin = plugin(
    "aside",
    msg("Side questions"),
    msg("Ask about a conversation without adding to it or interrupting the agent"),
    &[msg("Main area"), fixed("claude")],
    &["src/actions/conversation/aside.rs", "src/gui/dialogs/conversation/aside.rs", "ui/dialogs/conversation/aside.slint"],
);
const BRANCH: Plugin = plugin(
    "branch",
    msg("Branch conversations"),
    msg("Copy a conversation into a new session, in a new worktree if you like, and take it in another direction"),
    &[msg("Main area"), fixed("claude")],
    &[
        "src/actions/conversation/branch.rs",
        "src/gui/dialogs/conversation/branch.rs",
        "ui/dialogs/conversation/branch.slint",
    ],
);
const EXPORT: Plugin = plugin(
    "export",
    msg("Save as Markdown"),
    msg("Save a whole conversation as a Markdown file"),
    &[msg("Main area")],
    &["src/actions/conversation/export.rs", "crates/features/chat/src/export.rs"],
);
const TASKS: Plugin = plugin(
    "tasks",
    msg("Background tasks"),
    msg("See the commands and subagents an agent left running, and what each one is doing"),
    &[msg("Main area"), fixed("claude")],
    &[
        "crates/features/chat/src/activity/mod.rs",
        "crates/features/chat/src/activity/files.rs",
        "crates/features/chat/src/activity/trace.rs",
        "src/actions/conversation/task.rs",
        "src/gui/inspector/viewer/task.rs",
        "src/gui/main/conversation/tasks.rs",
        "ui/pages/conversation/tasks.slint",
    ],
);
const ALLOWED: Plugin = plugin(
    "allowed",
    msg("Always-allowed actions"),
    msg("Remember a rule when you allow something, so agents in that folder do not ask again"),
    &[msg("Main area"), fixed("claude")],
    &[
        "src/actions/conversation/allowed.rs",
        "src/gui/settings/claude/allowed.rs",
        "ui/pages/settings/claude/allowed.slint",
    ],
);
const WORKTREE_CLEAN: Plugin = plugin(
    "worktree-clean",
    msg("Clean up worktrees"),
    msg("Find worktrees that are merged and unused, and remove the ones you choose"),
    &[msg("Left sidebar"), fixed("git")],
    &["src/actions/worktree/clean.rs", "src/gui/dialogs/clean.rs", "ui/dialogs/clean.slint"],
);

const PAST: Plugin = plugin(
    "past",
    msg("Past conversations"),
    msg("List the conversations Claude Code had in this folder; resume them or move them to the Trash"),
    &[fixed("claude"), msg("Main area")],
    &["src/actions/session/past/mod.rs", "src/gui/inspector/past.rs"],
);

const COMPLETION: Plugin = plugin(
    "completion",
    msg("Command and file completion"),
    msg("Type / in the input box for claude commands, or @ to pick a file"),
    &[fixed("claude"), msg("Main area")],
    &[
        "crates/features/chat/src/completion.rs",
        "src/actions/claude/commands.rs",
        "src/gui/main/completion.rs",
        "ui/controls/completion.slint",
    ],
);

const TURNS: Plugin = plugin(
    "turns",
    msg("Conversation pages"),
    msg("One question per page: the message you sent and every reply after it, with paging back"),
    &[msg("Main area"), fixed("claude")],
    &["src/gui/main/conversation/turns.rs", "ui/pages/conversation/turns.slint"],
);

const QUOTE: Plugin = plugin(
    "quote",
    msg("Send to input"),
    msg("Select text in a file and bring it to the input box"),
    &[msg("Main area")],
    &["crates/features/chat/src/quote.rs", "src/gui/main/conversation/quote.rs", "ui/controls/quote.slint"],
);
