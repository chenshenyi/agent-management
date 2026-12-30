//! 檔案畫面的逐行追溯：另外在背景讀，讀得慢也不耽誤打開檔案。

pub(super) mod trace;

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use slint::{ComponentHandle as _, Model as _, SharedString};

use super::super::{Load, PAGE_VIEWER, load, next, reload_view, show_commit, with_window};
use super::{Source, table};
use crate::actions::inspect::Target;
use crate::actions::worktree::blame::{self, PLUGIN};
use crate::gui::Gui;
use crate::gui::ui::{AppWindow, Inspector, ViewRow};
use am_core::locale::tr;
use am_diff::{Kind, contents};
use am_explorer::git::blame::Line;
use am_git::history as commits;

/// 畫在一行左邊的字；沒有追溯的行全是空的
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Mark {
    /// 這一行還沒 commit；字在畫的時候才翻譯
    uncommitted: bool,
    /// 點它打開的 commit；還沒 commit 的行是空的
    commit: SharedString,
    short: SharedString,
    date: SharedString,
    author: SharedString,
    summary: SharedString,
}

impl Mark {
    fn of(line: &Line) -> Self {
        if !line.committed() {
            return Self { uncommitted: true, ..Self::default() };
        }
        Self {
            uncommitted: false,
            commit: line.hash.as_str().into(),
            short: line.short().into(),
            date: blame::date(line).into(),
            author: line.author.as_str().into(),
            summary: line.summary.as_str().into(),
        }
    }

    /// 寫到一列上；回傳有沒有變
    fn write(&self, row: &mut ViewRow) -> bool {
        let now = Self {
            uncommitted: false,
            commit: row.blame_commit.clone(),
            short: row.blame_short.clone(),
            date: row.blame_date.clone(),
            author: row.blame_author.clone(),
            summary: row.blame_summary.clone(),
        };
        if now == *self {
            return false;
        }
        let Self { commit, short, date, author, summary, .. } = self.clone();
        row.blame_commit = commit;
        row.blame_short = short;
        row.blame_date = date;
        row.blame_author = author;
        row.blame_summary = summary;
        true
    }
}

/// 讀到的追溯；沒開或還沒讀好是空的
#[derive(Debug, Default)]
pub(super) struct Found {
    /// 照檔案的行號
    marks: Vec<Mark>,
    /// 讀的時候 repo 的狀態（[`stamp`]）；正在讀或沒開是 `None`
    head: Option<String>,
}

impl Found {
    /// 這一列左邊該寫什麼；折行接下去的列與插進來的列沒有行號，也就沒有
    fn mark(&self, row: &ViewRow) -> Mark {
        let number: Option<usize> = row.new.parse().ok();
        let found = number.and_then(|number| self.marks.get(number.checked_sub(1)?));
        match found {
            Some(one) if one.uncommitted => Mark { short: tr("Not committed yet").into(), ..Mark::default() },
            found => found.cloned().unwrap_or_default(),
        }
    }

    pub(super) fn dress(&self, rows: &mut [ViewRow]) {
        if !self.marks.is_empty() {
            for row in rows {
                self.mark(row).write(row);
            }
        }
    }
}

/// 同一個 commit 的字只做一次，每一行共用
fn marks(lines: &[Line]) -> Vec<Mark> {
    let mut known: BTreeMap<&str, Mark> = BTreeMap::new();
    lines.iter().map(|line| known.entry(&line.hash).or_insert_with(|| Mark::of(line)).clone()).collect()
}

/// 只改畫面上每一列的追溯：內容沒變，不必重新折行與上色
fn redraw(gui: &Gui) {
    with_window(gui, |_, inspector| {
        let (rows, state) = (inspector.get_view_lines(), gui.inspector.borrow());
        for index in 0..rows.row_count() {
            if let Some(mut row) = rows.row_data(index)
                && state.view.blame.mark(&row).write(&mut row)
            {
                rows.set_row_data(index, row);
            }
        }
    });
}

