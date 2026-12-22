//! 快速指令：存起來的終端機指令、背景指令與給 agent 的話，手動或照排程執行。視窗與命令列都呼叫這裡。

pub mod background;

use std::fs;
use std::path::{Path, PathBuf};

use jiff::{Timestamp, ZonedDateTime};
use uuid::Uuid;

use super::{Context, config, session};
use crate::model::quick::{Definition, Deleted, Job, Quick, Receiver};
use crate::model::session::claude::quote;
use am_core::locale::{tr, tr_in};
use am_core::problem::{Outcome, Problem};
use am_core::trf;

/// 沒取名字時用內容的第一行，最長幾個字
const NAME_LIMIT: usize = 40;

/// 成功後關掉 macOS「終端機」的那個視窗：腳本結束後它預設留著。視窗裡還有別的分頁就不關
const CLOSE: &str = r#"on run argv
delay 0.5
tell application "Terminal"
repeat with one in windows
if (count of tabs of one) is 1 and tty of tab 1 of one is item 1 of argv then
close one saving no
return
end if
end repeat
end tell
end run"#;

fn key(directory: &Path) -> Outcome<PathBuf> {
    fs::canonicalize(directory).map_err(|error| Problem::io(tr("open"), directory, &error))
}

/// `directory` 用得到哪些資料夾的：它自己與每一層父資料夾（worktree 走主要 repo 的層級）
fn levels(directory: &Path) -> Outcome<Vec<PathBuf>> {
    key(directory).map(|directory| config::chain(&directory))
}

/// `directory` 與父層的；不給是全部
pub fn list(context: &Context, directory: Option<&Path>) -> Outcome<Vec<Quick>> {
    let mut found = context.quick.load()?.commands;
    if let Some(levels) = directory.map(levels).transpose()? {
        found.retain(|one| levels.contains(&one.definition.directory));
    }
    Ok(found)
}

pub fn get(context: &Context, id: &str) -> Outcome<Quick> {
    context.quick.load()?.find(id).cloned()
}

/// 檢查並整理使用者填的內容
fn checked(mut definition: Definition) -> Outcome<Definition> {
    let text = definition.job.text().trim();
    if text.is_empty() {
        return Err(Problem::Refused(tr("There is nothing to run yet").to_owned()));
    }
    definition.name = match definition.name.trim() {
        "" => text.lines().next().unwrap_or_default().chars().take(NAME_LIMIT).collect(),
        name => name.to_owned(),
    };
    definition.directory = key(&definition.directory)?;
    Ok(definition)
}

/// 新增；給 `id` 是整個換掉那一個（執行記錄留著）
pub fn save(context: &Context, id: Option<&str>, definition: Definition) -> Outcome<Quick> {
    let definition = checked(definition)?;
    let now = Timestamp::now().as_second();
    let fresh = Quick {
        id: Uuid::new_v4().simple().to_string().chars().take(8).collect(),
        definition: definition.clone(),
        paused: false,
        anchor: now,
        problem: String::new(),
    };
    let mut saved = fresh.clone();
    context.quick.update(|quicks| {
        let Some(id) = id else {
            quicks.commands.push(fresh);
            return Ok(());
        };
        let found = quicks.find(id)?;
        // 排程沒改就照原本的節奏
        if found.definition.schedule != definition.schedule {
            found.anchor = now;
            found.paused = false;
        }
        found.definition = definition;
        found.problem.clear();
        saved = found.clone();
        Ok(())
    })?;
    Ok(saved)
}

/// 複製一份到別的資料夾；有排程的先暫停，不會多跑一份
pub fn copy(context: &Context, id: &str, directory: &Path) -> Outcome<Quick> {
    let mut definition = get(context, id)?.definition;
    directory.clone_into(&mut definition.directory);
    let made = save(context, None, definition)?;
    if made.definition.schedule.is_some() {
        set_paused(context, &made.id, true)?;
    }
    get(context, &made.id)
}

/// 近期刪除的：`directory` 與父層的，不給是全部
pub fn deleted(context: &Context, directory: Option<&Path>) -> Outcome<Vec<Deleted>> {
    let now = Timestamp::now();
    let mut found = context.quick.load()?.deleted;
    found.retain(|one| one.days_left(now).is_some());
    if let Some(levels) = directory.map(levels).transpose()? {
        found.retain(|one| levels.contains(&one.quick.definition.directory));
    }
    Ok(found)
}

