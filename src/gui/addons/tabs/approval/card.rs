//! 一項核可畫成的卡片。

use std::path::PathBuf;

use crate::actions::approval;
use crate::model::approval::part::Via;
use crate::model::approval::reply::{CHECKLIST, Reply, is_question};
use crate::model::approval::{Item, State};
use crate::model::background::{self, End};
use crate::system::clock;
use am_core::locale::tr;
use am_core::trf;
use am_plugin::{Action, Field, TabRow};

/// 點了第幾張圖的動作開頭
pub(super) const IMAGE: &str = "image:";
/// 選了第幾個選項、打開第幾個連結（從 1 起算）、要不要新開 session
pub(super) const PICK: &str = "pick:";
pub(super) const LINK: &str = "link:";
/// 不是照卡片試的，後面接怎麼確認的
pub(super) const VIA: &str = "via:";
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
    /// 還不能核可的原因
    pub blocked: Option<String>,
    pub command: Runner,
}

/// 卡片上的指令現在能怎樣
#[derive(Default)]
pub(super) enum Runner {
    /// 佇列被移除時不能跑，不畫按鈕；跑過的結果照樣看得到
    #[default]
    Unavailable,
    Ready,
    /// 最近一次跑得怎麼樣；第二個是還能不能按
    Ran(Ran, bool),
}

impl Runner {
    const fn last(&self) -> Option<&Ran> {
        match self {
            Self::Ran(ran, _) => Some(ran),
            Self::Unavailable | Self::Ready => None,
        }
    }

    const fn offered(&self) -> bool {
        match self {
            Self::Unavailable => false,
            Self::Ready => true,
            Self::Ran(_, available) => *available,
        }
    }
}

/// 指令最近一次執行
pub(super) struct Ran {
    pub state: background::State,
    /// `Failed (exit code 1) · 0:05`
    pub label: String,
    /// 沒成功時輸出的最後幾行
    pub output: Vec<String>,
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
        State::Rejected | State::Replaced | State::Resolved => "muted",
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
            // 選項底下的說明
            let section = content.details.get(&number).cloned().unwrap_or_default();
            Action { section, switch: !content.multi, ..Action::new(format!("{PICK}{number}"), title).checked(checked) }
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
    let asked = item.asked.iter().map(|one| trf!("You asked: {text}", text = one));
    let paused = item.paused.iter().map(|one| trf!("On hold: {reason}", reason = one.reason));
    let status = match (item.state, item.note.is_empty()) {
        // 上一次沒交出去的原因
        (State::Pending, _) => item.note.clone(),
        (state, true) => state.label().to_owned(),
        (state, false) => trf!("{state}: {note}", state = state.label(), note = item.note),
    };
    let status = [status, if item.state.handled() { replied(item) } else { String::new() }];
    asked.chain(paused).chain(status).filter(|one| !one.is_empty()).collect::<Vec<_>>().join("\n")
}

fn decisions(item: &Item, blocked: bool) -> Vec<Action> {
    if item.kind == CHECKLIST {
        return vec![
            Action::new("confirm-all", tr("Confirm all")).checked(true),
            Action::new("wrong", tr("Something is wrong")),
        ];
    }
    if is_question(&item.kind) {
        return vec![Action::new("answer", tr("Send answer")).checked(true), Action::new("ask", tr("Ask first"))];
    }
    let passing = approval::is_acceptance(&item.kind);
    if passing && !item.content.parts.is_empty() {
        let left = item.answered() < item.content.parts.len();
        return vec![
            Action::new("approve", tr("Send the results")).checked(true).disabled(left),
            Action::new("reject", tr("Send back")),
        ];
    }
    let title = match item.state {
        _ if passing => tr("Passed"),
        State::Failed => tr("Try again"),
        State::Pending | State::Sending | State::Done | State::Rejected | State::Replaced | State::Resolved => {
            tr("Approve")
        }
    };
    // 驗收的原因直接寫在卡片上，不必再開表單
    let back = if passing { tr("Send back") } else { tr("Send back…") };
    vec![Action::new("approve", title).checked(true).disabled(blocked), Action::new("reject", back)]
}

/// 指令那一段：標示在卡片的細節裡，完整寫出
fn command(item: &Item) -> String {
    let content = &item.content;
    if content.run.is_empty() {
        return String::new();
    }
    trf!("“{name}” runs: {command}", name = button(item), command = content.run)
}

fn button(item: &Item) -> String {
    let name = &item.content.run_name;
    if name.is_empty() { tr("Run").to_owned() } else { name.clone() }
}

