//! `pipeline` 的命令：`gh`、`glab` 是假的，照位置回答；看得到的每一次呼叫與會改到網站的請求都記下來。

use std::env;
use std::fs;
use std::os::unix::fs::PermissionsExt as _;
use std::path::PathBuf;
use std::process::{Command, Output};
use std::thread;
use std::time::Duration;

use serde_json::{Value, json};
use tempfile::TempDir;

use super::super::end_to_end::{command, run};

/// 兩家共用：`get-<位置>` 是回答；POST（GraphQL 以外）記在 `sent`，有 `refuse` 就拒絕
const TOOL: &str = r#"#!/bin/sh
cd "$(dirname "$0")" || exit 1
[ "$1" = api ] || { echo "unexpected: $*" >&2; exit 1; }
case "$2" in --method=*) method=${2#--method=};; *) method=GET;; esac
for one; do case "$one" in api|--*) ;; *) at=$one;; esac; done
name=$(printf %s "$at" | tr '/?&=%{}:' '_________')
# 真的 `gh` 不帶這個旗標不印有顏色碼的 log
case "$at" in */logs) case "$*" in *--allow-escape-sequences*) ;; *) echo 'terminal escape sequences' >&2; exit 1;; esac;; esac
if [ "$method" = GET ] || [ "$at" = graphql ]; then
  [ -e "get-$name" ] || { echo "404 $at" >&2; exit 1; }
  cat "get-$name"
  exit
fi
[ -e refuse ] && { cat refuse >&2; exit 1; }
echo "$method $at" >> sent
echo '{}'"#;

struct Hub {
    root: TempDir,
    work: PathBuf,
}

impl Hub {
    fn new(tool: &str, remote: &str) -> Self {
        let root = TempDir::new().unwrap();
        let work = root.path().join("work");
        let git = |arguments: &[&str]| {
            assert!(Command::new("git").args(arguments).current_dir(root.path()).status().unwrap().success());
        };
        git(&["init", "-q", "-b", "feat", "work"]);
        git(&["-C", "work", "remote", "add", "origin", remote]);
        fs::create_dir_all(root.path().join("bin")).unwrap();
        let script = root.path().join("bin").join(tool);
        fs::write(&script, TOOL).unwrap();
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
        Self { root, work }
    }

    fn file(&self, name: &str) -> PathBuf {
        self.root.path().join("bin").join(name)
    }

    fn answer(&self, at: &str, text: &str) {
        let name = at.replace(['/', '?', '&', '=', '%', '{', '}', ':'], "_");
        fs::write(self.file(&format!("get-{name}")), text).unwrap();
    }

    fn run(&self, arguments: &[&str]) -> Output {
        let path = format!("{}:{}", self.root.path().join("bin").display(), env::var("PATH").unwrap());
        command(self.root.path()).args(arguments).current_dir(&self.work).env("PATH", path).output().unwrap()
    }

    fn text(&self, arguments: &[&str]) -> String {
        let done = self.run(arguments);
        assert!(done.status.success(), "{arguments:?}: {}", String::from_utf8_lossy(&done.stderr));
        String::from_utf8_lossy(&done.stdout).into_owned()
    }

    fn json(&self, arguments: &[&str]) -> Value {
        serde_json::from_str(&self.text(&[arguments, &["--json"]].concat())).unwrap()
    }

    fn refused(&self, arguments: &[&str]) -> String {
        let done = self.run(arguments);
        assert!(!done.status.success(), "{arguments:?} should fail");
        String::from_utf8_lossy(&done.stderr).into_owned()
    }

    /// 送到網站的；讀過就清掉
    fn sent(&self) -> Vec<String> {
        let text = fs::read_to_string(self.file("sent")).unwrap_or_default();
        drop(fs::remove_file(self.file("sent")));
        text.lines().map(str::to_owned).collect()
    }

    fn cards(&self) -> usize {
        let listed = run(self.root.path(), &["approval", "list", "--json"]);
        serde_json::from_slice::<Value>(&listed.stdout).unwrap().as_array().unwrap().len()
    }

    /// 提出、確認還沒送、核可，回傳送出的請求
    fn approved(&self, arguments: &[&str], kind: &str) -> Vec<String> {
        let made = self.json(arguments);
        assert_eq!(made["kind"], kind, "{made}");
        assert_eq!(self.sent(), Vec::<String>::new(), "nothing before approval: {arguments:?}");
        let done = self.json(&["approval", "approve", made["id"].as_str().unwrap()]);
        assert_eq!(done["state"], "done", "{done}");
        self.sent()
    }
}

