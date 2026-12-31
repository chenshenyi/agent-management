//! 核可之後真的送出去：組出 `gh`、`glab`、`acli`、`git` 的命令。內容一律用 stdin 或 `--旗標=值` 給，不經過 shell，
//! 也不會被當成別的旗標。

mod comment;
mod gate;
mod gitlab;
mod milestone;
mod run;

use std::ffi::OsString;
use std::path::Path;
use std::process::Command;

use serde_json::{Value, json};

use crate::actions::Context;
use crate::actions::quick::launch;
use crate::model::approval::{Content, Item, Verdict, kind};
use am_core::locale::tr;
use am_core::paths;
use am_core::problem::{Outcome, Problem};
use am_core::trf;
use am_forge::{Forge, NO_ANSWER};
pub use gate::{blocked, requires};

/// 一個命令與它的 stdin
#[derive(Debug)]
pub struct Step {
    pub command: Command,
    pub input: Option<String>,
}

fn step<Argument: Into<OsString>>(
    mut command: Command,
    arguments: impl IntoIterator<Item = Argument>,
    input: Option<&str>,
) -> Step {
    command.args(arguments.into_iter().map(Into::into));
    Step { command, input: input.map(str::to_owned) }
}

/// 推的是提出時的那個 commit：之後又加的 commit 使用者沒看過。不強推
fn push(directory: &Path, content: &Content) -> Step {
    let mut command = paths::command("git");
    command.current_dir(directory).env("GIT_TERMINAL_PROMPT", "0");
    let reference = format!("{}:refs/heads/{}", content.commit, content.branch);
    step(command, ["push", "origin", &reference], None)
}

/// `gh api` 裡那個 MR 的位置；沒寫 repo 就由 `gh` 看資料夾
fn pull(content: &Content) -> String {
    let place = content.repository.split_once('/').map_or("{owner}/{repo}", |(_, place)| place);
    format!("repos/{place}/pulls/{}", content.target)
}

fn host(content: &Content) -> Option<String> {
    content.repository.split_once('/').map(|(host, _)| format!("--hostname={host}"))
}

/// 一份 review 的請求（`POST /repos/{owner}/{repo}/pulls/{number}/reviews`）
fn review(content: &Content) -> String {
    let event = match content.verdict.unwrap_or_default() {
        Verdict::Comment => "COMMENT",
        Verdict::Approve => "APPROVE",
        Verdict::RequestChanges => "REQUEST_CHANGES",
    };
    let comments = content.comments.iter().map(|one| {
        let side = if one.removed { "LEFT" } else { "RIGHT" };
        let mut made = json!({ "path": one.path, "line": one.line, "side": side, "body": one.body });
        if let (Some(start), Some(fields)) = (one.start, made.as_object_mut()) {
            fields.insert("start_line".to_owned(), start.into());
            fields.insert("start_side".to_owned(), side.into());
        }
        made
    });
    let comments: Vec<Value> = comments.collect();
    json!({ "commit_id": content.commit, "event": event, "body": content.body, "comments": comments }).to_string()
}

/// 開 issue 的參數；內文從 stdin 給
fn gh_issue(content: &Content) -> Vec<String> {
    let mut all = vec!["issue".to_owned(), "create".to_owned(), format!("--title={}", content.title)];
    all.extend(content.labels.iter().map(|label| format!("--label={label}")));
    all.extend((!content.milestone.is_empty()).then(|| format!("--milestone={}", content.milestone)));
    all.push("--body-file=-".to_owned());
    all
}