/// 可以追溯的檔案：repo 根目錄與相對它的路徑。開著的要是檔案的文字內容，而且在選到的那個 repo 裡
/// （點 commit 是在那個 repo 裡找）
fn blamable(gui: &Gui) -> Option<(PathBuf, String)> {
    if !gui.enabled(PLUGIN) {
        return None;
    }
    let state = gui.inspector.borrow();
    let Some(Source::File(file)) = &state.viewing else {
        return None;
    };
    // 只有說明沒有行號的（二進位檔、圖片）沒有東西可追
    if !state.view.lines.first().is_some_and(|line| line.kind == Kind::Context) {
        return None;
    }
    let top = state.target.as_ref()?.top.clone()?;
    let relative = blame::locate(&top, file).ok()?;
    Some((top, relative))
}

/// 換了看的東西：上一個檔案的追溯與還沒回來的結果都不要了。
/// 換到另一個檔案時欄位先留著，讀好才決定（[`update`]），中間不會縮回去又展開
pub(super) fn forget(gui: &Gui) {
    next(gui, Load::Blame);
    let file = {
        let mut state = gui.inspector.borrow_mut();
        state.view.blame = Found::default();
        matches!(state.viewing, Some(Source::File(_)))
    };
    with_window(gui, |_, inspector| {
        inspector.set_view_blamable(file && inspector.get_view_blamable());
        inspector.set_view_blame_note(SharedString::new());
    });
}

/// 變了就要重讀：`HEAD`，加上檔案有沒有進 git（`git add` 不會動 `HEAD`）
fn stamp(top: &Path, relative: &str) -> String {
    let head = am_git::commit_of(top, "HEAD").unwrap_or_default();
    let tracked = commits::tracked(top, relative).unwrap_or_default();
    format!("{head} {tracked}")
}

/// 畫面上的是舊內容（agent 或終端機改過檔案，檔案畫面不會自己重讀）
fn outdated(top: &Path, relative: &str, shown: &[am_diff::Line]) -> bool {
    let Ok(bytes) = fs::read(top.join(relative)) else {
        return false;
    };
    let disk = contents(&bytes);
    let numbered = |line: &&am_diff::Line| line.new.is_some();
    shown
        .iter()
        .filter(numbered)
        .any(|line| !disk.iter().filter(numbered).any(|one| one.new == line.new && one.text == line.text))
}

/// git 看到的行跟畫面上的是不是同一份：clean filter 可能增減行，照行號對會標錯人
fn same(shown: &[am_diff::Line], blamed: &[Line]) -> bool {
    shown.iter().filter_map(|line| Some((line.new?, line))).all(|(number, line)| {
        let found = number.checked_sub(1).and_then(|index| blamed.get(index));
        found.is_some_and(|one| one.text.trim_end_matches('\r') == line.text.trim_end_matches('\r'))
    })
}

/// 內容放上畫面之後；重讀而內容沒變的留著原本的，有沒有新的 commit 由 [`follow`] 看
pub(super) fn loaded(gui: &Gui) {
    let kept = {
        let blame = &gui.inspector.borrow().view.blame;
        blame.head.is_some() && !blame.marks.is_empty()
    };
    if !kept {
        update(gui);
    }
}

/// 照現在看的東西重來：能追溯才露出開關，開著就讀，不然清掉
pub fn update(gui: &Gui) {
    let found = blamable(gui);
    let mut on = false;
    with_window(gui, |_, inspector| {
        inspector.set_view_blamable(found.is_some());
        on = inspector.get_view_blame();
    });
    let Some((top, relative)) = found.filter(|_| on) else {
        forget(gui);
        return redraw(gui);
    };
    gui.inspector.borrow_mut().view.blame.head = None;
    let work = move || {
        // 先記狀態：讀到一半才 commit 的，下一次會發現
        let head = stamp(&top, &relative);
        let target = Target { directory: top.clone(), top: Some(top) };
        let outcome = blame::lines(&target, &relative).map(|lines| (marks(&lines), lines));
        (target.directory, relative, head, outcome)
    };
    load(gui, Load::Blame, work, |done, (folder, path, head, outcome)| {
        let stale = matches!(&outcome, Ok((_, lines)) if {
            let view = &done.inspector.borrow().view;
            !same(&view.lines, lines) && outdated(&folder, &path, &view.lines)
        });
        if stale {
            // 重讀完會再追溯一次
            return reload_view(done);
        }
        let note = {
            let view = &mut done.inspector.borrow_mut().view;
            let (marks, note) = match outcome {
                Ok((marks, lines)) if same(&view.lines, &lines) => (marks, String::new()),
                Ok(_) => {
                    let reason = tr("The lines git sees are not the ones shown here, so line blame is left out");
                    (Vec::new(), reason.to_owned())
                }
                Err(problem) => (Vec::new(), problem.to_string()),
            };
            view.blame = Found { marks, head: Some(head) };
            note
        };
        with_window(done, |_, inspector| inspector.set_view_blame_note(note.into()));
        redraw(done);
    });
}

