//! CSV 的內容切成欄位的位置，與一個修改要換掉哪幾段。

use std::mem;
use std::ops::Range;
use std::path::Path;

use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::trf;

use super::Edit;

const MARK: &str = "\u{feff}";

/// 一列：每個欄位在檔案裡的位置（含引號），不含換行
pub(super) type Record = Vec<Range<usize>>;

pub(super) struct Sheet {
    text: String,
    delimiter: char,
    pub(super) records: Vec<Record>,
}

/// 換掉的位置與新的內容
type Patch = (Range<usize>, String);

const fn end(record: &[Range<usize>]) -> usize {
    match record.last() {
        Some(field) => field.end,
        None => 0,
    }
}

fn delimiter(path: &Path, text: &str) -> char {
    if path.extension().is_some_and(|one| one.eq_ignore_ascii_case("tsv")) {
        return '\t';
    }
    // 第一列（引號外）出現最多次的
    let mut quoted = false;
    let first: String = text
        .chars()
        .take_while(|&one| {
            quoted ^= one == '"';
            quoted || one != '\n'
        })
        .scan(false, |inside, one| {
            *inside ^= one == '"';
            Some(if *inside { ' ' } else { one })
        })
        .collect();
    let count = |wanted: char| first.matches(wanted).count();
    [';', '\t', '|'].into_iter().fold(',', |best, one| if count(one) > count(best) { one } else { best })
}

/// 每一列的欄位；整列空白的跳過
fn records(text: &str, delimiter: char) -> Vec<Record> {
    let mut found = Vec::new();
    let mut record = Record::new();
    let mut start = if text.starts_with(MARK) { MARK.len() } else { 0 };
    let mut quoted = false;
    let finish = |open: &mut Record, field: Range<usize>, done: &mut Vec<Record>| {
        // `\r\n` 的 `\r` 是換行的一部分
        let end = if text.get(field.clone()).is_some_and(|one| one.ends_with('\r')) {
            field.end.saturating_sub(1)
        } else {
            field.end
        };
        open.push(field.start..end);
        let blank = open.len() == 1 && field.start == end;
        let full = mem::take(open);
        if !blank {
            done.push(full);
        }
    };
    for (at, one) in text.char_indices().skip(usize::from(start > 0)) {
        let next = at.saturating_add(one.len_utf8());
        if one == '"' {
            // 引號只有在欄位開頭才算；欄位裡兩個連在一起的，關了又馬上打開
            if quoted || at == start || text.get(start..at).is_some_and(|before| before.starts_with('"')) {
                quoted = !quoted;
            }
        } else if quoted {
        } else if one == delimiter {
            record.push(start..at);
            start = next;
        } else if one == '\n' {
            finish(&mut record, start..at, &mut found);
            start = next;
        }
    }
    if start < text.len() || !record.is_empty() {
        finish(&mut record, start..text.len(), &mut found);
    }
    found
}

fn decoded(raw: &str) -> String {
    raw.strip_prefix('"')
        .map_or_else(|| raw.to_owned(), |inside| inside.strip_suffix('"').unwrap_or(inside).replace("\"\"", "\""))
}

/// 寫進檔案的樣子；`keep` 是原本就有引號
fn encoded(value: &str, delimiter: char, keep: bool) -> String {
    if keep || value.starts_with(MARK) || value.contains([delimiter, '"', '\n', '\r']) {
        format!("\"{}\"", value.replace('"', "\"\""))
    } else {
        value.to_owned()
    }
}

impl Sheet {
    pub(super) fn new(path: &Path, text: String) -> Self {
        let delimiter = delimiter(path, &text);
        let records = records(&text, delimiter);
        Self { text, delimiter, records }
    }

    fn raw(&self, record: &Record, column: usize) -> &str {
        record.get(column).and_then(|one| self.text.get(one.clone())).unwrap_or_default()
    }

    pub(super) fn value(&self, record: &Record, column: usize) -> String {
        decoded(self.raw(record, column))
    }

    fn width(&self) -> usize {
        self.records.iter().map(Vec::len).max().unwrap_or_default()
    }

    pub(super) fn names(&self) -> Vec<String> {
        let first = self.records.first();
        (0..self.width()).map(|column| first.map_or_default(|one| self.value(one, column))).collect()
    }

