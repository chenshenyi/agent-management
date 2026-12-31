//! GitLab 的 pipeline 與 job。清單用 GraphQL：REST 的清單沒有 commit 的標題與花了多久。

use std::collections::BTreeMap;
use std::path::Path;

use serde_json::{Value, json};

use super::{Detail, JOBS, Job, Jobs, OF_BRANCH, RECENT, Run, Status, lasted, seconds_of};
use crate::Forge;
use crate::api::Site;
use crate::board::text;
use crate::tracker::array;
use am_core::locale::tr;
use am_git::remote;

const LIST: &str = "query($project: ID!, $branch: String, $current: Int, $recent: Int!) { project(fullPath: $project) { \
     current: pipelines(ref: $branch, first: $current) { nodes { ...shown } } \
     recent: pipelines(first: $recent) { nodes { ...shown } } } } \
     fragment shown on Pipeline { id iid name status ref sha duration createdAt startedAt path commit { title } }";

fn parse_node(value: &Value, base: &str) -> Run {
    let word = text(value, "status").to_lowercase();
    let status = Status::of(&word);
    // `gid://gitlab/Ci::Pipeline/123`
    let id = text(value, "id").rsplit('/').next().and_then(|one| one.parse().ok()).unwrap_or_default();
    let seconds = if status == Status::Running {
        lasted(&text(value, "startedAt"), None)
    } else {
        value.get("duration").and_then(Value::as_u64)
    };
    let title = value.pointer("/commit/title").and_then(Value::as_str).unwrap_or_default();
    let path = text(value, "path");
    Run {
        id,
        reference: format!("#{id}"),
        name: text(value, "name"),
        title: title.to_owned(),
        branch: text(value, "ref"),
        commit: text(value, "sha"),
        url: if path.is_empty() { path } else { format!("{base}{path}") },
        status,
        state: status.label(&word),
        created: seconds_of(&text(value, "createdAt")),
        seconds,
    }
}

/// 這個分支的與最近的；一次問完
pub(super) fn runs(directory: &Path, branch: &str) -> Result<(Vec<Run>, Vec<Run>), String> {
    let address = remote::web_url(directory).ok().flatten().ok_or_else(|| tr("This folder has no known git remote"))?;
    // `https://主機/群組/repo`
    let (scheme, rest) = address.split_once("://").unwrap_or(("https", &address));
    let (host, project) = rest.split_once('/').ok_or_else(|| tr("This folder has no known git remote"))?;
    // 沒有分支就一筆都不要
    let (current, filter) = if branch.is_empty() { (0, Value::Null) } else { (OF_BRANCH, json!(branch)) };
    let body = json!({ "query": LIST,
        "variables": { "project": project, "branch": filter, "current": current, "recent": RECENT } });
    let found = Site::on(directory, Forge::GitLab, host).graphql(&body)?;
    let base = format!("{scheme}://{host}");
    let listed = |key: &str| -> Result<Vec<Run>, String> {
        let nodes = found.pointer(&format!("/data/project/{key}/nodes")).unwrap_or(&Value::Null);
        Ok(array(nodes)?.iter().map(|one| parse_node(one, &base)).collect())
    };
    Ok((listed("current")?, listed("recent")?))
}

fn number(value: &Value, key: &str) -> u64 {
    value.get(key).and_then(Value::as_u64).unwrap_or_default()
}

/// REST 給的秒數有小數
fn duration(value: &Value) -> Option<u64> {
    let seconds = value.get("duration")?;
    seconds.as_u64().or_else(|| {
        let written = seconds.as_f64()?.to_string();
        written.split('.').next()?.parse().ok()
    })
}

fn parse_job(value: &Value) -> Job {
    let word = text(value, "status");
    let status = Status::of(&word);
    let seconds = if status == Status::Running { lasted(&text(value, "started_at"), None) } else { duration(value) };
    Job {
        id: number(value, "id"),
        name: text(value, "name"),
        stage: text(value, "stage"),
        url: text(value, "web_url"),
        status,
        state: status.label(&word),
        allow_failure: value.get("allow_failure").and_then(Value::as_bool).unwrap_or_default(),
        seconds,
    }
}

