//! Claude Code 的 MCP 伺服器：清單與連線狀態、新增、移除、登入，以及在本程式裡停用。
//! 網址只留主機；網址的其餘部分、指令的參數、標頭與環境變數可能是金鑰，不顯示、不寫進錯誤訊息，也不放在命令列參數裡。

use std::cmp::Reverse;

use serde::Deserialize;
use serde_json::{Map, Value, json};

use super::off::{self, Kind};
use super::{LOOK, done, plain, run};
use crate::actions::Context;
use crate::actions::conversation::allowed::refuse_agents;
use crate::actions::session::open;
use crate::model::session::claude::quote;
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::trf;

/// 連到伺服器的方式；`stdio` 是在這台電腦執行一個指令
pub const TYPES: [&str; 3] = ["http", "sse", "stdio"];

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Server {
    pub name: String,
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(rename = "displayUrl")]
    pub address: String,
    /// 照 Claude Code 的寫法，例：`connected`、`failed`
    pub state: String,
    #[serde(skip)]
    pub enabled: bool,
}

impl Server {
    /// 登入得了的：不是本機指令，而且還沒連上
    pub fn can_sign_in(&self) -> bool {
        self.kind != "stdio" && self.state.contains("auth")
    }

    /// 在這台電腦的 Claude Code 設定裡，移除得掉；claude.ai 帳號的與 plugin 帶來的不行
    pub fn removable(&self) -> bool {
        !self.name.starts_with("claude.ai ") && !self.name.starts_with("plugin:")
    }

    pub fn state_label(&self) -> &str {
        match self.state.as_str() {
            _ if !self.enabled => tr("Turned off"),
            "connected" => tr("Connected"),
            "failed" => tr("Could not connect"),
            "tools-failed" => tr("Connected, but its tools could not be listed"),
            "pending-approval" => tr("Waiting for approval in the terminal"),
            "not-checked" | "" => tr("Not checked"),
            _ if self.can_sign_in() => tr("Needs signing in"),
            other => other,
        }
    }
}

/// 只留通訊協定與主機：帳號、路徑與 `?` 之後都可能是金鑰（有些服務把 token 放在路徑裡）
fn without_secrets(address: &str) -> String {
    let (scheme, rest) = address.split_once("://").unwrap_or(("", address));
    let place = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let host = place.rsplit('@').next().unwrap_or_default();
    let more = if place.len() < rest.trim_end_matches('/').len() { "/…" } else { "" };
    if scheme.is_empty() { format!("{host}{more}") } else { format!("{scheme}://{host}{more}") }
}

fn parse(text: &str) -> Vec<Server> {
    let lines = text.lines().filter_map(|line| serde_json::from_str::<Server>(line).ok());
    let shown = lines.map(|one| {
        // 本機指令的參數可能帶金鑰
        let address = if one.kind == "stdio" { String::new() } else { without_secrets(&one.address) };
        Server { address, ..one }
    });
    shown.filter(|one| !one.name.is_empty()).collect()
}

/// 問一次現在的狀態：claude 會連到每一個伺服器，所以只在使用者要看的時候查
pub fn list(context: &Context) -> Outcome<Vec<Server>> {
    let answer = run(context, &["mcp", "list", "--json"], LOOK, None)?;
    let mut found = parse(&answer.text);
    if found.is_empty() && !answer.success {
        return Err(Problem::Fatal(tr("claude could not list its MCP servers (it may be too old)").to_owned()));
    }
    let off = off::load(context)?.servers;
    for one in &mut found {
        one.enabled = !off.contains(&one.name);
    }
    Ok(found)
}

/// 要新增的
#[derive(Debug, Clone, Default)]
pub struct New {
    pub name: String,
    pub kind: String,
    /// 網址，`stdio` 是指令與參數
    pub target: String,
    /// 一行一個 `名稱=值`：網址的是標頭，`stdio` 的是環境變數
    pub secrets: String,
}

