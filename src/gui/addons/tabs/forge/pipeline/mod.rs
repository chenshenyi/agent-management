//! pipeline 分頁：目前分支的在前，再來是最近的。點一筆展開它的工作，點工作在中間欄看 log。
//! 會改到網站的操作先問，使用者在確認框同意後才送（跟核可卡片同一套檢查與紀錄）。

pub(super) mod rows;

use std::collections::BTreeSet;
use std::mem;
use std::path::Path;
use std::time::{Duration, Instant};

use super::super::progress::{Shared, Told};
use super::{Key, Lookup, Pushes, place, sites};
use crate::actions::Context;
use crate::actions::inspect::{self, Target};
use crate::actions::remote::pipeline::{self as actions, Act};
use crate::actions::worktree::jj;
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::trf;
use am_forge::Forge;
use am_forge::cache::FRESH;
use am_forge::runs::{self, Jobs, Overview};
use am_plugin::{Action, Confirm, JobLog, Method, Plugin, Query, Response};

/// 有在跑的多久重查一次
const ACTIVE: Duration = Duration::from_secs(10);
/// 剛送出操作後多久之內也算有在跑：網站晚幾秒才反映
const SETTLING: Duration = Duration::from_secs(60);
/// 確認過的操作前面多這個
const CONFIRMED: &str = "do:";
const RUN: &str = "run:";
const JOB: &str = "job:";

/// 列的代號指的是哪一筆或哪一個工作
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Picked {
    Run(u64),
    Job(u64),
}

impl Picked {
    fn of(item: &str) -> Option<Self> {
        let number = |rest: &str| rest.parse::<u64>().ok();
        let run = item.strip_prefix(RUN).and_then(number).map(Self::Run);
        run.or_else(|| item.strip_prefix(JOB).and_then(number).map(Self::Job))
    }

    const fn id(self) -> u64 {
        match self {
            Self::Run(id) | Self::Job(id) => id,
        }
    }
}

#[derive(Debug)]
pub struct Pipelines {
    context: Context,
    forge: Forge,
    found: Lookup<Overview>,
    jobs: Lookup<Jobs>,
    /// 展開中的那幾筆
    open: BTreeSet<u64>,
    pushes: Pushes,
    working: Shared,
    told: Told,
    /// 上一次送出操作的時間
    acted: Option<Instant>,
    /// 網站上的東西剛被改過：下一次不管新不新鮮都重查
    stale: bool,
}

impl Pipelines {
    pub fn new(context: Context) -> Self {
        Self {
            context,
            forge: Forge::GitHub,
            found: Lookup::default(),
            jobs: Lookup::default(),
            open: BTreeSet::new(),
            pushes: Pushes::default(),
            working: Shared::default(),
            told: Told::default(),
            acted: None,
            stale: false,
        }
    }

    fn key(&self, top: &Path) -> Key {
        (top.to_path_buf(), self.forge, jj::forge_branch(&self.context, top))
    }

    fn jobs_key(&self, top: &Path, run: u64) -> Key {
        (top.to_path_buf(), self.forge, run.to_string())
    }

    fn settling(&self) -> bool {
        self.acted.is_some_and(|at| at.elapsed() < SETTLING)
    }

    /// 多舊算舊：有在跑或剛送出操作時查得勤
    fn age(&self, active: bool) -> Duration {
        if active || self.settling() { ACTIVE } else { FRESH }
    }

    /// 該查的丟到背景查：清單，與展開中那幾筆的工作
    fn look(&mut self, top: &Path, anyway: bool) {
        let (listed, forge) = (self.key(top), self.forge);
        let again = anyway || mem::take(&mut self.stale);
        if self.pushes.moved(&listed) {
            self.found.outdated(&listed);
        }
        let known = self.found.found(&listed);
        let age = self.age(known.as_ref().is_some_and(Overview::active) || self.pushes.recent(&listed));
        let (place, branch) = (top.to_path_buf(), listed.2.clone());
        self.found.refresh_within(&listed, age, again, move || runs::overview(&place, forge, &branch));
        for &run in &self.open {
            self.look_jobs(top, run, known.as_ref(), again);
        }
    }

    fn look_jobs(&self, top: &Path, run: u64, known: Option<&Overview>, anyway: bool) {
        let status = known.and_then(|all| all.all().find(|one| one.id == run)).map(|one| one.status);
        let key = self.jobs_key(top, run);
        let age = self.age(unfinished(status, self.jobs.found(&key).as_ref()));
        let (place, forge) = (top.to_path_buf(), self.forge);
        self.jobs.refresh_within(&key, age, anyway, move || runs::jobs(&place, forge, run));
    }

