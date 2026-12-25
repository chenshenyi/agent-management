//! mermaid 原文畫成的圖；同一段只畫一次。

use std::cell::RefCell;
use std::collections::HashMap;

use am_markdown::diagram;
use slint::{Image, SharedString};

/// 記到這麼多就全部重來
const KEPT: usize = 64;

thread_local! {
    static DRAWN: RefCell<HashMap<SharedString, Option<Image>>> = RefCell::default();
}

/// 回覆每次更新都重排：回傳同一張 `Image`，畫面才不會當成換了圖
pub fn picture(source: &SharedString) -> Option<Image> {
    DRAWN.with_borrow_mut(|drawn| {
        if drawn.len() >= KEPT && !drawn.contains_key(source) {
            drawn.clear();
        }
        let draw = || diagram::svg(source).and_then(|svg| Image::load_from_svg_data(svg.as_bytes()).ok());
        drawn.entry(source.clone()).or_insert_with(draw).clone()
    })
}
