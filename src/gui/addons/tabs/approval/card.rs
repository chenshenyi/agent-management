//! 一項核可畫成的卡片。

use std::path::PathBuf;

use super::button;
use crate::actions::approval;
use crate::model::approval::{Item, State};
use crate::system::clock;
use am_core::locale::tr;
use am_core::trf;
use am_plugin::{Action, TabRow};

/// 點了第幾張圖的動作開頭
pub(super) const IMAGE: &str = "image:";
/// 收著的卡片最多顯示內容的幾行、幾個字
const PREVIEW_LINES: usize = 8;
const PREVIEW_CHARS: usize = 400;

/// 項目本身之外要畫的
#[derive(Default)]
pub(super) struct Extras {
    /// 附圖的縮圖
    pub images: Vec<PathBuf>,
    /// 可以在裝置上打開
    pub device: bool,
}

/// 收著時的內容，與「看全文」上的字（放得下就沒有）
fn preview(body: &str) -> (String, String) {
    let lines = body.lines().count();
    let mut text: String = body.lines().take(PREVIEW_LINES).collect::<Vec<_>>().join("\n");
    let long = text.chars().count() > PREVIEW_CHARS;
    if long {
        text = text.chars().take(PREVIEW_CHARS).collect();
    }
    if !long && lines <= PREVIEW_LINES {
        return (text, String::new());
    }
    (
        format!("{}…", text.trim_end()),
        trf!("Show everything ({lines} lines, {chars} characters)", lines, chars = body.chars().count()),
    )
}

const fn tone(state: State) -> &'static str {
    match state {
        State::Pending => "",
        State::Sending => "accent",
        State::Done => "success",
        State::Failed => "danger",
        State::Rejected => "muted",
    }
}

pub(super) fn card(item: &Item, expanded: bool, depth: u32, extras: &Extras) -> TabRow {
    // 整份 review 連同留在程式碼上的每一則
    let whole = item.content.whole();
    let (short, more) = preview(&whole);
    let (body, more) = match (more.is_empty(), expanded) {
        (false, true) => (whole, tr("Show less").to_owned()),
        _ => (short, more),
    };
    let status = match (item.state, item.note.is_empty()) {
        (State::Pending, _) => String::new(),
        (state, true) => state.label().to_owned(),
        (state, false) => trf!("{state}: {note}", state = state.label(), note = item.note),
    };
    let mut buttons = Vec::new();
    let mut menu = Vec::new();
    if item.state.waiting() {
        let passing = approval::is_acceptance(&item.kind);
        let first = if passing { tr("Passed") } else { tr("Approve") };
        let title = if item.state == State::Failed { tr("Try again") } else { first };
        buttons.push(Action { checked: true, ..button("approve", title) });
        buttons.push(button("reject", tr("Send back…")));
        // 只推送、核准之類的沒有字可以改
        if !item.content.title.is_empty() || !item.content.body.is_empty() {
            buttons.push(button("edit", tr("Edit…")));
        }
    }
    if !item.url.is_empty() {
        buttons.push(button("open", tr("View on the web")));
    }
    if item.state != State::Sending {
        menu.push(button("remove", tr("Remove from the list")));
    }
    TabRow {
        id: item.id.clone(),
        text: item.content.title.clone(),
        detail: clock::clock(item.created),
        depth,
        card: true,
        images: extras.images.iter().map(|one| one.display().to_string()).collect(),
        label: approval::label(&item.kind),
        meta: approval::facts(item),
        body,
        more,
        status,
        spin: item.state == State::Sending,
        tone: tone(item.state).to_owned(),
        buttons,
        // 跟決定用的按鈕同一列放不下
        aside: extras.device.then(|| button("device", tr("Open on the device"))).into_iter().collect(),
        menu,
        ..TabRow::default()
    }
}
