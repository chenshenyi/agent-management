//! 對話分頁：一問一頁，一頁裡的回覆很多時先顯示最新的幾則。目前看第幾頁、從第幾則開始記在這裡。

use std::fs;
use std::mem;
use std::path::Path;
use std::rc::Rc;
use std::slice;
use std::sync::{Arc, Mutex};

use jiff::Timestamp;
use jiff::tz::TimeZone;
use slint::ComponentHandle as _;

use super::logs::Logs;
use super::{goal, links, quote, reply};
use crate::actions::Context;
use crate::actions::conversation::context::{self, Fill};
use crate::actions::session::peers;
use crate::gui::main::view::sync;
use crate::gui::ui::{AppWindow, Conversation, TurnEntry};
use crate::gui::{Gui, inspector};
use crate::model::session::State;
use crate::model::session::store::PROMPT;
use am_chat::goal::Goal;
use am_chat::refs::{self, Item};
use am_chat::turns::{self, Log, Turn};
use am_core::locale::tr;
use am_core::trf;

/// 一則回覆最多顯示幾個字
const REPLY_CHARS: usize = 60_000;
/// 一次載入幾則回覆，與加起來大約幾個字；全部一起排版會停頓，也很占記憶體
const REPLIES: usize = 20;
const REPLIES_CHARS: usize = 30_000;

/// 一頁裡從第幾則回覆開始顯示
#[derive(Debug, Default)]
struct Window {
    page: usize,
    start: usize,
    /// 使用者載入過更早的：之後有新的回覆也不收回去
    extended: bool,
}

#[derive(Debug, Default)]
struct Held {
    session: String,
    logs: Logs,
    /// `None` 是跟著最新一頁
    chosen: Option<usize>,
    /// 畫面上有幾頁（含還沒寫進紀錄的那一問）
    total: usize,
    /// 彈窗的清單：問題變了才重做，不必每秒複製全部的訊息
    entries: Option<(Key, Arc<[TurnEntry]>)>,
    /// 前面的問答還在讀：不知道總共幾問，先只有最新的
    partial: bool,
    shown: Option<Window>,
    /// 按了「顯示更早的回覆」，下次讀的時候處理
    earlier: bool,
    /// 可以選的輸出風格；要讀每個檔案的開頭，換了 session 才重讀
    styles: Option<Vec<String>>,
    /// 選到這個 session 時要停在第幾問（從搜尋跳過來的）
    wanted: Option<(String, usize)>,
}

/// 目前選到的 session 的對話；背景的重讀與畫面共用
#[derive(Debug, Default)]
pub struct Conversations {
    held: Mutex<Held>,
}

/// 要放上畫面的一頁
#[derive(Debug, Default)]
pub struct Page {
    /// 分頁停用時只有最後一則回覆
    pub paged: bool,
    /// 從最新往回
    pub entries: Arc<[TurnEntry]>,
    pub index: usize,
    /// 使用者自己的話；附的引用另外放
    pub question: String,
    pub refs: Vec<Item>,
    /// 前面的問答還在讀
    pub partial: bool,
    pub replies: Vec<String>,
    /// 前面還有幾則回覆沒有顯示
    pub earlier: usize,
    /// context 用量；移除了或還沒有回覆是 `None`
    pub fill: Option<Fill>,
    /// 目前的目標；移除了或沒有是 `None`
    pub goal: Option<Goal>,
}

/// 清單要不要重做的依據：問題的數量與最後一問
type Key = (usize, String);

/// 別的 session 送來的，開頭那一行換成看得懂的
fn worded(question: &str) -> String {
    let (from, body) = peers::sender(question);
    from.map_or_else(
        || question.to_owned(),
        |one| format!("{}\n\n{body}", trf!("From session “{title}”:", title = one.title)),
    )
}

/// 彈窗的清單，從最新往回；`number` 是它在對話裡的第幾問（從 1 起）
fn entries(turns: &[&Turn]) -> Vec<TurnEntry> {
    let time = |turn: &Turn| {
        let at = turn.at.parse::<Timestamp>();
        at.map_or_default(|at| at.to_zoned_datetime(TimeZone::system()).strftime("%m-%d %H:%M").to_string())
    };
    let rows = turns.iter().enumerate().map(|(row, turn)| TurnEntry {
        number: i32::try_from(row.saturating_add(1)).unwrap_or(i32::MAX),
        time: time(turn).into(),
        text: worded(&refs::summary(&turn.question)).into(),
    });
    rows.rev().collect()
}

