//! 哪個 worktree 用哪台模擬器、是不是本程式開的，存在 `devices.json`（XDG state）。
//! 一個 worktree 每個平台一台，一台只給一個 worktree：兩個版本的同一個 App 裝在同一台會互相蓋掉。

use std::ops::RangeInclusive;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use am_core::file;
use am_core::locale::tr;
use am_core::problem::Outcome;
use am_core::trf;

/// 檔案格式版本（docs/formats.md）
const VERSION: u32 = 1;
/// Android 模擬器的主控台連接埠：偶數，adb 只找得到這一段
const PORTS: RangeInclusive<u16> = 5554..=5682;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Claim {
    pub worktree: PathBuf,
    /// `ios`、`android`
    pub platform: String,
    /// iOS 的 UDID、Android 的 AVD 名稱
    pub device: String,
    /// 本程式開的機；只有這種才會由本程式關。看到它關著就清掉
    pub started: bool,
    /// 本程式開 Android 模擬器時給它的連接埠
    #[serde(skip_serializing_if = "Option::is_none")]
    pub port: Option<u16>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Devices {
    pub version: u32,
    pub claims: Vec<Claim>,
}

impl Devices {
    pub fn find(&self, worktree: &Path, platform: &str) -> Option<&Claim> {
        self.claims.iter().find(|one| one.platform == platform && one.worktree == worktree)
    }

    /// 正在用這台的別的 worktree；資料夾已經不在的不算
    pub fn holder(&self, worktree: &Path, platform: &str, device: &str) -> Option<&Claim> {
        let others = self.claims.iter().filter(|one| one.worktree != worktree);
        others.filter(|one| one.platform == platform && one.device == device).find(|one| one.worktree.exists())
    }

    /// 替 `worktree` 選一台並記下。`available` 是（代號、開著沒有），照偏好排；`wanted` 是指定的那台。
    /// 沒指定時：原本那台，不然第一台沒人用又關著的（不動使用者正開著的），再不然第一台沒人用的。
    ///
    /// 回傳的 `started` 在這台關著（接下來由本程式開）或本來就是本程式開的時是 true；關著的 Android 另外分一個連接埠
    pub fn claim(
        &mut self,
        worktree: &Path,
        platform: &str,
        available: &[(&str, bool)],
        wanted: Option<&str>,
    ) -> Result<Claim, String> {
        let mine = self.find(worktree, platform).cloned();
        let listed = |id: &str| available.iter().find(|(one, _)| *one == id).copied();
        let free = |id: &str| self.holder(worktree, platform, id).is_none();
        let chosen = match wanted {
            Some(id) => listed(id).ok_or_else(|| trf!("No device “{id}”; see them with `device list`", id))?,
            None => mine
                .as_ref()
                .and_then(|one| listed(&one.device))
                .or_else(|| available.iter().find(|(id, booted)| !booted && free(id)).copied())
                .or_else(|| available.iter().find(|(id, _)| free(id)).copied())
                .ok_or_else(|| {
                    if available.is_empty() {
                        tr("There is no simulator to use; create one in Xcode or Android Studio first").to_owned()
                    } else {
                        tr("Every device is used by another worktree; create one more, or shut one down there")
                            .to_owned()
                    }
                })?,
        };
        let (device, booted) = chosen;
        if let Some(other) = self.holder(worktree, platform, device) {
            return Err(trf!("That device is used by {worktree}", worktree = other.worktree.display()));
        }
        if let Some(old) = mine.filter(|old| old.device != device && old.started)
            && listed(&old.device).is_some_and(|(_, running)| running)
        {
            return Err(trf!("This worktree’s device {id} is still running; shut it down first", id = old.device));
        }
        // 原本的 worktree 不在了的紀錄一起接手
        let ours = self.claims.iter().find(|one| one.platform == platform && one.device == device && one.started);
        let port = ours.and_then(|one| one.port).filter(|_| booted);
        let claim = Claim {
            worktree: worktree.to_path_buf(),
            platform: platform.to_owned(),
            device: device.to_owned(),
            started: !booted || ours.is_some(),
            port,
        };
        self.claims.retain(|one| one.platform != platform || (one.worktree != worktree && one.device != device));
        self.claims.push(claim.clone());
        Ok(claim)
    }

    /// 給 `worktree` 剛分到的 Android 模擬器一個沒人用的連接埠
    pub fn reserve_port(&mut self, worktree: &Path, platform: &str, busy: &[u16]) -> Option<u16> {
        let taken = |port: &u16| busy.contains(port) || self.claims.iter().any(|one| one.port == Some(*port));
        let port = PORTS.step_by(2).find(|port| !taken(port))?;
        let claim = self.claims.iter_mut().find(|one| one.platform == platform && one.worktree == worktree)?;
        claim.port = Some(port);
        Some(port)
    }

    /// 這台關著了（或開不起來）：之後再開就不算本程式開的
    pub fn switched_off(&mut self, platform: &str, device: &str) {
        for claim in self.claims.iter_mut().filter(|one| one.platform == platform && one.device == device) {
            claim.started = false;
            claim.port = None;
        }
    }
}

#[derive(Debug, Clone)]
pub struct DeviceFile {
    path: PathBuf,
    lock: PathBuf,
}

impl DeviceFile {
    pub const fn new(path: PathBuf, lock: PathBuf) -> Self {
        Self { path, lock }
    }

    pub fn load(&self) -> Outcome<Devices> {
        file::load(&self.path)
    }

    pub fn update(&self, change: impl FnOnce(&mut Devices) -> Outcome) -> Outcome {
        file::update(&self.path, &self.lock, |all: &mut Devices| {
            all.version = VERSION;
            change(all)
        })
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;

    use super::Devices;

    const OFF: [(&str, bool); 3] = [("mine", true), ("one", false), ("two", false)];

    #[test]
    fn each_worktree_gets_its_own_and_the_users_running_one_is_left_alone() {
        let root = tempfile::tempdir().unwrap();
        let (first, second) = (root.path().join("a"), root.path().join("b"));
        fs::create_dir_all(&first).unwrap();
        fs::create_dir_all(&second).unwrap();
        let mut all = Devices::default();
        let one = all.claim(&first, "ios", &OFF, None).unwrap();
        assert_eq!((one.device.as_str(), one.started), ("one", true));
        assert_eq!(all.claim(&second, "ios", &OFF, None).unwrap().device, "two");
        assert!(all.claim(&second, "ios", &OFF, Some("one")).unwrap_err().contains("is used by"));
        // 使用者自己開的：可以用，但不算本程式開的
        let theirs = all.claim(&first, "ios", &OFF, Some("mine")).unwrap();
        assert!(!theirs.started);
        // 別的平台互不相干
        assert_eq!(all.claim(&first, "android", &OFF, None).unwrap().device, "one");
    }

    #[test]
    fn what_was_started_here_stays_ours_until_it_is_seen_off() {
        let mut all = Devices::default();
        let worktree = Path::new("/gone");
        all.claim(worktree, "android", &[("one", false)], None).unwrap();
        assert_eq!(all.reserve_port(worktree, "android", &[5554]), Some(5556));
        // 開著之後再要一次仍然是我們的
        let again = all.claim(worktree, "android", &[("one", true)], None).unwrap();
        assert_eq!((again.started, again.port), (true, Some(5556)));
        // worktree 不在了：別人接手時也接手「是我們開的」
        let next = all.claim(Path::new("/next"), "android", &[("one", true)], None).unwrap();
        assert!(next.started && all.claims.len() == 1);
        all.switched_off("android", "one");
        assert!(!all.claim(Path::new("/next"), "android", &[("one", true)], None).unwrap().started);
        assert!(all.claim(worktree, "android", &[], None).unwrap_err().contains("no simulator"));
    }
}
