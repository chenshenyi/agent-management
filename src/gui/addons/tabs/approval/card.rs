//! 一項核可畫成的卡片。

use std::path::PathBuf;

use crate::actions::approval;
use crate::model::approval::reply::{Reply, is_question};
use crate::model::approval::{Item, State};
use crate::system::clock;
use am_core::locale::tr;
use am_core::trf;
use am_plugin::{Action, Field, TabRow};

/// 點了第幾張圖的動作開頭
pub(super) const IMAGE: &str = "image:";
/// 選了第幾個選項、打開第幾個連結（從 1 起算）、要不要新開 session
pub(super) const PICK: &str = "pick:";
pub(super) const LINK: &str = "link:";
pub(super) const NEW_SESSION: &str = "new-session";
/// 卡片上輸入框的代號開頭，後面是項目的代號
pub(super) const COMMENT: &str = "comment:";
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
    /// 卡片整張收起來，只留標題
    pub folded: bool,
    /// 還沒送出的回答
    pub draft: Reply,
    /// 沒有 session 會收到回答
    pub orphaned: bool,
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
        State::Rejected | State::Replaced => "muted",
    }
}

/// 回答用的選項；沒有人接的多一個「新開 session」
fn choices(item: &Item, extras: &Extras) -> Vec<Action> {
    let content = &item.content;
    let mut found: Vec<Action> = (1..)
        .zip(&content.options)
        .map(|(number, option)| {
            let title =
                if content.recommend == Some(number) { trf!("{option} (recommended)", option) } else { option.clone() };
            let checked = extras.draft.picks.contains(&number);
            Action { switch: !content.multi, ..Action::new(format!("{PICK}{number}"), title).checked(checked) }
        })
        .collect();
    if extras.orphaned {
        let title = tr("Start a new session to continue");
        found.push(Action::new(NEW_SESSION, title).checked(extras.draft.new_session));
    }
    found
}

/// 處理過的卡片：使用者選了什麼、說了什麼
fn replied(item: &Item) -> String {
    let reply = item.reply.clone().unwrap_or_default();
    let picked = (1..).zip(&item.content.options).filter(|(number, _)| reply.picks.contains(number));
    let mut lines: Vec<String> = picked.map(|(_, option)| format!("✓ {option}")).collect();
    lines.extend(Some(reply.comment).filter(|one| !one.is_empty()));
    lines.join("\n")
}

/// 狀態、結果，與處理過的回答
fn status(item: &Item) -> String {
    let status = match (item.state, item.note.is_empty()) {
        // 上一次沒交出去的原因
        (State::Pending, _) => item.note.clone(),
        (state, true) => state.label().to_owned(),
        (state, false) => trf!("{state}: {note}", state = state.label(), note = item.note),
    };
    let status = [status, if item.state.handled() { replied(item) } else { String::new() }];
    status.into_iter().filter(|one| !one.is_empty()).collect::<Vec<_>>().join("\n")
}

fn decisions(item: &Item) -> Vec<Action> {
    if is_question(&item.kind) {
        return vec![Action::new("answer", tr("Send answer")).checked(true), Action::new("edit", tr("Edit…"))];
    }
    let passing = approval::is_acceptance(&item.kind);
    let title = match item.state {
        _ if passing => tr("Passed"),
        State::Failed => tr("Try again"),
        State::Pending | State::Sending | State::Done | State::Rejected | State::Replaced => tr("Approve"),
    };
    // 驗收的原因直接寫在卡片上，不必再開表單
    let back = if passing { tr("Send back") } else { tr("Send back…") };
    let mut buttons = vec![Action::new("approve", title).checked(true), Action::new("reject", back)];
    // 只推送、核准之類的沒有字可以改
    if !item.content.title.is_empty() || !item.content.body.is_empty() {
        buttons.push(Action::new("edit", tr("Edit…")));
    }
    buttons
}

pub(super) fn card(item: &Item, expanded: bool, depth: u32, extras: &Extras) -> TabRow {
    if extras.folded {
        return TabRow {
            id: item.id.clone(),
            text: item.content.title.clone(),
            detail: clock::clock(item.created),
            depth,
            card: true,
            expanded: Some(false),
            label: approval::label(&item.kind),
            ..TabRow::default()
        };
    }
    // 整份 review 連同留在程式碼上的每一則
    let whole = item.content.whole();
    let (short, more) = preview(&whole);
    let (body, more) = match (more.is_empty(), expanded) {
        (false, true) => (whole, tr("Show less").to_owned()),
        _ => (short, more),
    };
    let mut buttons = Vec::new();
    let mut menu = Vec::new();
    let answered_here = item.state.waiting() && (is_question(&item.kind) || approval::is_acceptance(&item.kind));
    if item.state.waiting() {
        buttons = decisions(item);
    }
    if !item.url.is_empty() {
        buttons.push(Action::new("open", tr("View on the web")));
    }
    if item.state != State::Sending {
        menu.push(Action::new("remove", tr("Remove from the list")));
    }
    let mut aside: Vec<Action> = (1..)
        .zip(&item.content.links)
        .map(|(number, link)| Action::new(format!("{LINK}{number}"), &link.label))
        .collect();
    aside.extend(extras.device.then(|| Action::new("device", tr("Open on the device"))));
    TabRow {
        id: item.id.clone(),
        text: item.content.title.clone(),
        detail: clock::clock(item.created),
        depth,
        card: true,
        expanded: Some(true),
        choices: if answered_here { choices(item, extras) } else { Vec::new() },
        field: answered_here
            .then(|| Field::text(&format!("{COMMENT}{}", item.id), tr("Comment (optional)"), &extras.draft.comment)),
        images: extras.images.iter().map(|one| one.display().to_string()).collect(),
        label: approval::label(&item.kind),
        meta: approval::facts(item),
        body,
        more,
        status: status(item),
        spin: item.state == State::Sending,
        tone: tone(item.state).to_owned(),
        buttons,
        // 跟決定用的按鈕同一列放不下
        aside,
        menu,
        ..TabRow::default()
    }
}