/// 太長的回覆從尾端截掉
fn limited(replies: &[String]) -> Vec<String> {
    let mut shown = Vec::new();
    for reply in replies {
        if let Some((end, _)) = reply.char_indices().nth(REPLY_CHARS) {
            shown.push(reply.get(..end).unwrap_or_default().to_owned());
            shown.push(tr("(too long, the rest is not shown; use the `turns` command to see everything)").to_owned());
        } else {
            shown.push(reply.clone());
        }
    }
    shown
}

/// 顯示到第 `end` 則為止的 `times` 批時，從第幾則開始；至少有一則
fn start_of(replies: &[String], end: usize, times: usize) -> usize {
    let mut chars = 0_usize;
    let before = replies.iter().take(end).rev().take(REPLIES.saturating_mul(times));
    let count = before
        .take_while(|one| {
            let fits = chars < REPLIES_CHARS.saturating_mul(times);
            chars = chars.saturating_add(one.chars().count());
            fits
        })
        .count();
    end.saturating_sub(count)
}

/// 這一頁現在從第幾則開始。一直有新的回覆時開頭先不動，多出一批才往後移，讀到一半的內容不會一直跑
fn windowed(shown: &mut Option<Window>, page: usize, replies: &[String], earlier: bool) -> usize {
    let same = shown.take().filter(|one| one.page == page && one.start <= replies.len());
    let mut window =
        same.unwrap_or_else(|| Window { page, start: start_of(replies, replies.len(), 1), extended: false });
    if earlier {
        window = Window { start: start_of(replies, window.start, 1), extended: true, ..window };
    } else if !window.extended && window.start < start_of(replies, replies.len(), 2) {
        window.start = start_of(replies, replies.len(), 1);
    }
    shown.insert(window).start
}

/// 交給背景執行、但 claude 沒寫進紀錄的那一問：還沒寫，或還沒寫就失敗、被停掉了
fn pending(context: &Context, session: &str, state: State, last: Option<&Turn>) -> Option<Turn> {
    let sent = match state {
        State::Running | State::Asking | State::WaitingLimit | State::NeedsApproval | State::Failed => true,
        // 在終端機裡被切斷的話，最後一問是在那裡說的，記著的是更早的那句
        State::Interrupted => !context.store.exit(session).ok().flatten().is_some_and(|one| one.cut),
        State::Planned | State::InTerminal | State::Done | State::Idle => false,
    };
    let prompt = sent.then(|| fs::read_to_string(context.store.data_directory(session).join(PROMPT)).ok())??;
    let question = prompt.trim();
    let known = last.is_some_and(|turn| turns::same(&turn.question, question));
    (!known && !question.is_empty()).then(|| Turn { question: question.to_owned(), ..Turn::default() })
}

/// 問題的數量或最後一問變了才重做
fn cached(cache: &mut Option<(Key, Arc<[TurnEntry]>)>, all: &[&Turn]) -> Arc<[TurnEntry]> {
    let key = (all.len(), all.last().map_or_default(|turn| turn.question.clone()));
    if let Some((seen, found)) = cache
        && *seen == key
    {
        return Arc::clone(found);
    }
    let found: Arc<[TurnEntry]> = entries(all).into();
    *cache = Some((key, Arc::clone(&found)));
    found
}

