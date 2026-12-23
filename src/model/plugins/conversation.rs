// 對話頁上可以移除的功能；由 `catalog.rs` 與 `build.rs` 引入。

const CONTEXT: Plugin = plugin(
    "context",
    msg("Context usage"),
    msg("See how much of its context a conversation uses and what takes up the space, and compact it when you want to"),
    &[msg("Main area"), fixed("claude")],
    &[
        "crates/features/chat/src/context.rs",
        "src/actions/conversation/context.rs",
        "src/gui/dialogs/conversation/context.rs",
        "ui/dialogs/conversation/context.slint",
    ],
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
