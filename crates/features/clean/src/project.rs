//! 專案裡被 git 忽略的東西是什麼。名稱對了還不夠，旁邊（或裡面）要有那個工具的檔案才算認得：
//! `build`、`dist` 這種名稱誰都可能拿去放自己的東西。

use std::fs::{self, File};
use std::io::Read as _;
use std::path::{Path, PathBuf};

use crate::{Candidate, Origin, real};

/// 一種產物
struct Kind {
    names: &'static [&'static str],
    /// 旁邊要有其中一個；`*.x` 是副檔名
    beside: &'static [&'static str],
    /// 怎麼再產生
    command: &'static str,
    /// 裡面是下載的套件，可能帶著自己的 git repo
    clones: bool,
}

const fn kind(names: &'static [&'static str], beside: &'static [&'static str], command: &'static str) -> Kind {
    Kind { names, beside, command, clones: false }
}

const fn packages(names: &'static [&'static str], beside: &'static [&'static str], command: &'static str) -> Kind {
    Kind { names, beside, command, clones: true }
}

const PYTHON: &[&str] = &["pyproject.toml", "setup.py", "setup.cfg", "requirements.txt", "Pipfile"];
const GRADLE: &[&str] = &["build.gradle", "build.gradle.kts", "settings.gradle", "settings.gradle.kts"];
/// Python 的快取跟著原始碼，每一層都有
const ANYWHERE: &[&str] = &[];

/// 從上面開始第一個對得上的
const KINDS: [Kind; 31] = [
    kind(&["target"], &["Cargo.toml"], "cargo build"),
    kind(&["target"], &["pom.xml"], "mvn package"),
    kind(&["target"], &["build.sbt", "build.properties", "plugins.sbt"], "sbt compile"),
    packages(&["node_modules"], &["package.json"], "npm install"),
    kind(
        &[
            ".next",
            ".nuxt",
            ".output",
            ".svelte-kit",
            ".astro",
            ".docusaurus",
            ".angular",
            ".turbo",
            ".parcel-cache",
            ".vite",
            "storybook-static",
        ],
        &["package.json"],
        "npm run build",
    ),
    kind(&["dist", "build", "out"], &["package.json"], "npm run build"),
    kind(&["coverage", ".nyc_output"], &["package.json"], "npm test"),
    kind(&["__pycache__"], ANYWHERE, "python"),
    kind(&[".pytest_cache"], ANYWHERE, "pytest"),
    kind(&[".mypy_cache"], ANYWHERE, "mypy"),
    kind(&[".ruff_cache"], ANYWHERE, "ruff"),
    packages(&[".tox"], &["tox.ini", "pyproject.toml", "setup.cfg"], "tox"),
    packages(&[".nox"], &["noxfile.py"], "nox"),
    kind(&["build", "dist"], PYTHON, "python -m build"),
    kind(&["build", ".gradle"], GRADLE, "gradle build"),
    packages(&[".build"], &["Package.swift"], "swift build"),
    packages(&["Pods"], &["Podfile"], "pod install"),
    packages(&["Carthage"], &["Cartfile"], "carthage bootstrap"),
    kind(&["DerivedData"], &["*.xcodeproj", "*.xcworkspace"], "xcodebuild"),
    kind(&["_build", ".elixir_ls"], &["mix.exs"], "mix compile"),
    packages(&["deps"], &["mix.exs"], "mix deps.get"),
    packages(&[".stack-work"], &["stack.yaml", "package.yaml", "*.cabal"], "stack build"),
    packages(&["dist-newstyle"], &["*.cabal", "cabal.project"], "cabal build"),
    kind(&["zig-cache", ".zig-cache", "zig-out"], &["build.zig"], "zig build"),
    kind(&[".dart_tool", "build"], &["pubspec.yaml"], "flutter build"),
    packages(&["vendor"], &["composer.lock"], "composer install"),
    kind(&["bin", "obj"], &["*.csproj", "*.fsproj", "*.vbproj"], "dotnet build"),
    kind(&[".godot"], &["project.godot"], "godot"),
    kind(&["Library", "Temp", "Obj"], &["ProjectSettings"], "unity"),
    packages(&[".lake"], &["lakefile.lean", "lakefile.toml"], "lake build"),
    kind(&["_site", ".jekyll-cache"], &["_config.yml"], "jekyll build"),
];

/// 快取自己做的記號（<https://bford.info/cachedir/>）
const TAG: &str = "CACHEDIR.TAG";
const SIGNATURE: &[u8; 43] = b"Signature: 8a477f597d28d172789f06886806bc55";

fn beside(folder: &Path, marker: &str) -> bool {
    let Some(extension) = marker.strip_prefix("*.") else {
        return folder.join(marker).exists();
    };
    let ends = |path: PathBuf| path.extension().is_some_and(|one| one == extension);
    fs::read_dir(folder).into_iter().flatten().flatten().any(|one| ends(one.path()))
}

