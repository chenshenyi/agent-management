//! pipeline 分頁的列：一筆一張卡片，展開的下面是它的工作（GitLab 照 stage 分組）。

use std::collections::BTreeSet;

use super::{JOB, RUN};
use crate::actions::remote::pipeline::Act;
use am_core::locale::tr;
use am_core::time::ago;
use am_core::trf;
use am_forge::Forge;
use am_forge::runs::{Job, Jobs, Overview, Run, Status, took};
use am_plugin::{Action, TabRow};

/// 一筆的工作查到什麼：還在查，與上次查到的
type Found = (bool, Option<Result<Jobs, String>>);

/// 狀態的圖示；還在跑的另外會轉
pub const fn icon(status: Status) -> &'static str {
    match status {
        Status::Passed => "check",
        Status::Failed => "close",
        Status::Cancelled => "stop",
        Status::Skipped => "minus",
        Status::Manual => "play",
        Status::Running | Status::Waiting | Status::Unknown => "spinner",
    }
}

fn web() -> Action {
    Action::new("web", tr("Open on the web"))
}

/// 現在做得了的操作
fn acts(forge: Forge, status: Status, on_job: bool) -> impl Iterator<Item = Action> {
    let fitting = Act::ALL.into_iter().filter(move |act| act.on_job() == on_job && act.fits(forge, status));
    fitting.map(|act| Action::new(act.name(), act.label()))
}

fn card(forge: Forge, one: &Run, open: bool) -> TabRow {
    // 卡片上只放現在最可能要按的那一個，其他在「⋯」
    let main = [Act::Cancel, Act::RerunFailed].into_iter().find(|act| act.fits(forge, one.status));
    let facts = [one.created.map(ago), one.seconds.map(took)];
    let commit: String = one.commit.chars().take(7).collect();
    let meta = [one.branch.as_str(), &commit].into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>();
    TabRow {
        id: format!("{RUN}{}", one.id),
        card: true,
        expanded: Some(open),
        label: one.label(),
        detail: facts.into_iter().flatten().collect::<Vec<_>>().join(" · "),
        text: if one.title.is_empty() { one.branch.clone() } else { one.title.clone() },
        meta: meta.join(" · "),
        status: one.state.clone(),
        tone: one.status.tone().to_owned(),
        icon: icon(one.status).to_owned(),
        spin: one.status == Status::Running,
        buttons: main.map(|act| Action::new(act.name(), act.label())).into_iter().collect(),
        menu: acts(forge, one.status, false).chain([web()]).collect(),
        ..TabRow::default()
    }
}

fn job(forge: Forge, one: &Job, depth: u32) -> TabRow {
    let mut menu = vec![Action::new("log", tr("View log"))];
    let mut buttons = Vec::new();
    if one.status == Status::Failed {
        let send = Action::new("send", tr("Send the log to the agent"));
        buttons.push(send.clone().icon("sparkles"));
        menu.push(send);
    }
    if Act::Play.fits(forge, one.status) {
        buttons.push(Action::new(Act::Play.name(), Act::Play.label()).icon("play"));
    }
    menu.extend(acts(forge, one.status, true));
    menu.push(web());
    let allowed = (one.status == Status::Failed && one.allow_failure).then(|| tr("allowed to fail").to_owned());
    let detail = [Some(one.state.clone()), one.seconds.map(took), allowed];
    let tone = if one.allow_failure && one.status == Status::Failed { "warning" } else { one.status.tone() };
    TabRow {
        id: format!("{JOB}{}", one.id),
        text: one.name.clone(),
        detail: detail.into_iter().flatten().collect::<Vec<_>>().join(" · "),
        detail_tone: tone.to_owned(),
        icon: icon(one.status).to_owned(),
        spin: one.status == Status::Running,
        depth,
        buttons,
        menu,
        ..TabRow::default()
    }
}

fn under(forge: Forge, (loading, found): Found) -> Vec<TabRow> {
    let found = match found {
        Some(Ok(found)) => found,
        Some(Err(problem)) => return vec![TabRow::note(problem)],
        None => return loading.then(|| TabRow::note(tr("Loading…"))).into_iter().collect(),
    };
    let mut rows = Vec::new();
    let mut stage = "";
    for one in &found.jobs {
        if !one.stage.is_empty() && one.stage != stage {
            stage = &one.stage;
            rows.push(TabRow::note(stage));
        }
        rows.push(job(forge, one, if one.stage.is_empty() { 1 } else { 2 }));
    }
    if found.jobs.is_empty() {
        rows.push(TabRow::note(tr("No jobs")));
    }
    if found.partial {
        rows.push(TabRow::note(trf!(
            "Only {count} jobs are listed; open it on the web to see the rest",
            count = found.jobs.len()
        )));
    }
    rows
}

fn heading(text: String) -> TabRow {
    TabRow { text, strong: true, ..TabRow::default() }
}

pub(super) fn rows(forge: Forge, found: &Overview, open: &BTreeSet<u64>, jobs: impl Fn(u64) -> Found) -> Vec<TabRow> {
    let mut rows = Vec::new();
    let mut add = |title: String, runs: &[Run]| {
        if runs.is_empty() {
            return;
        }
        rows.push(heading(title));
        for one in runs {
            let open = open.contains(&one.id);
            rows.push(card(forge, one, open));
            if open {
                rows.extend(under(forge, jobs(one.id)));
            }
        }
    };
    add(trf!("Branch {branch}", branch = found.branch), &found.current);
    add(tr("Recent pipelines").to_owned(), &found.others);
    rows
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::rows;
    use am_forge::Forge;
    use am_forge::runs::{Job, Jobs, Overview, Run, Status};

    #[test]
    fn jobs_sit_under_their_stage_and_only_fitting_buttons_show() {
        let run = |id, status| Run { id, status, branch: "main".to_owned(), ..Run::default() };
        let overview = Overview {
            branch: "main".to_owned(),
            current: vec![run(1, Status::Failed)],
            others: vec![run(2, Status::Running), run(3, Status::Passed)],
        };
        let job = |id, stage: &str, status| Job { id, stage: stage.to_owned(), status, ..Job::default() };
        let jobs = Jobs { jobs: vec![job(5, "build", Status::Failed), job(6, "test", Status::Manual)], partial: false };
        let shown = rows(Forge::GitLab, &overview, &BTreeSet::from([1]), |_| (false, Some(Ok(jobs.clone()))));
        let ids: Vec<&str> = shown.iter().map(|one| if one.id.is_empty() { &*one.text } else { &*one.id }).collect();
        assert_eq!(
            ids,
            ["Branch main", "run:1", "build", "job:5", "test", "job:6", "Recent pipelines", "run:2", "run:3"]
        );
        let buttons = |at: usize| shown[at].buttons.iter().map(|one| one.id.as_str()).collect::<Vec<_>>();
        assert_eq!(buttons(1), ["rerun-failed"]);
        assert_eq!(buttons(3), ["send"]);
        assert_eq!(buttons(5), ["play"]);
        assert_eq!((buttons(7), buttons(8)), (vec!["cancel"], Vec::new()));
    }
}
