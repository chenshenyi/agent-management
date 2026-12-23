//! Claude Code 的技能：`/skill-doctor` 列的（不呼叫模型），加上在這裡停用的。

use super::off::{self, Kind};
use super::{LOOK, done};
use crate::actions::Context;
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::{trf, trn};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Skill {
    pub name: String,
    /// 哪裡來的，照 Claude Code 的寫法（例：`user`、`claude.ai sync`、plugin 的名稱）
    pub source: String,
    /// 每一輪都佔的 token 數；沒列進系統提示的沒有
    pub context: Option<u64>,
    pub uses: u64,
    /// 上次使用離現在多久，照 Claude Code 的寫法（例：`4 days`）；沒用過是空的
    pub last: String,
    /// 屬於 Claude Code 的 plugin：跟著那個 plugin 一起啟用、停用
    pub of_plugin: bool,
    pub enabled: bool,
}

impl Skill {
    /// 給人看的一行：來源、佔多少、用過幾次
    pub fn detail(&self) -> String {
        let mut parts = vec![self.source.clone()];
        if let Some(tokens) = self.context {
            parts.push(trf!("about {tokens} tokens in every turn", tokens));
        }
        parts.push(if self.uses == 0 {
            tr("never used").to_owned()
        } else {
            let times = trn!(n = self.uses, "used {n} time" | "used {n} times");
            if self.last.is_empty() { times } else { trf!("{times}, last {ago} ago", times, ago = ago(&self.last)) }
        });
        parts.retain(|one| !one.is_empty());
        parts.join(" · ")
    }
}

/// `4 days` 換成現在的語言；不認得的照原文
fn ago(text: &str) -> String {
    let parsed = text.split_once(' ').and_then(|(number, unit)| Some((number.parse::<u64>().ok()?, unit)));
    match parsed {
        Some((n, "minute" | "minutes" | "min")) => trn!(n, "{n} minute" | "{n} minutes"),
        Some((n, "hour" | "hours")) => trn!(n, "{n} hour" | "{n} hours"),
        Some((n, "day" | "days")) => trn!(n, "{n} day" | "{n} days"),
        Some((n, "week" | "weeks")) => trn!(n, "{n} week" | "{n} weeks"),
        _ => text.to_owned(),
    }
}

fn number(text: &str) -> Option<u64> {
    let digits: String = text.chars().filter(char::is_ascii_digit).collect();
    let found: u64 = digits.parse().ok()?;
    // `~1.2k`：小數點去掉之後是十分之一千
    match (text.ends_with('k'), text.contains('.')) {
        (true, true) => found.checked_mul(100),
        (true, false) => found.checked_mul(1000),
        (false, _) => Some(found),
    }
}

/// 一列：欄與欄之間至少兩個空白
fn row(line: &str) -> Option<Skill> {
    let cells: Vec<&str> = line.split("  ").map(str::trim).filter(|cell| !cell.is_empty()).collect();
    let [name, source, context, _, uses, last] = cells.as_slice() else {
        return None;
    };
    let uses = number(uses.strip_suffix('×')?)?;
    let last = if *last == "never" { "" } else { last };
    Some(Skill {
        name: (*name).to_owned(),
        source: (*source).to_owned(),
        context: number(context),
        uses,
        last: last.to_owned(),
        of_plugin: name.split_once(':').is_some_and(|(plugin, _)| plugin == *source),
        enabled: true,
    })
}

/// `/skill-doctor` 印的表；沒有表頭（舊版不認得這個指令）是 `None`
fn parse(text: &str) -> Option<Vec<Skill>> {
    let mut lines = text.lines().skip_while(|line| !(line.contains("skill") && line.contains("last used")));
    lines.next()?;
    Some(lines.map_while(row).collect())
}

pub fn list(context: &Context) -> Outcome<Vec<Skill>> {
    let args = ["-p", "/skill-doctor", "--no-session-persistence", "--tools", "", "--model", "haiku"];
    let text = done(context, &args, LOOK, None)?;
    let mut found = parse(&text)
        .ok_or_else(|| Problem::Fatal(tr("claude did not list its skills (it may be too old)").to_owned()))?;
    let off = off::load(context)?.skills;
    for one in &mut found {
        one.enabled = !off.contains(&one.name);
    }
    // 停用之後連 claude 都不再列的，還是要能啟用回來
    let gone = off.iter().filter(|name| !found.iter().any(|one| one.name == **name));
    let missing: Vec<Skill> = gone.map(|name| Skill { name: name.clone(), ..Skill::default() }).collect();
    found.extend(missing);
    Ok(found)
}

/// 只影響本程式啟動的 agent，下一次啟動生效
pub fn set_enabled(context: &Context, name: &str, enabled: bool) -> Outcome {
    off::set(context, Kind::Skill, name, enabled)
}

#[cfg(test)]
mod tests {
    use super::{number, parse};

    const TABLE: &str = "Skills loaded this session

  skill                            source           context  7d tokens   uses  last used
  anthropic-skills:pdf             claude.ai sync      ~150          -     0×  never
  frontend-design:frontend-design  frontend-design      ~80       1.2k    12×  4 days
  my-skill                         user                   -          -     1×  1 day

  context = this skill's one-line listing
  7d tokens = tokens attributed  to  the  skill  over  the";

    #[test]
    fn the_table_becomes_skills() {
        let found = parse(TABLE).unwrap();
        let names: Vec<_> = found.iter().map(|one| (one.name.as_str(), one.context, one.uses, one.of_plugin)).collect();
        assert_eq!(
            names,
            [
                ("anthropic-skills:pdf", Some(150), 0, false),
                ("frontend-design:frontend-design", Some(80), 12, true),
                ("my-skill", None, 1, false),
            ]
        );
        assert_eq!(found[0].detail(), "claude.ai sync · about 150 tokens in every turn · never used");
        assert_eq!(found[2].detail(), "user · used 1 time, last 1 day ago");
        assert_eq!(parse("Unknown skill: skill-doctor"), None);
    }

    #[test]
    fn short_numbers_are_read() {
        assert_eq!(
            [number("~260"), number("~1.2k"), number("3k"), number("-")],
            [Some(260), Some(1200), Some(3000), None]
        );
    }
}
