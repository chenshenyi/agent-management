//! 命令列唯一的輸出處。

use serde_json::Value;

#[derive(Debug, Clone, Copy)]
pub struct Output {
    json: bool,
}

impl Output {
    pub const fn new(json: bool) -> Self {
        Self { json }
    }

    /// 只有 `--json` 才用得到的內容，不印就不必花時間查
    pub const fn wants_json(self) -> bool {
        self.json
    }

    /// 不影響結果的問題印到 stderr
    #[expect(clippy::print_stderr, reason = "命令列的警告")]
    pub fn warn(message: &str) {
        eprintln!("{message}");
    }

    /// `--json` 印 `value`，否則印 `lines`
    #[expect(clippy::print_stdout, reason = "命令列唯一的輸出處")]
    pub fn emit(self, value: &Value, lines: &[String]) {
        if self.json {
            println!("{value}");
            return;
        }
        for line in lines {
            println!("{line}");
        }
    }
}
