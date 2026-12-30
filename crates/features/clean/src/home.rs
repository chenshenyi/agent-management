//! 用戶資料夾底下，開發工具放快取的地方。
//!
//! 只列快取那一層，不列工具的根目錄：`CARGO_HOME` 裡還有裝好的程式與登入資料。
//! 位置會被環境變數換掉的照變數；找到的一定要真的在家目錄裡面，變數指到別處（外接磁碟、測試時別人的家目錄）的不列。

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use crate::{Candidate, Origin, real};

const CACHE_HOME: &str = "XDG_CACHE_HOME";

/// 從哪裡算起
enum Base {
    /// 環境變數指的資料夾，沒設時是家目錄底下的這個位置
    Tool(&'static str, &'static str),
    /// 家目錄底下
    Home(&'static str),
    /// `XDG_CACHE_HOME`（沒設是 `~/.cache`）底下
    Cache(&'static str),
}

use Base::{Cache, Home, Tool};
use Origin::{Built, Doubtful, Fetched};

const CARGO: Base = Tool("CARGO_HOME", ".cargo");
const GRADLE: Base = Tool("GRADLE_USER_HOME", ".gradle");
const NPM: Base = Tool("npm_config_cache", ".npm");
const XCODE: Base = Home("Library/Developer/Xcode");

/// 從哪裡算起、底下哪一層（空的是它自己）、清掉之後會怎樣
const PLACES: [(Base, &str, Origin); 50] = [
    (CARGO, "registry/cache", Fetched("Cargo")),
    (CARGO, "registry/src", Fetched("Cargo")),
    (CARGO, "git/db", Fetched("Cargo")),
    (CARGO, "git/checkouts", Fetched("Cargo")),
    (Tool("RUSTUP_HOME", ".rustup"), "downloads", Fetched("rustup")),
    (Tool("SCCACHE_DIR", "Library/Caches/Mozilla.sccache"), "", Built("cargo build")),
    (NPM, "_cacache", Fetched("npm")),
    (NPM, "_npx", Fetched("npx")),
    (Tool("YARN_CACHE_FOLDER", "Library/Caches/Yarn"), "", Fetched("Yarn")),
    (Home(".yarn/berry/cache"), "", Fetched("Yarn")),
    (Home("Library/pnpm/store"), "", Fetched("pnpm")),
    (Home("Library/Caches/pnpm"), "", Fetched("pnpm")),
    (Tool("BUN_INSTALL_CACHE_DIR", ".bun/install/cache"), "", Fetched("Bun")),
    (Tool("DENO_DIR", "Library/Caches/deno"), "", Fetched("Deno")),
    (Home("Library/Caches/typescript"), "", Fetched("TypeScript")),
    (Home("Library/Caches/node-gyp"), "", Fetched("node-gyp")),
    (Home("Library/Caches/electron"), "", Fetched("Electron")),
    (Home("Library/Caches/ms-playwright"), "", Fetched("Playwright")),
    (Home("Library/Caches/Cypress"), "", Fetched("Cypress")),
    (Cache("puppeteer"), "", Fetched("Puppeteer")),
    (Tool("PIP_CACHE_DIR", "Library/Caches/pip"), "", Fetched("pip")),
    (Tool("UV_CACHE_DIR", ".cache/uv"), "", Fetched("uv")),
    (Cache("uv"), "", Fetched("uv")),
    // 同一層的 `virtualenvs` 是環境，不是快取
    (Home("Library/Caches/pypoetry"), "cache", Fetched("Poetry")),
    (Home("Library/Caches/pypoetry"), "artifacts", Fetched("Poetry")),
    (Cache("pre-commit"), "", Fetched("pre-commit")),
    (Tool("GOMODCACHE", "go/pkg/mod"), "", Fetched("Go")),
    (Tool("GOCACHE", "Library/Caches/go-build"), "", Built("go build")),
    (Home("Library/Caches/golangci-lint"), "", Built("golangci-lint run")),
    (GRADLE, "caches", Fetched("Gradle")),
    (GRADLE, "wrapper/dists", Fetched("Gradle")),
    // `mvn install` 放進去的沒有別的地方可以下載
    (Home(".m2/repository"), "", Doubtful("Maven")),
    (Home("Library/Caches/Coursier"), "", Fetched("Coursier")),
    (Home(".ivy2/cache"), "", Fetched("Ivy")),
    (Tool("HOMEBREW_CACHE", "Library/Caches/Homebrew"), "", Fetched("Homebrew")),
    (Home("Library/Caches/CocoaPods"), "", Fetched("CocoaPods")),
    (Home("Library/Caches/org.swift.swiftpm"), "", Fetched("SwiftPM")),
    (Home("Library/Caches/org.carthage.CarthageKit"), "", Fetched("Carthage")),
    (XCODE, "DerivedData", Built("xcodebuild")),
    (XCODE, "UserData/Previews", Built("Xcode")),
    (XCODE, "iOS DeviceSupport", Fetched("Xcode")),
    (Home("Library/Developer/CoreSimulator/Caches"), "", Built("Xcode")),
    (Tool("COMPOSER_CACHE_DIR", "Library/Caches/composer"), "", Fetched("Composer")),
    (Home(".bundle/cache"), "", Fetched("Bundler")),
    (Tool("PUB_CACHE", ".pub-cache"), "hosted", Fetched("Dart")),
    (Tool("TF_PLUGIN_CACHE_DIR", ".terraform.d/plugin-cache"), "", Fetched("Terraform")),
    (Tool("CCACHE_DIR", "Library/Caches/ccache"), "", Built("ccache")),
    // 本機歷史（沒 commit 也找得回來的舊版本）放在這裡面
    (Home("Library/Caches/JetBrains"), "", Doubtful("JetBrains")),
    // 模型很大，有的下架了或要重新申請
    (Tool("HF_HOME", ".cache/huggingface"), "hub", Doubtful("Hugging Face")),
    (Cache("huggingface"), "hub", Doubtful("Hugging Face")),
];

/// 會換掉位置的環境變數；其他的不讀
#[must_use]
pub fn variables() -> Vec<&'static str> {
    let of = |base: &Base| if let Tool(name, _) = base { Some(*name) } else { None };
    let mut names: Vec<_> = PLACES.iter().filter_map(|(base, ..)| of(base)).chain([CACHE_HOME]).collect();
    names.sort_unstable();
    names.dedup();
    names
}

/// 變數寫的位置；沒設、不是完整路徑的不算
fn given(variables: &BTreeMap<String, String>, name: &str) -> Option<PathBuf> {
    variables.get(name).map(PathBuf::from).filter(|path| path.is_absolute())
}

/// 存在、不是符號連結，而且真的在家目錄裡面（不是家目錄本身）
fn inside(home: &Path, path: &Path) -> bool {
    let real_home = fs::canonicalize(home);
    let found = fs::canonicalize(path);
    real(path) && found.is_ok_and(|one| real_home.is_ok_and(|top| one != top && one.starts_with(top)))
}

/// `home` 底下找得到的快取：認得的，加上放快取的資料夾裡不認得的。`own` 是本程式自己的資料夾名稱，不列
#[must_use]
pub fn find(home: &Path, variables: &BTreeMap<String, String>, own: &str) -> Vec<Candidate> {
    let cache = given(variables, CACHE_HOME).unwrap_or_else(|| home.join(".cache"));
    let mut found: Vec<Candidate> = Vec::new();
    for (base, under, origin) in &PLACES {
        let mut path = match base {
            Tool(name, usual) => given(variables, name).unwrap_or_else(|| home.join(usual)),
            Home(usual) => home.join(usual),
            Cache(name) => cache.join(name),
        };
        if !under.is_empty() {
            path.push(under);
        }
        if path.is_dir() && inside(home, &path) && found.iter().all(|one| one.path != path) {
            found.push(Candidate { path, origin: *origin, clones: true });
        }
    }
    let others = others(home, &cache, own, &found);
    found.extend(others);
    found
}

/// 放快取的資料夾裡其他的；不知道是誰的，裡面有 git repo 時不敢說是下載來的。裡面有認得的就不再列整個
fn others(home: &Path, cache: &Path, own: &str, known: &[Candidate]) -> Vec<Candidate> {
    // 有人把它指到放別的東西的地方（例如 `~/Library`）：名稱看不出是快取就不猜
    let named = cache.file_name().is_some_and(|name| name.to_string_lossy().to_lowercase().contains("cache"));
    if !named || !inside(home, cache) {
        return Vec::new();
    }
    let listed = fs::read_dir(cache).into_iter().flatten().flatten();
    let mut found: Vec<_> = listed
        .filter(|one| one.file_name() != own)
        .map(|one| one.path())
        .filter(|path| path.is_dir() && inside(home, path) && known.iter().all(|one| !one.path.starts_with(path)))
        .map(|path| Candidate { path, origin: Origin::Cache, clones: false })
        .collect();
    found.sort_by(|one, other| one.path.cmp(&other.path));
    found
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::fs;
    use std::os::unix::fs::symlink;
    use std::path::Path;

    use super::{find, variables};
    use crate::Origin;

    fn make(root: &Path, folders: &[&str]) {
        for folder in folders {
            fs::create_dir_all(root.join(folder)).unwrap();
        }
    }

    fn set(pairs: &[(&str, &Path)]) -> BTreeMap<String, String> {
        pairs.iter().map(|(name, path)| ((*name).to_owned(), path.to_str().unwrap().to_owned())).collect()
    }

    #[test]
    fn known_caches_are_found_where_the_variables_say() {
        let root = tempfile::tempdir().unwrap();
        let home = root.path().join("me");
        make(&home, &[".npm/_cacache", ".cargo/registry/cache", "tools/cargo/registry/src", "tools/cargo/bin"]);
        make(&home, &[".cache/uv", ".cache/huggingface/hub", ".cache/other", ".cache/mine"]);
        fs::write(home.join(".cache/file"), "x").unwrap();
        let shown = |variables: &BTreeMap<String, String>| -> Vec<_> {
            let found = find(&home, variables, "mine");
            found.iter().map(|one| one.path.strip_prefix(&home).unwrap().to_str().unwrap().to_owned()).collect()
        };
        let usual = [".cargo/registry/cache", ".npm/_cacache", ".cache/uv", ".cache/huggingface/hub", ".cache/other"];
        assert_eq!(shown(&BTreeMap::new()), usual);
        let moved = shown(&set(&[("CARGO_HOME", &home.join("tools/cargo"))]));
        assert_eq!(moved[0], "tools/cargo/registry/src");
        assert!(!moved.iter().any(|one| one.starts_with(".cargo") || one.ends_with("bin")), "{moved:?}");
        let origins: Vec<_> = find(&home, &BTreeMap::new(), "mine").iter().map(|one| one.origin.safe()).collect();
        assert_eq!(origins, [true, true, true, false, false]);
        assert_eq!(find(&home, &BTreeMap::new(), "mine").last().unwrap().origin, Origin::Cache);
    }

    /// 測試與別的帳號的程式會繼承使用者真的變數：一定不能照著走到家目錄外面
    #[test]
    fn nothing_outside_the_home_folder_is_ever_listed() {
        let root = tempfile::tempdir().unwrap();
        let [home, outside] = ["me", "real"].map(|name| root.path().join(name));
        make(&home, &["empty", ".npm"]);
        make(&outside, &["registry/cache", "cache/uv", "_cacache"]);
        symlink(outside.join("_cacache"), home.join(".npm/_cacache")).unwrap();
        symlink(&outside, home.join(".cache")).unwrap();
        let none = |variables: &BTreeMap<String, String>| assert_eq!(find(&home, variables, "x"), []);
        none(&BTreeMap::new());
        none(&set(&[("CARGO_HOME", &outside), ("XDG_CACHE_HOME", &outside.join("cache"))]));
        none(&set(&[("UV_CACHE_DIR", &home), ("GOCACHE", &home.join("../real/registry"))]));
        none(&set(&[("GOCACHE", Path::new("empty"))]));
        // 指到不是放快取的資料夾：裡面的東西不猜
        none(&set(&[("XDG_CACHE_HOME", &home)]));
    }

    #[test]
    fn only_variables_that_move_a_cache_are_read() {
        let names = variables();
        assert!(names.contains(&"CARGO_HOME") && names.contains(&"XDG_CACHE_HOME"));
        assert!(names.iter().all(|one| !one.contains("TOKEN") && !one.contains("KEY")), "{names:?}");
    }
}
