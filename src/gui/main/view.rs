//! 把樹與 session 狀態轉成視窗要顯示的資料。

use std::collections::{BTreeMap, BTreeSet};
use std::mem;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use slint::{ComponentHandle as _, Model as _, ModelRc, SharedString, VecModel};

use super::super::Gui;
use super::super::ui::{AppWindow, Detail, Inspector, ModeOption, Place, QueuedMessage};
use super::cards::{self, Chips};
use super::conversation::reply;
use super::conversation::tasks::{self, Activities};
use super::conversation::turns::{self, Conversations, Page as Turn};
use super::conversation::{context as context_usage, goal};
use super::events::{DIRECTORY_PREFIX, session_key};
use super::queue as waiting;
use crate::actions::Context;
use crate::actions::config as actions;
use crate::actions::conversation::{modes, plan};
use crate::actions::filter::{self, Search};
use crate::actions::session::approval;
use crate::actions::session::attention::{self, Entry, Kind};
use crate::actions::session::queue::{self, Listing};
use crate::actions::web;
use crate::gui::highlight::Languages;
use crate::model::session::Session;
use crate::model::session::State;
use crate::model::session::claude;
use crate::model::session::marks;
use crate::model::workspace::Workspace;
use crate::model::workspace::tree::{self, Item, Line, Opened, Snapshot};
use crate::system::clock;
use am_chat::activity::Task;
use am_chat::approval::Ask;
use am_core::locale::tr;
use am_core::problem::Outcome;
use am_core::trf;
use am_plugin::Target;

pub fn text(path: &Path) -> SharedString {
    path.to_string_lossy().as_ref().into()
}

/// 顯示用：家目錄縮寫成 `~`
pub fn short(context: &Context, path: &Path) -> SharedString {
    path.strip_prefix(&context.local.home).map_or_else(|_| text(path), |rest| format!("~/{}", rest.display()).into())
}

pub fn list<T: Clone + 'static>(items: Vec<T>) -> ModelRc<T> {
    ModelRc::from(Rc::new(VecModel::from(items)))
}

/// 把清單改成 `rows`：改在原本的清單上（只動有變的列），畫面的捲動位置才不會跳回開頭。
/// 原本的清單改不了（畫面的預設值）時用 `replace` 整份換掉
pub fn sync<T: Clone + 'static>(
    current: &ModelRc<T>,
    rows: Vec<T>,
    same: impl Fn(&T, &T) -> bool,
    replace: impl FnOnce(ModelRc<T>),
) {
    let Some(model) = current.as_any().downcast_ref::<VecModel<T>>() else {
        return replace(list(rows));
    };
    while model.row_count() > rows.len() {
        model.remove(model.row_count().saturating_sub(1));
    }
    for (index, row) in rows.into_iter().enumerate() {
        match model.row_data(index) {
            Some(old) if same(&old, &row) => {}
            Some(_) => model.set_row_data(index, row),
            None => model.push(row),
        }
    }
}

/// 只改符合條件的列（勾選、收合…），其他的不動
pub fn update_rows<T: 'static>(rows: &ModelRc<T>, wanted: impl Fn(&T) -> bool, change: impl Fn(&mut T)) {
    for index in 0..rows.row_count() {
        if let Some(mut row) = rows.row_data(index).filter(&wanted) {
            change(&mut row);
            rows.set_row_data(index, row);
        }
    }
}

