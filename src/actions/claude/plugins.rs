//! Claude Code 自己的 plugin（跟本程式的 extension 是兩回事）：清單、啟用、停用、更新、安裝。
//! 改的是 Claude Code 的設定，在終端機自己開的 claude 也一起變。

use std::cmp::Reverse;

use serde::Deserialize;

use super::{CHANGE, LOOK, done, plain, run};
use crate::actions::Context;
use crate::actions::conversation::allowed::refuse_agents;
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::trf;

/// Claude Code 內建的那些，代號的結尾
const BUILTIN: &str = "@builtin";

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Installed {
    /// `名稱@市集`
    pub id: String,
    pub version: String,
    /// `user`、`project`、`local`
    pub scope: String,
    pub enabled: bool,
    pub display_name: String,
    pub summary: String,
}

impl Installed {
    pub fn title(&self) -> &str {
        let name = self.id.split_once('@').map_or(self.id.as_str(), |(name, _)| name);
        if self.display_name.is_empty() { name } else { &self.display_name }
    }

    /// 附在 Claude Code 裡的：只能啟用、停用
    pub fn builtin(&self) -> bool {
        self.id.ends_with(BUILTIN)
    }

    /// 給人看的一行：說明，或市集與版本
    pub fn detail(&self) -> String {
        if self.builtin() {
            return self.summary.clone();
        }
        let market = self.id.split_once('@').map_or("", |(_, market)| market);
        [market, self.version.as_str()].into_iter().filter(|one| !one.is_empty()).collect::<Vec<_>>().join(" · ")
    }
}

/// 市集裡的一個
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Offer {
    pub plugin_id: String,
    pub name: String,
    pub description: String,
    pub marketplace_name: String,
    source: Source,
    pub install_count: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(untagged)]
enum Source {
    /// 在市集的 repo 裡
    Inside(String),
    Elsewhere(Place),
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
struct Place {
    url: String,
    repo: String,
    path: String,
    sha: String,
    /// 由本機的命令決定的
    command: String,
}

impl Default for Source {
    fn default() -> Self {
        Self::Elsewhere(Place::default())
    }
}

impl Offer {
    /// 程式從哪裡來，安裝前給使用者看
    pub fn origin(&self) -> String {
        match &self.source {
            Source::Inside(path) => {
                trf!("{path} in the marketplace {market}", path, market = self.marketplace_name)
            }
            Source::Elsewhere(place) if !place.command.is_empty() => {
                trf!("what this command prints: {command}", command = place.command)
            }
            Source::Elsewhere(place) => {
                let address = if place.url.is_empty() { &place.repo } else { &place.url };
                let commit: String = place.sha.chars().take(12).collect();
                let parts = [address.as_str(), place.path.as_str(), commit.as_str()];
                parts.into_iter().filter(|one| !one.is_empty()).collect::<Vec<_>>().join(" · ")
            }
        }
    }

