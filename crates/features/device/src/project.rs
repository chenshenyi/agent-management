//! 資料夾看不看得出是 iOS 或 Android 專案。只看它自己與 `ios/`、`android/`（React Native、Flutter）。

use std::fs;
use std::path::Path;

use super::Platform;

fn says(file: &Path, word: &str) -> bool {
    fs::read_to_string(file).is_ok_and(|text| text.contains(word))
}

fn ios(directory: &Path) -> bool {
    let entries = fs::read_dir(directory).into_iter().flatten().filter_map(Result::ok);
    let project = entries
        .map(|one| one.path())
        .any(|path| path.extension().is_some_and(|extension| extension == "xcodeproj" || extension == "xcworkspace"));
    project || says(&directory.join("Package.swift"), ".iOS(")
}

fn android(directory: &Path) -> bool {
    // 單純的 Java 專案也有 Gradle 檔，要提到 Android 的 plugin 或有 manifest
    let manifest = ["app/src/main/AndroidManifest.xml", "src/main/AndroidManifest.xml"];
    let gradle = [
        "settings.gradle",
        "settings.gradle.kts",
        "build.gradle",
        "build.gradle.kts",
        "app/build.gradle",
        "app/build.gradle.kts",
        "gradle/libs.versions.toml",
    ];
    manifest.iter().any(|one| directory.join(one).is_file())
        || gradle.iter().any(|one| says(&directory.join(one), "com.android"))
}

/// 這個資料夾是哪些平台的專案
#[must_use]
pub fn platforms(directory: &Path) -> Vec<Platform> {
    Platform::ALL
        .into_iter()
        .filter(|platform| {
            let (found, inner): (fn(&Path) -> bool, _) = match platform {
                Platform::Ios => (ios, "ios"),
                Platform::Android => (android, "android"),
            };
            found(directory) || found(&directory.join(inner))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::{Platform, platforms};

    #[test]
    fn projects_are_told_apart() {
        let cases: [(&str, &str, &[Platform]); 6] = [
            ("App.xcodeproj/project.pbxproj", "", &[Platform::Ios]),
            ("ios/App.xcworkspace/contents.xcworkspacedata", "", &[Platform::Ios]),
            ("Package.swift", "platforms: [.macOS(.v14)]", &[]),
            ("android/app/src/main/AndroidManifest.xml", "", &[Platform::Android]),
            ("build.gradle", "id 'com.android.application'", &[Platform::Android]),
            ("build.gradle", "id 'java'", &[]),
        ];
        for (file, content, expected) in cases {
            let root = tempfile::tempdir().unwrap();
            let path = root.path().join(file);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, content).unwrap();
            assert_eq!(platforms(root.path()), expected, "{file} {content}");
        }
    }
}
