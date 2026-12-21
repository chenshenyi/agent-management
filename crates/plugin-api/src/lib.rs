//! plugin 與本程式之間的介面。plugin 只交出資料（狀態列的一格、卡片上的字、分頁的列、可以按的動作），
//! 畫面由本程式畫；內建的與市集安裝的實作同一個 [`Plugin`]。

use std::path::PathBuf;
use std::time::Duration;

use serde::{Deserialize, Serialize};

/// 本程式問 plugin 的事
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Method {
    Statusbar,
    Card,
    Tab,
    Action,
    /// 側欄篩選：哪些 repo 與 worktree 符合
    Filter,
}

impl Method {
    /// 外部 plugin 的協定裡寫的名稱
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Statusbar => "statusbar",
            Self::Card => "card",
            Self::Tab => "tab",
            Self::Action => "action",
            Self::Filter => "filter",
        }
    }
}

/// 一次請求除了問什麼之外要帶的東西
#[derive(Debug, Default, Clone)]
pub struct Query {
    pub action: Option<String>,
    pub targets: Vec<Target>,
    /// 分頁：目前看的資料夾、輸入框的字、點的那一列
    pub directory: Option<PathBuf>,
    pub input: Option<String>,
    pub item: Option<String>,
    /// 分頁：目前選到的 session（沒選 session 是 `None`）
    pub session: Option<String>,
}

pub trait Plugin: Send {
    /// 隔多久問一次狀態列與卡片
    fn interval(&self) -> Duration;

    /// 在背景執行緒呼叫，可以慢
    ///
    /// # Errors
    ///
    /// 做不到時的原因，顯示給使用者。
    fn call(&mut self, method: Method, query: &Query) -> Result<Response, String>;
}

/// 側欄上的一個 repo 或 worktree
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Target {
    pub path: String,
    pub branch: String,
}

/// plugin 的回答（外部 plugin 是 stdout 一個 JSON）；每種請求用得到的欄位不同
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
pub struct Response {
    pub text: String,
    /// 狀態列那一格標成作用中
    pub active: bool,
    pub lines: Vec<String>,
    pub actions: Vec<Action>,
    pub message: String,
    pub chips: Vec<Chip>,
    /// 分頁：輸入框的提示字（沒有是不顯示輸入框）與各列
    pub placeholder: String,
    pub rows: Vec<TabRow>,
    /// 分頁：輸入框旁的篩選選單（`Action::section` 分組，`checked` 是開著的）與底部的按鈕
    pub filters: Vec<Action>,
    pub footer: Vec<Action>,
    /// 篩選：符合的路徑（要求裡的 `targets` 的子集）
    pub matches: Vec<String>,
    /// 請主程式在中間欄打開檔案（分頁的資料夾裡的）
    pub open: Option<Open>,
    /// 請主程式在中間欄看分頁那個資料夾（repo）裡的一個 commit，或其中一個檔案的改動
    pub show: Option<Show>,
}

/// 分頁的一列
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
pub struct TabRow {
    pub id: String,
    pub text: String,
    /// 右邊的小字
    pub detail: String,
    pub depth: u32,
    /// 有值就在最前面畫勾選框（值是勾了沒有）；點它送出 `toggle` 動作
    pub checked: Option<bool>,
    /// 勾選框後面的小圖示：`question`、`eye`、`spinner`；空的不畫
    pub icon: String,
    /// 圖示轉圈（進行中）
    pub spin: bool,
    /// 圖示與文字的語意色：`success`、`accent`、`danger`、`warning`、`muted`；空的是一般
    pub tone: String,
    /// 右鍵選單
    pub menu: Vec<Action>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct Show {
    pub commit: String,
    /// 有路徑是那個檔案在這個 commit 的改動，空的是整個 commit
    #[serde(default)]
    pub path: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct Open {
    /// 相對分頁的資料夾
    pub path: String,
    #[serde(default)]
    pub line: u32,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
pub struct Action {
    pub id: String,
    pub title: String,
    /// 目前選中的那一項
    #[serde(default)]
    pub checked: bool,
    /// 篩選選單裡的分組標題；其他地方不用
    #[serde(default)]
    pub section: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct Chip {
    pub path: String,
    pub text: String,
    /// 語意色：`success`、`accent`、`danger`、`warning`、`muted`；空的是一般的小字
    #[serde(default)]
    pub tone: String,
}

#[cfg(test)]
mod tests {
    use super::Method;

    /// 裝好的外部 plugin 靠這些字認得請求
    #[test]
    fn method_names_are_part_of_the_protocol() {
        let names = [Method::Statusbar, Method::Card, Method::Tab, Method::Action, Method::Filter].map(Method::name);
        assert_eq!(names, ["statusbar", "card", "tab", "action", "filter"]);
    }
}

#[cfg(test)]
mod properties {
    use proptest::prelude::*;

    use super::Response;

    proptest! {
        // plugin 回來的是任意位元組：讀不懂就是錯誤，不能 panic
        #[test]
        fn a_plugins_answer_is_untrusted_input(text in "(?s).{0,400}") {
            drop(serde_json::from_str::<Response>(&text));
        }

        #[test]
        fn a_response_survives_the_wire(text in "(?s).{0,60}", message in "(?s).{0,60}", active: bool) {
            let response = Response { text, active, message, ..Response::default() };
            let wire = serde_json::to_string(&response).unwrap();
            prop_assert_eq!(serde_json::from_str::<Response>(&wire).unwrap(), response);
        }
    }
}
