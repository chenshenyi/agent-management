//! 各種輸入共用的計算（畫面的 `Inputs`）：月曆、日期對不對、選項的搜尋與勾選。不必有 App 狀態。

mod calendar;
mod names;

use jiff::civil::Date;
use slint::{ComponentHandle as _, Model as _, ModelRc, SharedString};

use super::main::view::list;
use super::ui::{AppWindow, Day, InputOption, Inputs, Month};
use am_core::locale::{code, tr};
use am_plugin::several;

fn month(shown: &str, value: &str) -> Month {
    let at = calendar::read(shown).unwrap_or_else(calendar::today);
    let (chosen, today) = (calendar::read(value), calendar::today());
    let (days, first) = (calendar::weeks(at, names::first_weekday()), names::first_weekday());
    let cell = |day: Date| Day {
        label: day.day().to_string().into(),
        date: day.to_string().into(),
        outside: day.month() != at.month(),
        today: day == today,
        chosen: Some(day) == chosen,
        current: day == at,
    };
    Month {
        title: names::month(at, code()).into(),
        weekdays: list(names::weekdays(first, code()).into_iter().map(SharedString::from).collect()),
        days: list(days.map(cell).collect()),
    }
}

/// 名稱或小字裡有打的每一段字
fn matching(options: &ModelRc<InputOption>, wanted: &str) -> Vec<InputOption> {
    let words: Vec<String> = wanted.split_whitespace().map(str::to_lowercase).collect();
    let found = |one: &InputOption| {
        let text = format!("{} {}", one.text, one.detail).to_lowercase();
        words.iter().all(|word| text.contains(word))
    };
    options.iter().filter(found).collect()
}

fn has(value: &str, id: &str) -> bool {
    value == id || several(value).any(|one| one == id)
}

/// 勾或不勾 `id`，其他的照原本的順序
fn flip(value: &str, id: &str) -> String {
    let mut all: Vec<&str> = several(value).filter(|one| *one != id).collect();
    if !has(value, id) {
        all.push(id);
    }
    all.join(",")
}

/// 不在清單上的（例如關掉的里程碑）寫它自己的代號
fn chosen(options: &ModelRc<InputOption>, value: &str) -> String {
    if let Some(one) = options.iter().find(|one| one.id == value) {
        return one.text.into();
    }
    let name = |id: &str| options.iter().find(|one| one.id == id).map_or_else(|| id.to_owned(), |one| one.text.into());
    several(value).map(name).collect::<Vec<_>>().join(tr(", "))
}

pub fn install(window: &AppWindow) {
    let inputs = window.global::<Inputs<'_>>();
    inputs.on_month(|shown, value| month(&shown, &value));
    inputs.on_step(|from, days, months| calendar::step(&from, days, months).into());
    inputs.on_dated(|text| text.trim().is_empty() || calendar::read(&text).is_some());
    inputs.on_matching(|options, wanted| list(matching(&options, &wanted)));
    inputs.on_has(|value, id| has(&value, &id));
    inputs.on_flip(|value, id| flip(&value, &id).into());
    inputs.on_chosen(|options, value| chosen(&options, &value).into());
}

#[cfg(test)]
mod tests {
    use super::super::main::view::list;
    use super::super::ui::InputOption;
    use super::{chosen, flip, has, matching};

    #[test]
    fn options_are_searched_ticked_and_written_out() {
        let option = |id: &str, text: &str, detail: &str| InputOption {
            id: id.into(),
            text: text.into(),
            detail: detail.into(),
        };
        let all = list(vec![option("", "None", ""), option("bug", "Bug", "broken"), option("ui", "Look", "screens")]);
        let found = |wanted: &str| matching(&all, wanted).into_iter().map(|one| one.id.to_string()).collect::<Vec<_>>();
        assert_eq!((found("BRO bug"), found("zzz").len(), found(" ").len()), (vec!["bug".to_owned()], 0, 3));
        assert_eq!(
            (flip("", "bug"), flip("bug,ui", "bug"), flip("bug", "ui")),
            ("bug".into(), "ui".into(), "bug,ui".into())
        );
        assert!(has("bug,ui", "ui") && !has("bug", "b") && has("", "") && !has("bug", ""));
        assert_eq!((chosen(&all, ""), chosen(&all, "ui")), ("None".to_owned(), "Look".to_owned()));
        assert!(chosen(&all, "bug,old").starts_with("Bug") && chosen(&all, "bug,old").ends_with("old"));
    }
}