impl Conversations {
    pub fn page(&self, context: &Context, config: &Path, session: &str, state: State) -> Page {
        let Ok(mut held) = self.held.lock() else {
            return Page::default();
        };
        if held.session != session {
            let (wanted, logs) = (held.wanted.take(), mem::take(&mut held.logs));
            *held = Held { session: session.to_owned(), wanted, logs, ..Held::default() };
        }
        let Held { logs, chosen, entries: cache, total: shown_total, partial, wanted, shown, earlier, .. } = &mut *held;
        let log = logs.open(config, session);
        *partial = log.partial();
        // 要停在第幾問，等知道總共幾問才算得出來
        let jumped = !*partial && wanted.as_ref().is_some_and(|(id, _)| id == session);
        if jumped {
            *chosen = wanted.take().map(|(_, page)| page);
        }
        let fill = if context.enabled("context") { context::fill(context, session, log) } else { None };
        let goal = context.enabled("goal").then(|| log.goal().cloned()).flatten();
        let turns = log.turns();
        if !context.enabled("turns") {
            let reply = turns.iter().rev().find_map(|turn| turn.replies.last());
            return Page { replies: limited(reply.map_or(&[], slice::from_ref)), fill, goal, ..Page::default() };
        }
        let waiting = pending(context, session, state, turns.last());
        let all: Vec<&Turn> = turns.iter().chain(&waiting).collect();
        let total = all.len();
        let last = total.saturating_sub(1);
        let index = chosen.map_or(last, |page| page.min(last));
        let turn = all.get(index);
        let found = cached(cache, &all);
        let replies = turn.map_or(&[][..], |one| &one.replies);
        let start = windowed(shown, index, replies, mem::take(earlier));
        let (question, refs) = turn.map_or_default(|one| refs::split(&one.question));
        let page = Page {
            paged: true,
            entries: found,
            index,
            question: worded(question),
            refs,
            partial: *partial,
            replies: limited(replies.get(start..).unwrap_or_default()),
            earlier: start,
            fill,
            goal,
        };
        *shown_total = total;
        // 跳到的就是最後一問時，之後跟著新的
        if jumped && index == last {
            *chosen = None;
        }
        page
    }

    /// 目前這個 session 可以選的輸出風格（`page` 之後才問）
    pub fn styles(&self, read: impl FnOnce() -> Vec<String>) -> Vec<String> {
        self.held.lock().map_or_default(|mut held| held.styles.get_or_insert_with(read).clone())
    }

    /// 正在看的那一頁的全部回覆（畫面上太長會截掉）
    pub fn reply(&self) -> String {
        self.held.lock().map_or_default(|held| {
            let turns = held.logs.current().map_or(&[][..], Log::turns);
            let last = held.total.max(turns.len()).saturating_sub(1);
            turns.get(held.chosen.unwrap_or(last)).map_or_default(|one| one.replies.join("\n\n"))
        })
    }

    /// 下次讀到 `session` 時停在第幾問；它可能還沒選到
    pub fn open_at(&self, session: &str, page: usize) {
        if let Ok(mut held) = self.held.lock() {
            held.wanted = Some((session.to_owned(), page));
        }
    }

    /// 下次讀的時候多顯示一批更早的回覆
    pub fn show_earlier(&self) {
        if let Ok(mut held) = self.held.lock() {
            held.earlier = true;
        }
    }

    /// 換頁；`None` 或超過最後一頁是跟著最新的
    pub fn go(&self, chosen: Option<usize>) {
        if let Ok(mut held) = self.held.lock() {
            if held.partial {
                held.wanted = chosen.map(|page| (held.session.clone(), page));
                return;
            }
            let total = held.total;
            held.chosen = chosen.filter(|&page| page.saturating_add(1) < total);
        }
    }
}

/// 放上分頁列與問題（回覆由 `reply` 排版）
pub fn show(window: &AppWindow, page: &Page) {
    let conversation = window.global::<Conversation<'_>>();
    sync(&conversation.get_entries(), page.entries.to_vec(), PartialEq::eq, |model| conversation.set_entries(model));
    conversation.set_paged(page.paged);
    conversation.set_current(i32::try_from(page.index).unwrap_or_default());
    conversation.set_loading(page.partial);
    conversation.set_earlier(i32::try_from(page.earlier).unwrap_or(i32::MAX));
    conversation.set_question(page.question.as_str().into());
    links::show(window, &page.refs);
    conversation.set_answer(page.replies.join("\n\n").into());
}

pub fn bind(window: &AppWindow, gui: &Rc<Gui>) {
    reply::bind(window, gui);
    links::bind(window, gui);
    quote::bind(window, gui);
    goal::bind(window, gui);
    let copied = Rc::clone(gui);
    window.global::<Conversation<'_>>().on_copy_reply(move || inspector::copy_text(&copied, &copied.turns.reply()));
    let earlier = Rc::clone(gui);
    window.global::<Conversation<'_>>().on_show_earlier(move || show_earlier(&earlier));
    let chosen = Rc::clone(gui);
    window.global::<Conversation<'_>>().on_go(move |page| jump(&chosen, usize::try_from(page).ok()));
}