/// 從近期刪除放回來；排程從現在往後算，刪掉期間的不補
pub fn restore(context: &Context, id: &str) -> Outcome {
    context.quick.update(|quicks| {
        let at = quicks.find_deleted(id)?;
        let mut one = quicks.deleted.remove(at).quick;
        one.anchor = Timestamp::now().as_second();
        quicks.commands.push(one);
        Ok(())
    })
}

/// 近期刪除裡的一個現在就刪掉，連執行記錄
pub fn purge(context: &Context, id: &str) -> Outcome {
    let mut gone = String::new();
    context.quick.update(|quicks| {
        let at = quicks.find_deleted(id)?;
        gone = quicks.deleted.remove(at).quick.id;
        Ok(())
    })?;
    background::forget(context, &gone)
}

/// 過期的真的刪掉
fn sweep(context: &Context) -> Outcome {
    let now = Timestamp::now();
    let expired = |one: &Deleted| one.days_left(now).is_none();
    if !context.quick.load()?.deleted.iter().any(expired) {
        return Ok(());
    }
    let mut gone = Vec::new();
    context.quick.update(|quicks| {
        gone = quicks.deleted.extract_if(.., |one| expired(one)).map(|one| one.quick.id).collect();
        Ok(())
    })?;
    gone.iter().try_for_each(|id| background::forget(context, id))
}

/// 移到近期刪除；還在跑的時候拒絕
pub fn remove(context: &Context, id: &str) -> Outcome {
    let found = get(context, id)?;
    if background::any_running(context, &found.id) {
        return Err(Problem::Refused(trf!("“{name}” is still running; stop it first", name = found.definition.name)));
    }
    context.quick.update(|quicks| {
        if let Some(at) = quicks.commands.iter().position(|one| one.id == found.id) {
            let quick = quicks.commands.remove(at);
            quicks.deleted.insert(0, Deleted { quick, deleted: Timestamp::now().as_second() });
        }
        Ok(())
    })
}

/// 暫停或恢復排程；恢復後從現在往後算，暫停期間的不補
pub fn set_paused(context: &Context, id: &str, paused: bool) -> Outcome {
    context.quick.update(|quicks| {
        let found = quicks.find(id)?;
        if found.definition.schedule.is_none() {
            return Err(Problem::Refused(trf!("“{name}” has no schedule", name = found.definition.name)));
        }
        found.paused = paused;
        found.anchor = Timestamp::now().as_second();
        Ok(())
    })
}

/// 停掉正在跑的背景指令
pub fn stop(context: &Context, id: &str) -> Outcome {
    background::stop(context, &get(context, id)?.id)
}

fn terminal_script(command: &str, close: bool) -> String {
    // 按 Ctrl+C 只停掉指令，不連這個腳本一起停
    let run = format!("trap : INT\n\"${{SHELL:-/bin/zsh}}\" -lic {}\ncode=$?\n", quote(command));
    let ending = if close {
        format!(
            "if [ \"$code\" -eq 0 ]; then\n\
             [ \"$TERM_PROGRAM\" = Apple_Terminal ] && \
             (nohup /usr/bin/osascript -e {} \"$(tty)\" </dev/null >/dev/null 2>&1 &)\nexit 0\nfi\n",
            quote(CLOSE)
        )
    } else {
        String::new()
    };
    trf!(
        "{run}{ending}trap - INT\nprintf '\\n[exit code %s]\\n' \"$code\"\nexec \"${{SHELL:-/bin/zsh}}\" -l\n",
        run,
        ending
    )
}

/// 把一段話交給資料夾裡的 session；沒送出去就不留新開的
pub(super) fn prompt(
    context: &Context,
    directory: &Path,
    name: &str,
    text: &str,
    receiver: Receiver,
) -> Outcome<String> {
    // 清單是新的在前，跟側欄的順序一樣
    let top = match receiver {
        Receiver::New => None,
        Receiver::Top => context.store.list()?.into_iter().find(|one| one.directory == directory),
    };
    let opened = if top.is_some() { tr_in("quick", "Sent to") } else { tr("Started") };
    let created = top.is_none();
    let target = top.map_or_else(|| session::create(context, directory, name, text), Ok)?;
    let launch = session::dispatch(context, &target, text, &[]);
    if created && launch.is_err() {
        // 沒送出去就不留空的 session，排程一直失敗時才不會越積越多
        session::remove(context, &target)?;
    }
    let note = match launch? {
        session::Launch::Queued => tr(" (the agent is still running, queued behind it)"),
        session::Launch::Untrusted => tr(" (this folder is not trusted yet, so it was opened in a terminal)"),
        session::Launch::Background | session::Launch::Terminal => "",
    };
    Ok(trf!("{opened} session “{title}”{note}", opened, title = target.title, note))
}

