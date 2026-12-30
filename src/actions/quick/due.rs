//! 快速指令的排程：到時間的執行，先跑檢查指令；順便清掉過期的近期刪除。

use jiff::{Timestamp, ZonedDateTime};

use super::{Context, launch, start};
use crate::actions::background;
use crate::model::background::End;
use crate::model::quick::{Definition, Deleted, Quick, Skipped};
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::trf;

/// 一個排程的名稱與結果
pub type Done = (String, Outcome<String>);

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

/// 給人看的「跳過了」
pub fn skipped_text(code: i32) -> String {
    trf!("Skipped, the check ended with exit code {code}", code)
}

/// 排程前的檢查沒過就回傳跳過的紀錄；過了或沒有檢查是 `None`
fn skipped(one: &Quick) -> Outcome<Option<Skipped>> {
    let Definition { directory, only_if, .. } = &one.definition;
    // 資料夾不見了讓執行那邊說明
    if only_if.is_empty() || !directory.is_dir() {
        return Ok(None);
    }
    match background::check(directory, only_if)? {
        End::Exit(0) => Ok(None),
        End::Exit(code) => Ok(Some(Skipped { at: Timestamp::now().as_second(), code })),
        End::TimedOut | End::Stopped => {
            Err(Problem::Refused(tr("The check before the schedule took too long").to_owned()))
        }
    }
}

/// 排程到了：檢查過了才執行
fn start_due(context: &Context, one: &Quick) -> Outcome<Result<String, Skipped>> {
    skipped(one)?.map_or_else(|| start(context, one, None).map(Ok), |missed| Ok(Err(missed)))
}

/// 執行到時間的，回傳各自的名稱與結果；沒能開始的原因記在那一個上。
/// 先在檔案裡推進時間再執行，兩個視窗同時開著也只跑一次
pub fn run_due(context: &Context) -> Outcome<Vec<Done>> {
    sweep(context)?;
    run(context, |_| true)
}

/// 只看這一個：macOS 在視窗關著時叫的（[`super::launch`]）。跟使用者核可的不一樣就不跑，也不算跑過，
/// 開著的視窗照樣會跑它
pub fn run_only(context: &Context, id: &str) -> Outcome<Vec<Done>> {
    let mut quicks = context.quick.load()?;
    if quicks.commands.iter_mut().any(|one| one.id == id && launch::approved(one)) {
        return run(context, |one| one.id == id && launch::approved(one));
    }
    // 清單上沒有或沒核可過的，檔案不該還在；等著核可的卡片留著
    launch::unload(context, id)?;
    Err(Problem::Refused(tr("This is not what you approved to run while the window is closed").to_owned()))
}

fn run(context: &Context, wanted: impl Fn(&Quick) -> bool) -> Outcome<Vec<Done>> {
    let now = ZonedDateTime::now();
    let due_now = |one: &Quick| wanted(one) && one.next(&now).is_some_and(|planned| planned <= now);
    if !context.quick.load()?.commands.iter().any(due_now) {
        return Ok(Vec::new());
    }
    let mut due = Vec::new();
    context.quick.update(|quicks| {
        due.extend(
            quicks.commands.iter_mut().filter_map(|one| (wanted(one) && one.take_due(&now)).then(|| one.clone())),
        );
        Ok(())
    })?;
    let mut done = Vec::new();
    for one in due {
        let started = start_due(context, &one);
        let problem = started.as_ref().err().map_or_default(ToString::to_string);
        let missed = started.as_ref().ok().and_then(|ran| ran.as_ref().err()).copied();
        if problem != one.problem || missed != one.skipped {
            context.quick.update(|quicks| {
                // 剛好被刪掉就不用記了
                if let Ok(found) = quicks.find(&one.id) {
                    found.problem = problem;
                    found.skipped = missed;
                }
                Ok(())
            })?;
        }
        let outcome = started.map(|ran| ran.unwrap_or_else(|one_missed| skipped_text(one_missed.code)));
        done.push((one.definition.name, outcome));
    }
    Ok(done)
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;

    use super::super::{list, save};
    use super::{run_due, skipped};
    use crate::actions::Context;
    use crate::model::quick::schedule::Schedule;
    use crate::model::quick::{Definition, Job, Quick};

    fn every_minute(directory: &Path) -> Definition {
        Definition {
            name: String::new(),
            directory: directory.to_path_buf(),
            job: Job::Terminal { command: "ls".to_owned(), close: false },
            schedule: Some(Schedule::parse("1m").unwrap()),
            catch_up: false,
            only_if: String::new(),
        }
    }

    /// 當作一分鐘過去了
    fn wait(context: &Context, one: &Quick) {
        let earlier = context.quick.update(|quicks| {
            quicks.find(&one.id)?.anchor -= 61;
            Ok(())
        });
        earlier.unwrap();
    }

    #[test]
    fn a_schedule_that_cannot_start_says_why() {
        let root = tempfile::tempdir().unwrap();
        let context = Context::at(root.path());
        let directory = root.path().join("gone");
        fs::create_dir_all(&directory).unwrap();
        let one = save(&context, None, every_minute(&directory)).unwrap();
        assert_eq!(run_due(&context).unwrap().len(), 0);
        wait(&context, &one);
        fs::remove_dir_all(&directory).unwrap();
        let done = run_due(&context).unwrap();
        assert!(done.len() == 1 && done[0].1.is_err());
        assert!(list(&context, None).unwrap()[0].problem.contains("gone"));
        assert_eq!(run_due(&context).unwrap().len(), 0);
    }

    #[test]
    fn a_schedule_only_runs_when_its_check_passes() {
        let root = tempfile::tempdir().unwrap();
        let context = Context::at(root.path());
        let directory = root.path().join("here");
        fs::create_dir_all(&directory).unwrap();
        let mut wanted = every_minute(&directory);
        wanted.only_if = " test -f ready ".to_owned();
        let one = save(&context, None, wanted).unwrap();
        assert_eq!(one.definition.only_if, "test -f ready");
        wait(&context, &one);
        assert!(run_due(&context).unwrap().remove(0).1.unwrap().contains("exit code 1"));
        let saved = list(&context, None).unwrap().remove(0);
        assert!(saved.skipped.unwrap().code == 1 && saved.problem.is_empty());
        // 檢查過了就放行；不真的執行，那會另外起行程
        fs::write(directory.join("ready"), "").unwrap();
        assert!(skipped(&saved).unwrap().is_none());
    }
}