/// 很長的送出訊息展開，或只露出開頭
pub fn unfold(gui: &Gui, open: bool) {
    if let Some(window) = gui.window.upgrade() {
        window.global::<Conversation<'_>>().set_expanded(open);
    }
}

/// 這一頁多顯示一批更早的回覆
pub fn show_earlier(gui: &Gui) {
    gui.turns.show_earlier();
    gui.refresh();
}

/// 換頁後馬上重讀
pub fn jump(gui: &Gui, page: Option<usize>) {
    gui.turns.go(page);
    gui.refresh();
}

#[cfg(test)]
mod tests {
    use std::fs;

    use am_chat::turns::Turn;

    use super::{REPLIES, REPLIES_CHARS, entries, pending, start_of, windowed};
    use crate::actions::Context;
    use crate::model::session::store::PROMPT;
    use crate::model::session::{Exit, State};

    #[test]
    fn a_message_that_never_reached_claude_is_still_shown() {
        let root = tempfile::tempdir().unwrap();
        let context = Context::at(root.path());
        for folder in [context.store.data_directory("one"), context.store.state_directory("one")] {
            fs::create_dir_all(folder).unwrap();
        }
        fs::write(context.store.data_directory("one").join(PROMPT), "/compact  names\n").unwrap();
        let shown = |last: Option<&str>| {
            let last = last.map(|text| Turn { question: text.to_owned(), ..Turn::default() });
            let state = context.store.state("one").unwrap();
            (state, pending(&context, "one", state, last.as_ref()).map(|turn| turn.question))
        };
        let words = Some("/compact  names".to_owned());
        assert_eq!(shown(Some("earlier")), (State::Interrupted, words.clone()));
        let exit = Exit { code: Some(1), ..Exit::default() };
        context.store.save_exit("one", &exit).unwrap();
        assert_eq!(shown(None), (State::Failed, words));
        assert_eq!(shown(Some("/compact names")), (State::Failed, None), "已經在對話裡");
        context.store.save_exit("one", &Exit { cut: true, ..Exit::default() }).unwrap();
        assert_eq!(shown(Some("said in the terminal")), (State::Interrupted, None));
        context.store.save_exit("one", &Exit { code: Some(0), ..Exit::default() }).unwrap();
        assert_eq!(shown(Some("earlier")), (State::Done, None));
    }

    #[test]
    fn the_list_runs_from_the_newest_back_and_keeps_each_number() {
        let turn = |text: &str| Turn { question: text.to_owned(), ..Turn::default() };
        let turns = [turn("Mon"), turn("二\n第二行"), turn("Wed")];
        let all: Vec<&Turn> = turns.iter().collect();
        let found = entries(&all);
        let shown: Vec<(i32, &str)> = found.iter().map(|one| (one.number, one.text.as_str())).collect();
        assert_eq!(shown, [(3, "Wed"), (2, "二\n第二行"), (1, "Mon")]);
    }

    #[test]
    fn many_replies_are_loaded_a_batch_at_a_time() {
        let mut replies = vec!["x".to_owned(); 50];
        let mut shown = None;
        assert_eq!(windowed(&mut shown, 3, &replies, false), 30);
        // 有新的回覆：開頭先不動，多出一批才往後移
        replies.resize(70, "x".to_owned());
        assert_eq!(windowed(&mut shown, 3, &replies, false), 30);
        replies.push("x".to_owned());
        assert_eq!(windowed(&mut shown, 3, &replies, false), 71 - REPLIES);
        // 載入過更早的就留著
        assert_eq!(windowed(&mut shown, 3, &replies, true), 31);
        replies.resize(200, "x".to_owned());
        assert_eq!(windowed(&mut shown, 3, &replies, false), 31);
        assert_eq!(windowed(&mut shown, 3, &replies, true), 11);
        assert_eq!(windowed(&mut shown, 3, &replies, true), 0);
        assert_eq!(windowed(&mut shown, 3, &replies, true), 0);
        // 換一問重算
        assert_eq!(windowed(&mut shown, 4, &replies[..5], false), 0);
        assert_eq!(windowed(&mut shown, 5, &[], false), 0);
        // 很長的回覆照字數算，至少有一則
        let long = vec!["字".repeat(REPLIES_CHARS); 3];
        assert_eq!((start_of(&long, 3, 1), start_of(&long, 3, 2)), (2, 1));
    }
}