    fn fold(&mut self, run: u64) {
        if !self.open.remove(&run) {
            self.open.insert(run);
        }
    }

    /// 網址只從查到的東西拿
    fn address(&self, top: &Path, picked: Picked) -> Option<String> {
        match picked {
            Picked::Run(id) => {
                self.found.found(&self.key(top))?.all().find(|one| one.id == id).map(|one| one.url.clone())
            }
            Picked::Job(id) => self.open.iter().find_map(|&run| {
                let found = self.jobs.found(&self.jobs_key(top, run))?;
                found.jobs.iter().find(|one| one.id == id).map(|one| one.url.clone())
            }),
        }
    }

    /// 要使用者看過再同意的：寫清楚是哪一筆、哪個分支與 commit
    fn confirm(&self, top: &Path, act: Act, picked: Picked) -> Option<Confirm> {
        let overview = self.found.found(&self.key(top))?;
        let (run, job) = match picked {
            Picked::Run(id) if !act.on_job() => (overview.all().find(|one| one.id == id)?.clone(), None),
            Picked::Job(id) if act.on_job() => self.open.iter().find_map(|&run| {
                let job = self.jobs.found(&self.jobs_key(top, run))?.jobs.into_iter().find(|one| one.id == id)?;
                Some((overview.all().find(|one| one.id == run)?.clone(), Some(job.name)))
            })?,
            Picked::Run(_) | Picked::Job(_) => return None,
        };
        let what = job.map_or_else(|| run.label(), |job| format!("{job} · {}", run.label()));
        let commit: String = run.commit.chars().take(7).collect();
        let prefix = if picked.id() == run.id { RUN } else { JOB };
        Some(Confirm {
            title: act.label().to_owned(),
            text: format!("{what}\n{}\n{} · {commit}", run.title, run.branch),
            warning: trf!("This is done on {name} right away.", name = self.forge.name()),
            label: act.label().to_owned(),
            action: format!("{CONFIRMED}{}", act.name()),
            item: format!("{prefix}{}", picked.id()),
            safe: act != Act::Cancel,
        })
    }

    /// 在背景做一件會花時間的事；同時只做一件
    fn work(&mut self, top: &Path, what: &'static str, work: impl FnOnce() -> Outcome<String> + Send + 'static) {
        if self.working.busy().is_none() {
            self.told.start(top);
            self.working.start(what, work);
        }
    }

    fn send(&mut self, top: &Path, act: Act, picked: Picked) {
        if act.on_job() != matches!(picked, Picked::Job(_)) {
            return;
        }
        let (context, place, forge) = (self.context.clone(), top.to_path_buf(), self.forge);
        self.acted = Some(Instant::now());
        self.work(top, tr("Sending…"), move || actions::send_now(&context, &place, forge, act, picked.id()));
    }

    /// 回傳要在中間欄看的 log
    fn act(&mut self, top: &Path, query: &Query, response: &mut Response) -> Outcome {
        let picked = query.item.as_deref().and_then(Picked::of);
        let action = query.action.as_deref();
        let named = |name: &str| Act::ALL.into_iter().find(|one| one.name() == name);
        match (action, picked) {
            (None | Some("fold"), Some(Picked::Run(run))) => self.fold(run),
            (None | Some("log"), Some(Picked::Job(job))) => {
                response.log = Some(JobLog { repository: top.to_path_buf(), gitlab: self.forge == Forge::GitLab, job });
            }
            (Some("send"), Some(Picked::Job(job))) => {
                let (context, place, forge) = (self.context.clone(), top.to_path_buf(), self.forge);
                let session = query.session.clone();
                self.work(top, tr("Sending to the agent…"), move || {
                    actions::hand(&context, &place, forge, job, session.as_deref())
                });
            }
            (Some("web"), Some(picked)) => {
                if let Some(url) = self.address(top, picked).filter(|url| url.starts_with("http")) {
                    inspect::open_url(&url)?;
                }
            }
            (Some("web"), None) => inspect::open_url(&inspect::remote(&Target::open(top)?)?)?,
            (Some(action), picked) => {
                // 代號一定跟著列來：沒有列的（例如命令列送給分頁的動作）什麼都不做
                let confirmed = action.strip_prefix(CONFIRMED);
                let act = named(confirmed.unwrap_or(action));
                let (Some(act), Some(picked)) = (act, picked) else {
                    if action == "refresh" {
                        return Ok(());
                    }
                    return Err(Problem::Refused(trf!("Nothing to do for “{action}”", action)));
                };
                if confirmed.is_some() {
                    self.send(top, act, picked);
                } else {
                    response.confirm = self.confirm(top, act, picked);
                }
            }
            (None, None) => {}
        }
        Ok(())
    }

