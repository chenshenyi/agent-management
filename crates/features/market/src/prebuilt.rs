//! 市集 extension 的預建執行檔：`plugin.json` 列出每個架構的網址、大小與雜湊，下載後核對過才用。
//! 雜湊跟著使用者確認的那個 commit；它只保證拿到的是清單上的那個檔案，不保證那是從同一份原始碼建的。

use std::collections::BTreeMap;
use std::env::consts::ARCH;
use std::fs;
use std::path::Path;
use std::process::{Command, Stdio};

use am_core::locale::tr;
use am_core::paths;
use am_core::problem::{Outcome, Problem};
use am_core::trf;
use serde::{Deserialize, Serialize};

use crate::external::MANIFEST_FILE;

/// 清單能列的架構
pub const TARGETS: [&str; 2] = ["aarch64-apple-darwin", "x86_64-apple-darwin"];
/// 一個執行檔最大多少
const BYTES: u64 = 64 * 1024 * 1024;
/// 下載最久幾秒
const SECONDS: &str = "300";

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
pub struct Artifacts {
    /// 是哪一版原始碼建的：跟 `plugin.json` 的 `version` 不同就是還沒建好，不用
    pub version: String,
    /// 架構 → 檔案
    pub targets: BTreeMap<String, Artifact>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct Artifact {
    pub url: String,
    /// 64 個十六進位字（小寫）
    pub sha256: String,
    pub size: u64,
}

impl Artifacts {
    /// # Errors
    ///
    /// 不認得的架構、不是 https、雜湊或大小不合格。
    pub fn check(&self) -> Result<(), String> {
        let bad = |target: &String, one: &Artifact| {
            let hex = |letter: char| letter.is_ascii_digit() || ('a'..='f').contains(&letter);
            let digest = one.sha256.len() == 64 && one.sha256.chars().all(hex);
            let address = one.url.starts_with("https://") && !one.url.contains(char::is_whitespace);
            !TARGETS.contains(&target.as_str()) || !address || !digest || one.size == 0 || one.size > BYTES
        };
        match self.targets.iter().find(|(target, one)| bad(target, one)) {
            Some((target, _)) => Err(trf!("Invalid entry in artifacts: {target}", target)),
            None => Ok(()),
        }
    }

    /// 這台電腦、這一版可以用的檔案；沒有就從原始碼建置
    #[must_use]
    pub fn pick(&self, version: &str) -> Option<&Artifact> {
        let target = format!("{ARCH}-apple-darwin");
        self.targets.get(&target).filter(|_| self.version == version)
    }
}

fn output(mut command: Command) -> Option<String> {
    let done = command.stdin(Stdio::null()).output().ok()?;
    done.status.success().then(|| String::from_utf8_lossy(&done.stdout).into_owned())
}

/// 下載到 `destination` 並核對。失敗不留下檔案
///
/// # Errors
///
/// 下載失敗，或大小、雜湊跟清單不符。
pub fn download(artifact: &Artifact, destination: &Path) -> Outcome {
    let mut curl = paths::command("curl");
    // `-q` 要在最前面：不讀使用者的 .curlrc。轉址之後也只能是 https
    curl.args(["-q", "--fail", "--silent", "--show-error", "--location", "--proto", "=https"])
        .args(["--proto-redir", "=https", "--max-time", SECONDS, "--max-filesize"])
        .arg(artifact.size.to_string())
        .arg("--output")
        .arg(destination)
        .args(["--", &artifact.url])
        .stdin(Stdio::null());
    let done =
        curl.output().map_err(|error| Problem::Fatal(trf!("{what}: could not run ({error})", what = "curl", error)))?;
    if !done.status.success() {
        drop(fs::remove_file(destination));
        let tail = String::from_utf8_lossy(&done.stderr);
        return Err(Problem::Fatal(trf!("{what} failed: {tail}", what = "curl", tail = tail.trim())));
    }
    verify(artifact, destination).inspect_err(|_| drop(fs::remove_file(destination)))
}

fn verify(artifact: &Artifact, file: &Path) -> Outcome {
    let size = fs::metadata(file).map_err(|error| Problem::io(tr("read"), file, &error))?.len();
    let mut shasum = paths::command("shasum");
    shasum.args(["-a", "256", "--"]).arg(file);
    let digest = output(shasum).unwrap_or_default();
    if size != artifact.size || digest.split_whitespace().next() != Some(artifact.sha256.as_str()) {
        return Err(Problem::Refused(trf!(
            "The downloaded file does not match the size or checksum in {manifest_file}; not installing it",
            manifest_file = MANIFEST_FILE
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::process::Command;

    use super::{Artifact, Artifacts, TARGETS, output, verify};

    fn artifact() -> Artifact {
        // 格式正確、不是任何檔案的雜湊
        let sha256 = "0".repeat(64);
        Artifact { url: "https://example.com/tool".to_owned(), sha256, size: 4 }
    }

    fn listed(target: &str, one: Artifact) -> Artifacts {
        Artifacts { version: "1".to_owned(), targets: [(target.to_owned(), one)].into() }
    }

    #[test]
    fn only_well_formed_entries_are_accepted() {
        assert_eq!(listed(TARGETS[0], artifact()).check(), Ok(()));
        let wrong = [
            listed("riscv64-linux", artifact()),
            listed(TARGETS[0], Artifact { url: "http://example.com/tool".to_owned(), ..artifact() }),
            listed(TARGETS[0], Artifact { url: "file:///tmp/tool".to_owned(), ..artifact() }),
            listed(TARGETS[0], Artifact { sha256: "abc".to_owned(), ..artifact() }),
            listed(TARGETS[0], Artifact { sha256: "A".repeat(64), ..artifact() }),
            listed(TARGETS[0], Artifact { size: 0, ..artifact() }),
            listed(TARGETS[0], Artifact { size: u64::MAX, ..artifact() }),
        ];
        for one in wrong {
            assert!(one.check().unwrap_err().contains("artifacts"), "{one:?}");
        }
    }

    #[test]
    fn a_file_for_another_version_or_machine_is_not_used() {
        let mut all = listed(TARGETS[0], artifact());
        all.targets.insert(TARGETS[1].to_owned(), artifact());
        assert!(all.pick("1").is_some());
        assert!(all.pick("2").is_none());
        all.targets.clear();
        assert!(all.pick("1").is_none());
    }

    #[test]
    fn size_and_checksum_both_have_to_match() {
        let directory = tempfile::tempdir().unwrap();
        let file = directory.path().join("tool");
        fs::write(&file, "tool").unwrap();
        let wrong = artifact();
        assert!(verify(&wrong, &file).is_err());
        let mut right = wrong;
        let mut shasum = Command::new("shasum");
        shasum.args(["-a", "256"]).arg(&file);
        right.sha256 = output(shasum).unwrap().split_whitespace().next().unwrap().to_owned();
        assert!(verify(&right, &file).is_ok());
        assert!(verify(&Artifact { size: 5, ..right }, &file).is_err());
    }
}
