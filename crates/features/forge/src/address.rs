//! 哪一個 MR：從網址或存檔裡的名稱（`github.com/owner/repo#7`、`gitlab.example.com/group/sub/repo!7`）讀出來。

use std::fmt::{self, Display, Formatter};

use crate::Forge;

/// 哪一個 MR
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Address {
    pub forge: Forge,
    pub host: String,
    /// `owner/repo`；GitLab 的群組可以有好幾層
    pub path: String,
    pub number: u64,
}

/// 存檔用的名稱，例：`github.com/owner/repo#7`
impl Display for Address {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        write!(f, "{}{}{}", self.repository(), self.forge.sigil(), self.number)
    }
}

impl Address {
    /// MR 的網址，後面可以再接別的；不是 MR 的網址是 `None`
    #[must_use]
    pub fn parse(url: &str) -> Option<Self> {
        let rest = url.strip_prefix("https://").or_else(|| url.strip_prefix("http://"))?;
        let rest = rest.split(['?', '#']).next()?;
        let (host, rest) = rest.split_once('/')?;
        let (forge, path, number) = match rest.split_once("/-/merge_requests/") {
            Some((path, number)) => (Forge::GitLab, path, number),
            None => rest.split_once("/pull/").map(|(path, number)| (Forge::GitHub, path, number))?,
        };
        let parts = path.split('/').filter(|part| !part.is_empty()).count();
        let whole = parts == path.split('/').count();
        let fits = if forge == Forge::GitHub { parts == 2 } else { parts >= 2 };
        if host.is_empty() || !whole || !fits {
            return None;
        }
        let number = number.split('/').next()?.parse().ok()?;
        Some(Self { forge, host: host.to_lowercase(), path: path.to_owned(), number })
    }

    /// 存檔用的名稱讀回來
    #[must_use]
    pub fn named(name: &str) -> Option<Self> {
        let (forge, repository, number) = split(name)?;
        let (host, path) = repository.split_once('/')?;
        Some(Self { forge, host: host.to_owned(), path: path.to_owned(), number: number.parse().ok()? })
    }

    /// `github.com/owner/repo`
    #[must_use]
    pub fn repository(&self) -> String {
        format!("{}/{}", self.host, self.path)
    }

    /// 網站把 MR 分支最新的那一版放在哪個 ref
    #[must_use]
    pub fn head(&self) -> String {
        match self.forge {
            Forge::GitHub => format!("refs/pull/{}/head", self.number),
            Forge::GitLab => format!("refs/merge-requests/{}/head", self.number),
        }
    }

    /// repo 自己的名稱，路徑的最後一段
    #[must_use]
    pub fn name(&self) -> &str {
        self.path.rsplit('/').next().unwrap_or_default()
    }

    /// repo 的網頁
    #[must_use]
    pub fn web(&self) -> String {
        format!("https://{}", self.repository())
    }
}

/// 存檔用的名稱拆成哪一家、哪個 repo、幾號
#[must_use]
pub fn split(name: &str) -> Option<(Forge, &str, &str)> {
    let at = name.rfind([Forge::GitHub.sigil(), Forge::GitLab.sigil()])?;
    let (repository, number) = name.split_at_checked(at)?;
    let forge = if number.starts_with(Forge::GitLab.sigil()) { Forge::GitLab } else { Forge::GitHub };
    Some((forge, repository, number.get(1..)?))
}

#[cfg(test)]
mod tests {
    use super::Address;

    #[test]
    fn only_the_page_of_an_mr_is_one() {
        for (url, name) in [
            ("https://GitHub.com/o/.github/pull/7", "github.com/o/.github#7"),
            ("https://github.com/o/.github/pull/7/files#diff", "github.com/o/.github#7"),
            ("https://code.example:8443/o/r/pull/12", "code.example:8443/o/r#12"),
            ("https://git.example.com/g/s/r/-/merge_requests/12/diffs?x=1#note_3", "git.example.com/g/s/r!12"),
        ] {
            let found = Address::parse(url).unwrap();
            assert_eq!(found.to_string(), name, "{url}");
            assert_eq!(Address::named(name), Some(found), "{name}");
        }
        for url in [
            "https://github.com/o/r/issues/7",
            "https://github.com/o/r",
            "https://github.com/o/r/pull/x",
            "https://github.com/o/pull/7",
            "https://gitlab.com/r/-/merge_requests/7",
            "https://gitlab.com/g/r/-/issues/7",
            "7",
        ] {
            assert_eq!(Address::parse(url), None, "{url}");
        }
    }
}
