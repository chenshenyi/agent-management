//! 在中間欄改文字檔。還沒存的字照檔案記著：去看別的、換頁再回來都還在，重讀也不會蓋掉。

use std::collections::BTreeMap;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use slint::platform::WindowEvent;
use slint::{ComponentHandle as _, SharedString, Timer};

use super::super::super::Gui;
use super::super::super::ui::{AppWindow, Editor};
use super::super::{Load, PAGE_VIEWER, load};
use super::find::{self, Seek};
use super::picture::Picture;
use super::{Source, code, log, reload, table};
use crate::actions::edit::{Draft, PLUGIN};
use crate::model::panel::EditAction;
use am_core::locale::tr;
use am_core::problem::Outcome;

/// 按 Tab 插入的字
const INDENT: &str = "  ";

#[derive(Debug, Default)]
pub struct State {
    /// 輸入框裡的是哪一個檔案
    current: Option<Draft>,
    /// 離開時還沒存的：檔案與打的字
    kept: BTreeMap<PathBuf, (Draft, SharedString)>,
    /// 正在寫的檔案；寫的時候又按了儲存就記著要再存一次（存好要不要繼續改）
    saving: BTreeMap<PathBuf, Option<bool>>,
    /// 畫面上的每一行
    pub(super) code: code::State,
    /// 尋找選起來的那一處（位元組）
    pub(super) marked: Option<Range<usize>>,
}