/// 定時：能不能追溯變了（換了 repo、extension 被移除或加回來）就重來；
/// 開著時有新的 commit（agent 或終端機做的）就重讀，還在讀的時候不插隊
pub fn follow(gui: &Gui) {
    let Some(window) = gui.window.upgrade().filter(|window| window.get_page() == PAGE_VIEWER) else {
        return;
    };
    let found = blamable(gui);
    if found.is_some() != window.global::<Inspector<'_>>().get_view_blamable() {
        return update(gui);
    }
    let Some(((top, relative), before)) = found.zip(gui.inspector.borrow_mut().view.blame.head.take()) else {
        return;
    };
    load(
        gui,
        Load::Blame,
        move || stamp(&top, &relative),
        move |done, now| {
            if now == before {
                done.inspector.borrow_mut().view.blame.head = Some(before);
            } else {
                update(done);
            }
        },
    );
}

/// 開關追溯欄；排版好的 markdown、CSV 表格換成原始碼才看得到
pub fn set(gui: &Gui, on: bool) {
    forget(gui);
    with_window(gui, |_, inspector| {
        inspector.set_view_blame(on);
        if on && (inspector.get_view_preview() || table::has_source(gui)) {
            inspector.set_view_source(true);
        }
    });
    update(gui);
}

pub(super) fn bind(window: &AppWindow, gui: &Rc<Gui>) {
    let inspector = window.global::<Inspector<'_>>();
    let toggling = Rc::clone(gui);
    inspector.on_toggle_blame(move || {
        let on = toggling.window.upgrade().is_some_and(|shown| shown.global::<Inspector<'_>>().get_view_blame());
        set(&toggling, !on);
    });
    let opening = Rc::clone(gui);
    inspector.on_open_blame(move |hash| show_commit(&opening, hash.to_string()));
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;

    use am_diff::contents;
    use slint::{ComponentHandle as _, Model as _};

    use super::{Line, PLUGIN, Source, follow, same};
    use crate::gui::flow_tests::{Stage, git};
    use crate::gui::inspector::{reload_view, show_file};
    use crate::gui::ui::{Inspector, ViewRow};

    fn rows(stage: &Stage) -> Vec<ViewRow> {
        stage.window.global::<Inspector<'_>>().get_view_lines().iter().collect()
    }

    fn open(stage: &Stage, file: &Path) {
        show_file(&stage.gui, file, 0);
        stage.wait("the file", |stage| !rows(stage).is_empty());
    }

    #[test]
    fn lines_tell_who_changed_them_and_open_that_commit() {
        let stage = Stage::new();
        let folder = stage.repository("shop");
        stage.gui.select_now(&format!("dir:{}", folder.display()));
        let file = folder.join("a.txt");
        fs::write(&file, "one\ntwo\n").unwrap();
        fs::write(folder.join("new.txt"), "n\n").unwrap();
        let page = stage.window.global::<Inspector<'_>>();
        open(&stage, &file);
        assert!(page.get_view_blamable() && !page.get_view_blame());
        assert!(rows(&stage).iter().all(|row| row.blame_short.is_empty()));

        page.invoke_toggle_blame();
        stage.wait("the blame", |stage| rows(stage).first().is_some_and(|row| !row.blame_short.is_empty()));
        let found = rows(&stage);
        assert_eq!(found[0].blame_author, "t");
        assert_eq!(found[0].blame_summary, "start");
        // 還沒 commit 的行沒有東西可以打開
        assert!(found[1].blame_commit.is_empty() && !found[1].blame_short.is_empty());

        // 別處 commit 之後自己跟上
        git(&folder, &["add", "a.txt"]);
        git(&folder, &["commit", "-qm", "later"]);
        follow(&stage.gui);
        stage.wait("the new commit", |stage| rows(stage).get(1).is_some_and(|row| row.blame_summary == "later"));

        // 換到沒進 git 的檔案：說明原因，內容照樣看得到
        open(&stage, &folder.join("new.txt"));
        stage.wait("the reason", |_| !page.get_view_blame_note().is_empty());
        assert!(rows(&stage).iter().all(|row| row.blame_short.is_empty()) && rows(&stage).len() == 1);

        // 開關記著：換回來馬上讀
        open(&stage, &file);
        stage.wait("the blame again", |stage| rows(stage).first().is_some_and(|row| !row.blame_commit.is_empty()));
        assert!(page.get_view_blame_note().is_empty());
        page.invoke_open_blame(rows(&stage)[0].blame_commit.clone());
        assert!(matches!(stage.gui.inspector.borrow().viewing, Some(Source::Commit { .. })));
        assert!(!page.get_view_blamable());
    }

    #[test]
    fn an_edit_made_elsewhere_and_a_later_add_are_picked_up() {
        let stage = Stage::new();
        let folder = stage.repository("shop");
        stage.gui.select_now(&format!("dir:{}", folder.display()));
        let page = stage.window.global::<Inspector<'_>>();
        open(&stage, &folder.join("a.txt"));
        page.invoke_toggle_blame();
        stage.wait("the blame", |stage| rows(stage).first().is_some_and(|row| !row.blame_short.is_empty()));
        fs::write(folder.join("a.txt"), "inserted\nchanged\n").unwrap();
        git(&folder, &["commit", "-qam", "outside"]);
        follow(&stage.gui);
        stage.wait("the new text", |stage| rows(stage).first().is_some_and(|row| row.blame_summary == "outside"));
        assert!(page.get_view_blame_note().is_empty());

        fs::write(folder.join("new.txt"), "n\n").unwrap();
        open(&stage, &folder.join("new.txt"));
        stage.wait("the reason", |_| !page.get_view_blame_note().is_empty());
        git(&folder, &["add", "new.txt"]);
        follow(&stage.gui);
        stage.wait("the blame after add", |stage| rows(stage).iter().all(|row| !row.blame_short.is_empty()));
    }

    #[test]
    fn lines_changed_by_a_filter_are_not_matched_by_number() {
        let blamed = |all: &[&str]| all.iter().map(|&text| Line { text: text.to_owned(), ..Line::default() }).collect();
        let cases: [(&str, Vec<Line>, bool); 3] = [
            ("a\r\nb\r\n", blamed(&["a", "b"]), true),
            ("a\nOUT\nb\n", blamed(&["a", "b"]), false),
            ("a\nb\n", blamed(&["a"]), false),
        ];
        for (text, lines, expected) in cases {
            assert_eq!(same(&contents(text.as_bytes()), &lines), expected, "{text:?}");
        }
    }

    #[test]
    fn a_late_blame_does_not_reach_the_next_file_and_removing_the_extension_hides_it() {
        let stage = Stage::new();
        let folder = stage.repository("shop");
        stage.gui.select_now(&format!("dir:{}", folder.display()));
        fs::write(folder.join("new.txt"), "n\n").unwrap();
        let page = stage.window.global::<Inspector<'_>>();
        open(&stage, &folder.join("a.txt"));
        page.invoke_toggle_blame();
        // 不等追溯回來就換檔案
        open(&stage, &folder.join("new.txt"));
        stage.pump_for_a_moment();
        assert!(rows(&stage).iter().all(|row| row.blame_short.is_empty()));

        open(&stage, &folder.join("a.txt"));
        stage.wait("the blame", |stage| rows(stage).iter().all(|row| !row.blame_short.is_empty()));
        // 重讀一樣的內容：欄位照舊
        reload_view(&stage.gui);
        stage.pump_for_a_moment();
        assert!(rows(&stage).iter().all(|row| !row.blame_short.is_empty()));
        // 開著的時候移除：定時的那一下收掉
        stage.gui.context.borrow_mut().config.plugins.disabled.push(PLUGIN.to_owned());
        follow(&stage.gui);
        assert!(!page.get_view_blamable());
        assert!(rows(&stage).iter().all(|row| row.blame_short.is_empty()));
    }
}
