//! GitHub Actions 的 workflow run 與 job。

use serde_json::Value;

use super::{Detail, JOBS, Job, Jobs, OF_BRANCH, RECENT, Run, Status, lasted, seconds_of};
use crate::api::{Site, query_value};
use crate::board::text;
use crate::listing::array;

fn number(value: &Value, key: &str) -> u64 {
    value.get(key).and_then(Value::as_u64).unwrap_or_default()
}

/// 還沒跑完的沒有 `conclusion`
fn word(value: &Value) -> String {
    let conclusion = text(value, "conclusion");
    if conclusion.is_empty() { text(value, "status") } else { conclusion }
}

fn parse_run(value: &Value) -> Run {
    let word = word(value);
    let status = Status::of(&word);
    let started = text(value, "run_started_at");
    let ended = text(value, "updated_at");
    let seconds = match status {
        Status::Waiting | Status::Manual => None,
        Status::Running => lasted(&started, None),
        Status::Passed | Status::Failed | Status::Cancelled | Status::Skipped | Status::Unknown => {
            lasted(&started, Some(&ended))
        }
    };
    Run {
        id: number(value, "id"),
        reference: format!("#{}", number(value, "run_number")),
        name: text(value, "name"),
        title: text(value, "display_title"),
        branch: text(value, "head_branch"),
        commit: text(value, "head_sha"),
        url: text(value, "html_url"),
        status,
        state: status.label(&word),
        created: seconds_of(&text(value, "created_at")),
        seconds,
    }
}

fn parse_job(value: &Value) -> Job {
    let word = word(value);
    let status = Status::of(&word);
    let (started, ended) = (text(value, "started_at"), text(value, "completed_at"));
    let seconds = match status {
        Status::Running => lasted(&started, None),
        Status::Waiting | Status::Manual | Status::Skipped => None,
        Status::Passed | Status::Failed | Status::Cancelled | Status::Unknown => lasted(&started, Some(&ended)),
    };
    Job {
        id: number(value, "id"),
        name: text(value, "name"),
        url: text(value, "html_url"),
        status,
        state: status.label(&word),
        seconds,
        ..Job::default()
    }
}

fn list(site: &Site<'_>, query: &str) -> Result<Vec<Run>, String> {
    let found = site.get(&format!("actions/runs?{query}"))?;
    Ok(array(found.get("workflow_runs").unwrap_or(&Value::Null))?.iter().map(parse_run).collect())
}

/// 這個分支的與最近的
pub(super) fn runs(site: &Site<'_>, branch: &str) -> Result<(Vec<Run>, Vec<Run>), String> {
    let current = if branch.is_empty() {
        Vec::new()
    } else {
        list(site, &format!("branch={}&per_page={OF_BRANCH}", query_value(branch)))?
    };
    Ok((current, list(site, &format!("per_page={RECENT}"))?))
}

pub(super) fn run(site: &Site<'_>, id: u64) -> Result<Run, String> {
    Ok(parse_run(&site.get(&format!("actions/runs/{id}"))?))
}

pub(super) fn jobs(site: &Site<'_>, run: u64) -> Result<Jobs, String> {
    let found = site.get(&format!("actions/runs/{run}/jobs?per_page={JOBS}"))?;
    let jobs: Vec<Job> = array(found.get("jobs").unwrap_or(&Value::Null))?.iter().map(parse_job).collect();
    let partial = usize::try_from(number(&found, "total_count")).unwrap_or(usize::MAX) > jobs.len();
    Ok(Jobs { jobs, partial })
}

pub(super) fn job(site: &Site<'_>, id: u64) -> Result<Detail, String> {
    let found = site.get(&format!("actions/jobs/{id}"))?;
    let run = run(site, number(&found, "run_id"))?;
    Ok(Detail { job: parse_job(&found), run })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{Status, parse_job, parse_run};

    #[test]
    fn a_run_shows_its_result_and_how_long_it_took() {
        let found = parse_run(&json!({ "id": 7, "run_number": 12, "name": "CI", "display_title": "t",
            "status": "completed", "conclusion": "failure", "run_started_at": "2026-01-01T00:00:00Z",
            "updated_at": "2026-01-01T00:02:00Z", "head_branch": "main" }));
        assert_eq!((found.label().as_str(), found.status, found.seconds), ("CI #12", Status::Failed, Some(120)));
        let queued =
            parse_run(&json!({ "status": "queued", "conclusion": null, "run_started_at": "2026-01-01T00:00:00Z" }));
        assert_eq!((queued.status, queued.seconds), (Status::Waiting, None));
        let job = parse_job(&json!({ "id": 1, "name": "test", "status": "completed", "conclusion": "skipped" }));
        assert_eq!((job.status, job.seconds), (Status::Skipped, None));
    }
}
