// 對話頁上可以移除的功能；由 `catalog.rs` 與 `build.rs` 引入。

const CONTEXT: Plugin = plugin(
    "context",
    msg("Context usage"),
    msg("See how much of its context a conversation uses and what takes up the space, and compact it when you want to"),
    &[msg("Main area"), fixed("claude")],
    &[
        "crates/features/chat/src/context.rs",
        "src/actions/conversation/context.rs",
        "src/gui/dialogs/context.rs",
        "ui/dialogs/conversation/context.slint",
    ],
);
