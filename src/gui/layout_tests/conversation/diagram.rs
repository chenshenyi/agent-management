//! mermaid 圖的「看原始碼」：每張自己按，`ui source` 一次蓋掉全部。

use std::time::Duration;

use i_slint_backend_testing::{ElementHandle, mock_elapsed_time};
use slint::{ComponentHandle as _, ModelRc, VecModel};

use crate::gui::layout_tests::find::{center, click, named};
use crate::gui::layout_tests::window;
use crate::gui::ui::{AppWindow, Conversation, Detail, Features, MarkdownBlock, Reply};

fn settle() {
    // `changed` 在下一輪才執行
    mock_elapsed_time(Duration::from_millis(20));
}

/// 跟 `ui source` 做的事一樣
fn command(window: &AppWindow, on: bool) {
    let reply = window.global::<Reply<'_>>();
    reply.set_diagram_source(on);
    reply.set_diagram_round(reply.get_diagram_round() + 1);
    settle();
}

fn sources(window: &AppWindow) -> usize {
    named(window, "ActionButton", "Show preview").len()
}

#[test]
fn the_command_overrides_what_was_flipped_by_hand() {
    let window = window();
    window.global::<Features<'_>>().set_markdown(true);
    window.set_detail(Detail { id: "a".into(), ..Detail::default() });
    window.global::<Conversation<'_>>().set_answer("flowchart".into());
    let block = MarkdownBlock { kind: 7, source: "flowchart TD".into(), ..MarkdownBlock::default() };
    window.global::<Reply<'_>>().set_blocks(ModelRc::new(VecModel::from(vec![block.clone(), block])));
    settle();
    let shown: Vec<ElementHandle> = named(&window, "ActionButton", "Show source");
    assert_eq!((shown.len(), sources(&window)), (2, 0));
    click(&window, center(&shown[0]));
    settle();
    assert_eq!(sources(&window), 1);
    // 指令本來就是關的，再下一次也要把按過的蓋回去
    command(&window, false);
    assert_eq!(sources(&window), 0);
    command(&window, true);
    assert_eq!(sources(&window), 2);
}