/// 執行一個，回傳做了什麼。`directory` 是目前選的資料夾：在指令那個資料夾裡面就在那裡跑，否則在指令自己的資料夾
pub fn run(context: &Context, id: &str, directory: Option<&Path>) -> Outcome<String> {
    start(context, &get(context, id)?, directory)
}

fn start(context: &Context, one: &Quick, directory: Option<&Path>) -> Outcome<String> {
    let Definition { name, directory: own, job, .. } = &one.definition;
    let inside = |place: &&Path| levels(place).is_ok_and(|levels| levels.contains(own));
    let directory = directory.filter(inside).unwrap_or(own);
    if !directory.is_dir() {
        return Err(Problem::Refused(trf!("The folder is gone: {directory}", directory = directory.display())));
    }
    let directory = key(directory)?;
    match job {
        Job::Terminal { command, close } => {
            session::open::in_terminal(context, &directory, &terminal_script(command, *close))?;
            Ok(trf!("Running “{name}” in a terminal", name))
        }
        Job::Background { command, limits } => {
            background::start(context, &one.id, name, &directory, command, limits)?;
            Ok(trf!("“{name}” is running in the background", name))
        }
        Job::Prompt { prompt: text, session } => prompt(context, &directory, name, text, *session),
    }
}

/// 執行到時間的，回傳各自的名稱與結果；沒能開始的原因記在那一個上。
/// 先在檔案裡推進時間再執行，兩個視窗同時開著也只跑一次
pub fn run_due(context: &Context) -> Outcome<Vec<(String, Outcome<String>)>> {
    sweep(context)?;
    let now = ZonedDateTime::now();
    if !context.quick.load()?.commands.iter().any(|one| one.next(&now).is_some_and(|planned| planned <= now)) {
        return Ok(Vec::new());
    }
    let mut due = Vec::new();
    context.quick.update(|quicks| {
        due.extend(quicks.commands.iter_mut().filter_map(|one| one.take_due(&now).then(|| one.clone())));
        Ok(())
    })?;
    let mut done = Vec::new();
    for one in due {
        let outcome = start(context, &one, None);
        let problem = outcome.as_ref().err().map_or_default(ToString::to_string);
        if problem != one.problem {
            context.quick.update(|quicks| {
                // 剛好被刪掉就不用記了
                if let Ok(found) = quicks.find(&one.id) {
                    found.problem = problem;
                }
                Ok(())
            })?;
        }
        done.push((one.definition.name, outcome));
    }
    Ok(done)
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;
    use std::process::Command;

    use jiff::Timestamp;

    use super::{copy, deleted, list, remove, restore, run_due, save, set_paused, terminal_script};
    use crate::actions::Context;
    use crate::model::quick::schedule::Schedule;
    use crate::model::quick::{Definition, Job, Quicks};

    fn definition(directory: &Path, command: &str) -> Definition {
        Definition {
            name: String::new(),
            directory: directory.to_path_buf(),
            job: Job::Terminal { command: command.to_owned(), close: false },
            schedule: None,
            catch_up: false,
        }
    }

    #[test]
    fn a_folder_sees_its_own_and_those_of_its_parents() {
        let root = tempfile::tempdir().unwrap();
        let context = Context::at(root.path());
        let [here, there] = ["here", "here/inside"].map(|name| root.path().join(name));
        for directory in [&here, &there] {
            fs::create_dir_all(directory).unwrap();
        }
        assert!(save(&context, None, definition(&here, " \n")).unwrap_err().to_string().contains("to run"));
        let own = save(&context, None, definition(&here, "make test\nsecond")).unwrap();
        assert_eq!(own.definition.name, "make test");
        save(&context, None, definition(&there, "ls")).unwrap();
        let names = |directory: Option<&Path>| -> Vec<String> {
            list(&context, directory).unwrap().into_iter().map(|one| one.definition.name).collect()
        };
        assert_eq!((names(Some(&here)), names(Some(&there)).len()), (vec!["make test".to_owned()], 2));

        // 換掉內容，代號不變；沒有排程的不能暫停
        let changed = save(&context, Some(&own.id), definition(&here, "make")).unwrap();
        assert_eq!((changed.id.as_str(), names(Some(&here))[0].as_str()), (own.id.as_str(), "make"));
        assert!(set_paused(&context, &own.id, true).unwrap_err().to_string().contains("no schedule"));
        remove(&context, &own.id).unwrap();
        assert_eq!(names(None), ["ls"]);
        assert_eq!((deleted(&context, Some(&there)).unwrap().len(), deleted(&context, None).unwrap().len()), (1, 1));
        restore(&context, &own.id).unwrap();
        assert_eq!((names(Some(&here)), deleted(&context, None).unwrap().len()), (vec!["make".to_owned()], 0));
        // 過了 30 天就真的不見
        remove(&context, &own.id).unwrap();
        let age = |days: i64| {
            let change = |quicks: &mut Quicks| {
                quicks.deleted[0].deleted = Timestamp::now().as_second() - days * 24 * 60 * 60;
                Ok(())
            };
            context.quick.update(change).unwrap();
            run_due(&context).unwrap();
            context.quick.load().unwrap().deleted.len()
        };
        assert_eq!((age(29), age(31)), (1, 0));
        assert!(restore(&context, &own.id).is_err());
    }

    #[test]
    fn a_copy_belongs_to_the_other_folder_and_waits_with_its_schedule() {
        let root = tempfile::tempdir().unwrap();
        let context = Context::at(root.path());
        let [here, there] = ["here", "there"].map(|name| root.path().join(name));
        for directory in [&here, &there] {
            fs::create_dir_all(directory).unwrap();
        }
        let mut wanted = definition(&here, "make");
        wanted.schedule = Some(Schedule::parse("0 9 * * *").unwrap());
        let one = save(&context, None, wanted).unwrap();
        let made = copy(&context, &one.id, &there).unwrap();
        assert!(made.id != one.id && made.paused && made.definition.directory.ends_with("there"));
        assert_eq!(made.definition.job, one.definition.job);
        assert!(!list(&context, Some(&here)).unwrap()[0].paused, "原本的照跑");
    }

    #[test]
    fn a_schedule_that_cannot_start_says_why() {
        let root = tempfile::tempdir().unwrap();
        let context = Context::at(root.path());
        let directory = root.path().join("gone");
        fs::create_dir_all(&directory).unwrap();
        let mut wanted = definition(&directory, "ls");
        wanted.schedule = Some(Schedule::parse("1m").unwrap());
        let one = save(&context, None, wanted).unwrap();
        assert_eq!(run_due(&context).unwrap().len(), 0);
        context
            .quick
            .update(|quicks| {
                quicks.find(&one.id)?.anchor -= 61;
                Ok(())
            })
            .unwrap();
        fs::remove_dir_all(&directory).unwrap();
        let done = run_due(&context).unwrap();
        assert!(done.len() == 1 && done[0].1.is_err());
        assert!(list(&context, None).unwrap()[0].problem.contains("gone"));
        assert_eq!(run_due(&context).unwrap().len(), 0);
    }

    /// 最後的互動 shell 換成 `true`，真的跑一次腳本
    #[test]
    fn the_terminal_script_keeps_the_window_unless_it_may_close() {
        let shell = tempfile::tempdir().unwrap();
        let fake = shell.path().join("sh");
        fs::write(&fake, "#!/bin/sh\n[ \"$1\" = -lic ] && exec /bin/sh -c \"$2\"\necho SHELL\n").unwrap();
        assert!(Command::new("chmod").arg("+x").arg(&fake).status().unwrap().success());
        let cases = [
            ("echo \"it's\"", false, "it's\n\n[exit code 0]\nSHELL\n"),
            ("echo done", true, "done\n"),
            ("exit 3", true, "\n[exit code 3]\nSHELL\n"),
        ];
        for (command, close, expected) in cases {
            let output = Command::new("/bin/sh")
                .args(["-c", &terminal_script(command, close)])
                .env("SHELL", &fake)
                .env("TERM_PROGRAM", "test")
                .output()
                .unwrap();
            assert_eq!(String::from_utf8_lossy(&output.stdout), expected, "{command} {close}");
        }
    }
}
