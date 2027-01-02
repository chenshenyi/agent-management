//! 每個啟動的 claude 帶著的技能：一份一個 markdown 檔，`{CLI}` 換成命令列的路徑。
//! 內文固定用英文，不隨介面語言：每個 session 都要讀，英文的 token 最少，也不會有譯文落後的時候；翻譯的只有決定何時用的那一句。

use serde_json::json;

use am_core::locale::{Msg, msg};

/// 一份技能
pub struct Skill {
    /// 屬於哪個 plugin；空的是一定要有，空白隔開的是有任一個在用就要
    pub owner: &'static str,
    pub name: &'static str,
    /// 每個 session 一開始就看得到的那一句：做什麼、什麼時候用
    pub about: Msg,
    body: &'static str,
}

impl Skill {
    /// `SKILL.md` 的全文
    pub fn text(&self, cli: &str) -> String {
        let Self { name, about, body, .. } = self;
        // 說明裡常有冒號，寫成有引號的 YAML（跟 JSON 的字串寫法一樣）
        format!("---\nname: {name}\ndescription: {}\n---\n\n{}", json!(about.tr()), body.replace("{CLI}", cli))
    }
}

pub const SKILLS: [Skill; 6] = [
    Skill {
        owner: "todo",
        name: "todo",
        about: msg(
            "Record things found while working that should be handled later in the To-do list in Agent Management's right sidebar, and check them off when done. Use it for tests to add, code to refactor, problems to follow up, work left unfinished this time, or when the user asks you to note something down.",
        ),
        body: include_str!("todo.md"),
    },
    Skill {
        owner: "approval",
        name: "approval",
        about: msg(
            "Hand anything that goes out or is hard to take back to the user for approval first: pushing branches; opening, editing (title, labels, reviewers), commenting on, reviewing, approving, merging or closing PRs, MRs and issues; rerunning pipelines; publishing releases; creating, commenting on or moving Jira issues; proposing features or plans. Also use it to ask the user a question with options when you need a decision. Unless the user clearly told you to do it directly, use this instead of running git push, gh, glab or acli yourself.",
        ),
        body: include_str!("approval.md"),
    },
    Skill {
        owner: "acceptance",
        name: "acceptance",
        about: msg(
            "Ask the user to test something and tell you whether it passes, with screenshots on the card when you have them. Use it after finishing a change the user should try, or before calling something accepted.",
        ),
        body: include_str!("acceptance.md"),
    },
    Skill {
        owner: "heavy",
        name: "heavy",
        about: msg(
            "Run commands that keep the CPU or memory busy through the queue of this computer, so that several agents do not overload it at once: full builds, whole test suites, linting a whole project, Docker image builds, bundling, large data processing, local model runs. Use it before running any such command, instead of running it directly.",
        ),
        body: include_str!("heavy.md"),
    },
    Skill {
        owner: "ios-simulator android-emulator",
        name: "device",
        about: msg(
            "Build an iOS or Android app, run it on the simulator or emulator of this worktree, take screenshots and ask the user to accept it with those screenshots. Use it after changing an iOS or Android app, whenever you need to see the app running, or before asking the user to test it.",
        ),
        body: include_str!("device.md"),
    },
    Skill {
        owner: "",
        name: "sessions",
        about: msg(
            "Work with other Claude Code sessions in Agent Management: start one in its own worktree, hand it a task, wait for it, read its result, send it a message, or report to the session that started you. Use it when the user asks to split work over several sessions, to run things in parallel, or to check on or talk to another session.",
        ),
        body: include_str!("sessions.md"),
    },
];

#[cfg(test)]
mod tests {
    use super::SKILLS;

    /// 說明是一行；每份都說得出命令列在哪裡，而且換掉之後沒有漏的
    #[test]
    fn every_skill_is_one_complete_file() {
        for skill in &SKILLS {
            let text = skill.text("/bin/am");
            assert!(text.starts_with(&format!("---\nname: {}\ndescription: \"", skill.name)));
            assert!(!skill.about.source().contains('\n'), "{}", skill.name);
            assert!(text.contains("starts with `/bin/am`") && !text.contains("{CLI}"), "{}", skill.name);
        }
    }

    /// 每個 session 都要讀，不要越寫越長
    #[test]
    fn skills_stay_short() {
        for skill in &SKILLS {
            assert!(skill.body.len() < 5500, "{}: {}", skill.name, skill.body.len());
        }
    }
}
