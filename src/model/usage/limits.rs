//! 訂閱額度：`claude -p --output-format stream-json` 的 `rate_limit_event`（2026-12-18 實測有 `status`、`resetsAt`、
//! `unifiedWindows.five_hour／seven_day` 的使用率）。背景執行完記在 state，狀態列與用量頁顯示最近一次看到的。

use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// state 底下的檔名
pub const FILE: &str = "limits.json";

/// 一段額度（5 小時或 7 天）
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Window {
    /// 用掉的比例，0～1
    pub utilization: f64,
    /// Unix 秒
    pub resets_at: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Limits {
    /// `rejected` 是額度用完、這次沒做
    pub status: String,
    pub resets_at: Option<i64>,
    pub five_hour: Option<Window>,
    pub seven_day: Option<Window>,
}

impl Limits {
    /// 這次失敗是因為額度用完時，什麼時候重置。`status` 不一定是 `rejected`（執行檔的說明提到被擋下時仍可能是
    /// `allowed`），所以用滿的區段也算
    pub fn exhausted_until(&self) -> Option<i64> {
        let windows = [self.five_hour, self.seven_day];
        let full = windows.into_iter().flatten().filter(|one| one.utilization >= 1.0).map(|one| one.resets_at).max();
        full.or_else(|| self.resets_at.filter(|_| self.status == "rejected"))
    }

    /// 還沒重置的那幾段；過期的使用率沒有意義
    #[must_use]
    pub fn current(self, now: i64) -> Self {
        let fresh = |window: Option<Window>| window.filter(|one| one.resets_at > now);
        Self { five_hour: fresh(self.five_hour), seven_day: fresh(self.seven_day), ..self }
    }
}

/// 輸出（一行一個 JSON）裡最後一個 `rate_limit_event`
pub fn parse(output: &str) -> Option<Limits> {
    let info = output.lines().rev().find_map(|line| {
        let value: Value = serde_json::from_str(line).ok()?;
        (value.get("type")?.as_str()? == "rate_limit_event").then(|| value.get("rate_limit_info").cloned())?
    })?;
    let resets = |value: &Value| value.get("resetsAt").and_then(Value::as_i64);
    let window = |name: &str| {
        let one = info.get("unifiedWindows")?.get(name)?;
        Some(Window { utilization: one.get("utilization")?.as_f64()?, resets_at: resets(one)? })
    };
    Some(Limits {
        status: info.get("status").and_then(Value::as_str).unwrap_or_default().to_owned(),
        resets_at: resets(&info),
        five_hour: window("five_hour"),
        seven_day: window("seven_day"),
    })
}

pub fn load(state: &Path) -> Option<Limits> {
    serde_json::from_slice(&fs::read(state.join(FILE)).ok()?).ok()
}

/// 只是顯示用的快取，寫不進去不影響執行
pub fn save(state: &Path, limits: &Limits) {
    if let Ok(bytes) = serde_json::to_vec(limits) {
        drop(fs::write(state.join(FILE), bytes));
    }
}

#[cfg(test)]
mod tests {
    use super::{Window, parse};

    #[test]
    fn last_event_wins_and_expired_windows_are_dropped() {
        let output = r#"{"type":"system"}
{"type":"rate_limit_event","rate_limit_info":{"status":"allowed","resetsAt":100}}
{"type":"rate_limit_event","rate_limit_info":{"status":"rejected","resetsAt":200,"unifiedWindows":{"five_hour":{"utilization":1,"resetsAt":200},"seven_day":{"utilization":0.28,"resetsAt":900}}}}
{"type":"result"}"#;
        let limits = parse(output).unwrap();
        assert_eq!(limits.exhausted_until(), Some(200));
        let full = r#"{"type":"rate_limit_event","rate_limit_info":{"status":"allowed","resetsAt":200,"unifiedWindows":{"seven_day":{"utilization":1.0,"resetsAt":900}}}}"#;
        assert_eq!(parse(full).unwrap().exhausted_until(), Some(900));
        let spare = r#"{"type":"rate_limit_event","rate_limit_info":{"status":"allowed","resetsAt":200}}"#;
        assert_eq!(parse(spare).unwrap().exhausted_until(), None);
        let later = limits.current(500);
        assert_eq!(later.five_hour, None);
        assert_eq!(later.seven_day, Some(Window { utilization: 0.28, resets_at: 900 }));
        assert!(parse("boom").is_none());
    }
}