fn tagged(folder: &Path) -> bool {
    let mut start = [0_u8; SIGNATURE.len()];
    let tag = folder.join(TAG);
    real(&tag) && File::open(tag).and_then(|mut file| file.read_exact(&mut start)).is_ok() && start == *SIGNATURE
}

/// 被忽略的 `path` 是什麼；`None` 是不能碰的（符號連結、不見了）
#[must_use]
pub fn classify(path: &Path) -> Option<Candidate> {
    if !real(path) {
        return None;
    }
    let found = |origin, clones| Some(Candidate { path: path.to_path_buf(), origin, clones });
    let (Some(folder), Some(name)) = (path.parent(), path.file_name()) else {
        return None;
    };
    if !path.is_dir() {
        return found(Origin::Unknown, false);
    }
    let fits = |one: &&Kind| {
        one.names.iter().any(|known| name == *known)
            && (one.beside.is_empty() || one.beside.iter().any(|marker| beside(folder, marker)))
    };
    if let Some(one) = KINDS.iter().find(fits) {
        return found(Origin::Built(one.command), one.clones);
    }
    // 名稱隨使用者取，看裡面有沒有工具自己寫的檔案
    if path.join("pyvenv.cfg").is_file() {
        // 沒有寫要裝什麼的，刪掉就不知道裝過什麼；有的工具照樣放快取的記號，所以在這裡就決定
        let listed = PYTHON.iter().any(|marker| beside(folder, marker));
        return found(if listed { Origin::Built("python -m venv") } else { Origin::Unknown }, true);
    }
    // 有 `CMakeLists.txt` 的是原始碼：直接在裡面建置，不是另外的建置資料夾
    if path.join("CMakeCache.txt").is_file() && !path.join("CMakeLists.txt").exists() {
        return found(Origin::Built("cmake"), true);
    }
    found(if tagged(path) { Origin::Tagged } else { Origin::Unknown }, false)
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::os::unix::fs::symlink;

    use super::{SIGNATURE, classify};
    use crate::Origin;

    #[test]
    fn a_name_needs_the_file_of_its_tool_beside_it() {
        let root = tempfile::tempdir().unwrap();
        let at = |name: &str| root.path().join(name);
        for folder in ["rust/target", "java/target", "bare/target", "app/node_modules", "app/build", "bare/build"] {
            fs::create_dir_all(at(folder)).unwrap();
        }
        for file in ["rust/Cargo.toml", "java/pom.xml", "app/package.json", "app/.env"] {
            fs::write(at(file), "").unwrap();
        }
        let origin = |name: &str| classify(&at(name)).unwrap().origin;
        assert_eq!(origin("rust/target"), Origin::Built("cargo build"));
        assert_eq!(origin("java/target"), Origin::Built("mvn package"));
        assert_eq!(origin("app/node_modules"), Origin::Built("npm install"));
        assert_eq!(origin("app/build"), Origin::Built("npm run build"));
        for unknown in ["bare/target", "bare/build", "app/.env"] {
            assert_eq!(origin(unknown), Origin::Unknown, "{unknown}");
        }

        // `obj` 旁邊的專案檔名稱隨使用者取
        fs::create_dir_all(at("net/obj")).unwrap();
        assert_eq!(origin("net/obj"), Origin::Unknown);
        fs::write(at("net/Shop.csproj"), "").unwrap();
        assert_eq!(origin("net/obj"), Origin::Built("dotnet build"));
    }

    #[test]
    fn what_tools_write_inside_is_evidence_and_links_are_left_alone() {
        let root = tempfile::tempdir().unwrap();
        let at = |name: &str| root.path().join(name);
        for folder in ["env", "out", "tagged", "fake"] {
            fs::create_dir_all(at(folder)).unwrap();
        }
        let origin = |name: &str| classify(&at(name)).unwrap().origin;
        // 沒有寫要裝什麼的虛擬環境，標了快取也一樣
        fs::write(at("env/pyvenv.cfg"), "").unwrap();
        fs::write(at("env/CACHEDIR.TAG"), SIGNATURE).unwrap();
        assert_eq!(origin("env"), Origin::Unknown);
        fs::write(at("requirements.txt"), "").unwrap();
        assert_eq!(origin("env"), Origin::Built("python -m venv"));
        fs::write(at("out/CMakeCache.txt"), "").unwrap();
        assert_eq!(origin("out"), Origin::Built("cmake"));
        fs::write(at("out/CMakeLists.txt"), "").unwrap();
        assert_eq!(origin("out"), Origin::Unknown);
        fs::write(at("tagged/CACHEDIR.TAG"), [&SIGNATURE[..], b"\n# made by x"].concat()).unwrap();
        fs::write(at("fake/CACHEDIR.TAG"), "Signature: something else that is long enough to be read").unwrap();
        assert_eq!((origin("tagged"), origin("fake")), (Origin::Tagged, Origin::Unknown));

        symlink(at("tagged"), at("link")).unwrap();
        assert_eq!(classify(&at("link")), None);
        assert_eq!(classify(&at("missing")), None);
    }
}
