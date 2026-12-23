//! 整段對話寫成 markdown：只有使用者的訊息與 agent 的回覆。

use am_core::locale::tr;
use am_core::trf;

use crate::turns::Turn;

/// `turns` 是全部的問答，照順序
#[must_use]
pub fn markdown(title: &str, turns: &[Turn]) -> String {
    let mut parts = vec![format!("# {title}")];
    for (index, turn) in turns.iter().enumerate() {
        let number = index.saturating_add(1);
        parts.push(format!("## {}", trf!("Question {number}  {time}", number, time = turn.at).trim_end()));
        parts.push(turn.question.trim().to_owned());
        if !turn.replies.is_empty() {
            parts.push(format!("### {}", tr("Reply")));
            parts.extend(turn.replies.iter().map(|one| one.trim().to_owned()));
        }
    }
    parts.retain(|one| !one.is_empty());
    format!("{}\n", parts.join("\n\n"))
}

#[cfg(test)]
mod tests {
    use super::markdown;
    use crate::turns::Turn;

    #[test]
    fn every_turn_keeps_its_replies_in_order() {
        let turn = |question: &str, replies: &[&str]| Turn {
            question: question.to_owned(),
            replies: replies.iter().map(|one| (*one).to_owned()).collect(),
            at: String::new(),
        };
        let text = markdown("Totals", &[turn("Why?\n", &["Looking", "Because"]), turn("ok", &[])]);
        assert_eq!(
            text,
            "# Totals\n\n## Question 1\n\nWhy?\n\n### Reply\n\nLooking\n\nBecause\n\n## Question 2\n\nok\n"
        );
    }
}
