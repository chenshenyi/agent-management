//! iOS 模擬器：`xcrun simctl`。

use std::path::Path;
use std::process::Command;
use std::time::Duration;

use am_core::locale::tr;
use am_core::paths;
use serde_json::Value;

use super::run::{self, QUICK, SLOW};
use super::{Device, Platform};

const RUNTIME: &str = "com.apple.CoreSimulator.SimRuntime.iOS-";

pub fn has_simctl(xcrun: &Path) -> bool {
    let mut command = paths::command(xcrun);
    command.args(["--find", "simctl"]);
    run::bytes(command, QUICK).is_ok()
}

fn simctl(xcrun: &Path) -> Command {
    let mut command = paths::command(xcrun);
    command.arg("simctl");
    command
}

/// `simctl list devices available --json` 裡的 iOS 裝置：新系統在前，同一版 iPhone 在前
fn parse(text: &str) -> Result<Vec<Device>, String> {
    let unreadable = || tr("Could not read the output").to_owned();
    let found: Value = serde_json::from_str(text).map_err(|_error| unreadable())?;
    let runtimes = found.get("devices").and_then(Value::as_object).ok_or_else(unreadable)?;
    let mut devices = Vec::new();
    for (runtime, listed) in runtimes {
        let Some(version) = runtime.strip_prefix(RUNTIME) else {
            continue;
        };
        let version = version.replace('-', ".");
        let order: Vec<u32> = version.split('.').map(|part| part.parse().unwrap_or_default()).collect();
        for one in listed.as_array().into_iter().flatten() {
            let field = |key: &str| one.get(key).and_then(Value::as_str).unwrap_or_default().to_owned();
            let device = Device {
                platform: Platform::Ios,
                id: field("udid"),
                name: field("name"),
                system: format!("iOS {version}"),
                booted: field("state") != "Shutdown",
                serial: None,
            };
            devices.push((order.clone(), device));
        }
    }
    devices.sort_by(|(left_version, left), (right_version, right)| {
        let phone = |device: &Device| !device.name.starts_with("iPhone");
        right_version.cmp(left_version).then(phone(left).cmp(&phone(right))).then(left.name.cmp(&right.name))
    });
    Ok(devices.into_iter().map(|(_, device)| device).collect())
}

pub fn list(xcrun: &Path) -> Result<Vec<Device>, String> {
    let mut command = simctl(xcrun);
    command.args(["list", "devices", "available", "--json"]);
    parse(&run::text(command, QUICK)?)
}

fn done(xcrun: &Path, arguments: &[&str], limit: Duration) -> Result<(), String> {
    let mut command = simctl(xcrun);
    command.args(arguments);
    run::bytes(command, limit).map(drop)
}

pub fn boot(xcrun: &Path, udid: &str, limit: Duration) -> Result<(), String> {
    let booted = done(xcrun, &["boot", udid], limit).and_then(|()| done(xcrun, &["bootstatus", udid, "-b"], limit));
    if booted.is_err() {
        drop(shutdown(xcrun, udid));
    }
    booted
}

pub fn shutdown(xcrun: &Path, udid: &str) -> Result<(), String> {
    done(xcrun, &["shutdown", udid], QUICK)
}

pub fn install(xcrun: &Path, udid: &str, app: &Path) -> Result<(), String> {
    let mut command = simctl(xcrun);
    command.args(["install", udid]).arg(app);
    run::bytes(command, SLOW).map(drop)
}

pub fn launch(xcrun: &Path, udid: &str, app: &str) -> Result<(), String> {
    done(xcrun, &["launch", udid, app], QUICK)
}

pub fn open_url(xcrun: &Path, udid: &str, url: &str) -> Result<(), String> {
    done(xcrun, &["openurl", udid, url], QUICK)
}

pub fn screenshot(xcrun: &Path, udid: &str, file: &Path) -> Result<(), String> {
    let mut command = simctl(xcrun);
    command.args(["io", udid, "screenshot"]).arg(file);
    run::bytes(command, QUICK).map(drop)
}

pub fn show(udid: &str) -> Result<(), String> {
    let mut command = paths::command("open");
    command.args(["-a", "Simulator", "--args", "-CurrentDeviceUDID", udid]);
    run::bytes(command, QUICK).map(drop)
}

#[cfg(test)]
mod tests {
    use super::parse;

    #[test]
    fn only_ios_devices_are_listed_newest_iphone_first() {
        let found = parse(
            r#"{"devices":{
                "com.apple.CoreSimulator.SimRuntime.iOS-9-3":[{"udid":"A","name":"iPhone 6","state":"Shutdown"}],
                "com.apple.CoreSimulator.SimRuntime.iOS-18-2":[{"udid":"B","name":"iPad","state":"Shutdown"},
                    {"udid":"C","name":"iPhone 16","state":"Booted"}],
                "com.apple.CoreSimulator.SimRuntime.watchOS-11-0":[{"udid":"D","name":"Watch","state":"Shutdown"}]}}"#,
        )
        .unwrap();
        let seen: Vec<_> = found.iter().map(|one| (one.id.as_str(), one.system.as_str(), one.booted)).collect();
        assert_eq!(seen, [("C", "iOS 18.2", true), ("B", "iOS 18.2", false), ("A", "iOS 9.3", false)]);
        assert!(parse("xcrun: error").is_err());
    }
}
