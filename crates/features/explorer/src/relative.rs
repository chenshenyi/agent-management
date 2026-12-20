//! 相對路徑的小工具：檔案樹、檔案操作與命令列共用。路徑以 `/` 分隔，空字串是根目錄。

/// 把名稱接在資料夾後面（資料夾是根目錄時就是名稱本身）
#[must_use]
pub fn join(folder: &str, name: &str) -> String {
    if folder.is_empty() { name.to_owned() } else { format!("{}/{name}", folder.trim_end_matches('/')) }
}

/// 把 `a/b/c` 拆成上一層 `a/b` 與名稱 `c`；沒有上一層時上一層是空字串
#[must_use]
pub fn split(path: &str) -> (&str, &str) {
    let trimmed = path.trim_end_matches('/');
    trimmed.rsplit_once('/').unwrap_or(("", trimmed))
}

#[must_use]
pub fn parent_of(path: &str) -> &str {
    split(path).0
}

#[must_use]
pub fn name_of(path: &str) -> &str {
    split(path).1
}

#[cfg(test)]
mod tests {
    use super::{join, name_of, parent_of, split};

    #[test]
    fn splits_and_joins_around_the_root() {
        assert_eq!(split("a/b/c"), ("a/b", "c"));
        assert_eq!(split("top"), ("", "top"));
        assert_eq!(split("dir/"), ("", "dir"));
        assert_eq!((parent_of("a/b"), name_of("a/b")), ("a", "b"));
        assert_eq!(join("", "x"), "x");
        assert_eq!(join("a/", "x"), "a/x");
        assert_eq!(join(parent_of("a/b/c"), name_of("a/b/c")), "a/b/c");
    }
}
