//! 對話分頁：一問一頁。紀錄只讀新增的部分；目前看第幾頁記在這裡。

use std::fs;
use std::path::Path;
use std::rc::Rc;
use std::slice;
use std::sync::Mutex;

use jiff::Timestamp;
use jiff::tz::TimeZone;
use slint::{ComponentHandle as _, SharedString};

use super::{quote, reply};
use crate::actions::Context;
use crate::gui::Gui;
use crate::gui::main::view::sync;
use crate::gui::ui::{AppWindow, Conversation};
use crate::model::session::State;
use crate::model::session::store::PROMPT;
use am_chat::transcripts;
use am_chat::turns::{Log, Turn};

/// 一頁最多顯示幾個字的回覆
const PAGE_CHARS: usize = 60_000;
/// 頁面清單上每一問顯示幾個字
const TITLE_CHARS: usize = 40;

#[derive(Debug, Default)]
struct Held {
    session: String,
    log: Log,
    /// `None` 是跟著最新一頁
    chosen: Option<usize>,
    /// 畫面上有幾頁（含還沒寫進紀錄的那一問）
    total: usize,
}

/// 目前選到的 session 的對話；背景的重讀與畫面共用
#[derive(Debug, Default)]
pub struct Conversations(Mutex<Held>);

/// 要放上畫面的一頁
#[derive(Debug, Default)]
pub struct Page {
    /// 分頁停用時只有最後一則回覆
    pub paged: bool,
    pub titles: Vec<String>,
    pub index: usize,
    pub question: String,
    pub replies: Vec<String>,
}

fn title(number: usize, turn: &Turn) -> String {
    let time = turn
        .at
        .parse::<Timestamp>()
        .map_or_default(|at| at.to_zoned_datetime(TimeZone::system()).strftime("%m-%d %H:%M").to_string());
    let first = turn.question.lines().next().unwrap_or_default();
    let shortened: String = first.chars().take(TITLE_CHARS).collect();
    format!("{number}. {time} {shortened}")
}

/// 回覆太長時從尾端截掉
fn limited(replies: &[String]) -> Vec<String> {
    let mut left = PAGE_CHARS;
    let mut shown = Vec::new();
    for reply in replies {
        let cut: String = reply.chars().take(left).collect();
        left = left.saturating_sub(cut.chars().count());
        let truncated = cut.len() < reply.len();
        shown.push(cut);
        if truncated {
            shown.push("（太長，後面不顯示；用 `turns` 命令看全文）".to_owned());
            break;
        }
    }
    shown
}

/// 執行中、但 claude 還沒寫進紀錄的那一問
fn pending(context: &Context, session: &str, state: State, last: Option<&Turn>) -> Option<Turn> {
    let working = matches!(state, State::Running | State::Asking | State::WaitingLimit | State::NeedsApproval);
    let prompt = working.then(|| fs::read_to_string(context.store.data_directory(session).join(PROMPT)).ok())??;
    let question = prompt.trim();
    let known = last.is_some_and(|turn| turn.question == question);
    (!known && !question.is_empty()).then(|| Turn { question: question.to_owned(), ..Turn::default() })
}

impl Conversations {
    pub fn page(&self, context: &Context, config: &Path, session: &str, state: State) -> Page {
        let Ok(mut held) = self.0.lock() else {
            return Page::default();
        };
        if held.session != session {
            *held = Held { session: session.to_owned(), ..Held::default() };
        }
        if let Some(file) = transcripts::find_file(config, session) {
            held.log.refresh(&file);
        }
        let chosen = held.chosen;
        let turns = held.log.turns();
        if !context.config.enabled("turns") {
            let reply = turns.iter().rev().find_map(|turn| turn.replies.last());
            return Page { replies: limited(reply.map_or(&[], slice::from_ref)), ..Page::default() };
        }
        let waiting = pending(context, session, state, turns.last());
        let all: Vec<&Turn> = turns.iter().chain(&waiting).collect();
        let total = all.len();
        let last = total.saturating_sub(1);
        let index = chosen.map_or(last, |chosen| chosen.min(last));
        let turn = all.get(index);
        let page = Page {
            paged: true,
            titles: all.iter().enumerate().map(|(row, one)| title(row.saturating_add(1), one)).collect(),
            index,
            question: turn.map_or_default(|one| one.question.clone()),
            replies: turn.map_or_default(|one| limited(&one.replies)),
        };
        held.total = total;
        page
    }

    /// 換頁；`None` 或超過最後一頁是跟著最新的
    pub fn go(&self, chosen: Option<usize>) {
        if let Ok(mut held) = self.0.lock() {
            let total = held.total;
            held.chosen = chosen.filter(|&page| page.saturating_add(1) < total);
        }
    }
}

/// 放上分頁列與問題（回覆由 `reply` 排版）
pub fn show(window: &AppWindow, page: &Page) {
    let conversation = window.global::<Conversation<'_>>();
    let titles: Vec<SharedString> = page.titles.iter().map(SharedString::from).collect();
    sync(&conversation.get_titles(), titles, PartialEq::eq, |model| conversation.set_titles(model));
    conversation.set_paged(page.paged);
    conversation.set_current(i32::try_from(page.index).unwrap_or_default());
    conversation.set_question(page.question.as_str().into());
    conversation.set_answer(page.replies.join("\n\n").into());
}

/// 對話相關的事件：回覆裡的連結、換頁、檔案畫面的引用
pub fn bind(window: &AppWindow, gui: &Rc<Gui>) {
    reply::bind(window, gui);
    quote::bind(window, gui);
    let chosen = Rc::clone(gui);
    window.global::<Conversation<'_>>().on_go(move |page| jump(&chosen, usize::try_from(page).ok()));
}

/// 換頁後馬上重讀
pub fn jump(gui: &Gui, page: Option<usize>) {
    gui.turns.go(page);
    gui.refresh();
}