fn gh_steps(directory: &Path, kind: &str, content: &Content) -> Option<Vec<Step>> {
    let Content { title, body, target, branch, base, commit, .. } = content;
    let gh = |arguments: &[String], input: Option<&str>| step(Forge::GitHub.command(directory), arguments, input);
    let own = |arguments: &[&str]| arguments.iter().map(|&one| one.to_owned()).collect::<Vec<String>>();
    let with_body = |arguments: &[&str]| {
        let mut all = own(arguments);
        all.push("--body-file=-".to_owned());
        vec![gh(&all, Some(body))]
    };
    // 可寫可不寫的內容
    let maybe_body = |arguments: &[&str]| {
        if body.is_empty() { vec![gh(&own(arguments), None)] } else { with_body(arguments) }
    };
    Some(match kind {
        "pr" => {
            let mut all = own(&["pr", "create", "--body-file=-"]);
            all.extend([format!("--title={title}"), format!("--head={branch}")]);
            all.extend((!base.is_empty()).then(|| format!("--base={base}")));
            all.extend(content.draft.then(|| "--draft".to_owned()));
            vec![push(directory, content), gh(&all, Some(body))]
        }
        "pr-comment" => with_body(&["pr", "comment", target]),
        "review" => match content.line {
            Some(line) if !content.file.is_empty() => {
                let mut all = own(&["api", "--method=POST"]);
                all.push(format!("repos/{{owner}}/{{repo}}/pulls/{target}/comments"));
                all.extend(["--field=body=@-".to_owned(), format!("--raw-field=commit_id={commit}")]);
                all.extend([format!("--raw-field=path={}", content.file), format!("--field=line={line}")]);
                all.extend(["--raw-field=side=RIGHT", "--jq=.html_url"].map(str::to_owned));
                vec![gh(&all, Some(body))]
            }
            _ => with_body(&["pr", "review", target, "--comment"]),
        },
        "submit-review" => {
            let mut all = own(&["api", "--method=POST", &format!("{}/reviews", pull(content)), "--input=-"]);
            all.extend(host(content));
            all.push("--jq=.html_url".to_owned());
            vec![gh(&all, Some(&review(content)))]
        }
        "approve" => maybe_body(&["pr", "review", target, "--approve"]),
        "request-changes" => with_body(&["pr", "review", target, "--request-changes"]),
        "merge" => {
            let way = if content.squash { "--squash" } else { "--merge" };
            vec![gh(&own(&["pr", "merge", target, way, &format!("--match-head-commit={commit}")]), None)]
        }
        "issue-reopen" => vec![gh(&own(&["issue", "reopen", target]), None)],
        "pr-close" | "issue-close" => {
            let mut all = own(&[if kind == "pr-close" { "pr" } else { "issue" }, "close", target]);
            all.extend((!body.is_empty()).then(|| format!("--comment={body}")));
            vec![gh(&all, None)]
        }
        "issue" => vec![gh(&gh_issue(content), Some(body))],
        "issue-comment" => with_body(&["issue", "comment", target]),
        "release" => {
            let mut all = own(&["release", "create", target, "--notes-file=-"]);
            all.extend([format!("--title={title}"), format!("--target={commit}")]);
            all.extend(content.draft.then(|| "--draft".to_owned()));
            vec![gh(&all, Some(body))]
        }
        _ => return None,
    })
}

fn glab_steps(directory: &Path, kind: &str, content: &Content) -> Option<Vec<Step>> {
    let Content { title, body, target, branch, base, commit, .. } = content;
    let glab = |arguments: Vec<String>| step(Forge::GitLab.command(directory), arguments, None);
    let own = |arguments: &[&str]| arguments.iter().map(|&one| one.to_owned()).collect::<Vec<String>>();
    let message = format!("--message={body}");
    Some(match kind {
        "mr" => {
            let mut all = own(&["mr", "create", "--yes"]);
            all.extend([
                format!("--title={title}"),
                format!("--description={body}"),
                format!("--source-branch={branch}"),
            ]);
            all.extend((!base.is_empty()).then(|| format!("--target-branch={base}")));
            all.extend(content.draft.then(|| "--draft".to_owned()));
            vec![push(directory, content), glab(all)]
        }
        "mr-comment" => vec![glab(own(&["mr", "note", "create", target, &message]))],
        "approve" => vec![glab(own(&["mr", "approve", target]))],
        "merge" => {
            let mut all = own(&["mr", "merge", target, "--yes", "--auto-merge=false", &format!("--sha={commit}")]);
            all.extend(content.squash.then(|| "--squash".to_owned()));
            vec![glab(all)]
        }
        "mr-close" => vec![glab(own(&["mr", "close", target]))],
        "issue" => {
            let mut all = own(&["issue", "create", "--yes"]);
            all.extend([format!("--title={title}"), format!("--description={body}")]);
            all.extend((!content.labels.is_empty()).then(|| format!("--label={}", content.labels.join(","))));
            all.extend((!content.milestone.is_empty()).then(|| format!("--milestone={}", content.milestone)));
            vec![glab(all)]
        }
        "issue-comment" => vec![glab(own(&["issue", "note", target, &message]))],
        "issue-close" => vec![glab(own(&["issue", "close", target]))],
        "issue-reopen" => vec![glab(own(&["issue", "reopen", target]))],
        _ => return None,
    })
}

