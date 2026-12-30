//! 清理開發工具留下的東西：專案裡被 git 忽略的，與用戶資料夾底下的快取。先分析，使用者選了才移到垃圾桶。
//!
//! 移走之前每一個都重新看過：列出來之後可能多了檔案、有 agent 開始在裡面工作，或那個路徑已經是別的東西。

use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, SystemTime};

use super::session::SESSION_ENV;
use super::{Context, worktree};
use crate::model::plugins::size_text;
use am_clean::measure::measure;
use am_clean::{Candidate, Item, Origin, home, project};
use am_core::locale::tr;
use am_core::paths;
use am_core::problem::{Outcome, Problem};
use am_core::{trf, trn};
use am_git::{Worktree, ignored};

pub const PLUGIN: &str = "cleanup";

/// 比這個小的不列，只說有幾個：一個專案可以有上百個 `.DS_Store`
const SMALL: u64 = 1024 * 1024;
/// 這麼久以內還在寫的不移走：很可能有東西正在建置
const WRITING: Duration = Duration::from_mins(2);
/// 同時量幾個；再多磁碟也不會更快
const PARALLEL: usize = 4;

/// 看哪裡
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum Scope {
    /// 這個資料夾的 repo 與它的 worktree；不在 repo 裡時是底下匯入的那些 repo
    Folder(PathBuf),
    /// 匯入的全部 repo
    All,
    /// 用戶資料夾底下的快取
    Home,
}

/// 一個 checkout，或用戶資料夾
#[derive(Debug, Clone, Default)]
pub struct Group {
    /// `None` 是用戶資料夾
    pub checkout: Option<Worktree>,
    /// 大的在前
    pub items: Vec<Item>,
    /// 太小沒列的有幾個
    pub small: usize,
    /// 有 agent 正在裡面工作
    pub working: bool,
    /// 看不了的原因
    pub problem: Option<String>,
}

impl Group {
    /// 這一個能不能選
    pub const fn offered(&self, item: &Item) -> bool {
        !self.working && !item.repository
    }

    /// 要不要先勾好
    pub fn suggested(&self, item: &Item, now: SystemTime) -> bool {
        self.offered(item) && item.suggested(now)
    }
}

/// 為什麼可以清、清掉會怎樣
pub fn explain(origin: Origin) -> String {
    match origin {
        Origin::Built(command) => trf!("Made again by {command}", command),
        Origin::Fetched(tool) => trf!("{tool} downloads it again when needed", tool),
        Origin::Tagged => tr("Marked as a cache by the tool that made it").to_owned(),
        Origin::Doubtful(tool) => trf!("{tool} cache; it may hold things that cannot be downloaded again", tool),
        Origin::Cache => tr("In the cache folder, but this app does not know the tool").to_owned(),
        Origin::Unknown => tr("Ignored by git, but not recognized; look inside first").to_owned(),
    }
}

/// 使用者設的、會換掉快取位置的環境變數
fn variables() -> &'static BTreeMap<String, String> {
    // 從 Finder 打開時要問登入 shell，可能要好幾秒：問一次就好
    static FOUND: OnceLock<BTreeMap<String, String>> = OnceLock::new();
    // 單元測試不看使用者真的變數，結果才不會照機器而變
    let names = if cfg!(test) { Vec::new() } else { home::variables() };
    FOUND.get_or_init(|| paths::variables(&names))
}

fn caches(context: &Context, variables: &BTreeMap<String, String>) -> Vec<Candidate> {
    let own = context.local.cache();
    home::find(&context.local.home, variables, own.file_name().and_then(|name| name.to_str()).unwrap_or_default())
}

/// 家目錄本身是 repo（管理設定檔用的）：忽略的東西是整個家目錄，不是產物
fn is_home(context: &Context, top: &Path) -> bool {
    fs::canonicalize(&context.local.home).is_ok_and(|home| fs::canonicalize(top).is_ok_and(|top| top == home))
}

fn checkouts(context: &Context, scope: &Scope) -> Outcome<Vec<Worktree>> {
    let folder = match scope {
        Scope::Home => return Ok(Vec::new()),
        Scope::All => None,
        Scope::Folder(folder) => {
            let folder = fs::canonicalize(folder).map_err(|error| Problem::io(tr("open"), folder, &error))?;
            if am_git::toplevel(&folder).is_some() {
                return am_git::worktrees(&folder);
            }
            Some(folder)
        }
    };
    let known = worktree::snapshot(context)?.worktrees.into_iter();
    let wanted = known.filter(|(repository, _)| folder.as_ref().is_none_or(|one| repository.starts_with(one)));
    Ok(wanted.flat_map(|(_, all)| all).filter(|one| one.path.is_dir()).collect())
}

/// 量 `candidates`，大的在前；第二個是太小沒列的有幾個
fn weigh(candidates: &[Candidate], cancel: &AtomicBool) -> (Vec<Item>, usize) {
    let next = AtomicUsize::new(0);
    let work = || {
        let mut done = Vec::new();
        while let Some(one) = candidates.get(next.fetch_add(1, Ordering::Relaxed)) {
            done.push(Item::new(one, &measure(&one.path, cancel)));
        }
        done
    };
    let mut items: Vec<Item> = thread::scope(|scope| {
        // 全部起好才開始等，寫成一條 iterator 會變成一個接一個
        let mut running = Vec::new();
        for _ in 0..PARALLEL.min(candidates.len()) {
            running.push(scope.spawn(work));
        }
        running.into_iter().filter_map(|one| one.join().ok()).flatten().collect()
    });
    let all = items.len();
    items.retain(|one| one.bytes >= SMALL);
    items.sort_by(|one, other| other.bytes.cmp(&one.bytes).then_with(|| one.path.cmp(&other.path)));
    let small = all.saturating_sub(items.len());
    (items, small)
}