pub(super) fn with_editor(gui: &Gui, body: impl FnOnce(&Editor<'_>)) {
    if let Some(window) = gui.window.upgrade() {
        body(&window.global::<Editor<'_>>());
    }
}

/// 中間欄正在看的檔案
fn viewed(gui: &Gui) -> Option<PathBuf> {
    match &gui.inspector.borrow().viewing {
        Some(Source::File(file)) => Some(file.clone()),
        _ => None,
    }
}

fn editing(gui: &Gui, path: &Path) -> bool {
    gui.inspector.borrow().edits.current.as_ref().is_some_and(|one| one.path == path)
}

/// 放進輸入框；`text` 跟檔案裡的不同就是還沒存
fn put(gui: &Gui, draft: Draft, original: SharedString, text: SharedString) {
    code::open(gui, &draft.path, &text);
    gui.inspector.borrow_mut().edits.current = Some(draft);
    with_editor(gui, |editor| {
        editor.set_problem(SharedString::new());
        editor.set_original(original);
        editor.set_text(text);
        editor.set_editing(true);
        editor.set_opened(editor.get_opened().wrapping_add(1));
    });
}

/// 收起輸入框，不管裡面的字
fn close(gui: &Gui) {
    gui.inspector.borrow_mut().edits.current = None;
    find::close(gui);
    code::close(gui);
    with_editor(gui, |editor| {
        editor.set_editing(false);
        editor.set_text(SharedString::new());
        editor.set_original(SharedString::new());
        editor.set_problem(SharedString::new());
    });
}

/// 要去看別的：沒存的字先記著
pub fn leave(gui: &Gui) {
    let Some(draft) = gui.inspector.borrow_mut().edits.current.take() else {
        return;
    };
    with_editor(gui, |editor| {
        if editor.get_text() != editor.get_original() {
            let kept = (draft, editor.get_text());
            gui.inspector.borrow_mut().edits.kept.insert(kept.0.path.clone(), kept);
        }
    });
    close(gui);
}

/// 剛打開一個檔案：有沒存的字就接著改
pub fn opened(gui: &Gui) {
    with_editor(gui, |editor| editor.set_available(false));
    let file = viewed(gui).filter(|_| gui.enabled(PLUGIN));
    let kept = file.and_then(|one| gui.inspector.borrow_mut().edits.kept.remove(&one));
    if let Some((draft, text)) = kept {
        put(gui, draft.clone(), draft.shown().into(), text);
        with_editor(gui, |editor| editor.set_problem(tr("These changes are not saved yet").into()));
    }
}

/// 內容讀好了：是不是能改的文字檔
pub fn loaded(gui: &Gui, picture: Option<&Picture>, table: Option<&table::State>) {
    let pixels = matches!(picture, Some(Picture::Pixels { .. }));
    let available = !pixels && !table.is_some_and(table::State::is_database) && viewed(gui).is_some();
    with_editor(gui, |editor| editor.set_available(available));
}

/// 開始改正在看的檔案；改不了的寫出原因
pub fn start(gui: &Gui) {
    let Some(file) = viewed(gui).filter(|_| gui.enabled(PLUGIN)) else {
        return gui.say(tr("Open a text file first"));
    };
    // 正在寫的等寫完，不然讀到的可能是舊的
    if editing(gui, &file) || gui.inspector.borrow().edits.saving.contains_key(&file) {
        return;
    }
    // 表格裡打了還沒存的先存
    table::leave(gui);
    let wanted = file.clone();
    load(
        gui,
        Load::Edit,
        move || Draft::open(&file),
        move |done, outcome| {
            if viewed(done).as_deref() != Some(&*wanted) || editing(done, &wanted) {
                return;
            }
            match outcome {
                Ok((draft, text)) => put(done, draft, text.as_str().into(), text.into()),
                Err(problem) => done.say(&problem.to_string()),
            }
        },
    );
}

/// 寫進檔案；`stay` 是存好繼續改，不然回到看的樣子
fn save(gui: &Gui, stay: bool) {
    let Some(draft) = gui.inspector.borrow().edits.current.clone() else {
        return;
    };
    // 一個檔案一次只寫一份：前一次還沒寫完就拿不到新的內容比對，會以為是別人改的
    if let Some(again) = gui.inspector.borrow_mut().edits.saving.get_mut(&draft.path) {
        *again = Some(stay);
        return;
    }
    let mut text = SharedString::new();
    let mut unchanged = false;
    with_editor(gui, |editor| {
        text = editor.get_text();
        unchanged = text == editor.get_original();
        editor.set_problem(SharedString::new());
    });
    if unchanged {
        if !stay {
            close(gui);
        }
        return;
    }
    write(gui, draft, text, stay);
}

fn write(gui: &Gui, draft: Draft, text: SharedString, stay: bool) {
    let path = draft.path.clone();
    gui.inspector.borrow_mut().edits.saving.insert(path.clone(), None);
    gui.background(
        move |_| (draft.save(&text), text),
        move |done, (outcome, text)| {
            saved(done, &path, outcome, &text, stay);
        },
    );
}

/// 寫完了，或寫不進去。這段時間裡可能又打了字、又按了儲存，或已經去看別的
fn saved(gui: &Gui, path: &Path, outcome: Outcome<Draft>, text: &SharedString, stay: bool) {
    let again = gui.inspector.borrow_mut().edits.saving.remove(path).flatten();
    match (outcome, editing(gui, path)) {
        (Ok(draft), true) => {
            gui.inspector.borrow_mut().edits.current = Some(draft);
            let mut same = false;
            with_editor(gui, |editor| {
                editor.set_original(text.clone());
                same = editor.get_text() == *text;
            });
            if let Some(later) = again {
                save(gui, later);
            } else if same && !stay {
                close(gui);
            }
        }
        // 字留在輸入框裡
        (Err(problem), true) => with_editor(gui, |editor| editor.set_problem(problem.to_string().into())),
        (Ok(draft), false) => {
            let kept = gui.inspector.borrow_mut().edits.kept.remove(path);
            if let Some((_, later)) = kept.filter(|(_, later)| later != text) {
                let waiting = (draft.clone(), later.clone());
                gui.inspector.borrow_mut().edits.kept.insert(path.to_path_buf(), waiting);
                if again.is_some() {
                    write(gui, draft, later, true);
                }
            }
        }
        (Err(problem), false) => gui.say(&problem.to_string()),
    }
    if viewed(gui).as_deref() == Some(path) {
        reload(gui);
    }
}

/// 檔案或上層資料夾改名（`new`）或刪掉了：沒存的字跟過去，或不要了
pub fn moved(gui: &Gui, old: &Path, new: Option<&Path>) {
    if gui.inspector.borrow().edits.current.as_ref().is_some_and(|one| one.path.starts_with(old)) {
        leave(gui);
    }
    let edits = &mut gui.inspector.borrow_mut().edits;
    let found: Vec<PathBuf> = edits.kept.keys().filter(|path| path.starts_with(old)).cloned().collect();
    for path in found {
        let kept = edits.kept.remove(&path);
        if let (Some((mut draft, text)), Some(new), Ok(rest)) = (kept, new, path.strip_prefix(old)) {
            draft.path = if rest.as_os_str().is_empty() { new.to_path_buf() } else { new.join(rest) };
            edits.kept.insert(draft.path.clone(), (draft, text));
        }
    }
}

/// 命令列與按鈕同一組；`text` 是要找的字
pub fn act(gui: &Gui, action: EditAction, text: Option<&str>) {
    match action {
        EditAction::Find if log::shown(gui) => log::open(gui, text),
        EditAction::Find if gui.inspector.borrow().edits.current.is_none() => {
            gui.say(tr("Start editing the file first"));
        }
        EditAction::Find => find::open(gui, text),
        EditAction::Start => start(gui),
        EditAction::Save => save(gui, false),
        EditAction::Discard => {
            // 等著再存一次的也不要了
            for again in gui.inspector.borrow_mut().edits.saving.values_mut() {
                *again = None;
            }
            close(gui);
        }
    }
}

/// 在中間欄打開 `path` 並開始改
pub fn open(gui: &Gui, path: PathBuf) {
    super::open(gui, Source::File(path), 0);
    if gui.enabled(PLUGIN) {
        start(gui);
    }
}

pub fn bind(window: &AppWindow, gui: &Rc<Gui>) {
    let editor = window.global::<Editor<'_>>();
    let starting = Rc::clone(gui);
    editor.on_start(move || act(&starting, EditAction::Start, None));
    let saving = Rc::clone(gui);
    editor.on_save(move |stay| save(&saving, stay));
    let dropping = Rc::clone(gui);
    editor.on_discard(move || act(&dropping, EditAction::Discard, None));
    let typing = Rc::clone(gui);
    editor.on_typed(move |preedit, cursor| {
        let mut text = SharedString::new();
        with_editor(&typing, |one| text = one.get_text());
        if typing.inspector.borrow().edits.current.is_some() {
            code::typed(&typing, &text, &preedit, usize::try_from(cursor).unwrap_or(0));
            find::recount(&typing);
        }
    });
    let looking = Rc::clone(gui);
    editor.on_look(move || act(&looking, EditAction::Find, None));
    let seeking = Rc::clone(gui);
    editor.on_seek(move |step| {
        let seek = match step {
            0 => Seek::Here,
            1 => Seek::Next,
            _ => Seek::Previous,
        };
        find::seek(&seeking, seek);
    });
    let stopping = Rc::clone(gui);
    editor.on_stop_finding(move || find::close(&stopping));
    let indenting = Rc::clone(gui);
    editor.on_indent(move || {
        let later = Rc::clone(&indenting);
        // 當成打了兩個空格，才能一起還原；要等這次按鍵處理完
        Timer::single_shot(Duration::ZERO, move || {
            if let Some(shown) = later.window.upgrade().filter(|one| one.get_page() == PAGE_VIEWER) {
                shown.window().dispatch_event(WindowEvent::KeyPressed { text: INDENT.into() });
                shown.window().dispatch_event(WindowEvent::KeyReleased { text: INDENT.into() });
            }
        });
    });
}
