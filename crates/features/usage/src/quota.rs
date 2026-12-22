//! 訂閱額度的目前用量：`claude -p /usage` 的 `usage_report.rate_limits`。這是本機指令，不呼叫模型、不花額度
//! （2026-12-18 實測）。最近一次查到的記在 state。

use std::path::Path;
use std::{fs, io, process};

use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::Tokens;
use am_core::locale::tr;
use am_core::trf;

/// state 底下的檔名
const FILE: &str = "quota.json";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Limit {
    /// `session`（5 小時）、`weekly_all` 等
    pub kind: String,
    /// 已用的百分比
    pub percent: f64,
    /// Unix 秒；沒有是這一段還沒起算，或剛重置、還沒查到新的
    pub resets_at: Option<i64>,
    /// 只算某個模型的額度時是模型名稱
    pub model: Option<String>,
    /// 這段期間本機對話紀錄裡的 token（不含其他電腦與網頁版）
    #[serde(default, skip_deserializing)]
    pub tokens: Tokens,
}

impl Limit {
    #[must_use]
    pub fn label(&self) -> String {
        match (self.kind.as_str(), &self.model) {
            ("session", _) => tr("Current session (5 hours)").to_owned(),
            ("weekly_all", _) => tr("This week (all models)").to_owned(),
            (_, Some(model)) => trf!("This week ({model})", model),
            (other, None) => other.to_owned(),
        }
    }

    /// 狀態列用的短名稱
    #[must_use]
    pub fn short_label(&self) -> String {
        match (self.kind.as_str(), &self.model) {
            ("session", _) => "session".to_owned(),
            ("weekly_all", _) => "week".to_owned(),
            (_, Some(model)) => format!("week {model}"),
            (other, None) => other.to_owned(),
        }
    }

    /// 5 小時的那一段；其他都是以週計
    #[must_use]
    pub fn is_session(&self) -> bool {
        self.kind == "session"
    }

    /// 一段有多長（秒）
    #[must_use]
    pub fn length(&self) -> i64 {
        let hours = if self.is_session() { 5 } else { 7 * 24 };
        hours * 3600
    }

    /// 這一段從什麼時候開始算
    #[must_use]
    pub fn starts_at(&self) -> Option<i64> {
        self.resets_at.map(|resets| resets.saturating_sub(self.length()))
    }

    /// 還沒有任何用量的一段
    fn idle(kind: &str) -> Self {
        Self { kind: kind.to_owned(), percent: 0.0, resets_at: None, model: None, tokens: Tokens::default() }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Quota {
    /// 查詢的時間（Unix 秒）
    pub updated_at: i64,
    pub limits: Vec<Limit>,
}

/// `/usage` 有沒有當成本機指令執行。舊版可能把它當提示詞送給模型，那樣每查一次都在花額度
#[must_use]
pub fn went_to_model(output: &str) -> bool {
    let events = || output.lines().filter_map(|line| serde_json::from_str::<Value>(line).ok());
    let turned = events().any(|one| one.get("num_turns").and_then(Value::as_u64).is_some_and(|turns| turns > 0));
    let local = events().any(|one| one.get("local_command_run").is_some());
    turned || (!local && events().any(|one| one.get("type").and_then(Value::as_str) == Some("result")))
}

/// `--output-format stream-json` 的輸出
#[must_use]
pub fn parse(output: &str, now: i64) -> Option<Quota> {
    let limits = output.lines().find_map(|line| {
        let value: Value = serde_json::from_str(line).ok()?;
        value.pointer("/usage_report/rate_limits/limits")?.as_array().cloned()
    })?;
    let limit = |one: &Value| {
        let resets: Option<Timestamp> = one.get("resets_at").and_then(Value::as_str).and_then(|text| text.parse().ok());
        Some(Limit {
            kind: one.get("kind")?.as_str()?.to_owned(),
            percent: one.get("percent").and_then(Value::as_f64).unwrap_or_default(),
            resets_at: resets.map(Timestamp::as_second),
            model: one.pointer("/scope/model/display_name").and_then(Value::as_str).map(str::to_owned),
            tokens: Tokens::default(),
        })
    };
    Some(Quota { updated_at: now, limits: limits.iter().filter_map(limit).collect() })
}

/// session 與本週一定列出；已經過了重置時間的歸零，舊的百分比沒有意義
#[must_use]
pub fn load(state: &Path, now: i64) -> Option<Quota> {
    let mut quota: Quota = serde_json::from_slice(&fs::read(state.join(FILE)).ok()?).ok()?;
    for limit in &mut quota.limits {
        if limit.resets_at.is_some_and(|resets| resets <= now) {
            limit.percent = 0.0;
            limit.resets_at = None;
        }
    }
    for (position, kind) in ["session", "weekly_all"].into_iter().enumerate() {
        if !quota.limits.iter().any(|one| one.kind == kind) {
            quota.limits.insert(position.min(quota.limits.len()), Limit::idle(kind));
        }
    }
    Some(quota)
}

/// 把額度寫進 `state`。
///
/// # Errors
///
/// 建資料夾、序列化或寫檔失敗。
pub fn save(state: &Path, quota: &Quota) -> io::Result<()> {
    fs::create_dir_all(state)?;
    // 視窗與命令列可能同時寫，先寫暫存檔再改名
    let temporary = state.join(format!("{FILE}.{}", process::id()));
    fs::write(&temporary, serde_json::to_vec(quota)?)?;
    fs::rename(temporary, state.join(FILE))
}

#[cfg(test)]
mod tests {
    use super::{load, parse, save, went_to_model};

    #[test]
    fn limits_are_read_and_reset_ones_are_dropped() {
        let output = r#"{"type":"system"}
{"type":"assistant","usage_report":{"rate_limits":{"limits":[{"kind":"session","percent":54,"resets_at":"1970-01-01T05:00:00+00:00","scope":null},{"kind":"weekly_all","percent":29,"resets_at":"1970-01-08T00:00:00+00:00","scope":null}]}}}"#;
        let quota = parse(output, 100).unwrap();
        assert_eq!(quota.limits.len(), 2);
        assert_eq!(quota.limits.first().and_then(super::Limit::starts_at), Some(0));
        let root = tempfile::tempdir().unwrap();
        save(root.path(), &quota).unwrap();
        let later = load(root.path(), 6 * 3600).unwrap();
        let seen: Vec<_> = later.limits.iter().map(|one| (one.kind.as_str(), one.resets_at.is_some())).collect();
        assert_eq!(seen, [("session", false), ("weekly_all", true)]);
        // claude 沒回報的那一段也列出來
        let weekly = parse(
            r#"{"usage_report":{"rate_limits":{"limits":[{"kind":"weekly_all","percent":1,"resets_at":null}]}}}"#,
            0,
        );
        save(root.path(), &weekly.unwrap()).unwrap();
        let filled = load(root.path(), 0).unwrap();
        assert_eq!(filled.limits.iter().map(|one| one.kind.as_str()).collect::<Vec<_>>(), ["session", "weekly_all"]);
        assert!(parse("boom", 0).is_none());
        let local = "{\"local_command_run\":{}}\n{\"type\":\"result\",\"num_turns\":0}";
        for (text, expected) in [(local, false), (r#"{"type":"result","num_turns":1}"#, true), ("boom", false)] {
            assert_eq!(went_to_model(text), expected, "{text}");
        }
    }
}
