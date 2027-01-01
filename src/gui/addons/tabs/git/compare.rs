//! Git 的「跟父分支比」：標題寫差幾個檔案。差異在背景算，以兩端的 commit 當代號：
//! 代號換了就另開一份，舊的那份算完也沒有人看。

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;

use am_core::locale::tr;
use am_core::problem::Outcome;
use am_core::{trf, trn};
use am_git::branches;
use am_plugin::{Action, Choice, Choose, Jump, Response, Show, TabRow};

use super::{Done, Git, Part, SEPARATOR};
use crate::actions::inspect::{self, Target};
use crate::actions::worktree::compare::{self, Against, Compared};
use crate::gui::addons::tabs::status_tone;
use crate::gui::addons::tabs::tree::{Shape, file as file_row, list};

/// 功能的代號
const FEATURE: &str = "compare";

type Found = Result<Compared, String>;

/// 一個 worktree 目前算的那一份
struct Entry {
    against: Against,
    slot: Arc<Mutex<Option<Found>>>,
    /// 同一個父分支上一次算好的：新的還沒好時先照它畫
    last: Option<(Against, Found)>,
}

#[derive(Default)]
pub(super) struct Comparing {
    /// worktree → 使用者指定要比的分支（不存，重開回到父分支）
    chosen: BTreeMap<PathBuf, String>,
    found: BTreeMap<PathBuf, Entry>,
}

impl Comparing {
    /// 這個 worktree 目前代表改動的 commit
    fn change(&self, top: &Path) -> Option<String> {
        let (_, outcome) = self.found.get(top)?.last.as_ref()?;
        outcome.as_ref().ok().map(|one| one.change.clone())
    }
}

/// 要比的兩端；指定的分支不在了就回到父分支。在父分支上、或沒有東西可比是 `None`
fn ends(git: &mut Git, top: &Path) -> Option<Against> {
    let chosen = git.comparing.chosen.get(top).map(String::as_str);
    let found = compare::against(&git.context, top, chosen).unwrap_or_else(|_| {
        git.comparing.chosen.remove(top);
        compare::against(&git.context, top, None).ok().flatten()
    });
    found.filter(|one| !one.own)
}

/// 開始算（代號沒變就不重算），回傳現在能畫的那一份與是不是還在算
fn latest(git: &mut Git, top: &Path, against: Against) -> (Option<(Against, Found)>, bool) {
    let previous = git.comparing.found.remove(top);
    let mut entry = match previous {
        Some(entry) if entry.against == against => entry,
        previous => {
            let slot = Arc::new(Mutex::new(None));
            let (filled, place, ends) = (Arc::clone(&slot), top.to_path_buf(), against.clone());
            drop(thread::spawn(move || {
                let outcome = compare::compare(&place, &ends).map_err(|problem| problem.to_string());
                *filled.lock().unwrap_or_else(PoisonError::into_inner) = Some(outcome);
            }));
            let last = previous.and_then(|one| one.last).filter(|(before, _)| before.name == against.name);
            Entry { against, slot, last }
        }
    };
    let outcome = entry.slot.lock().unwrap_or_else(PoisonError::into_inner).clone();
    let pending = outcome.is_none();
    if let Some(outcome) = outcome {
        entry.last = Some((entry.against.clone(), outcome));
    }
    let shown = entry.last.clone();
    git.comparing.found.insert(top.to_path_buf(), entry);
    (shown, pending)
}

/// 這一區的內容。算的期間照上一份畫
pub(super) fn respond(git: &mut Git, target: &Target) -> Response {
    let choose = Action::new("compare-choose", tr("Compare with another branch…")).icon("git");
    let nothing =
        |line: &str| Response { lines: vec![line.to_owned()], corner: vec![choose.clone()], ..Response::default() };
    let Some(top) = target.top.clone() else {
        return Response::default();
    };
    let Some(against) = ends(git, &top) else {
        git.comparing.found.remove(&top);
        return nothing(tr("No parent branch to compare with"));
    };
    let (shown, pending) = latest(git, &top, against);
    let Some((drawn, outcome)) = shown else {
        return Response { pending, ..nothing(tr("Comparing…")) };
    };
    let found = match outcome {
        Ok(found) => found,
        Err(problem) => {
            let failed = TabRow { tone: "danger".to_owned(), ..TabRow::note(problem) };
            let title = trf!("Compare with {base}", base = drawn.name);
            return Response { rows: vec![failed], pending, ..nothing(&title) };
        }
    };
    let title = trn!(
        count = found.files.len(),
        "Compared with {base} ({count} file)" | "Compared with {base} ({count} files)",
        base = drawn.name
    );
    let lag = compare::lag(found.behind);
    let title = if lag.is_empty() { title } else { format!("{title}, {lag}") };
    let mut corner = vec![choose];
    if !found.files.is_empty() {
        corner.insert(0, Action::new("compare-all", tr("View all changes")).icon("eye"));
    }
    // restack 只接父分支，跟指定的分支比時不給按
    if found.behind > 0 && !git.comparing.chosen.contains_key(&top) {
        corner.insert(0, Action::new("restack", tr("Restack…")).icon("refresh"));
    }
    // 會衝突時標題用警告色寫出來，不然寫有幾個檔案
    let conflicts = found.conflicts.as_deref().filter(|one| !one.is_empty());
    let (summary, tone) = match conflicts {
        Some(conflicts) => (compare::verdict(conflicts), "warning"),
        None if found.files.is_empty() => (String::new(), ""),
        None => (found.files.len().to_string(), ""),
    };
    let mut lines = vec![title];
    lines.extend(conflicts.map(|_| summary.clone()));
    if !found.files.is_empty() && dirty(target) {
        lines.push(tr("Changes that are not committed yet are not included").to_owned());
    }
    Response {
        rows: listed(git, &found),
        lines,
        summary,
        summary_tone: tone.to_owned(),
        corner,
        pending,
        ..Response::default()
    }
}

