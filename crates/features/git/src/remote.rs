//! remote 的網頁位址：把 `git@host:owner/repo.git` 這類寫法轉成瀏覽器打得開的 `https://host/owner/repo`。

use std::path::Path;

use am_core::problem::Outcome;

use crate::git;

/// 只認 `ssh`、`git`、`http(s)` 與 scp 式（`user@host:path`）；本機路徑與其他協定回 `None`
#[must_use]
pub fn web_address(raw: &str) -> Option<String> {
    let raw = raw.trim();
    let (host, path) = if let Some((scheme, rest)) = raw.split_once("://") {
        if !["ssh", "git", "http", "https"].contains(&scheme) {
            return None;
        }
        let (authority, path) = rest.split_once('/')?;
        let host = authority.rsplit('@').next()?.split(':').next()?;
        (host, path)
    } else {
        let (authority, path) = raw.split_once(':')?;
        if authority.contains('/') {
            return None;
        }
        (authority.rsplit('@').next()?, path)
    };
    let path = path.trim_matches('/').trim_end_matches(".git");
    (!host.is_empty() && !path.is_empty() && !host.contains(char::is_whitespace))
        .then(|| format!("https://{host}/{path}"))
}

/// 這個 repo 的 remote（有 `origin` 用它，否則第一個）的網頁位址；沒有 remote 或寫法不認得是 `None`
///
/// # Errors
///
/// git 執行不了。
pub fn web_url(repository: &Path) -> Outcome<Option<String>> {
    let names = git(repository, &["remote"])?;
    let name = if names.lines().any(|one| one == "origin") { Some("origin") } else { names.lines().next() };
    let Some(name) = name else {
        return Ok(None);
    };
    Ok(web_address(&git(repository, &["remote", "get-url", name])?))
}

#[cfg(test)]
mod tests {
    use super::web_address;

    #[test]
    fn common_remote_spellings_become_web_pages() {
        for (raw, expected) in [
            ("git@github.com:owner/repo.git", Some("https://github.com/owner/repo")),
            ("https://github.com/owner/repo.git", Some("https://github.com/owner/repo")),
            ("https://user@gitlab.com/group/sub/repo", Some("https://gitlab.com/group/sub/repo")),
            ("ssh://git@host.example:2222/owner/repo.git", Some("https://host.example/owner/repo")),
            ("/Users/someone/repos/thing", None),
            ("file:///tmp/repo", None),
            ("../sibling", None),
            ("", None),
        ] {
            assert_eq!(web_address(raw).as_deref(), expected, "{raw}");
        }
    }
}
