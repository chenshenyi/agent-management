//! 對話的目標：Claude Code 的 `/goal`。每次 agent 要停下來時檢查條件，沒達成就繼續做；狀態寫在對話紀錄裡。

use serde_json::Value;

/// 設定目標的指令，後面接條件；接 `clear` 是清掉
pub const GOAL: &str = "/goal";
/// 清掉目標的參數
pub const CLEAR: &str = "clear";
/// 紀錄裡目標的狀態那一種附件
pub(crate) const STATUS: &str = "goal_status";

/// 還在追的目標，或剛達成的那一個
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Goal {
    pub condition: String,
    /// 上一次檢查說為什麼還沒達成，或怎麼看出達成了
    pub reason: String,
    /// 檢查過幾次，也就是做了幾輪
    pub rounds: usize,
    pub met: bool,
}

/// 依紀錄的一筆更新目標；`asked` 是這一筆是使用者的下一問
pub(crate) fn follow(goal: &mut Option<Goal>, entry: &Value, asked: bool) {
    if asked {
        // 達成的那一個留到下一問為止
        goal.take_if(|one| one.met);
        return;
    }
    let Some(status) = entry.get("attachment").filter(|one| one.get("type").and_then(Value::as_str) == Some(STATUS))
    else {
        return;
    };
    let flag = |name: &str| status.get(name).and_then(Value::as_bool) == Some(true);
    let text = |name: &str| status.get(name).and_then(Value::as_str).unwrap_or_default().to_owned();
    // `sentinel` 是使用者下的指令：設定或清掉；沒有的是一次檢查
    if flag("sentinel") {
        *goal = (!flag("met")).then(|| Goal { condition: text("condition"), ..Goal::default() });
        return;
    }
    let rounds = goal.as_ref().map_or(0, |one| one.rounds).saturating_add(1);
    *goal = Some(Goal { condition: text("condition"), reason: text("reason"), rounds, met: flag("met") });
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{Goal, follow};

    #[test]
    fn a_goal_is_followed_until_it_is_met_or_cleared() {
        let status = |met: bool, sentinel: bool, reason: &str| json!({ "type": "attachment", "attachment": { "type": "goal_status", "met": met, "sentinel": sentinel, "condition": "tests pass", "reason": reason } });
        let mut goal = None;
        follow(&mut goal, &status(false, true, ""), false);
        assert_eq!(goal, Some(Goal { condition: "tests pass".to_owned(), ..Goal::default() }));
        follow(&mut goal, &status(false, false, "two fail"), false);
        follow(&mut goal, &json!({ "type": "user" }), true);
        follow(&mut goal, &status(false, false, "one fails"), false);
        let found = goal.clone().unwrap();
        assert_eq!((found.rounds, found.reason.as_str(), found.met), (2, "one fails", false));
        // 達成的留到下一問
        follow(&mut goal, &status(true, false, "all pass"), false);
        assert!(goal.as_ref().is_some_and(|one| one.met && one.rounds == 3));
        follow(&mut goal, &json!({ "type": "user" }), true);
        assert_eq!(goal, None);
        follow(&mut goal, &status(false, true, ""), false);
        follow(&mut goal, &status(true, true, ""), false);
        assert_eq!(goal, None);
    }
}