/// 照 stage 排：代號是建立的順序，重跑過的工作代號比較大，所以 stage 的先後看它最早的那一個；
/// 同名的（重跑過）只留最新的
fn ordered(all: &[Job]) -> Vec<Job> {
    let mut first: BTreeMap<&str, u64> = BTreeMap::new();
    let mut latest: BTreeMap<(&str, &str), &Job> = BTreeMap::new();
    for one in all {
        let seen = first.entry(&one.stage).or_insert(one.id);
        *seen = (*seen).min(one.id);
        let kept = latest.entry((&one.stage, &one.name)).or_insert(one);
        if one.id > kept.id {
            *kept = one;
        }
    }
    let mut jobs: Vec<Job> = latest.into_values().cloned().collect();
    jobs.sort_by_key(|one| (first.get(one.stage.as_str()).copied().unwrap_or_default(), one.id));
    jobs
}

pub(super) fn jobs(site: &Site<'_>, run: u64) -> Result<Jobs, String> {
    let found = site.get(&format!("pipelines/{run}/jobs?per_page={JOBS}&include_retried=true"))?;
    let all: Vec<Job> = array(&found)?.iter().map(parse_job).collect();
    Ok(Jobs { partial: all.len() >= JOBS, jobs: ordered(&all) })
}

fn title_of(site: &Site<'_>, commit: &str) -> String {
    let hexadecimal = !commit.is_empty() && commit.chars().all(|one| one.is_ascii_hexdigit());
    let found = hexadecimal.then(|| site.get(&format!("repository/commits/{commit}")).ok()).flatten();
    found.map_or_default(|one| text(&one, "title"))
}

pub(super) fn run(site: &Site<'_>, id: u64) -> Result<Run, String> {
    let found = site.get(&format!("pipelines/{id}"))?;
    let word = text(&found, "status");
    let status = Status::of(&word);
    let commit = text(&found, "sha");
    Ok(Run {
        id: number(&found, "id"),
        reference: format!("#{}", number(&found, "id")),
        name: text(&found, "name"),
        title: title_of(site, &commit),
        branch: text(&found, "ref"),
        url: text(&found, "web_url"),
        status,
        state: status.label(&word),
        created: seconds_of(&text(&found, "created_at")),
        seconds: duration(&found),
        commit,
    })
}

pub(super) fn job(site: &Site<'_>, id: u64) -> Result<Detail, String> {
    let found = site.get(&format!("jobs/{id}"))?;
    let pipeline = found.get("pipeline").cloned().unwrap_or_default();
    let run = Run {
        id: number(&pipeline, "id"),
        reference: format!("#{}", number(&pipeline, "id")),
        title: found.pointer("/commit/title").and_then(Value::as_str).unwrap_or_default().to_owned(),
        branch: text(&found, "ref"),
        commit: found.pointer("/commit/id").and_then(Value::as_str).unwrap_or_default().to_owned(),
        url: text(&pipeline, "web_url"),
        ..Run::default()
    };
    Ok(Detail { job: parse_job(&found), run })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{Job, ordered, parse_job, parse_node};

    #[test]
    fn a_node_from_the_list_says_what_and_how_long() {
        let node = json!({ "id": "gid://gitlab/Ci::Pipeline/9", "status": "SUCCESS", "ref": "main", "duration": 68,
            "path": "/g/r/-/pipelines/9", "commit": { "title": "t" } });
        let found = parse_node(&node, "https://x");
        assert_eq!((found.id, found.title.as_str(), found.seconds), (9, "t", Some(68)));
        assert_eq!(found.url, "https://x/g/r/-/pipelines/9");
        assert_eq!(parse_job(&json!({ "duration": 68.3, "status": "success" })).seconds, Some(68));
    }

    #[test]
    fn stages_keep_their_order_after_a_job_was_retried() {
        let job =
            |id: u64, stage: &str, name: &str| Job { id, stage: stage.into(), name: name.into(), ..Job::default() };
        let found = ordered(&[
            job(9, "build", "make"),
            job(3, "test", "unit"),
            job(1, "build", "make"),
            job(2, "build", "lint"),
        ]);
        let shown: Vec<(u64, &str)> = found.iter().map(|one| (one.id, one.stage.as_str())).collect();
        assert_eq!(shown, [(2, "build"), (9, "build"), (3, "test")]);
    }
}