    fn show(&mut self, top: &Path, response: &mut Response) {
        if let Some(Ok(text) | Err(text)) = self.working.take() {
            self.told.put(text);
            self.stale = true;
        }
        let key = self.key(top);
        let (loading, found) = self.found.known(&key);
        match found {
            Some(Ok(overview)) => {
                let jobs = |run| self.jobs.known(&self.jobs_key(top, run));
                response.rows = rows::rows(self.forge, &overview, &self.open, jobs);
                if overview.all().next().is_none() {
                    response.lines.push(tr("No pipelines yet").to_owned());
                }
            }
            Some(Err(problem)) => response.lines.push(problem),
            None => {}
        }
        let busy = self.working.busy();
        self.found.tell(&key, response);
        response.lines.extend(busy.map(str::to_owned));
        response.lines.extend(self.told.line(top));
        response.lines.extend(loading.then(|| tr("Loading…").to_owned()));
        let jobs_loading = self.open.iter().any(|&run| self.jobs.known(&self.jobs_key(top, run)).0);
        // 剛做完還沒重查的再問一次
        response.pending = loading || jobs_loading || busy.is_some() || self.stale;
    }
}

/// 那一筆在跑，或上次讀到的工作還有在跑的：清單先知道跑完了，工作要再讀一次才跟上
fn unfinished(status: Option<runs::Status>, jobs: Option<&Jobs>) -> bool {
    let cached = jobs.is_some_and(|found| found.jobs.iter().any(|one| one.status.active()));
    status.is_some_and(runs::Status::active) || cached
}

impl Plugin for Pipelines {
    fn call(&mut self, _method: Method, query: &Query) -> Result<Response, String> {
        self.context.refresh();
        let (top, forge) = place(&self.context, query)?;
        self.forge = forge;
        self.told.follow(&top, query);
        let mut response = Response {
            toggles: sites(&self.context, &top, forge),
            corner: vec![Action::new("refresh", tr("Refresh")).icon("refresh")],
            more: vec![Action::new("web", tr("Open repo on the web"))],
            ..Response::default()
        };
        let acted = self.act(&top, query, &mut response);
        self.look(&top, query.action.as_deref() == Some("refresh"));
        self.show(&top, &mut response);
        if let Err(problem) = acted {
            response.message = problem.to_string();
        }
        Ok(response)
    }
}

#[cfg(test)]
mod tests {
    use super::{Picked, Pipelines, unfinished};
    use crate::actions::Context;
    use am_forge::runs::{Job, Jobs, Status};
    use am_plugin::{Query, Response};

    #[test]
    fn jobs_read_mid_run_are_read_again_soon_after_it_ends() {
        let jobs = |status| Jobs { jobs: vec![Job { status, ..Job::default() }], partial: false };
        assert!(unfinished(Some(Status::Passed), Some(&jobs(Status::Running))));
        assert!(unfinished(Some(Status::Running), None));
        assert!(!unfinished(Some(Status::Passed), Some(&jobs(Status::Passed))));
    }

    #[test]
    fn a_row_says_which_it_is() {
        assert_eq!(Picked::of("run:7"), Some(Picked::Run(7)));
        assert_eq!(Picked::of("job:8"), Some(Picked::Job(8)));
        for other in ["run:", "job:-1", "x:1", "run:1; rm"] {
            assert_eq!(Picked::of(other), None, "{other}");
        }
    }

    #[test]
    fn a_confirmed_action_without_a_row_does_nothing() {
        let root = tempfile::tempdir().unwrap();
        let mut tab = Pipelines::new(Context::at(root.path()));
        for action in ["do:cancel", "do:play", "cancel"] {
            let query = Query { action: Some(action.to_owned()), ..Query::default() };
            let mut response = Response::default();
            assert!(tab.act(root.path(), &query, &mut response).is_err(), "{action}");
            assert!(tab.working.busy().is_none() && response.confirm.is_none(), "{action}");
        }
    }
}
