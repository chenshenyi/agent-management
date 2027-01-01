//! 側欄右鍵的備註與狀態，跟命令列的 `worktree note`、`worktree status` 同一組動作。

use std::path::{Path, PathBuf};

use super::events::DIRECTORY_PREFIX;
use crate::actions::worktree::marks;
use crate::gui::Gui;
use crate::gui::dialogs::{self, Prompt};
use crate::gui::ui::AppWindow;
use am_core::locale::tr;
use am_core::problem::Outcome;
use am_plugin::{Choice, Choose};

/// 挑狀態的對話框送回來的動作
pub const STATUS: &str = "worktree-status";

fn report(gui: &Gui, outcome: Outcome) {
    if let Err(problem) = outcome {
        gui.say(&problem.to_string());
    }
    gui.refresh();
}

/// 點了這張卡片：上面的備註算看過
pub fn seen(gui: &Gui, key: &str) {
    let Some(path) = key.strip_prefix(DIRECTORY_PREFIX).map(Path::new) else {
        return;
    };
    if gui.unread.borrow().contains(path) {
        let outcome = marks::mark(&gui.context.borrow(), path, false);
        report(gui, outcome);
    }
}

fn ask_status(gui: &Gui, window: &AppWindow, path: &Path) {
    let known = marks::statuses(&gui.context.borrow(), path);
    if known.is_empty() {
        return gui.say(tr("List the statuses in the setting worktree.statuses first"));
    }
    let choice = |id: &str, text: &str| Choice { id: id.to_owned(), text: text.to_owned(), ..Choice::default() };
    let none = choice("", tr("No status"));
    let options = known.iter().map(|one| choice(one, one)).chain([none]).collect();
    let item = path.display().to_string();
    let choose = Choose { title: tr("Status").to_owned(), folders: None, action: STATUS.to_owned(), item, options };
    dialogs::ask_choice(gui, window, "", choose);
}

/// 挑好了狀態；空的是清掉
pub fn chosen(gui: &Gui, path: &str, name: &str) {
    let outcome = marks::set_status(&gui.context.borrow(), Path::new(path), Some(name).filter(|one| !one.is_empty()));
    report(gui, outcome);
}

pub fn write(gui: &Gui, path: &Path, text: &str) {
    let outcome = marks::write(&gui.context.borrow(), path, text, false);
    report(gui, outcome);
}

pub fn row_action(gui: &Gui, window: &AppWindow, key: &str, name: &str) {
    let Some(path) = key.strip_prefix(DIRECTORY_PREFIX).map(PathBuf::from) else {
        return;
    };
    match name {
        "note" => {
            let found = marks::note(&gui.context.borrow(), &path);
            let text = found.ok().flatten().map_or_default(|note| note.text);
            dialogs::ask_name(gui, window, tr("Note"), &text, Prompt::Note(path));
        }
        "clear-note" => write(gui, &path, ""),
        "note-unread" => {
            let outcome = marks::mark(&gui.context.borrow(), &path, true);
            report(gui, outcome);
        }
        _ => ask_status(gui, window, &path),
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::thread;
    use std::time::{Duration, Instant};

    use slint::{ComponentHandle as _, Model as _};

    use crate::actions::worktree::{self, marks};
    use crate::gui::flow_tests::Stage;
    use crate::gui::layout_tests::find::labelled;
    use crate::gui::main::filters;
    use crate::gui::tick;
    use crate::gui::ui::{DialogKind, Dialogs, Row};

    /// 重算側欄，等到第一張卡片符合
    fn wait(stage: &Stage, what: &str, done: impl Fn(&Row) -> bool) {
        let limit = Instant::now() + Duration::from_secs(20);
        stage.gui.refresh();
        while !stage.window.get_rows().iter().next().is_some_and(|row| done(&row)) {
            assert!(Instant::now() < limit, "still waiting for {what}");
            tick::finish_jobs(&stage.gui);
            stage.gui.show_frame();
            if !stage.gui.refreshing.get() {
                stage.gui.refresh();
            }
            thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn a_note_is_unread_until_its_card_is_clicked_and_a_status_is_picked_from_the_list() {
        let stage = Stage::new();
        let folder = stage.repository("shop");
        let context = stage.gui.context.borrow().clone();
        let settings = context.local.config_file();
        fs::create_dir_all(settings.parent().unwrap()).unwrap();
        fs::write(settings, "[worktree]\nstatuses = [\"merged\"]\n").unwrap();
        worktree::add_root(&context, &folder).unwrap();
        stage.gui.snapshot.replace(worktree::snapshot(&context).unwrap().into());
        marks::write(&context, &folder, "tests passed", true).unwrap();
        wait(&stage, "the note", |row| row.unread && row.note == "tests passed");
        assert_eq!(labelled(&stage.window, "Unread note").len(), 1);

        let key = format!("dir:{}", folder.display());
        stage.window.invoke_select(key.as_str().into());
        wait(&stage, "the note to be read", |row| !row.unread && row.note == "tests passed");

        let action = |name: &str| stage.window.invoke_row_action(key.as_str().into(), name.into());
        let dialogs = stage.window.global::<Dialogs<'_>>();
        action("note");
        assert_eq!((dialogs.get_kind(), dialogs.get_prompt_text().as_str()), (DialogKind::Prompt, "tests passed"));
        dialogs.set_prompt_text("waiting for CI".into());
        dialogs.invoke_confirm_prompt();
        wait(&stage, "the new note", |row| row.note == "waiting for CI");

        action("status");
        assert_eq!((dialogs.get_kind(), dialogs.get_choices().row_count()), (DialogKind::Choose, 2));
        dialogs.invoke_chosen("merged".into());
        wait(&stage, "the status", |row| row.chips.iter().any(|chip| chip.text == "merged"));
        // 用到的狀態可以篩選；拿掉之後選項不見，篩選也跟著放開
        filters::set(&stage.gui, ["status:merged".to_owned()].into());
        wait(&stage, "the filter", |_| stage.gui.filters.borrow().len() == 1);
        action("status");
        dialogs.invoke_chosen("".into());
        wait(&stage, "no status", |row| row.chips.row_count() == 0);
        assert!(stage.gui.filters.borrow().is_empty());
        action("clear-note");
        wait(&stage, "no note", |row| row.note.is_empty());
    }
}
