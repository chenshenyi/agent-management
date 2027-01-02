//! 送給分頁 plugin 的一個請求，與回答裡要使用者看的話留多久。

use am_plugin::{Outcome, Query, Response};

use crate::gui::chrome::said::Tone;

/// 為什麼問
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// 定時重讀，或還沒做完時的再問一次
    Reread,
    /// 主輸入框的字變了：跟重讀一樣只留最新一個，但算使用者做的
    Typed,
    /// 點了一列或做一個動作：一個都不能丟
    Act,
    /// 命令列要做的：換了資料夾也要做完，只是不畫
    Command,
}

impl Kind {
    /// 排在後面的重讀可以取代它
    pub(super) const fn replaceable(self) -> bool {
        matches!(self, Self::Reread | Self::Typed)
    }
}

/// 這個請求的回答能不能請主程式打開網址、改剪貼簿：使用者點了或送出的才行。
/// 邊打字邊送的欄位（`set:`）與拖分隔線（`split:`）也是動作，但沒有人按下什麼
pub(super) fn clicked(kind: Kind, action: Option<&str>) -> bool {
    kind == Kind::Act && !action.is_some_and(|one| one.starts_with("set:") || one.starts_with("split:"))
}

#[derive(Debug)]
pub(super) struct Request {
    pub name: String,
    pub query: Query,
    pub kind: Kind,
    /// 排進來時的世代；換了分頁或資料夾之後才回來的不畫。分頁沒開著時是 `None`
    pub token: Option<u64>,
}

impl Request {
    /// 拖完分隔線送出的位置
    pub(super) fn places_line(&self) -> bool {
        self.query.action.as_deref().is_some_and(|one| one.starts_with("split:"))
    }
}

/// 沒說是哪一種的：內建的都是失敗的原因；外部 plugin 可能是還不認得這個欄位的舊版，不當成失敗
const fn tone(outside: bool, outcome: Outcome) -> Tone {
    match outcome {
        Outcome::Done => Tone::Done,
        Outcome::Unsaid if outside => Tone::Note,
        Outcome::Unsaid | Outcome::Warning => Tone::Problem,
    }
}

/// 分頁上的那句話。動作的結果留到下一個動作；重讀失敗的原因重讀成功就收掉，暫時的失敗才不會一直掛著
#[derive(Debug, Default)]
pub(super) struct Note {
    kept: String,
    /// `kept` 說的是哪一種
    tone: Option<Tone>,
    passing: String,
}

impl Note {
    /// 收下一個回答。`outside` 是外部 plugin：它還沒做完時附的話是進度，不是結果
    pub(super) fn take(&mut self, kind: Kind, outside: bool, answer: &Result<Response, String>) {
        if kind != Kind::Reread {
            self.kept.clear();
        }
        self.passing.clear();
        match answer {
            Err(problem) if kind == Kind::Reread => self.passing.clone_from(problem),
            Err(problem) => self.keep(problem, Tone::Problem),
            Ok(found) if found.message.is_empty() => {}
            Ok(found) if outside && found.pending => self.passing.clone_from(&found.message),
            Ok(found) => self.keep(&found.message, tone(outside, found.outcome)),
        }
    }

    fn keep(&mut self, text: &str, tone: Tone) {
        text.clone_into(&mut self.kept);
        self.tone = Some(tone);
    }

    /// 說在狀態列的：動作的結果
    pub(super) fn said(&self) -> (Tone, &str) {
        (self.tone.unwrap_or(Tone::Problem), &self.kept)
    }

    /// 寫在分頁裡的：這一次沒讀到的原因、還在做什麼。分頁什麼都沒有時（`blank`）也寫為什麼是空的
    pub(super) fn inside(&self, blank: bool) -> &str {
        if blank && self.passing.is_empty() { &self.kept } else { &self.passing }
    }
}

#[cfg(test)]
mod tests {
    use am_plugin::{Query, Response};

    use super::{Kind, Note, Outcome, Request, Tone, clicked};

    #[test]
    fn a_waiting_request_tells_whether_it_moves_a_line() {
        for (action, expected) in [(Some("split:40,20"), true), (Some("commit"), false), (None, false)] {
            let query = Query { action: action.map(str::to_owned), ..Query::default() };
            let one = Request { name: "git".to_owned(), query, kind: Kind::Act, token: Some(1) };
            assert_eq!(one.places_line(), expected, "{action:?}");
        }
    }

    #[test]
    fn only_a_click_or_a_submit_lets_the_host_act() {
        for action in [None, Some("copy"), Some("submit:address"), Some("confirm-remove")] {
            assert!(clicked(Kind::Act, action), "{action:?}");
        }
        for action in [Some("set:address"), Some("split:40")] {
            assert!(!clicked(Kind::Act, action), "{action:?}");
        }
        assert!(!clicked(Kind::Reread, None) && !clicked(Kind::Typed, None) && !clicked(Kind::Command, None));
    }

    /// 外部 plugin 可能是還不認得 `outcome` 的舊版，它說做成了也不能看成失敗
    #[test]
    fn a_message_without_a_kind_is_a_failure_only_from_inside() {
        let tone = |outside, outcome| {
            let mut note = Note::default();
            let answer = Response { message: "x".to_owned(), outcome, ..Response::default() };
            note.take(Kind::Act, outside, &Ok(answer));
            note.said().0
        };
        assert_eq!((tone(false, Outcome::Unsaid), tone(true, Outcome::Unsaid)), (Tone::Problem, Tone::Note));
        for outside in [false, true] {
            assert_eq!((tone(outside, Outcome::Warning), tone(outside, Outcome::Done)), (Tone::Problem, Tone::Done));
        }
    }

    #[test]
    fn a_result_stays_and_a_passing_problem_goes() {
        let said =
            |message: &str, pending| Ok(Response { message: message.to_owned(), pending, ..Response::default() });
        let mut note = Note::default();
        let mut after = |kind, outside, answer: Result<Response, String>| {
            note.take(kind, outside, &answer);
            format!("{}{}", note.inside(false), if note.inside(false).is_empty() { note.said().1 } else { "" })
        };
        assert_eq!(after(Kind::Act, false, said("not committed", true)), "not committed");
        assert_eq!(after(Kind::Reread, false, said("", true)), "not committed");
        assert_eq!(after(Kind::Reread, false, Err("git is busy".to_owned())), "git is busy");
        assert_eq!(after(Kind::Reread, false, said("", false)), "not committed");
        // 背景做完的結果也是重讀時送來的
        assert_eq!(after(Kind::Reread, false, said("pushed", false)), "pushed");
        assert_eq!(after(Kind::Typed, false, said("", false)), "");
        assert_eq!(after(Kind::Act, true, said("Working…", true)), "Working…");
        assert_eq!(after(Kind::Reread, true, said("", false)), "");
    }
}