/// 有沒有 commit 的改動；讀不出來當作沒有
fn dirty(target: &Target) -> bool {
    inspect::status(target).is_ok_and(|overview| !overview.changes.is_empty())
}

fn listed(git: &Git, found: &Compared) -> Vec<TabRow> {
    let changed = |path: &str| found.files.iter().any(|one| one.file.path == path);
    // 這個分支沒有列出這個路徑（改名之類）的衝突檔案，只能另外列
    let unlisted = found.conflicts.iter().flatten().filter(|path| !changed(path));
    let apart = unlisted.map(|path| {
        let row =
            TabRow { detail: tr("Conflicts").to_owned(), detail_tone: "git-conflict".to_owned(), ..TabRow::default() };
        file_row(row, path, None)
    });
    apart.chain(files(git, found)).collect()
}

fn files(git: &Git, found: &Compared) -> Vec<TabRow> {
    let change = &found.change;
    let files: Vec<_> = found.files.iter().map(|one| (one.file.path.clone(), one)).collect();
    let shape = Shape { tree: git.saved.tree, closed: &git.folders, depth: 0 };
    let file = |path: &str, one: &&compare::Changed| {
        let id = format!("cf:{change}{SEPARATOR}{path}");
        let counts = one.counts.map_or_else(String::new, |(added, removed)| format!("+{added} −{removed} "));
        let detail = format!("{counts}{}", one.file.status.letter());
        let clashes = found.conflicts.iter().flatten().any(|other| *other == one.file.path);
        let (detail, detail_tone, tone) = if clashes {
            (format!("{} · {detail}", tr("Conflicts")), "git-conflict", "git-conflict")
        } else {
            (detail, "", status_tone(one.file.status))
        };
        TabRow {
            selected: git.selected == id,
            detail,
            detail_tone: detail_tone.to_owned(),
            tone: tone.to_owned(),
            id,
            ..TabRow::default()
        }
    };
    list(shape, change, &files, file, |_| TabRow::default())
}

/// 可以拿來比的分支；第一個是回到父分支
fn choices(target: &Target) -> Outcome<Choose> {
    let top = target.repository()?;
    let choice = |id: String, text: String| Choice { id, text, detail: String::new(), depth: 0 };
    let mut options = vec![choice(String::new(), tr("The parent branch").to_owned())];
    // 目前的分支不列：跟自己比沒有東西
    let local = branches::list(top)?.into_iter().filter(|one| one.worktree.as_deref() != Some(top)).map(|one| one.name);
    let remote = branches::remote_only(top)?;
    options.extend(local.chain(remote).map(|name| choice(name.clone(), name)));
    Ok(Choose {
        title: tr("Compare with").to_owned(),
        options,
        folders: None,
        action: "compare-with".to_owned(),
        item: String::new(),
    })
}

/// 是這裡的動作才做
pub(super) fn act(
    git: &mut Git,
    action: &str,
    item: &str,
    input: &str,
    target: &Target,
    done: &mut Done,
) -> Outcome<bool> {
    let top = target.repository()?;
    match action {
        "compare-all" => {
            done.show = git.comparing.change(top).map(|commit| Show { commit, ..Show::default() });
        }
        "compare-choose" => done.review.choose = Some(choices(target)?),
        "compare-with" => {
            let name = item.strip_prefix(super::manage::BRANCH).unwrap_or(input);
            if name.is_empty() {
                git.comparing.chosen.remove(top);
            } else {
                git.comparing.chosen.insert(top.to_path_buf(), name.to_owned());
            }
            // 從改動或分支那裡選的：帶使用者去看結果
            if git.asked != Part::Compare {
                done.jump = Some(Jump { tab: FEATURE.to_owned(), action: String::new() });
            }
        }
        _ => return Ok(false),
    }
    Ok(true)
}