/// `send` 出去的字到了假的 claude
fn told(hub: &Hub, job: &str, expected: &str) {
    let told = hub.root.path().join("told");
    let claude = hub.root.path().join("claude-fake");
    let script = format!(
        "#!/bin/sh\ncase \"$1\" in agents) echo '[]'; exit 0;; --help|--version) exit 0;; esac\ncat >> '{}'\necho '{{\"type\":\"result\",\"is_error\":false,\"result\":\"ok\"}}'\n",
        told.display()
    );
    fs::write(&claude, script).unwrap();
    fs::set_permissions(&claude, fs::Permissions::from_mode(0o755)).unwrap();
    assert!(run(hub.root.path(), &["config", "set", "claude.program", claude.to_str().unwrap()]).status.success());
    hub.text(&["pipeline", "send", job]);
    for _ in 0..200 {
        if fs::read_to_string(&told).is_ok_and(|text| text.contains(expected)) {
            return;
        }
        thread::sleep(Duration::from_millis(50));
    }
    panic!("{expected} was not sent: {:?}", fs::read_to_string(&told));
}

fn workflow(id: u64, branch: &str, conclusion: &str) -> Value {
    json!({ "id": id, "run_number": id, "name": "CI", "display_title": format!("change {id}"), "status": "completed",
        "conclusion": conclusion, "head_branch": branch, "head_sha": "0123456789abcdef",
        "html_url": format!("https://github.com/o/r/actions/runs/{id}"),
        "run_started_at": "2026-01-01T00:00:00Z", "updated_at": "2026-01-01T00:01:05Z" })
}

fn github() -> Hub {
    let hub = Hub::new("gh", "https://github.com/o/r.git");
    let at = "repos/{owner}/{repo}/actions";
    let list = |runs: &[Value]| json!({ "workflow_runs": runs }).to_string();
    hub.answer(&format!("{at}/runs?branch=feat&per_page=10"), &list(&[workflow(5, "feat", "failure")]));
    let recent = [workflow(9, "main", "success"), workflow(5, "feat", "failure")];
    hub.answer(&format!("{at}/runs?per_page=30"), &list(&recent));
    hub.answer(&format!("{at}/runs/5"), &workflow(5, "feat", "failure").to_string());
    let job = json!({ "id": 22, "run_id": 5, "name": "test", "status": "completed", "conclusion": "failure",
        "html_url": "https://github.com/o/r/actions/runs/5/job/22" });
    hub.answer(&format!("{at}/runs/5/jobs?per_page=100"), &json!({ "total_count": 1, "jobs": [job] }).to_string());
    hub.answer(&format!("{at}/jobs/22"), &job.to_string());
    hub.answer(
        &format!("{at}/jobs/22/logs"),
        "2026-12-21T04:21:29.0727298Z \u{1b}[31massertion failed\u{1b}[0m\n2026-12-21T04:21:29.0727298Z ##[error]exit 1\n",
    );
    // `gh run view --log-failed`：交給 agent 的那一段
    let script = fs::read_to_string(hub.file("gh")).unwrap().replace(
        "[ \"$1\" = api ]",
        "[ \"$1 $2 $4\" = \"run view 22\" ] && { printf 'test\\tRun\\t2026-12-21T04:21:29.0727298Z boom in test\\n'; exit; }\n[ \"$1\" = api ]",
    );
    fs::write(hub.file("gh"), script).unwrap();
    hub
}

#[test]
fn github_runs_are_read_and_changes_wait_for_approval() {
    let hub = github();
    let listed = hub.json(&["pipeline", "list"]);
    assert_eq!((&listed["branch"], &listed["current"][0]["id"]), (&"feat".into(), &5.into()), "{listed}");
    // 目前分支列過的不在最近的裡重複
    assert_eq!(listed["others"].as_array().unwrap().len(), 1, "{listed}");
    assert_eq!((&listed["current"][0]["status"], &listed["current"][0]["seconds"]), (&"failed".into(), &65.into()));
    assert_eq!(hub.json(&["pipeline", "jobs", "5"])["jobs"][0]["id"], 22);
    assert_eq!(hub.text(&["pipeline", "log", "22"]), "assertion failed\n##[error]exit 1\n");
    told(&hub, "22", "boom in test");
    assert_eq!(hub.sent(), Vec::<String>::new(), "reading sends nothing");

    let at = "POST repos/{owner}/{repo}/actions";
    for (arguments, kind, path) in [
        (&["pipeline", "rerun", "5"][..], "github:run-rerun", "runs/5/rerun"),
        (&["pipeline", "rerun", "5", "--failed"], "github:run-rerun-failed", "runs/5/rerun-failed-jobs"),
        (&["pipeline", "rerun-job", "22"], "github:job-rerun", "jobs/22/rerun"),
        (&["pipeline", "cancel", "5"], "github:run-cancel", "runs/5/cancel"),
    ] {
        assert_eq!(hub.approved(arguments, kind), [format!("{at}/{path}")], "{arguments:?}");
    }

    let before = hub.cards();
    assert!(hub.refused(&["pipeline", "play", "22"]).contains("no “Start manual job”"));
    assert!(hub.refused(&["pipeline", "rerun", "404"]).contains("404"));
    assert_eq!(hub.cards(), before, "nothing was proposed");
    // 退回的不送
    let made = hub.json(&["pipeline", "cancel", "5"]);
    assert_eq!(made["title"], "CI #5 · change 5");
    hub.text(&["approval", "reject", made["id"].as_str().unwrap()]);
    assert_eq!(hub.sent(), Vec::<String>::new());
    // 網站拒絕：卡片留著、寫出原因
    let again = hub.json(&["pipeline", "cancel", "5"]);
    fs::write(hub.file("refuse"), "Cannot cancel a workflow run that is completed. (HTTP 409)\n").unwrap();
    let id = again["id"].as_str().unwrap();
    assert!(hub.refused(&["approval", "approve", id]).contains("409"));
    assert_eq!(hub.json(&["approval", "show", id])["state"], "failed");
}