/// 把指令切成參數；引號裡的空白不切
fn words(text: &str) -> Option<Vec<String>> {
    let mut found = Vec::new();
    let mut word: Option<String> = None;
    let mut quote = None;
    for one in text.trim().chars() {
        match (quote, one) {
            (Some(open), _) if one == open => quote = None,
            (None, '\'' | '"') => {
                quote = Some(one);
                word.get_or_insert_default();
            }
            (None, _) if one.is_whitespace() => found.extend(word.take()),
            _ => word.get_or_insert_default().push(one),
        }
    }
    found.extend(word);
    quote.is_none().then_some(found)
}

impl New {
    fn pairs(&self) -> Outcome<Vec<(&str, &str)>> {
        let lines = self.secrets.lines().map(str::trim).filter(|line| !line.is_empty());
        let split = |line: &'_ str| line.split_once('=').map(|(name, _)| name.trim().len());
        // 訊息裡不寫那一行的內容
        lines
            .map(|line| match (split(line), line.split_once('=')) {
                (Some(1..), Some((name, value))) => Ok((name.trim(), value.trim())),
                _ => Err(Problem::Refused(tr("Write headers and variables as NAME=value, one per line").to_owned())),
            })
            .collect()
    }

    /// 錯誤訊息裡拿掉使用者填的值；網址與指令的參數也可能帶金鑰
    fn hidden(&self, text: String) -> String {
        let target = self.target.trim();
        let mut secrets: Vec<String> = words(target).unwrap_or_default().into_iter().skip(1).collect();
        secrets.push(target.to_owned());
        secrets
            .extend(self.secrets.lines().filter_map(|line| line.split_once('=')).map(|(_, one)| one.trim().to_owned()));
        // 長的先換，才不會被裡面的一小段拆開；太短的（`-y`）不是金鑰，換了只會讓訊息看不懂
        secrets.retain(|one| one.len() > 3);
        secrets.sort_by_key(|one| Reverse(one.len()));
        secrets.iter().fold(text, |shown, one| shown.replace(one.as_str(), "•••"))
    }

    fn definition(&self) -> Outcome<Value> {
        let fields: Map<String, Value> =
            self.pairs()?.into_iter().map(|(name, value)| (name.to_owned(), value.into())).collect();
        let refused = |text: &str| Err(Problem::Refused(text.to_owned()));
        let target = self.target.trim();
        if self.kind == "stdio" {
            return match words(target).as_deref() {
                Some([program, args @ ..]) => {
                    Ok(json!({ "type": "stdio", "command": program, "args": args, "env": fields }))
                }
                _ => refused(tr("Write the command that starts the server")),
            };
        }
        if !TYPES.contains(&self.kind.as_str()) {
            let kinds = TYPES.join(", ");
            return Err(Problem::Refused(trf!("The type is one of {kinds}", kinds)));
        }
        if !target.starts_with("https://") && !target.starts_with("http://") {
            return refused(tr("The address has to start with https:// or http://"));
        }
        Ok(json!({ "type": self.kind, "url": target, "headers": fields }))
    }
}

/// 加進 Claude Code 的設定（每個資料夾都能用）。內容從 stdin 給，不出現在行程的參數裡
pub fn add(context: &Context, new: &New) -> Outcome {
    refuse_agents()?;
    let name = plain(&new.name)?;
    let definition = new.definition()?.to_string();
    let answer = run(context, &["mcp", "add-json", "--scope", "user", name, "-"], LOOK, Some(&definition))?;
    if answer.success {
        return Ok(());
    }
    Err(Problem::Fatal(new.hidden(answer.reason())))
}

/// `claude mcp get` 印的 `Scope: User config (…)`
fn scope(text: &str) -> Option<&'static str> {
    let line = text.lines().find_map(|line| line.trim().strip_prefix("Scope:"))?.trim().to_lowercase();
    ["user", "project", "local"].into_iter().find(|one| line.starts_with(one))
}