fn jira(directory: &Path, kind: &str, content: &Content) -> Option<Vec<Step>> {
    let Content { title, body, target, project, issue_type, status, .. } = content;
    let arguments = match kind {
        "issue" => {
            let mut all = vec!["create".to_owned(), format!("--project={project}"), format!("--type={issue_type}")];
            all.push(format!("--summary={title}"));
            all.extend((!body.is_empty()).then(|| format!("--description={body}")));
            all
        }
        "comment" => {
            vec!["comment".to_owned(), "create".to_owned(), format!("--key={target}"), format!("--body={body}")]
        }
        "transition" => {
            vec!["transition".to_owned(), format!("--key={target}"), format!("--status={status}"), "--yes".to_owned()]
        }
        _ => return None,
    };
    let mut command = paths::command("acli");
    command.current_dir(directory).args(["jira", "workitem"]);
    Some(vec![step(command, arguments, None)])
}

/// 依序要跑的命令；不必對外送的分類（驗收、提案）是空的。GitLab 的整份 review、改留言、pipeline 與放 `LaunchAgent` 不走這裡，見 [`send`]
pub fn steps(item: &Item) -> Outcome<Vec<Step>> {
    let (service, kind) = item.kind.split_once(':').unwrap_or_default();
    let found = match service {
        "github" => gh_steps(&item.directory, kind, &item.content),
        "gitlab" => glab_steps(&item.directory, kind, &item.content),
        "jira" => jira(&item.directory, kind, &item.content),
        "git" if kind == "push" => Some(vec![push(&item.directory, &item.content)]),
        "acceptance" | "proposal" | "question" => Some(Vec::new()),
        _ => None,
    };
    found.ok_or_else(|| Problem::Refused(trf!("This version does not send “{kind}”", kind = item.kind)))
}

/// 太久沒有回應的：不知道送出去了沒有，要說出來
fn failed(reason: String) -> Problem {
    if reason != NO_ANSWER.tr() {
        return Problem::Fatal(reason);
    }
    let unsure = tr(". It may already have been sent; check the website before trying again");
    Problem::Fatal(format!("{reason}{unsure}"))
}

/// 跑完回傳最後一個命令的輸出
pub fn send(context: &Context, item: &Item) -> Outcome<String> {
    gate::pass(context, item)?;
    match item.kind.as_str() {
        launch::KIND => return launch::start(context, item),
        "gitlab:submit-review" => return gitlab::submit(item),
        kind if kind.ends_with(":edit-comment") => return comment::update(item),
        kind if kind.contains(":milestone") => return milestone::send(item),
        name if kind::is_pipeline(name) => return run::send(item),
        _ => {}
    }
    let mut output = String::new();
    for one in steps(item)? {
        output = am_forge::execute(one.command, one.input).map_err(failed)?;
    }
    Ok(output)
}

/// 輸出裡的網址（新開的 MR、issue、留言）
pub fn url_in(output: &str) -> String {
    let found = output.split_whitespace().rfind(|word| word.starts_with("https://") || word.starts_with("http://"));
    found.unwrap_or_default().to_owned()
}

#[cfg(test)]
mod tests {
    use std::iter;