/// 跟 [`sync`] 一樣改在原本的清單上，但頭尾相同的不動，只換中間：長清單中間插入或拿掉幾列時，後面的不必重畫
pub fn splice<T: Clone + PartialEq + 'static>(
    current: &ModelRc<T>,
    mut rows: Vec<T>,
    replace: impl FnOnce(ModelRc<T>),
) {
    let Some(model) = current.as_any().downcast_ref::<VecModel<T>>().filter(|model| model.row_count() > 0) else {
        return replace(list(rows));
    };
    let old: Vec<T> = model.iter().collect();
    let head = old.iter().zip(&rows).take_while(|(before, after)| before == after).count();
    let rest = old.len().min(rows.len()).saturating_sub(head);
    let tail = old.iter().rev().zip(rows.iter().rev()).take(rest).take_while(|(before, after)| before == after).count();
    for _ in head..old.len().saturating_sub(tail) {
        model.remove(head);
    }
    rows.truncate(rows.len().saturating_sub(tail));
    for (index, row) in rows.into_iter().enumerate().skip(head) {
        model.insert(index, row);
    }
}

/// 選單上的權限模式；完全不問的只在設定與命令列選得到
const MODES: [&str; 5] = ["", "plan", "manual", "acceptEdits", "auto"];

fn detail(shown: Shown) -> Detail {
    let Shown { session, state, log, model, effort, styles, plan, held, carried, ask, .. } = shown;
    let mut detail = Detail {
        id: session.id.as_str().into(),
        state: if matches!(state, State::Idle | State::Running | State::Done) { "" } else { state.label() }.into(),
        idle: state == State::Idle,
        model: model.into(),
        effort: effort.into(),
        mode_label: modes::mode_label(session.permission_mode.as_deref().unwrap_or_default()).into(),
        mode: session.permission_mode.unwrap_or_default().into(),
        modes: list(MODES.map(|id| ModeOption { id: id.into(), title: modes::mode_label(id).into() }).to_vec()),
        style: session.output_style.unwrap_or_default().into(),
        styles: list(styles.into_iter().map(Into::into).collect()),
        planned: plan.is_some(),
        plan: plan.unwrap_or_default().into(),
        running: state.working(),
        in_terminal: state == State::InTerminal,
        cut: state == State::Interrupted,
        // 還在終端機裡時沒有東西能確認
        queue_held: held && state != State::InTerminal,
        queue_carried: carried && state == State::InTerminal,
        ..Detail::default()
    };
    detail.notice = log.into();
    if let Some(ask) = ask {
        detail.ask = ask.text().into();
        detail.ask_id = ask.id.into();
        detail.ask_rule = ask.rule.unwrap_or_default().into();
    }
    detail
}

/// 一次更新要顯示的東西；在背景執行緒算好
pub struct Frame {
    pub(in crate::gui) lines: Vec<Line>,
    /// 匯入的根資料夾
    /// 匯入的資料夾，與卡片上的備註、狀態
    pub workspace: Workspace,
    selected: String,
    detail: Option<Shown>,
    /// 篩選前全部的 repo 與 worktree（plugin 的篩選問的是這些）
    pub all_targets: Vec<Target>,
    /// 等著使用者的事
    pub waiting: Vec<Entry>,
    /// 關掉通知的 session（id）
    pub quiet: BTreeSet<String>,
    /// 每個 session 在背景跑幾個任務；沒有的不列
    pub background: BTreeMap<String, usize>,
}

/// 側欄選到的列
pub struct Selection {
    pub key: String,
    /// 使用者正看著它：結果出來就算看過
    pub watching: bool,
}

/// 等著使用者的事；正在看的那個 session 標成看過。讀不了的來源這次不列，它自己的分頁會說原因
fn waiting_sessions(context: &Context, sessions: &[(Session, State)], shown: &Selection) -> Outcome<Vec<Entry>> {
    let mut found = attention::collect(context, sessions).entries;
    let watched = found
        .iter()
        .position(|one| shown.watching && !one.seen && one.dismissible() && shown.key == session_key(&one.id));
    if let Some(entry) = watched.map(|index| found.remove(index)) {
        marks::mark_seen(&context.store, &entry.id)?;
        if entry.kind != Kind::Done {
            found.push(Entry { seen: true, ..entry });
        }
    }
    Ok(found)
}

