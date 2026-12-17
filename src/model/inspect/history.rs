//! 解析 `git log`。

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Commit {
    pub hash: String,
    pub short: String,
    pub author: String,
    /// 相對時間（例：3 days ago）
    pub when: String,
    /// 指到這裡的分支與 tag
    pub refs: String,
    pub subject: String,
}

/// 只收十六進位，免得被 git 當成參數
pub fn is_hash(text: &str) -> bool {
    (4..=64).contains(&text.len()) && text.chars().all(|one| one.is_ascii_hexdigit())
}

pub fn parse(log: &str) -> Vec<Commit> {
    log.split('\u{1e}')
        .filter_map(|record| {
            let mut fields = record.trim_start_matches('\n').split('\u{1f}').map(str::to_owned);
            Some(Commit {
                hash: fields.next().filter(|hash| !hash.is_empty())?,
                short: fields.next()?,
                author: fields.next()?,
                when: fields.next()?,
                refs: fields.next()?,
                subject: fields.next()?,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{is_hash, parse};

    #[test]
    fn reads_records_and_rejects_non_hashes() {
        let log = "aaaa\u{1f}aa\u{1f}Me\u{1f}now\u{1f}HEAD -> main\u{1f}修正 a | b\u{1e}\nbbbb\u{1f}bb\u{1f}Me\u{1f}then\u{1f}\u{1f}init\u{1e}\n";
        let found: Vec<_> = parse(log).into_iter().map(|one| (one.hash, one.refs, one.subject)).collect();
        let text = str::to_owned;
        assert_eq!(
            found,
            [(text("aaaa"), text("HEAD -> main"), text("修正 a | b")), (text("bbbb"), text(""), text("init"))]
        );
        assert_eq!(parse(""), []);
        assert!(is_hash("0d1d2fb") && !is_hash("--all") && !is_hash("HEAD"));
    }
}