    use super::{Step, steps, url_in};
    use crate::model::approval::kind::{Need, SERVICES, is_pipeline};
    use crate::model::approval::{Content, Item};

    fn item(kind: &str) -> Item {
        let content = Content {
            title: "--title; rm".to_owned(),
            body: "--web $(x)".to_owned(),
            target: "12".to_owned(),
            branch: "feat".to_owned(),
            commit: "abc".to_owned(),
            project: "TEAM".to_owned(),
            issue_type: "Task".to_owned(),
            status: "Done".to_owned(),
            ..Content::default()
        };
        Item { kind: kind.to_owned(), directory: "/w".into(), content, ..Item::default() }
    }

    fn arguments(step: &Step) -> Vec<String> {
        let program = step.command.get_program().to_string_lossy().rsplit('/').next().unwrap_or_default().to_owned();
        iter::once(program).chain(step.command.get_args().map(|one| one.to_string_lossy().into_owned())).collect()
    }

    /// 內容像旗標也不會變成旗標：只出現在 `--旗標=` 後面或 stdin
    #[test]
    fn every_kind_can_be_sent_and_text_is_never_taken_for_a_flag() {
        for service in &SERVICES {
            for (_, kind) in service.kinds() {
                let name = format!("{}:{}", service.id, kind.id);
                // 這些不是幾個命令：直接打 API 或放排程
                let api = name == "gitlab:submit-review"
                    || kind.id == "edit-comment"
                    || kind.id.starts_with("milestone")
                    || is_pipeline(&name);
                if api || name == "schedule:launch" {
                    continue;
                }
                let made = steps(&item(&name)).unwrap();
                assert_eq!(made.is_empty(), ["acceptance", "proposal", "question"].contains(&service.id), "{name}");
                for one in &made {
                    let all = arguments(one);
                    assert!(!all.iter().any(|text| text == "--web $(x)" || text == "--title; rm"), "{name}: {all:?}");
                }
                let last = made.last();
                if kind.needs.contains(&Need::Body) && !made.is_empty() {
                    let sent = last.is_some_and(|one| {
                        one.input.as_deref() == Some("--web $(x)")
                            || one.input.as_deref().is_some_and(|text| text.contains(r#""body":"--web $(x)""#))
                            || arguments(one).iter().any(|one| one.ends_with("=--web $(x)"))
                    });
                    assert!(sent, "{name} loses its text");
                }
            }
        }
        assert!(steps(&item("github:nope")).is_err());
    }

    #[test]
    fn a_pull_request_pushes_exactly_the_commit_that_was_shown() {
        let mut one = item("github:pr");
        one.content.base = "main".to_owned();
        one.content.draft = true;
        let made = steps(&one).unwrap();
        assert_eq!(arguments(&made[0]), ["git", "push", "origin", "abc:refs/heads/feat"]);
        let create = arguments(&made[1]);
        assert!(["--head=feat", "--base=main", "--draft"].iter().all(|flag| create.iter().any(|text| text == flag)));
        let merge = arguments(&steps(&item("github:merge")).unwrap()[0]);
        assert_eq!(merge, ["gh", "pr", "merge", "12", "--merge", "--match-head-commit=abc"]);
    }

    #[test]
    fn a_review_comment_goes_on_the_line_when_one_is_given() {
        let mut one = item("github:review");
        assert!(arguments(&steps(&one).unwrap()[0]).contains(&"--comment".to_owned()));
        one.content.file = "src/a.rs".to_owned();
        one.content.line = Some(7);
        let inline = arguments(&steps(&one).unwrap()[0]);
        assert_eq!(inline[1], "api");
        assert!(
            inline.contains(&"--raw-field=path=src/a.rs".to_owned()) && inline.contains(&"--field=line=7".to_owned())
        );
    }

    #[test]
    fn the_address_is_found_in_the_output() {
        assert_eq!(url_in("Creating pull request\nhttps://github.com/o/r/pull/3\n"), "https://github.com/o/r/pull/3");
        assert_eq!(url_in("done"), "");
    }
}
