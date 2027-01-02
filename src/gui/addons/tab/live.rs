//! 一個功能在畫面上的狀態：內容是哪個資料夾的、打到一半的字、說過的話。一個分頁裡的每個功能各有一份。

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

use slint::Timer;

use super::request::Note;

/// 內容屬於誰：資料夾，「改動」（回合）再加 session
pub(super) type Key = (PathBuf, Option<String>);

#[derive(Default)]
pub(super) struct Live {
    /// 目前畫面上是哪裡的內容；不在畫面上是 `None`
    pub shown: RefCell<Option<Key>>,
    pub input: RefCell<String>,
    /// 換了資料夾或離開畫面就加一：舊的回答回來時丟掉
    pub token: Cell<u64>,
    /// 使用者要看的那句話
    pub note: RefCell<Note>,
    /// 其中已經說在狀態列的
    pub told: RefCell<String>,
    /// 上一個請求什麼時候開始、花了多久：定時重讀太慢時拉長間隔
    pub started: Cell<Option<Instant>>,
    pub spent: Cell<Duration>,
    pub typing: Timer,
    /// 打了還沒送出去的欄位：按按鈕或換欄位時先送，才不會漏掉最後幾個字
    pub typed: RefCell<Option<String>>,
    /// 下一個請求的拖放落點（列的代號）
    pub drop_target: RefCell<Option<String>>,
    /// 稍後再問一次（回答說還沒做完）
    pub again: Timer,
    /// 欄位已經照 `shown` 填過：之後輸入框以使用者打的為準
    pub filled: Cell<bool>,
    /// 上次看時這裡用不用得到它；變了就重讀
    pub fits: Cell<Option<bool>>,
}

impl Live {
    /// 換成別的內容：打到一半的與還沒回來的都不要了
    pub(super) fn reset(&self, shown: Option<Key>) {
        self.shown.replace(shown);
        self.token.set(self.token.get().wrapping_add(1));
        self.input.borrow_mut().clear();
        self.typed.take();
        self.typing.stop();
        self.again.stop();
        self.note.take();
        self.told.take();
        self.filled.set(false);
    }
}

#[derive(Default)]
pub(super) struct Lives(RefCell<BTreeMap<String, Rc<Live>>>);

impl Lives {
    pub(super) fn of(&self, feature: &str) -> Rc<Live> {
        Rc::clone(self.0.borrow_mut().entry(feature.to_owned()).or_default())
    }

    pub(super) fn all(&self) -> Vec<(String, Rc<Live>)> {
        self.0.borrow().iter().map(|(name, one)| (name.clone(), Rc::clone(one))).collect()
    }
}
