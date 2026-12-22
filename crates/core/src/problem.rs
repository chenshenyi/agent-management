//! 錯誤模型：有副作用的函式回傳 `Outcome<T>`，只在 `main` 決定結束碼。

use crate::trf;
use std::fmt;
use std::path::Path;

/// 結束碼：0 成功、1 一般錯誤、2 用法錯誤（clap）、3 拒絕（目前的狀態不允許，什麼都沒改）
const EXIT_FAILED: u8 = 1;
const EXIT_REFUSED: u8 = 3;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Problem {
    /// 無法完成
    Fatal(String),
    /// 目前的狀態不允許（例：session 還在跑），什麼都沒改
    Refused(String),
}

impl Problem {
    /// 把 I/O 或解析錯誤寫成「哪一步、哪個檔案、原因」
    pub fn io(step: &str, path: &Path, error: &impl fmt::Display) -> Self {
        Self::Fatal(trf!("Could not {step} {path}: {error}", step, path = path.display(), error))
    }

    #[must_use]
    pub const fn exit_code(&self) -> u8 {
        match self {
            Self::Fatal(_) => EXIT_FAILED,
            Self::Refused(_) => EXIT_REFUSED,
        }
    }
}

impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Fatal(message) | Self::Refused(message) => f.write_str(message),
        }
    }
}

pub type Outcome<T = ()> = Result<T, Problem>;
