//! 網站上的 MR、issue 與 release：送出當下用 `gh`／`glab` 查一次。

use std::path::Path;

use super::{Ask, Reference, Resolved, gone, needs};
use crate::actions::plugins::host;
use crate::actions::remote::review;
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::trf;
use am_forge::Forge;
use am_forge::address::Address;
use am_forge::pull::{self, Issue, Pull};
use am_forge::tracker::release;

/// 網址看得出是哪一家；號碼看資料夾的 remote
fn forges(ask: &Ask<'_>, place: &Path, named: Option<Forge>) -> Outcome<Vec<Forge>> {
    am_forge::set_gitlab_hosts(&ask.context.config.gitlab.hosts);
    let found = named.map_or_else(|| am_forge::hosts(place), |one| vec![one]);
    let used: Vec<Forge> = found.iter().copied().filter(|one| ask.context.enabled(host(*one))).collect();
    match (used.is_empty(), found.first()) {
        (false, _) => Ok(used),
        (true, Some(one)) => needs(ask.context, &[host(*one)]).map(|()| used),
        (true, None) => Err(Problem::Refused(tr("This repo is not on GitHub or GitLab").to_owned())),
    }
}

fn first<T>(forges: &[Forge], look: impl Fn(Forge) -> Result<T, String>) -> Outcome<T> {
    let mut reason = String::new();
    for &forge in forges {
        match look(forge) {
            Ok(found) => return Ok(found),
            Err(problem) => reason = problem,
        }
    }
    Err(Problem::Fatal(trf!("Could not read it from the site: {reason}", reason)))
}

pub(super) fn request(ask: &Ask<'_>, reference: &Reference) -> Outcome<Resolved> {
    let (which, place) = ask.placed(&reference.code);
    // `#7`、`!7` 也收
    let which = which.trim_start_matches(['#', '!']);
    if which.starts_with('-') {
        return Err(gone(reference));
    }
    let forges = forges(ask, &place, Address::parse(which).map(|one| one.forge))?;
    let found = first(&forges, |forge| pull::view(&place, forge, which))?;
    Ok(request_item(ask, &place, &found))
}

pub(super) fn request_item(ask: &Ask<'_>, place: &Path, pull: &Pull) -> Resolved {
    let number = format!("{}{}", pull.address.forge.sigil(), pull.address.number);
    let folder = place.display().to_string();
    let branches = format!("{} → {}", pull.branch, pull.base);
    let facts = [("state", pull.state.label()), ("branch", branches.as_str())];
    let mut commands = Vec::new();
    if ask.context.enabled(review::PLUGIN) {
        commands.push(vec!["review", "open", &pull.url, "--dir", &folder]);
        commands.push(vec!["review", "show", &pull.url, "--dir", &folder]);
    }
    if ask.context.enabled("approval") {
        commands.push(vec!["approval", "kinds"]);
    }
    let label = format!("{number} {}", pull.title);
    let item = Ask::item("mr", (&pull.url, &label), &facts, &commands);
    Resolved { label, icon: "pull-request", item }
}

pub(super) fn issue(ask: &Ask<'_>, reference: &Reference) -> Outcome<Resolved> {
    let (which, place) = ask.placed(&reference.code);
    let which = which.trim_start_matches('#');
    if which.starts_with('-') {
        return Err(gone(reference));
    }
    let named = Issue::forge_of(which);
    let forges = forges(ask, &place, named)?;
    let found = first(&forges, |forge| pull::issue(&place, forge, which))?;
    Ok(issue_item(ask, &found))
}

pub(super) fn issue_item(ask: &Ask<'_>, issue: &Issue) -> Resolved {
    let label = format!("#{} {}", issue.number, issue.title);
    let facts = [("state", issue.state.as_str()), ("description", issue.body.as_str())];
    let commands = if ask.context.enabled("approval") { vec![vec!["approval", "kinds"]] } else { Vec::new() };
    let item = Ask::item("issue", (&issue.url, &label), &facts, &commands);
    Resolved { label, icon: "issue", item }
}

pub(super) fn release(ask: &Ask<'_>, reference: &Reference) -> Outcome<Resolved> {
    let (tag, place) = ask.placed(&reference.code);
    let found = first(&forges(ask, &place, None)?, |forge| release::one(&place, forge, tag))?;
    let facts = [("tag", found.tag.as_str()), ("published", found.at.as_str()), ("notes", found.body.as_str())];
    let item = Ask::item("release", (&found.url, &found.title), &facts, &[]);
    Ok(Resolved { label: found.title, icon: "tag", item })
}
