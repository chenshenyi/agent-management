//! 額度用完的偵測：`claude -p --output-format stream-json` 的 `rate_limit_event`（2026-12-18 實測有 `status`、
//! `resetsAt`、`unifiedWindows.five_hour／seven_day` 的使用率）。畫面上的目前用量看 `quota`。

use serde_json::Value;

/// 一段額度（5 小時或 7 天）
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Window {
    /// 用掉的比例，0～1
    pub utilization: f64,
    /// Unix 秒
    pub resets_at: i64,
}

#[derive(Debug, Clone, Default, PartialEq)]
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
    #[must_use]
    pub fn exhausted_until(&self) -> Option<i64> {
        let windows = [self.five_hour, self.seven_day];
        let full = windows.into_iter().flatten().filter(|one| one.utilization >= 1.0).map(|one| one.resets_at).max();
        full.or_else(|| self.resets_at.filter(|_| self.status == "rejected"))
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

#[cfg(test)]
mod tests {
    use super::parse;

    /// 真的 claude 2.1.352 撞到 5 小時上限時的事件（對本機假 API 回 429 錄的）
    #[test]
    fn real_rejected_event_gives_the_reset_time() {
        let output = r#"{"type":"rate_limit_event","rate_limit_info":{"status":"rejected","resetsAt":1797569458,"rateLimitType":"five_hour","isUsingOverage":false,"unifiedWindows":{"five_hour":{"utilization":1,"resetsAt":1797569458,"status":"rejected"},"seven_day":{"utilization":0.3,"resetsAt":1797655858,"status":"allowed"}}}}"#;
        assert_eq!(parse(output).unwrap().exhausted_until(), Some(1_797_569_458));
    }

    #[test]
    fn last_event_wins_and_full_windows_count() {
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
        assert!(parse("boom").is_none());
    }
}