    /// 這個檔案用的換行
    fn newline(&self) -> &'static str {
        if self.text.contains("\r\n") { "\r\n" } else { "\n" }
    }

    fn record(&self, row: usize) -> Outcome<&Record> {
        self.records.get(row).ok_or_else(|| Problem::Refused(trf!("There is no row {row}", row)))
    }

    /// 一整列寫成文字；只有一欄而且是空的要有引號，不然就是空白列
    fn line(&self, values: &[String]) -> String {
        let written: Vec<String> = values.iter().map(|one| encoded(one, self.delimiter, false)).collect();
        if written.iter().all(String::is_empty) && written.len() < 2 {
            return "\"\"".to_owned();
        }
        written.join(&self.delimiter.to_string())
    }

    fn width_with(&self, column: usize) -> Outcome<usize> {
        let width = self.width();
        if column < width {
            return Ok(width);
        }
        Err(Problem::Refused(trf!("There is no column {column}", column = column.saturating_add(1))))
    }

    /// 換掉一格
    fn set(&self, row: usize, column: usize, value: &str) -> Outcome<Vec<Patch>> {
        let record = self.record(row)?;
        self.width_with(column)?;
        let Some(field) = record.get(column) else {
            // 這一列比較短，補到那一欄
            let missing = column.saturating_sub(record.len()).saturating_add(1);
            let text =
                format!("{}{}", self.delimiter.to_string().repeat(missing), encoded(value, self.delimiter, false));
            return Ok(vec![(end(record)..end(record), text)]);
        };
        // 原本不需要引號卻有，是這個檔案的寫法：照舊。需要才有的，新的值不需要就拿掉，復原才會跟原本一樣
        let habit = self.raw(record, column).starts_with('"')
            && !encoded(&self.value(record, column), self.delimiter, false).starts_with('"');
        let keep = habit || (value.is_empty() && record.len() == 1);
        Ok(vec![(field.clone(), encoded(value, self.delimiter, keep))])
    }

    /// 在一列後面加一列
    fn add_row(&self, after: Option<usize>, values: &[String]) -> Outcome<Vec<Patch>> {
        let width = self.width().max(1);
        if values.len() > width {
            return Err(Problem::Refused(tr("There are more values than columns").to_owned()));
        }
        let mut all = values.to_vec();
        all.resize(width, String::new());
        let line = self.line(&all);
        if self.records.is_empty() {
            return Ok(vec![(self.text.len()..self.text.len(), line)]);
        }
        let last = self.records.len().saturating_sub(1);
        let at = end(self.record(after.unwrap_or(last))?);
        Ok(vec![(at..at, format!("{}{line}", self.newline()))])
    }

    /// 拿掉一列與它的換行
    fn remove_row(&self, row: usize) -> Outcome<Vec<Patch>> {
        if row == 0 {
            return Err(Problem::Refused(tr("The header row cannot be removed").to_owned()));
        }
        let record = self.record(row)?;
        let start = record.first().map_or(0, |one| one.start);
        let next = self.text.get(end(record)..).and_then(|rest| rest.find('\n'));
        // 最後一列沒有換行時，連前面那個換行一起拿掉
        let range = next.map_or_else(
            || {
                let before = self.text.get(..start).unwrap_or_default();
                let before = before.strip_suffix('\n').unwrap_or(before);
                before.strip_suffix('\r').unwrap_or(before).len()..self.text.len()
            },
            |at| start..end(record).saturating_add(at).saturating_add(1),
        );
        Ok(vec![(range, String::new())])
    }

    /// 在一欄後面加一欄
    fn add_column(&self, after: usize, name: &str) -> Outcome<Vec<Patch>> {
        self.width_with(after)?;
        let patch = |(row, record): (usize, &Record)| {
            // 比較短的列本來就沒有後面的欄位，不用補
            let at = record.get(after)?.end;
            let value = if row == 0 { encoded(name, self.delimiter, false) } else { String::new() };
            Some((at..at, format!("{}{value}", self.delimiter)))
        };
        Ok(self.records.iter().enumerate().filter_map(patch).collect())
    }

    /// 拿掉一欄與它旁邊的分隔字元
    fn remove_column(&self, column: usize) -> Outcome<Vec<Patch>> {
        if self.width_with(column)? == 1 {
            return Err(Problem::Refused(tr("The only column cannot be removed").to_owned()));
        }
        let patch = |record: &Record| {
            let field = record.get(column)?;
            let before = column.checked_sub(1).and_then(|one| record.get(one));
            let after = record.get(column.saturating_add(1));
            Some(match (before, after) {
                (Some(before), _) => (before.end..field.end, String::new()),
                (None, Some(after)) => (field.start..after.start, String::new()),
                (None, None) => (field.clone(), "\"\"".to_owned()),
            })
        };
        Ok(self.records.iter().filter_map(patch).collect())
    }

    /// 換掉哪些地方，由前往後
    fn patches(&self, edit: &Edit) -> Outcome<Vec<Patch>> {
        match edit {
            Edit::Set { row, column, value } => self.set(*row, *column, value),
            Edit::AddRow { after, values } => self.add_row(*after, values),
            Edit::RemoveRow(row) => self.remove_row(*row),
            Edit::AddColumn { after, name } => self.add_column(*after, name),
            Edit::RemoveColumn(column) => self.remove_column(*column),
        }
    }

    pub(super) fn edited(&self, edit: &Edit) -> Outcome<String> {
        let mut changed = String::with_capacity(self.text.len());
        let mut from = 0;
        for (range, text) in self.patches(edit)? {
            changed.push_str(self.text.get(from..range.start).unwrap_or_default());
            changed.push_str(&text);
            from = range.end;
        }
        changed.push_str(self.text.get(from..).unwrap_or_default());
        Ok(changed)
    }
}