pub fn remove(context: &Context, name: &str) -> Outcome {
    let name = plain(name)?;
    let found = done(context, &["mcp", "get", name], LOOK, None)?;
    let place = scope(&found).map_or_default(|one| vec!["-s", one]);
    done(context, &[&["mcp", "remove"], place.as_slice(), &[name]].concat(), LOOK, None)?;
    // 之後用同一個名稱再加回來的不該還是停用的；agent 移除的不清，不然等於替自己啟用
    if refuse_agents().is_ok() && off::load(context)?.servers.iter().any(|one| one == name) {
        off::set(context, Kind::Server, name, true)?;
    }
    Ok(())
}

/// 只影響本程式啟動的 agent，下一次啟動生效
pub fn set_enabled(context: &Context, name: &str, enabled: bool) -> Outcome {
    off::set(context, Kind::Server, name, enabled)
}

/// 在終端機登入：claude 會打開瀏覽器
pub fn sign_in(context: &Context, name: &str) -> Outcome {
    refuse_agents()?;
    let line = format!("{} mcp login {}\n", quote(&context.config.claude.program), quote(plain(name)?));
    open::in_terminal(context, &context.local.home, &line)
}

#[cfg(test)]
mod tests {
    use super::{New, parse, scope, without_secrets, words};

    #[test]
    fn nothing_secret_is_listed() {
        let text = r#"warning
{"name":"docs","type":"http","displayUrl":"https://me:pw@example.com/mcp?token=abc","state":"needs-auth"}
{"name":"local","type":"stdio","displayUrl":"tool --key abc","state":"connected"}
{"name":"claude.ai Notes","type":"claudeai-proxy","state":"connected"}"#;
        let found = parse(text);
        let shown: Vec<_> =
            found.iter().map(|one| (one.address.as_str(), one.can_sign_in(), one.removable())).collect();
        assert_eq!(shown, [("https://example.com/…", true, true), ("", false, true), ("", false, false)]);
    }

    #[test]
    fn a_new_server_is_described_without_repeating_secrets_in_errors() {
        let new = |kind: &str, target: &str, secrets: &str| New {
            name: "x".to_owned(),
            kind: kind.to_owned(),
            target: target.to_owned(),
            secrets: secrets.to_owned(),
        };
        let local = new("stdio", "npx -y 'a b'", "KEY=v=1\n\nOTHER = 2").definition().unwrap();
        let expected = serde_json::json!({ "type": "stdio", "command": "npx", "args": ["-y", "a b"], "env": { "KEY": "v=1", "OTHER": "2" } });
        assert_eq!(local, expected);
        let web = new("http", " https://example.com/mcp ", "Authorization=Bearer x").definition().unwrap();
        assert_eq!(
            (web["url"].as_str(), web["headers"]["Authorization"].as_str()),
            (Some("https://example.com/mcp"), Some("Bearer x"))
        );
        for wrong in [
            new("http", "example.com", ""),
            new("stdio", " ", ""),
            new("other", "https://x", ""),
            new("stdio", "a 'b", ""),
        ] {
            assert!(wrong.definition().is_err());
        }
        let problem = new("http", "https://x", "hunter2").definition().unwrap_err().to_string();
        assert!(!problem.contains("hunter2"));
    }

    #[test]
    fn an_address_keeps_only_its_host() {
        let cases = [
            ("https://example.com/s/token/mcp", "https://example.com/…"),
            ("https://example.com?key=a", "https://example.com/…"),
            ("https://example.com/", "https://example.com"),
            ("https://me:pw@example.com", "https://example.com"),
            ("example.com:80/x", "example.com:80/…"),
        ];
        for (address, shown) in cases {
            assert_eq!(without_secrets(address), shown);
        }
    }

    #[test]
    fn small_parts() {
        assert_eq!(words("a  \"b c\" ''"), Some(vec!["a".to_owned(), "b c".to_owned(), String::new()]));
        assert_eq!(scope("docs:\n  Scope: User config (available in all your projects)\n"), Some("user"));
        assert_eq!(scope("nothing"), None);
    }
}