fn gitlab() -> Hub {
    let hub = Hub::new("glab", "git@gitlab.example.com:g/r.git");
    let node = |id: u64, status: &str| {
        json!({ "id": format!("gid://gitlab/Ci::Pipeline/{id}"), "status": status, "ref": "feat", "sha": "abc",
            "duration": 30, "path": format!("/g/r/-/pipelines/{id}"), "commit": { "title": "change" } })
    };
    let found = json!({ "data": { "project": { "current": { "nodes": [node(7, "FAILED")] },
        "recent": { "nodes": [node(8, "RUNNING"), node(7, "FAILED")] } } } });
    hub.answer("graphql", &found.to_string());
    let pipeline = json!({ "id": 7, "status": "failed", "ref": "feat", "sha": "abc", "duration": 30,
        "web_url": "https://gitlab.example.com/g/r/-/pipelines/7" });
    hub.answer("projects/:id/pipelines/7", &pipeline.to_string());
    hub.answer("projects/:id/repository/commits/abc", r#"{"title":"change"}"#);
    let job = |id: u64, stage: &str, status: &str| {
        json!({ "id": id, "name": format!("job-{id}"), "stage": stage, "status": status, "ref": "feat",
            "duration": 3.5, "allow_failure": false, "pipeline": { "id": 7 }, "commit": { "id": "abc", "title": "change" } })
    };
    let jobs = json!([job(33, "deploy", "manual"), job(31, "build", "success"), job(32, "test", "failed")]);
    hub.answer("projects/:id/pipelines/7/jobs?per_page=100&include_retried=true", &jobs.to_string());
    for (id, status) in [(32, "failed"), (33, "manual")] {
        hub.answer(&format!("projects/:id/jobs/{id}"), &job(id, "test", status).to_string());
    }
    hub.answer(
        "projects/:id/jobs/32/trace",
        "section_start:1:x\r\u{1b}[0K$ make test\nboom in test\nsection_end:2:x\r\u{1b}[0K\nERROR: Job failed\n",
    );
    hub
}

#[test]
fn gitlab_pipelines_are_read_and_changes_wait_for_approval() {
    let hub = gitlab();
    let listed = hub.json(&["pipeline", "list"]);
    assert_eq!((&listed["current"][0]["id"], &listed["others"][0]["id"]), (&7.into(), &8.into()), "{listed}");
    assert_eq!(listed["current"][0]["url"], "https://gitlab.example.com/g/r/-/pipelines/7");
    let jobs = hub.json(&["pipeline", "jobs", "7"]);
    let stages: Vec<&str> = jobs["jobs"].as_array().unwrap().iter().map(|one| one["stage"].as_str().unwrap()).collect();
    assert_eq!(stages, ["build", "test", "deploy"]);
    assert_eq!(hub.text(&["pipeline", "log", "32"]), "$ make test\nboom in test\nERROR: Job failed\n");
    told(&hub, "32", "boom in test");
    assert_eq!(hub.sent(), Vec::<String>::new(), "reading sends nothing");

    for (arguments, kind, path) in [
        (&["pipeline", "rerun", "7", "--failed"][..], "gitlab:run-retry", "pipelines/7/retry"),
        (&["pipeline", "cancel", "7"], "gitlab:run-cancel", "pipelines/7/cancel"),
        (&["pipeline", "rerun-job", "32"], "gitlab:job-retry", "jobs/32/retry"),
        (&["pipeline", "play", "33"], "gitlab:job-play", "jobs/33/play"),
    ] {
        assert_eq!(hub.approved(arguments, kind), [format!("POST projects/:id/{path}")], "{arguments:?}");
    }
    let before = hub.cards();
    assert!(hub.refused(&["pipeline", "rerun", "7"]).contains("GitLab has no"));
    assert!(hub.refused(&["pipeline", "send", "33"]).contains("Only a failed job"));
    assert_eq!(hub.cards(), before);
    // agent 不能核可自己提的
    let made = hub.json(&["pipeline", "play", "33"]);
    let agent = command(hub.root.path())
        .args(["approval", "approve", made["id"].as_str().unwrap()])
        .env("CLAUDECODE", "1")
        .output()
        .unwrap();
    assert!(!agent.status.success());
    assert_eq!(hub.sent(), Vec::<String>::new());
}
