//! 一張卡片裡分開回答的部分：驗收的子項目、提問的小題，與暫緩。

use clap::ValueEnum;
use serde::{Deserialize, Serialize};

use am_core::locale::tr;

/// 驗收的一個子項目，或提問的一小題
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Part {
    pub title: String,
    /// 驗收怎麼試
    #[serde(skip_serializing_if = "String::is_empty")]
    pub body: String,
    /// 提問可以選哪些；沒有的用寫的
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub options: Vec<String>,
}

/// 一個子項目試的結果
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ValueEnum)]
#[serde(rename_all = "snake_case")]
pub enum Checked {
    Pass,
    Fail,
    /// Not tested; counts as neither passed nor failed
    Skip,
}

impl Checked {
    pub const ALL: [Self; 3] = [Self::Pass, Self::Fail, Self::Skip];

    pub fn label(self) -> &'static str {
        match self {
            Self::Pass => tr("Passed"),
            Self::Fail => tr("Did not pass"),
            Self::Skip => tr("Not tested"),
        }
    }
}

/// 使用者對一個部分的回答
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PartReply {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub verdict: Option<Checked>,
    /// 選了第幾個，從 1 起算
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pick: Option<usize>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub comment: String,
}

impl PartReply {
    pub const fn answered(&self) -> bool {
        self.verdict.is_some() || self.pick.is_some() || !self.comment.is_empty()
    }
}

/// 沒有照卡片寫的試，用別的方式確認過了
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ValueEnum)]
#[serde(rename_all = "snake_case")]
pub enum Via {
    /// By reading the code
    Review,
    /// In a simulator
    Simulator,
    /// By automated tests
    Test,
}

impl Via {
    pub const ALL: [Self; 3] = [Self::Review, Self::Simulator, Self::Test];

    /// 動作的代號，也是存檔裡的名稱
    pub const fn name(self) -> &'static str {
        match self {
            Self::Review => "review",
            Self::Simulator => "simulator",
            Self::Test => "test",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Review => tr("Confirmed by reading the code"),
            Self::Simulator => tr("Confirmed in a simulator"),
            Self::Test => tr("Confirmed by automated tests"),
        }
    }
}

/// 還不能試：不算等著使用者
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Pause {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub reason: String,
    /// Unix 秒
    pub at: i64,
}
