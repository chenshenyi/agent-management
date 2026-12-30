//! 選項是代號的設定，視窗上顯示的名稱。寫進設定檔與命令列的仍是代號。

use am_core::locale::{Msg, msg};

const NAMES: [(&str, &str, Msg); 15] = [
    ("terminal.open_in", "app", msg("Terminal app")),
    ("terminal.open_in", "window", msg("In this window")),
    ("claude.permission_mode", "acceptEdits", msg("Accept file edits")),
    ("claude.permission_mode", "auto", msg("Automatic")),
    ("claude.permission_mode", "bypassPermissions", msg("Skip all permission checks")),
    ("claude.permission_mode", "manual", msg("Ask every time")),
    ("claude.permission_mode", "dontAsk", msg("Deny without asking")),
    ("claude.permission_mode", "plan", msg("Plan only")),
    ("claude.when_denied", "ask", msg("Wait for my answer")),
    ("claude.when_denied", "terminal", msg("Open a terminal")),
    ("claude.when_denied", "notice", msg("Deny and tell me")),
    ("claude.on_limit", "resume", msg("Continue after the reset")),
    ("claude.on_limit", "notice", msg("Stop there")),
    ("claude.entrypoint", "default", msg("What Claude Code reports")),
    ("claude.entrypoint", "agent-management", msg("This app's name")),
];

/// 設定 `key` 的值 `code` 在視窗上叫什麼；沒有另外取名的是 `None`
pub fn value_name(key: &str, code: &str) -> Option<&'static Msg> {
    NAMES.iter().find(|(of, value, _)| *of == key && *value == code).map(|(.., name)| name)
}

#[cfg(test)]
mod tests {
    use super::{NAMES, value_name};
    use crate::model::settings::{Kind, SETTINGS};

    #[test]
    fn every_value_of_a_named_setting_has_a_name() {
        for setting in SETTINGS {
            let Kind::Choice(values) = setting.kind else {
                continue;
            };
            for value in values {
                assert!(value_name(setting.key, value).is_some(), "{} = {value}", setting.key);
            }
        }
        for (key, value, _) in NAMES {
            let known = SETTINGS
                .iter()
                .any(|one| one.key == key && matches!(one.kind, Kind::Choice(all) if all.contains(&value)));
            assert!(known, "{key} = {value}");
        }
    }
}