struct Shown {
    session: Session,
    state: State,
    log: String,
    /// 目前看的那一問與它的回覆
    page: Turn,
    /// 下一次啟動會用的模型與 effort（session 自己選的，沒有就照設定）；空的是照 Claude Code 自己的
    model: String,
    effort: String,
    /// 可以選的輸出風格
    styles: Vec<String>,
    /// 等著看的計畫
    plan: Option<String>,
    /// 在背景跑的任務
    tasks: Vec<Task>,
    queued: Vec<QueuedMessage>,
    /// 排隊的暫停中，等使用者確認順序
    held: bool,
    /// 有一則由終端機帶著
    carried: bool,
    /// 正在等使用者同意的動作
    ask: Option<Ask>,
}

impl Frame {
    /// 設定頁的側欄：只留資料夾與 repo
    pub fn folders_only(mut self) -> Self {
        self.lines.retain(|line| matches!(line.item, Item::Folder { .. } | Item::Repository { .. }));
        self
    }
}

/// 讀全部的狀態檔。session 很多時要花時間，不在 UI 執行緒做
/// 上一次排好的側欄列和它的輸入：輸入全都一樣（每秒重算時絕大多數情況）就直接用，
/// 不再把上千個 repo 重新排一遍（路徑比對是閒置時最大的一筆開銷）
type Memo = (Arc<Snapshot>, Workspace, Vec<(Session, State)>, Vec<Opened>, BTreeSet<String>, Vec<Line>);

fn lines_of(
    snapshot: &Arc<Snapshot>,
    workspace: &Workspace,
    sessions: &[(Session, State)],
    opened: &[Opened],
    collapsed: &BTreeSet<String>,
) -> Vec<Line> {
    static LAST: OnceLock<Mutex<Option<Memo>>> = OnceLock::new();
    let mut last = LAST.get_or_init(|| Mutex::new(None)).lock().unwrap_or_else(PoisonError::into_inner);
    if let Some((then_snapshot, then_workspace, then_sessions, then_opened, then_collapsed, found)) = last.as_ref()
        && Arc::ptr_eq(then_snapshot, snapshot)
        && then_workspace == workspace
        && then_sessions == sessions
        && then_opened == opened
        && then_collapsed == collapsed
    {
        return found.clone();
    }
    let found = tree::lines(snapshot, workspace, sessions, opened, collapsed);
    *last = Some((
        Arc::clone(snapshot),
        workspace.clone(),
        sessions.to_vec(),
        opened.to_vec(),
        collapsed.clone(),
        found.clone(),
    ));
    found
}

/// 選到的 session 頁要的東西
fn shown_session(
    context: &Context,
    session: Session,
    state: State,
    tasks: Vec<Task>,
    conversations: &Conversations,
) -> Outcome<Shown> {
    let log = match state {
        State::Failed => context.store.log_tail(&session.id),
        State::WaitingLimit => context.store.waiting_until(&session.id).map_or_default(|until| {
            trf!(
                "Usage limit reached; it continues by itself after {until}. Press Stop if you do not want to wait.",
                until = clock::clock(until)
            )
        }),
        State::NeedsApproval => context.store.approval_notice(&session.id),
        State::Asking
        | State::Planned
        | State::Running
        | State::InTerminal
        | State::Done
        | State::Interrupted
        | State::Idle => String::new(),
    };
    let config = claude::config_directory(&context.local.home);
    let page = conversations.page(context, &config, &session.id, state);
    let inherited = actions::config_for(context, &session.directory).claude;
    let chosen = claude::for_session(&inherited, &session);
    let model = chosen.model.unwrap_or_default();
    let Listing { queued, held, carried } = queue::listing(context, &session)?;
    let queued = queued.iter().map(waiting::row).collect();
    let ask = approval::pending(context, &session.id);
    let styles = conversations.styles(|| modes::styles(context, &session.directory));
    let plan = plan::waiting(context, &session.id, state);
    Ok(Shown {
        session,
        state,
        log,
        page,
        model,
        effort: chosen.effort,
        styles,
        plan,
        tasks,
        queued,
        held,
        carried,
        ask,
    })
}

