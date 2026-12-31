//! pipeline 的操作，視窗與命令列共用：哪些能做、卡片上寫什麼、把失敗工作的 log 交給 session。
//! 視窗在使用者確認後直接送出；命令列（agent 也能跑）只能提出核可卡片。

use std::path::Path;

use crate::actions::remote::feedback::{self, About};
use crate::actions::{Context, approval, plugins};
use crate::model::approval::{Content, Item};
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::trf;
use am_forge::Forge;
use am_forge::board::feedback::Check;
use am_forge::board::{Current, Entry};
use am_forge::runs::{self, Detail, Run, Status};

/// 對 pipeline 或一個工作做什麼
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Act {
    Rerun,
    RerunFailed,
    Cancel,
    RerunJob,
    Play,
}

impl Act {
    pub const ALL: [Self; 5] = [Self::Rerun, Self::RerunFailed, Self::Cancel, Self::RerunJob, Self::Play];

    /// 分頁動作的代號
    pub const fn name(self) -> &'static str {
        match self {
            Self::Rerun => "rerun",
            Self::RerunFailed => "rerun-failed",
            Self::Cancel => "cancel",
            Self::RerunJob => "rerun-job",
            Self::Play => "play",
        }
    }

    /// 對象是一個工作，不是整筆
    pub const fn on_job(self) -> bool {
        matches!(self, Self::RerunJob | Self::Play)
    }

    /// 核可的分類；那一家沒有這種操作是 `None`
    pub const fn kind(self, forge: Forge) -> Option<&'static str> {
        Some(match (forge, self) {
            (Forge::GitHub, Self::Rerun) => "github:run-rerun",
            (Forge::GitHub, Self::RerunFailed) => "github:run-rerun-failed",
            (Forge::GitHub, Self::Cancel) => "github:run-cancel",
            (Forge::GitHub, Self::RerunJob) => "github:job-rerun",
            (Forge::GitLab, Self::RerunFailed) => "gitlab:run-retry",
            (Forge::GitLab, Self::Cancel) => "gitlab:run-cancel",
            (Forge::GitLab, Self::RerunJob) => "gitlab:job-retry",
            (Forge::GitLab, Self::Play) => "gitlab:job-play",
            (Forge::GitLab, Self::Rerun) | (Forge::GitHub, Self::Play) => return None,
        })
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Rerun => tr("Rerun pipeline"),
            Self::RerunFailed => tr("Rerun failed jobs"),
            Self::Cancel => tr("Cancel pipeline"),
            Self::RerunJob => tr("Rerun job"),
            Self::Play => tr("Start manual job"),
        }
    }

    /// 現在的狀態做得了嗎；網站仍可能拒絕（例如太久以前的）
    pub const fn fits(self, forge: Forge, status: Status) -> bool {
        self.kind(forge).is_some()
            && match self {
                Self::Rerun => !status.active(),
                Self::RerunFailed => matches!(status, Status::Failed | Status::Cancelled),
                Self::Cancel => status.active(),
                // GitHub 要整筆跑完才能重跑一個工作
                Self::RerunJob => match forge {
                    Forge::GitHub => !status.active(),
                    Forge::GitLab => matches!(status, Status::Passed | Status::Failed | Status::Cancelled),
                },
                Self::Play => matches!(status, Status::Manual),
            }
    }
}

fn unavailable(forge: Forge, act: Act) -> Problem {
    Problem::Refused(trf!("{name} has no “{action}”", name = forge.name(), action = act.label()))
}

fn short(commit: &str) -> String {
    commit.chars().take(7).collect()
}

/// 卡片上寫的：哪一筆、哪個分支與 commit、哪個工作。都是網站查到的
fn wording(run: &Run, job: Option<&str>, target: u64) -> Content {
    let what = job.map_or_else(|| run.label(), |job| format!("{job} · {}", run.label()));
    let title: String = format!("{what} · {}", run.title).split_whitespace().collect::<Vec<_>>().join(" ");
    let body = [
        trf!("Branch {branch}", branch = run.branch),
        trf!("Commit {commit}", commit = short(&run.commit)),
        run.url.clone(),
    ];
    Content { title, body: body.join("\n"), target: target.to_string(), ..Content::default() }
}

/// 查出 `id`（照 `act` 是 pipeline 或工作的代號）是什麼，寫成卡片
fn described(top: &Path, forge: Forge, act: Act, id: u64) -> Outcome<(&'static str, Content)> {
    let kind = act.kind(forge).ok_or_else(|| unavailable(forge, act))?;
    let content = if act.on_job() {
        let Detail { job, run } = runs::job(top, forge, id).map_err(Problem::Fatal)?;
        wording(&run, Some(&job.name), id)
    } else {
        wording(&runs::run(top, forge, id).map_err(Problem::Fatal)?, None, id)
    };
    Ok((kind, content))
}

/// 只給視窗叫（使用者剛在確認框同意過）。要連網，在背景執行緒叫
pub fn send_now(context: &Context, top: &Path, forge: Forge, act: Act, id: u64) -> Outcome<String> {
    let (category, card) = described(top, forge, act, id)?;
    approval::send_now(context, top, category, card).map(|done| done.note)
}

/// 放進「核可」等使用者同意
pub fn propose(context: &Context, top: &Path, forge: Forge, act: Act, id: u64, session: Option<&str>) -> Outcome<Item> {
    plugins::require(context, "approval")?;
    let (category, card) = described(top, forge, act, id)?;
    approval::add(context, top, category, card, session)
}

/// 把失敗工作的 log 結尾交給 session，跟 MR 分頁交「失敗的檢查」同一套
pub fn hand(context: &Context, top: &Path, forge: Forge, id: u64, to: Option<&str>) -> Outcome<String> {
    let Detail { job, run } = runs::job(top, forge, id).map_err(Problem::Fatal)?;
    if job.status != Status::Failed {
        return Err(Problem::Refused(tr("Only a failed job can be sent").to_owned()));
    }
    let request = Entry { reference: run.label(), title: run.title, ..Entry::default() };
    let check = Check { name: job.name, url: job.url, job: id.to_string() };
    let current = Current { request, failed: vec![check], ..Current::default() };
    feedback::send(context, top, forge, &current, (About::Checks, &[]), to)
}

#[cfg(test)]
mod tests {
    use super::{Act, wording};
    use crate::model::approval::kind;
    use am_forge::Forge;
    use am_forge::runs::{Run, Status};

    #[test]
    fn every_act_a_site_has_is_a_category() {
        for forge in [Forge::GitHub, Forge::GitLab] {
            for act in Act::ALL {
                assert!(act.kind(forge).is_none_or(|name| kind::find(name).is_some()), "{act:?}");
            }
        }
        assert!(Act::Cancel.fits(Forge::GitHub, Status::Running));
        assert!(!Act::Cancel.fits(Forge::GitHub, Status::Passed));
        assert!(!Act::Rerun.fits(Forge::GitLab, Status::Failed), "GitLab only retries what failed");
        assert!(Act::Play.fits(Forge::GitLab, Status::Manual));
    }

    #[test]
    fn the_card_says_which_run_in_one_title_line() {
        let run = Run {
            reference: "#3".to_owned(),
            name: "CI".to_owned(),
            title: "a\nb".to_owned(),
            branch: "main".to_owned(),
            commit: "0123456789".to_owned(),
            ..Run::default()
        };
        let content = wording(&run, Some("test"), 9);
        assert_eq!((content.title.as_str(), content.target.as_str()), ("test · CI #3 · a b", "9"));
        assert!(content.body.contains("main") && content.body.contains("0123456"), "{}", content.body);
    }
}
