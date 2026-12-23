//! Claude Code 的版本、更新與登入狀態。帳號的信箱與組織不讀出來，也不顯示。

use std::path::PathBuf;
use std::time::Duration;

use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{CHANGE, LOOK, PLUGIN, done, folder, run};
use crate::actions::Context;
use crate::actions::session::open;
use crate::model::session::claude::{config_directory, quote};
use crate::system::claude::ask;
use am_core::locale::tr;
use am_core::paths;
use am_core::problem::{Outcome, Problem};
use am_core::{file, trf, trn};

/// 每個發佈頻道現在的版本
const VERSIONS: &str = "https://registry.npmjs.org/-/package/@anthropic-ai/claude-code/dist-tags";
pub const CHANGELOG: &str = "https://github.com/anthropics/claude-code/blob/main/CHANGELOG.md";
const DAY: i64 = 24 * 3600;
/// 登入剩幾天內到期就提醒
const NOTICE: i64 = 3 * DAY;
/// 平常多久看一次登入狀態；正在提醒時看得勤一點，登入之後提醒才會消失
const EVERY: i64 = 6 * 3600;
const EVERY_WHILE_REMINDING: i64 = 5 * 60;

/// 上次查到的登入狀態
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SignIn {
    /// 什麼時候查的（Unix 秒）
    pub checked: i64,
    pub signed_in: bool,
    /// 怎麼登入的，照 Claude Code 的寫法（例：`claude.ai`）
    pub method: String,
    /// 訂閱方案（例：`pro`）；用 API 金鑰時是空的
    pub plan: String,
    /// 什麼時候到期（Unix 秒）；不會到期的沒有
    pub expires: Option<i64>,
}

impl SignIn {
    fn parse(text: &str, now: i64) -> Option<Self> {
        let found: Value = serde_json::from_str(text.get(text.find('{')?..)?).ok()?;
        let word = |name: &str| found.get(name).and_then(Value::as_str).unwrap_or_default().to_owned();
        Some(Self {
            checked: now,
            signed_in: found.get("loggedIn")?.as_bool()?,
            method: word("authMethod"),
            plan: word("subscriptionType"),
            expires: word("loginExpiresAt").parse::<Timestamp>().ok().map(Timestamp::as_second),
        })
    }

    /// 沒登入、已經到期或快到期
    pub fn needs_attention(&self, now: i64) -> bool {
        !self.signed_in || self.expires.is_some_and(|expires| expires.saturating_sub(now) <= NOTICE)
    }

    /// 還有多久到期；不會到期的沒有
    pub fn remaining(&self, now: i64) -> Option<String> {
        let left = self.expires?.saturating_sub(now);
        Some(match left.checked_div(DAY).unwrap_or_default() {
            _ if left <= 0 => tr("The sign-in has expired").to_owned(),
            0 => tr("The sign-in expires within a day").to_owned(),
            days => trn!(days, "The sign-in expires in {days} day" | "The sign-in expires in {days} days"),
        })
    }

    /// 給人看的一行：怎麼登入的與方案
    pub fn label(&self) -> String {
        if !self.signed_in {
            return tr("Not signed in").to_owned();
        }
        let way = if self.plan.is_empty() { self.method.clone() } else { format!("{} · {}", self.method, self.plan) };
        trf!("Signed in ({way})", way)
    }
}

fn path(context: &Context) -> PathBuf {
    context.local.state().join("sign-in.json")
}

/// 上次查到的；還沒查過是 `None`
pub fn saved(context: &Context) -> Option<SignIn> {
    let found: SignIn = file::load(&path(context)).ok()?;
    (found.checked > 0).then_some(found)
}

fn save(context: &Context, found: &SignIn) -> Outcome {
    file::update(&path(context), &context.local.state().join("sign-in.lock"), |one: &mut SignIn| {
        found.clone_into(one);
        Ok(())
    })
}

/// 問 Claude Code 現在的登入狀態並記下來
pub fn check(context: &Context) -> Outcome<SignIn> {
    // 沒登入時結束碼不是 0，照樣有輸出
    let answer = run(context, &["auth", "status", "--json"], LOOK, None)?;
    let found = SignIn::parse(&answer.text, Timestamp::now().as_second())
        .ok_or_else(|| Problem::Fatal(tr("claude did not report the sign-in status (it may be too old)").to_owned()))?;
    save(context, &found)?;
    Ok(found)
}

/// 該再查一次了；背景定時看
pub fn due(context: &Context, now: i64) -> bool {
    context.enabled(PLUGIN)
        && saved(context).is_none_or(|one| {
            let every = if one.needs_attention(now) { EVERY_WHILE_REMINDING } else { EVERY };
            now.saturating_sub(one.checked) >= every
        })
}

/// 登入要處理時的提醒：代號與給人看的一句
pub fn reminder(context: &Context, now: i64) -> Option<(String, String)> {
    let found = saved(context).filter(|one| context.enabled(PLUGIN) && one.needs_attention(now))?;
    let text = if found.signed_in { found.remaining(now)? } else { tr("Not signed in").to_owned() };
    Some((format!("sign-in:{}", found.expires.unwrap_or_default()), text))
}

