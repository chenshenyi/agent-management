//! Claude Code 的 Stop hook：收下回報；無頭執行時格式不對就要求重寫一次。

use jiff::Timestamp;
use serde::Deserialize;
use serde_json::json;

use super::FORMAT_VERSION;
use super::report::{self, Delivery};
use super::store::Store;
use crate::system::problem::{Outcome, Problem};

#[derive(Debug, Deserialize)]
struct Input {
    #[serde(default)]
    last_assistant_message: String,
    /// 這次停下是 Stop hook 擋下後的再一次
    #[serde(default)]
    stop_hook_active: bool,
}

/// 處理 hook 的 stdin；回傳值是要印到 stdout 的回應
pub fn handle(store: &Store, id: &str, enforce: bool, input: &str) -> Outcome<Option<String>> {
    let input: Input =
        serde_json::from_str(input).map_err(|error| Problem::Fatal(format!("hook 輸入不是預期的格式：{error}")))?;
    let parsed = report::parse(&input.last_assistant_message);
    let (report, problem, raw) = match parsed {
        Ok(report) => (Some(report), None, None),
        // 終端機裡的一般對話不要求回報，保留之前收到的
        Err(_) if !enforce => return Ok(None),
        Err(reason) if !input.stop_hook_active => {
            let reason = format!("{reason}。請依系統提示的格式，以一個 agent-result 區塊重新回報結果。");
            return Ok(Some(json!({ "decision": "block", "reason": reason }).to_string()));
        }
        Err(reason) => (None, Some(reason), Some(input.last_assistant_message)),
    };
    let received_at = Timestamp::now().to_string();
    store.save_delivery(id, &Delivery { version: FORMAT_VERSION, received_at, report, problem, raw })?;
    Ok(None)
}

#[cfg(test)]
mod tests {
    use std::fs;

    use serde_json::json;

    use super::handle;
    use crate::model::session::store::Store;

    fn input(message: &str, active: bool) -> String {
        json!({ "last_assistant_message": message, "stop_hook_active": active }).to_string()
    }

    #[test]
    fn blocks_once_then_records_the_problem() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::new(root.path(), root.path(), root.path());
        fs::create_dir_all(store.data_directory("one")).unwrap();

        assert!(handle(&store, "one", true, &input("好了", false)).unwrap().unwrap().contains("block"));
        assert!(store.delivery("one").unwrap().is_none());
        assert_eq!(handle(&store, "one", true, &input("好了", true)).unwrap(), None);
        assert_eq!(store.delivery("one").unwrap().unwrap().raw.as_deref(), Some("好了"));
    }

    #[test]
    fn terminal_chat_keeps_the_previous_report() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::new(root.path(), root.path(), root.path());
        fs::create_dir_all(store.data_directory("one")).unwrap();
        let good = "```agent-result\n{\"status\":\"done\",\"summary\":\"好\"}\n```";

        handle(&store, "one", false, &input(good, false)).unwrap();
        assert_eq!(handle(&store, "one", false, &input("閒聊", false)).unwrap(), None);
        assert!(store.delivery("one").unwrap().unwrap().report.is_some());
    }
}
