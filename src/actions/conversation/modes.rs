//! 這個 session 自己的模型、effort、權限模式與輸出風格，以及啟動 claude 時實際用的設定。

use std::fs;
use std::path::Path;

use super::allowed::{self, refuse_agents};
use crate::actions::claude::off;
use crate::actions::{Context, config};
use crate::model::session::Session;
use crate::model::session::claude;
use crate::model::settings::PERMISSION_MODES;
use crate::system::config::Claude;
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::trf;

/// Claude Code 內建的輸出風格（`default` 就是不選）
const STYLES: [&str; 2] = ["Explanatory", "Learning"];

/// 要改的項目：`None` 不動、空字串清掉改回設定
#[derive(Debug, Clone, Copy, Default)]
pub struct Change<'text> {
    pub model: Option<&'text str>,
    pub effort: Option<&'text str>,
    pub mode: Option<&'text str>,
    pub style: Option<&'text str>,
}

impl Change<'_> {
    pub const fn is_empty(&self) -> bool {
        self.model.is_none() && self.effort.is_none() && self.mode.is_none() && self.style.is_none()
    }
}

/// 改這個 session 自己的選擇；下一次啟動才生效
pub fn set(context: &Context, session: &Session, change: Change<'_>) -> Outcome<Session> {
    if let Some(mode) = change.mode.map(str::trim) {
        refuse_agents()?;
        if !mode.is_empty() && !PERMISSION_MODES.contains(&mode) {
            let modes = PERMISSION_MODES.join(", ");
            return Err(Problem::Refused(trf!("No permission mode {mode}; there are {modes}", mode, modes)));
        }
    }
    let current =
        context.store.get(&session.id)?.ok_or_else(|| Problem::Refused(tr("This session is gone").to_owned()))?;
    let pick = |new: Option<&str>, old: Option<String>| match new.map(str::trim) {
        None => old,
        Some("") => None,
        Some(value) => Some(value.to_owned()),
    };
    let changed = Session {
        model: pick(change.model, current.model.clone()),
        effort: pick(change.effort, current.effort.clone()),
        permission_mode: pick(change.mode, current.permission_mode.clone()),
        output_style: pick(change.style, current.output_style.clone()),
        ..current
    };
    context.store.save(&changed)?;
    Ok(changed)
}

/// 啟動這個 session 的 claude 用的設定：自己的選擇蓋過設定，輸出風格、「以後都允許」的規則與停用的技能、MCP 伺服器放進 `--settings`
pub fn launch(context: &Context, session: &Session) -> Claude {
    let mut chosen = claude::for_session(&config::config_for(context, &session.directory).claude, session);
    let rules = allowed::rules(context, &session.directory);
    chosen.extra_args = claude::with_settings(chosen.extra_args, session.output_style.as_deref(), &rules);
    chosen.extra_args = off::apply(context, chosen.extra_args);
    chosen
}

/// 檔案開頭 `name:` 寫的名稱，沒寫就是檔名
fn style_name(path: &Path) -> Option<String> {
    let text = fs::read_to_string(path).ok()?;
    let mut lines = text.lines();
    let front = lines.next().is_some_and(|line| line.trim() == "---");
    let named = lines.take_while(|line| front && line.trim() != "---").find_map(|line| line.strip_prefix("name:"));
    let own = named.map(|name| name.trim().trim_matches(['"', '\'']).to_owned()).filter(|name| !name.is_empty());
    own.or_else(|| Some(path.file_stem()?.to_string_lossy().into_owned()))
}

/// 這個資料夾可以選的輸出風格：內建的，與使用者或 repo 自己寫的
pub fn styles(context: &Context, directory: &Path) -> Vec<String> {
    let places = [claude::config_directory(&context.local.home), directory.join(".claude")];
    let files = places.iter().filter_map(|place| fs::read_dir(place.join("output-styles")).ok()).flatten().flatten();
    let paths = files.map(|entry| entry.path()).filter(|path| path.extension().is_some_and(|one| one == "md"));
    let mut own: Vec<String> = paths.filter_map(|path| style_name(&path)).collect();
    own.sort();
    own.dedup();
    own.retain(|name| !STYLES.contains(&name.as_str()));
    STYLES.iter().map(|&name| name.to_owned()).chain(own).collect()
}

/// 權限模式給人看的名稱；空的是照設定
pub fn mode_label(mode: &str) -> &str {
    match mode {
        "" => tr("default"),
        "plan" => tr("Plan only"),
        "manual" => tr("Ask before every change"),
        "acceptEdits" => tr("Edit files without asking"),
        "auto" => tr("Claude decides when to ask"),
        "dontAsk" => tr("Deny what is not allowed"),
        "bypassPermissions" => tr("Never ask"),
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::{Change, launch, set, styles};
    use crate::actions::{Context, session};

    #[test]
    fn a_session_keeps_its_own_style_until_cleared() {
        let root = tempfile::tempdir().unwrap();
        let context = Context::at(root.path());
        let made = session::create(&context, root.path(), "", "").unwrap();
        assert!(!launch(&context, &made).extra_args.contains(&"--settings".to_owned()));
        let styled = Change { style: Some("Learning"), ..Change::default() };
        let changed = set(&context, &made, styled).unwrap();
        assert!(launch(&context, &changed).extra_args.iter().any(|one| one.contains(r#""outputStyle":"Learning""#)));
        // 只改一項，其他的留著
        let other = set(&context, &made, Change { model: Some("haiku"), ..Change::default() }).unwrap();
        assert_eq!((other.model.as_deref(), other.output_style.as_deref()), (Some("haiku"), Some("Learning")));
        let cleared = set(&context, &made, Change { style: Some(""), ..Change::default() }).unwrap();
        assert_eq!(cleared.output_style, None);
    }

    #[test]
    fn styles_include_the_ones_the_folder_brings() {
        let root = tempfile::tempdir().unwrap();
        let context = Context::at(root.path());
        let own = root.path().join(".claude/output-styles");
        fs::create_dir_all(&own).unwrap();
        fs::write(own.join("a.md"), "---\nname: \"Short answers\"\n---\nBe brief.").unwrap();
        fs::write(own.join("plain.md"), "name: not front matter").unwrap();
        fs::write(own.join("notes.txt"), "x").unwrap();
        assert_eq!(styles(&context, root.path()), ["Explanatory", "Learning", "Short answers", "plain"]);
    }
}