pub fn compute(
    context: &Context,
    snapshot: &Arc<Snapshot>,
    collapsed: &BTreeSet<String>,
    search: &Search,
    selection: Selection,
    (conversations, activities): (&Conversations, &Activities),
) -> Outcome<Frame> {
    let mut sessions = Vec::new();
    for session in context.store.list()? {
        let state = context.store.state(&session.id)?;
        sessions.push((session, state));
    }
    let waiting = waiting_sessions(context, &sessions, &selection)?;
    let mut running = activities.read(context, &sessions);
    let background = running.iter().map(|(id, tasks)| (id.clone(), tasks.len())).collect();
    let selected = selection.key;
    let ids = sessions.iter().map(|(one, _)| &one.id);
    let quiet = ids.filter(|id| marks::quiet(&context.store, id)).cloned().collect();
    let workspace = context.workspace.load()?;
    // 搜尋時全部展開，符合的藏在收合的資料夾裡也找得到
    let searching = !search.is_empty();
    let nothing_collapsed = BTreeSet::new();
    let opened = web::opened(context)?;
    let folded = if searching { &nothing_collapsed } else { collapsed };
    let lines = lines_of(snapshot, &workspace, &sessions, &opened, folded);
    let all_targets = lines
        .iter()
        .filter_map(|line| match &line.item {
            Item::Repository { path } | Item::Worktree { path, .. } => {
                Some(Target { path: path.display().to_string(), branch: line.branch.clone() })
            }
            Item::Folder { .. } | Item::Session { .. } | Item::Opened { .. } | Item::Others => None,
        })
        .collect();
    let lines = filter::run(context, lines, search)?;
    let shown = sessions.into_iter().find(|(one, _)| selected == session_key(&one.id));
    let detail = shown.map(|(session, state)| {
        let tasks = running.remove(&session.id).unwrap_or_default();
        shown_session(context, session, state, tasks, conversations)
    });
    let detail = detail.transpose()?;
    Ok(Frame { lines, workspace, selected, detail, all_targets, waiting, quiet, background })
}

/// 把算好的結果放上視窗。不碰表單，輸入到一半不會被重設
pub fn apply(
    window: &AppWindow,
    mut frame: Frame,
    chips: &Chips<'_>,
    replies: &reply::State,
    languages: &Arc<Languages>,
) {
    let rows = cards::build(&frame.lines, &frame.workspace, &frame.selected, chips);
    sync(&window.get_rows(), rows, cards::same, |new| window.set_rows(new));
    window.set_selected(frame.selected.as_str().into());
    let directory = frame.detail.as_ref().map_or_default(|one| one.session.directory.clone());
    let empty = Turn::default();
    let page = frame.detail.as_ref().map_or(&empty, |one| &one.page);
    let plan = frame.detail.as_ref().and_then(|one| one.plan.as_deref());
    turns::show(window, page);
    goal::show(window, page.goal.as_ref());
    reply::show(replies, window, (&page.question, &page.replies, plan.unwrap_or_default()), &directory, languages);
    tasks::show(window, frame.detail.as_ref().map_or(&[], |one| &one.tasks));
    context_usage::show(window, page.fill);
    let queued = frame.detail.as_mut().map_or_default(|one| mem::take(&mut one.queued));
    let mut detail = frame.detail.map_or_default(detail);
    detail.quiet = frame.quiet.contains(detail.id.as_str());
    detail.queued = waiting::keep(window, &detail.id, queued);
    window.set_detail(detail);
}