/// 開終端機登入：claude 會打開瀏覽器
pub fn sign_in(context: &Context) -> Outcome {
    let line = format!("{} auth login\n", quote(&context.config.claude.program));
    open::in_terminal(context, &context.local.home, &line)
}

/// 現在的版本，例：`2.1.356`
pub fn version(context: &Context) -> Outcome<String> {
    let text = done(context, &["--version"], LOOK, None)?;
    Ok(text.split_whitespace().next().unwrap_or_default().to_owned())
}

/// 使用者在 Claude Code 選的發佈頻道
fn channel(context: &Context) -> String {
    let settings: Option<Value> = file::load(&config_directory(&context.local.home).join("settings.json")).ok();
    let chosen = settings.as_ref().and_then(|one| one.get("autoUpdatesChannel")).and_then(Value::as_str);
    chosen.unwrap_or("latest").to_owned()
}

/// 上網查最新的版本；只在使用者按了才查
pub fn newest(context: &Context) -> Outcome<String> {
    let folder = folder(context)?;
    let mut command = paths::command("curl");
    command.args(["--silent", "--show-error", "--fail", "--location", "--max-time", "20", VERSIONS]);
    let answer = ask(command, &folder, Duration::from_secs(30), None).map_err(Problem::Fatal)?;
    if !answer.success {
        return Err(Problem::Fatal(trf!("Could not look up the newest version: {reason}", reason = answer.reason())));
    }
    let found: Option<Value> = serde_json::from_str(&answer.text).ok();
    let version = found.and_then(|one| Some(one.get(channel(context))?.as_str()?.to_owned()));
    version.ok_or_else(|| Problem::Fatal(tr("The answer did not include a version").to_owned()))
}

/// `wanted` 比 `current` 新；讀不懂的只看一不一樣
pub fn newer(current: &str, wanted: &str) -> bool {
    let numbers = |text: &str| text.split('.').map(|part| part.parse::<u64>().ok()).collect::<Option<Vec<_>>>();
    match (numbers(current), numbers(wanted)) {
        (Some(current), Some(wanted)) => wanted > current,
        _ => current != wanted,
    }
}

/// 更新到最新版，回傳 claude 說的
pub fn update(context: &Context) -> Outcome<String> {
    done(context, &["update"], CHANGE, None).map(|text| text.trim().to_owned())
}

/// Claude Code 自己的安裝檢查，照它印的
pub fn doctor(context: &Context) -> Outcome<String> {
    done(context, &["doctor"], LOOK, None).map(|text| text.trim().to_owned())
}

#[cfg(test)]
mod tests {
    use super::{DAY, SignIn, check, due, newer, reminder};
    use crate::actions::Context;

    #[test]
    fn only_what_is_shown_is_kept() {
        let text = r#"{"loggedIn":true,"authMethod":"claude.ai","loginExpiresAt":"2027-01-06T09:27:22.248Z","email":"a@example.com","subscriptionType":"pro"}"#;
        let found = SignIn::parse(text, 5).unwrap();
        assert_eq!((found.label(), found.expires), ("Signed in (claude.ai · pro)".to_owned(), Some(1_799_227_642)));
        assert!(!serde_json::to_string(&found).unwrap().contains("example.com"));
        assert_eq!(SignIn::parse("error", 5), None);
    }

    #[test]
    fn a_sign_in_that_ends_soon_is_a_reminder() {
        let root = tempfile::tempdir().unwrap();
        let context = Context::at(root.path());
        assert!(due(&context, 100) && reminder(&context, 100).is_none());
        let save = |signed_in, expires| {
            let one = SignIn { checked: 100, signed_in, expires, ..SignIn::default() };
            super::save(&context, &one).unwrap();
        };
        save(true, Some(10 * DAY));
        assert!(!due(&context, 1000) && reminder(&context, 1000).is_none());
        let text = |now: i64| reminder(&context, now).map(|(_, text)| text);
        assert_eq!(text(8 * DAY).as_deref(), Some("The sign-in expires in 2 days"));
        assert_eq!(text(11 * DAY).as_deref(), Some("The sign-in has expired"));
        save(false, None);
        assert!(due(&context, 1000));
        assert_eq!(text(1000).as_deref(), Some("Not signed in"));
        save(true, None);
        assert_eq!(text(100 * DAY), None);
    }

    #[test]
    fn a_program_that_cannot_run_is_an_error() {
        let root = tempfile::tempdir().unwrap();
        let mut context = Context::at(root.path());
        context.config.claude.program = "/nowhere/claude".to_owned();
        assert!(check(&context).is_err());
    }

    #[test]
    fn versions_compare_by_number() {
        assert!(newer("2.1.99", "2.1.356") && !newer("2.1.356", "2.1.356") && !newer("2.2.0", "2.1.9"));
        assert!(newer("custom", "2.1.0"));
    }
}
