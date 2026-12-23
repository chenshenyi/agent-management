//! 「Claude Code」各頁查到的東西變成畫面上的列。

use jiff::Timestamp;

use super::{Found, OFFERS, Page};
use crate::actions::claude::mcp::Server;
use crate::actions::claude::plugins::{self, Installed, Offer};
use crate::actions::claude::skills::Skill;
use crate::actions::claude::status::{self, SignIn};
use crate::gui::main::view::list;
use crate::gui::ui::{ClaudeButton, ClaudeItem};
use am_core::locale::tr;
use am_core::trf;

fn button(id: &str, title: &str) -> ClaudeButton {
    ClaudeButton { id: id.into(), title: title.into(), danger: false }
}

fn danger(id: &str, title: &str) -> ClaudeButton {
    ClaudeButton { danger: true, ..button(id, title) }
}

fn item(id: &str, title: &str, detail: &str, buttons: Vec<ClaudeButton>) -> ClaudeItem {
    ClaudeItem {
        id: id.into(),
        title: title.into(),
        detail: detail.into(),
        buttons: list(buttons),
        ..ClaudeItem::default()
    }
}

fn switch(enabled: bool) -> ClaudeButton {
    if enabled { button("disable", tr("Disable")) } else { button("enable", tr("Enable")) }
}

fn version(found: &Found) -> ClaudeItem {
    let (detail, main) = match &found.newest {
        None => (String::new(), button("newest", tr("Check for updates"))),
        Some(newest) if status::newer(&found.version, newest) => {
            (trf!("{newest} is available", newest), button("update", tr("Update now")))
        }
        Some(_) => (tr("This is the newest version").to_owned(), button("newest", tr("Check for updates"))),
    };
    let title = trf!("Version {version}", version = found.version);
    item("version", &title, &detail, vec![button("changes", tr("What's new")), main])
}

fn sign_in(found: &SignIn, now: i64) -> ClaudeItem {
    let detail = found.remaining(now).unwrap_or_default();
    let again = if found.signed_in { tr("Sign in again…") } else { tr("Sign in…") };
    let shown = item("sign-in", &found.label(), &detail, vec![button("sign-in", again)]);
    ClaudeItem { warning: found.needs_attention(now), ..shown }
}

fn plugin(one: &Installed) -> ClaudeItem {
    let mut buttons = vec![switch(one.enabled)];
    if !one.builtin() {
        buttons.insert(0, danger("uninstall", tr("Uninstall")));
        buttons.insert(1, button("update", tr("Update")));
    }
    let group = if one.builtin() { tr("Part of Claude Code") } else { tr("Installed") };
    let shown = item(&one.id, one.title(), &one.detail(), buttons);
    ClaudeItem { off: !one.enabled, group: group.into(), ..shown }
}

fn offer(one: &Offer) -> ClaudeItem {
    let detail = format!("{} · {}", one.marketplace_name, one.description.lines().next().unwrap_or_default());
    let shown = item(&one.plugin_id, &one.name, &detail, vec![button("install", tr("Install…"))]);
    ClaudeItem { group: tr("Available").into(), ..shown }
}

fn skill(one: &Skill) -> ClaudeItem {
    let buttons = if one.of_plugin { Vec::new() } else { vec![switch(one.enabled)] };
    ClaudeItem { off: !one.enabled, ..item(&one.name, &one.name, &one.detail(), buttons) }
}

fn server(one: &Server) -> ClaudeItem {
    let mut buttons = Vec::new();
    if one.removable() {
        buttons.push(danger("remove", tr("Remove…")));
    }
    if one.enabled && one.can_sign_in() {
        buttons.push(button("sign-in", tr("Sign in…")));
    }
    buttons.push(switch(one.enabled));
    let detail = [one.state_label(), one.kind.as_str(), one.address.as_str()];
    let detail = detail.into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join(" · ");
    let warning = one.enabled && (one.can_sign_in() || one.state.ends_with("failed"));
    ClaudeItem { off: !one.enabled, warning, ..item(&one.name, &one.name, &detail, buttons) }
}

/// 這一頁的列；`words` 是搜尋框的字（只有 plugin 頁）
pub fn of(page: Page, found: &Found, words: &str) -> Vec<ClaudeItem> {
    match page {
        Page::Version => vec![version(found), sign_in(&found.sign_in, Timestamp::now().as_second())],
        Page::Plugins => {
            let installed = found.plugins.iter();
            let missing: Vec<Offer> = found
                .offers
                .iter()
                .flatten()
                .filter(|one| !installed.clone().any(|had| had.id == one.plugin_id))
                .cloned()
                .collect();
            let offers = plugins::search(&missing, words, OFFERS);
            offers.iter().map(offer).chain(installed.map(plugin)).collect()
        }
        Page::Skills => found.skills.iter().map(skill).collect(),
        Page::Servers => found.servers.iter().map(server).collect(),
    }
}

#[cfg(test)]
mod tests {
    use slint::Model as _;

    use super::of;
    use crate::actions::claude::mcp::Server;
    use crate::actions::claude::skills::Skill;
    use crate::gui::settings::claude::{Found, Page};
    use crate::gui::ui::ClaudeItem;

    fn buttons(one: &ClaudeItem) -> Vec<String> {
        one.buttons.iter().map(|one| one.id.to_string()).collect()
    }

    #[test]
    fn only_what_can_be_done_is_offered() {
        let server = |name: &str, state: &str, enabled| Server {
            name: name.to_owned(),
            kind: "http".to_owned(),
            state: state.to_owned(),
            enabled,
            ..Server::default()
        };
        let servers = vec![
            server("docs", "needs-auth", true),
            server("claude.ai Notes", "connected", true),
            server("old", "failed", false),
        ];
        let found = Found { servers, ..Found::default() };
        let rows = of(Page::Servers, &found, "");
        assert_eq!(
            rows.iter().map(buttons).collect::<Vec<_>>(),
            [vec!["remove", "sign-in", "disable"], vec!["disable"], vec!["remove", "enable"]]
        );
        assert_eq!(
            rows.iter().map(|one| (one.warning, one.off)).collect::<Vec<_>>(),
            [(true, false), (false, false), (false, true)]
        );

        let skills = vec![Skill { of_plugin: true, enabled: true, ..Skill::default() }, Skill::default()];
        let listed = of(Page::Skills, &Found { skills, ..Found::default() }, "");
        assert_eq!(listed.iter().map(buttons).collect::<Vec<_>>(), [vec![], vec!["enable".to_owned()]]);
    }

    #[test]
    fn an_update_is_offered_only_when_there_is_one() {
        let found = |newest: Option<&str>| Found {
            version: "2.1.9".to_owned(),
            newest: newest.map(str::to_owned),
            ..Found::default()
        };
        let last = |newest| buttons(&of(Page::Version, &found(newest), "")[0]).pop().unwrap();
        assert_eq!([last(None), last(Some("2.1.9")), last(Some("2.1.10"))], ["newest", "newest", "update"]);
    }
}