/// 選取或重新掃描後填一次資料夾頁；回傳「掛在」各選項代表的父節點
pub fn place(window: &AppWindow, gui: &Gui) -> Outcome<Vec<Option<PathBuf>>> {
    let context = gui.context.borrow();
    let snapshot = gui.snapshot.borrow();
    // 按鈕上只寫 App 名稱，設定裡可以是完整的路徑
    let shown = gui.selected.borrow().strip_prefix(DIRECTORY_PREFIX).map(PathBuf::from);
    let opened_with =
        shown.map_or_else(|| context.config.clone(), |path| actions::config_for(&context, &path)).open.folder;
    let folder_app = Path::new(&opened_with).file_stem().unwrap_or_default().to_string_lossy();
    let inspector = window.global::<Inspector<'_>>();
    inspector.set_folder_app(folder_app.as_ref().into());
    let selected = gui.selected.borrow().clone();
    // 只看資料夾、repo、worktree；種類直接從掃描結果查，不必把整棵樹攤平
    let Some(path) = selected.strip_prefix(DIRECTORY_PREFIX).map(Path::new).filter(|path| path.is_dir()) else {
        window.set_place(Place::default());
        return Ok(Vec::new());
    };
    let is_worktree = snapshot.worktrees.values().flatten().any(|one| one.path == path);
    let kind = if snapshot.worktrees.contains_key(path) {
        "repository"
    } else if is_worktree {
        "worktree"
    } else {
        "folder"
    };
    window.set_place(Place { kind: kind.into() });
    if kind == "worktree" {
        // 只有 worktree 頁需要「掛在」的選項，才讀 workspace.json
        let workspace = context.workspace.load()?;
        return Ok(fill_parents(window, &snapshot, &workspace, path));
    }
    Ok(Vec::new())
}

/// `child` 可以改掛的位置：第一項是自己的 repo，不含自己與自己的子 worktree
fn fill_parents(window: &AppWindow, snapshot: &Snapshot, workspace: &Workspace, child: &Path) -> Vec<Option<PathBuf>> {
    let mut parents = vec![None];
    let mut labels = vec![SharedString::from(tr("Under its own repo"))];
    let mut current = 0;
    for (owner, worktrees) in &snapshot.worktrees {
        for one in worktrees.iter().filter(|one| !workspace.descends_from(&one.path, child)) {
            if workspace.parent_of(child) == Some(one.path.as_path()) {
                current = labels.len();
            }
            let name = owner.file_name().unwrap_or_default().to_string_lossy();
            labels.push(format!("{name} · {}", one.branch).into());
            parents.push(Some(one.path.clone()));
        }
    }
    window.set_parent_labels(list(labels));
    window.set_parent_index(i32::try_from(current).unwrap_or_default());
    parents
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use slint::{Model as _, ModelRc};

    use super::{list, splice, sync};

    #[test]
    fn lists_are_edited_in_place() {
        let model: ModelRc<i32> = list(vec![1, 2, 3]);
        for wanted in [vec![1, 5], vec![1, 5, 7, 8], Vec::new()] {
            let mut replaced = false;
            sync(&model, wanted.clone(), PartialEq::eq, |_| replaced = true);
            assert!(!replaced, "同一份清單");
            assert_eq!(model.iter().collect::<Vec<_>>(), wanted);
        }
        let mut replaced = false;
        sync(&ModelRc::default(), vec![1], PartialEq::eq, |_| replaced = true);
        assert!(replaced, "預設的清單改不了, 整份換");
    }

    #[test]
    fn only_the_middle_of_a_long_list_changes() {
        let current = list((1..=5).collect::<Vec<i32>>());
        for rows in [vec![1, 2, 9, 3, 4, 5], vec![1, 2, 3, 4, 5], vec![1, 1, 5, 5], vec![], vec![7]] {
            let empty = current.row_count() == 0;
            let replaced = Cell::new(None);
            splice(&current, rows.clone(), |model| replaced.set(Some(model)));
            let replaced = replaced.take();
            assert_eq!(replaced.is_some(), empty, "{rows:?}");
            assert_eq!(replaced.unwrap_or_else(|| current.clone()).iter().collect::<Vec<_>>(), rows);
        }
    }
}
