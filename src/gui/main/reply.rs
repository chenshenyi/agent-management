//! 最後一則回覆的 markdown：切好的區塊放上畫面，點連結用瀏覽器開。

use std::process::Stdio;

use slint::{ComponentHandle as _, StyledText};

use super::view::list;
use crate::gui::ui::{AppWindow, MarkdownBlock, Reply};
use am_core::paths;
use am_markdown::Block;

/// 解析不了的行內寫法（例如沒包起來的 `<tag>`）照原文顯示
fn styled(source: &str) -> StyledText {
    StyledText::from_markdown(source).unwrap_or_else(|_| StyledText::from_plain_text(source))
}

fn block(found: Block) -> MarkdownBlock {
    let kind = |kind| MarkdownBlock { kind, ..MarkdownBlock::default() };
    match found {
        Block::Text(source) => MarkdownBlock { styled: styled(&source), ..kind(0) },
        Block::Heading(level, text) => MarkdownBlock { level: level.into(), text: text.into(), ..kind(1) },
        Block::Code(text) => MarkdownBlock { text: text.into(), ..kind(2) },
        Block::Quote(source) => MarkdownBlock { styled: styled(&source), ..kind(3) },
        Block::Rule => kind(4),
    }
}

/// 回覆變了才重排：每次重讀都換掉的話，捲動位置會回到開頭
pub fn show(window: &AppWindow, source: &str) {
    let reply = window.global::<Reply<'_>>();
    if reply.get_source() == source {
        return;
    }
    reply.set_source(source.into());
    reply.set_blocks(list(am_markdown::blocks(source).into_iter().map(block).collect()));
}

/// 回覆是 agent 寫的，裡面的連結只開網頁
pub fn bind(window: &AppWindow) {
    window.global::<Reply<'_>>().on_open_link(|link| {
        if link.starts_with("https://") || link.starts_with("http://") {
            drop(paths::command("/usr/bin/open").arg(link.as_str()).stdin(Stdio::null()).status());
        }
    });
}
