//! plugin 相依的版本要求（cargo 的寫法）。主程式不直接依賴 `semver`，都經過這裡。

use semver::{Version, VersionReq};

/// 這個字串是不是合法的版本要求（`*`、`^1.2`、`>=0.3` 等）
#[must_use]
pub fn valid_requirement(requirement: &str) -> bool {
    VersionReq::parse(requirement).is_ok()
}

/// `version` 滿不滿足 `requirement`；要求寫不對、版本讀不懂都算不滿足，`*` 一律滿足
#[must_use]
pub fn satisfies(requirement: &str, version: &str) -> bool {
    let Ok(wanted) = VersionReq::parse(requirement) else {
        return false;
    };
    wanted == VersionReq::STAR || Version::parse(version).is_ok_and(|found| wanted.matches(&found))
}

#[cfg(test)]
mod tests {
    use super::{satisfies, valid_requirement};

    #[test]
    fn requirements_follow_cargo_rules() {
        assert!(satisfies("^1.2", "1.9.0") && !satisfies("^1.2", "2.0.0"));
        assert!(satisfies("*", "not a version"), "a star asks for nothing");
        assert!(!satisfies("^1", "garbage") && !satisfies("???", "1.0.0"));
        assert!(valid_requirement(">=0.3, <0.5") && !valid_requirement("one"));
    }
}