/// 指令跑得怎麼樣，接在卡片的狀態後面
fn ran(extras: &Extras) -> String {
    let Some(run) = extras.command.last() else { return String::new() };
    let mut lines = vec![trf!("Command: {command}", command = run.label)];
    lines.extend(run.output.iter().cloned());
    lines.join("\n")
}

/// 卡片的顏色；還沒下結論的跟著指令的結果
fn shade(item: &Item, extras: &Extras) -> &'static str {
    let run = extras.command.last().filter(|_| item.state == State::Pending).map(|one| one.state);
    match run {
        Some(background::State::Waiting | background::State::Running) => "accent",
        Some(background::State::Ended(End::Exit(0))) => "success",
        Some(background::State::Ended(End::Exit(_) | End::TimedOut)) => "danger",
        Some(background::State::Ended(End::Stopped) | background::State::Interrupted) | None => tone(item.state),
    }
}

/// 「⋯」與右鍵選單
fn menu(item: &Item) -> Vec<Action> {
    let mut found = Vec::new();
    if item.state.waiting() {
        if item.kind == CHECKLIST {
            found.push(Action::new("ask", tr("Ask first")));
        }
        if approval::is_acceptance(&item.kind) {
            found.push(match item.paused {
                Some(_) => Action::new("resume", tr("It can be tested now")),
                None => Action::new("pause", tr("Put on hold")),
            });
            found.extend(Via::ALL.map(|one| Action::new(format!("{VIA}{}", one.name()), one.label())));
        }
        // 只推送、核准之類的沒有字可以改；要跑的排程照卡片上寫的，改了字也不會改到它
        let worded = !item.content.title.is_empty() || !item.content.body.is_empty();
        if worded && item.content.quick.is_none() {
            found.push(Action::new("edit", tr("Edit…")));
        }
    }
    if item.state != State::Sending {
        found.push(Action::new("remove", tr("Remove from the list")));
    }
    found
}

/// 留言；驗收暫緩的原因也寫在這裡
fn comment(item: &Item, draft: &Reply) -> Field {
    let can_wait = approval::is_acceptance(&item.kind) && item.paused.is_none();
    let hint = if can_wait { tr("Comment, or why it has to wait (optional)") } else { tr("Comment (optional)") };
    Field::text(&format!("{COMMENT}{}", item.id), hint, &draft.comment)
}

/// 不是下結論的按鈕：指令、連結與在裝置上打開
fn aside(item: &Item, extras: &Extras) -> Vec<Action> {
    let mut found: Vec<Action> = Vec::new();
    if extras.command.offered() && !item.content.run.is_empty() && item.state.waiting() {
        let busy = extras.command.last().is_some_and(|one| one.state.active());
        found.push(Action::new("run", button(item)).disabled(busy));
    }
    let links = (1..).zip(&item.content.links);
    found.extend(links.map(|(number, link)| Action::new(format!("{LINK}{number}"), &link.label)));
    found.extend(extras.device.then(|| Action::new("device", tr("Open on the device"))));
    found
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
    let answered_here = item.state.waiting() && (is_question(&item.kind) || approval::is_acceptance(&item.kind));
    let mut buttons = if item.state.waiting() { decisions(item, extras.blocked.is_some()) } else { Vec::new() };
    if !item.url.is_empty() {
        buttons.push(Action::new("open", tr("View on the web")));
    }
    TabRow {
        id: item.id.clone(),
        text: item.content.title.clone(),
        detail: clock::clock(item.created),
        depth,
        card: true,
        expanded: Some(true),
        choices: if answered_here { choices(item, extras) } else { Vec::new() },
        field: answered_here.then(|| comment(item, &extras.draft)),
        images: extras.images.iter().map(|one| one.display().to_string()).collect(),
        label: approval::label(&item.kind),
        meta: [approval::facts(item), command(item)]
            .into_iter()
            .filter(|one| !one.is_empty())
            .collect::<Vec<_>>()
            .join("\n"),
        body,
        more,
        status: extras
            .blocked
            .clone()
            .into_iter()
            .chain([status(item), ran(extras)])
            .filter(|one| !one.is_empty())
            .collect::<Vec<_>>()
            .join("\n"),
        spin: item.state == State::Sending || extras.command.last().is_some_and(|one| one.state.active()),
        tone: shade(item, extras).to_owned(),
        buttons,
        // 跟決定用的按鈕同一列放不下
        aside: aside(item, extras),
        menu: menu(item),
        ..TabRow::default()
    }
}