/// 一個 checkout 裡的，與它裡面指到別處的符號連結
fn look(context: &Context, checkout: &Worktree, cancel: &AtomicBool) -> (Group, Vec<PathBuf>) {
    let working = context.working(&checkout.path, env::var(SESSION_ENV).ok().as_deref());
    let group = Group { checkout: Some(checkout.clone()), working, ..Group::default() };
    if is_home(context, &checkout.path) {
        let reason = tr("Skipped: this repo is the whole user folder").to_owned();
        return (Group { problem: Some(reason), ..group }, Vec::new());
    }
    let listing = match ignored::list(&checkout.path) {
        Ok(listing) => listing,
        Err(problem) => return (Group { problem: Some(problem.to_string()), ..group }, Vec::new()),
    };
    let candidates: Vec<_> = listing.ignored.iter().filter_map(|path| project::classify(path)).collect();
    let (mut items, small) = weigh(&candidates, cancel);
    let touched = ignored::touched(&checkout.path, &listing.changed);
    for item in &mut items {
        item.active = touched;
    }
    // `node_modules/` 這種規則比對不到符號連結，所以沒 commit 的那些也看
    let links = listing.ignored.iter().chain(&listing.changed).filter(|path| path.is_symlink());
    (Group { items, small, ..group }, links.filter_map(|path| fs::canonicalize(path).ok()).collect())
}

/// 分析 `scope`；每看完一處就交給 `found`，全部看完回傳最後的結果（多了誰跟誰共用）
pub fn scan(context: &Context, scope: &Scope, cancel: &AtomicBool, found: impl Fn(&[Group])) -> Outcome<Vec<Group>> {
    let mut groups = Vec::new();
    let mut links = Vec::new();
    if *scope == Scope::Home {
        let (items, small) = weigh(&caches(context, variables()), cancel);
        groups.push(Group { items, small, ..Group::default() });
    }
    for checkout in checkouts(context, scope)? {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let (group, more) = look(context, &checkout, cancel);
        groups.push(group);
        links.extend(more);
        found(&groups);
    }
    for item in groups.iter_mut().flat_map(|group| &mut group.items) {
        item.shared = links.iter().filter(|link| link.starts_with(&item.path)).count();
    }
    Ok(groups)
}

fn unlisted() -> Problem {
    Problem::Refused(tr("it is not something the analysis lists (any more)").to_owned())
}

/// 現在的 `path` 是什麼；不在分析列得出來的裡面就拒絕，任意的路徑不能從這裡移走
fn examine(context: &Context, path: &Path) -> Outcome<Item> {
    let folder = path.parent().and_then(|one| fs::canonicalize(one).ok()).ok_or_else(unlisted)?;
    let same = |one: &Path| {
        one.file_name() == path.file_name()
            && one.parent().is_some_and(|up| fs::canonicalize(up).is_ok_and(|up| up == folder))
    };
    let weighed = |candidate: &Candidate| Item::new(candidate, &measure(&candidate.path, &AtomicBool::new(false)));
    if let Some(one) = caches(context, variables()).iter().find(|one| same(&one.path)) {
        return Ok(weighed(one));
    }
    let top = am_git::toplevel(&folder).filter(|top| !is_home(context, top)).ok_or_else(unlisted)?;
    if context.working(&top, env::var(SESSION_ENV).ok().as_deref()) {
        return Err(Problem::Refused(tr("an agent is working in this folder").to_owned()));
    }
    let ignored = ignored::list(&top)?.ignored;
    let found = ignored.iter().find(|one| same(one)).and_then(|one| project::classify(one));
    found.map(|one| weighed(&one)).ok_or_else(unlisted)
}

/// 現在可以移走的 `path`；不行時說原因
pub fn check(context: &Context, path: &Path) -> Outcome<Item> {
    let item = examine(context, path)?;
    // 清單不列小的（`.env` 就是），也就不能從這裡移走
    if item.bytes < SMALL {
        return Err(unlisted());
    }
    if item.repository {
        return Err(Problem::Refused(tr("there is a git repo or worktree inside").to_owned()));
    }
    let writing = |used| SystemTime::now().duration_since(used).is_ok_and(|age| age < WRITING);
    if item.used.is_some_and(writing) {
        return Err(Problem::Refused(tr("something wrote to it in the last two minutes; try again later").to_owned()));
    }
    Ok(item)
}

/// 移走的結果
#[derive(Debug, Default)]
pub struct Removed {
    pub items: Vec<Item>,
    /// 沒移走的與原因
    pub problems: Vec<String>,
}

impl Removed {
    pub fn summary(&self) -> String {
        let count = self.items.len();
        if count == 0 {
            return tr("Nothing was moved").to_owned();
        }
        let size = size_text(self.items.iter().map(|one| one.bytes).sum());
        trn!(
            count,
            "Moved {count} item ({size}) to the Trash; the space is free once you empty it"
                | "Moved {count} items ({size}) to the Trash; the space is free once you empty it",
            size
        )
    }
}

/// 把 `chosen` 一個一個用 `trash` 移走；做不到的說明原因，其他的照做
pub fn remove(context: &Context, chosen: &[PathBuf], trash: impl Fn(&Path) -> Outcome) -> Removed {
    let mut done = Removed::default();
    for path in chosen {
        match check(context, path).and_then(|item| trash(&item.path).map(|()| item)) {
            Ok(item) => done.items.push(item),
            Err(problem) => done.problems.push(trf!("{path}: {problem}", path = path.display(), problem)),
        }
    }
    done
}