    /// 確認安裝時要看的全部
    pub fn review(&self) -> String {
        let about = if self.description.is_empty() { tr("(no description)") } else { &self.description };
        trf!(
            "{about}\n\nIt comes from {origin}.\n\nA Claude Code plugin can add skills, hooks that run commands, and MCP servers, for every folder and also in the terminal. Install it only if you trust the source.",
            about,
            origin = self.origin()
        )
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Listing {
    available: Vec<Offer>,
}

fn unreadable() -> Problem {
    Problem::Fatal(tr("Could not read the list from claude (it may be too old)").to_owned())
}

pub fn installed(context: &Context) -> Outcome<Vec<Installed>> {
    let text = done(context, &["plugin", "list", "--json"], LOOK, None)?;
    let mut found: Vec<Installed> = serde_json::from_str(&text).map_err(|_error| unreadable())?;
    found.sort_by_key(Installed::builtin);
    Ok(found)
}

/// 市集裡可以裝的，裝的人多的在前
pub fn available(context: &Context) -> Outcome<Vec<Offer>> {
    let text = done(context, &["plugin", "list", "--available", "--json"], LOOK, None)?;
    let mut found = serde_json::from_str::<Listing>(&text).map_err(|_error| unreadable())?.available;
    found.sort_by_key(|one| Reverse(one.install_count));
    Ok(found)
}

/// 名稱或說明包含每一個字的
pub fn search(offers: &[Offer], words: &str, limit: usize) -> Vec<Offer> {
    let words: Vec<String> = words.split_whitespace().map(str::to_lowercase).collect();
    let matches = |one: &&Offer| {
        let text = format!("{} {}", one.plugin_id, one.description).to_lowercase();
        words.iter().all(|word| text.contains(word))
    };
    offers.iter().filter(matches).take(limit).cloned().collect()
}

fn find(context: &Context, id: &str) -> Outcome<Installed> {
    let mut all = installed(context)?;
    let index = all.iter().position(|one| one.id == id);
    index.map(|index| all.swap_remove(index)).ok_or_else(|| {
        Problem::Refused(trf!("Claude Code has no plugin {id}; use the full name, such as name@marketplace", id))
    })
}

fn change(context: &Context, verb: &str, id: &str, more: &[&str]) -> Outcome {
    let one = find(context, plain(id)?)?;
    let scope: &[&str] = if one.scope.is_empty() { &[] } else { &["-s", &one.scope] };
    done(context, &[&["plugin", verb], scope, more, &[one.id.as_str()]].concat(), CHANGE, None).map(drop)
}

pub fn set_enabled(context: &Context, id: &str, enabled: bool) -> Outcome {
    if enabled {
        refuse_agents()?;
    }
    change(context, if enabled { "enable" } else { "disable" }, id, &[])
}

pub fn update(context: &Context, id: &str) -> Outcome {
    refuse_agents()?;
    change(context, "update", id, &[])
}

pub fn uninstall(context: &Context, id: &str) -> Outcome {
    change(context, "uninstall", id, &[])
}

/// 安裝之前要給使用者看過 [`Offer::review`]。沒帶 `-y`：市集另外要求執行命令時 claude 會拒絕，不替使用者答應
pub fn install(context: &Context, id: &str) -> Outcome {
    refuse_agents()?;
    let answer = run(context, &["plugin", "install", "-s", "user", plain(id)?], CHANGE, None)?;
    if answer.success { Ok(()) } else { Err(Problem::Fatal(answer.reason())) }
}

#[cfg(test)]
mod tests {
    use super::{Installed, Listing, search};

    #[test]
    fn offers_say_where_they_come_from() {
        let text = r#"{"installed":[],"available":[
            {"pluginId":"a@m","name":"a","description":"Review code","marketplaceName":"m","source":"./plugins/a","installCount":3},
            {"pluginId":"b@m","name":"b","marketplaceName":"m","source":{"source":"git-subdir","url":"https://example.com/b.git","path":"p","sha":"0123456789abcdef"}},
            {"pluginId":"c@m","name":"c","marketplaceName":"m","source":{"source":"command","command":"tool path"}}]}"#;
        let offers = serde_json::from_str::<Listing>(text).unwrap().available;
        let origins: Vec<String> = offers.iter().map(super::Offer::origin).collect();
        assert_eq!(
            origins,
            [
                "./plugins/a in the marketplace m",
                "https://example.com/b.git · p · 0123456789ab",
                "what this command prints: tool path"
            ]
        );
        assert!(offers[1].review().contains("example.com"));
        let found = |words: &str| search(&offers, words, 9).into_iter().map(|one| one.name).collect::<Vec<_>>();
        assert_eq!(
            (found("code review"), found("nothing").len(), search(&offers, "", 2).len()),
            (vec!["a".to_owned()], 0, 2)
        );
    }

    #[test]
    fn built_in_ones_are_told_apart() {
        let text = r#"[{"id":"x@m","version":"1.2","scope":"user","enabled":true},
            {"id":"cc-plugin-flag@builtin","version":"unknown","enabled":false,"displayName":"Flags","summary":"Keeps flags"}]"#;
        let found: Vec<Installed> = serde_json::from_str(text).unwrap();
        assert_eq!((found[0].title(), found[0].detail(), found[0].builtin()), ("x", "m · 1.2".to_owned(), false));
        assert_eq!(
            (found[1].title(), found[1].detail(), found[1].builtin()),
            ("Flags", "Keeps flags".to_owned(), true)
        );
    }
}
