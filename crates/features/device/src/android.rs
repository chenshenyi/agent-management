//! Android 模擬器：`adb` 與 SDK 的 `emulator`。只認模擬器，接上的實機不列。

use std::fs::{self, File};
use std::os::unix::process::CommandExt as _;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use am_core::locale::tr;
use am_core::paths;
use am_core::trf;

use super::run::{self, QUICK, SLOW};
use super::{Device, Platform, plain};

const STEP: Duration = Duration::from_millis(500);
/// 叫出模擬器的視窗：它是 `qemu-system-*` 這個行程，不是一般的 app
const FRONT: &str = r#"tell application "System Events" to set frontmost of (every process whose name starts with "qemu-system") to true"#;

fn adb(adb: &Path, serial: &str) -> Command {
    let mut command = paths::command(adb);
    command.args(["-s", serial]);
    command
}

/// `adb devices` 裡的模擬器序號
fn serials(text: &str) -> Vec<&str> {
    let first = text.lines().filter_map(|line| line.split_whitespace().next());
    first.filter(|one| one.starts_with("emulator-") && plain(one)).collect()
}

/// `emu avd name` 與 `-list-avds` 的輸出裡混著訊息；名稱沒有空白
fn names(text: &str) -> impl Iterator<Item = &str> {
    text.lines().map(str::trim).filter(|line| plain(line) && *line != "OK")
}

/// 正在跑的模擬器：（序號、AVD 名稱）
fn running(program: &Path) -> Result<Vec<(String, String)>, String> {
    let mut command = paths::command(program);
    command.arg("devices");
    let listed = run::text(command, QUICK)?;
    let mut found = Vec::new();
    for serial in serials(&listed) {
        // 剛好在關的問不到，略過
        if let Some(name) = name_of(program, serial) {
            found.push((serial.to_owned(), name));
        }
    }
    Ok(found)
}

pub fn list(program: &Path, emulator: Option<&Path>) -> Result<Vec<Device>, String> {
    let running = running(program)?;
    let mut known: Vec<String> = match emulator {
        Some(emulator) => {
            let mut command = paths::command(emulator);
            command.arg("-list-avds");
            names(&run::text(command, QUICK)?).map(str::to_owned).collect()
        }
        None => Vec::new(),
    };
    for (_, name) in &running {
        if !known.contains(name) {
            known.push(name.clone());
        }
    }
    let device = |id: String| {
        let serial = running.iter().find(|(_, name)| *name == id).map(|(serial, _)| serial.clone());
        Device {
            platform: Platform::Android,
            name: id.replace('_', " "),
            system: "Android".to_owned(),
            booted: serial.is_some(),
            serial,
            id,
        }
    };
    Ok(known.into_iter().map(device).collect())
}

/// 連同它開出來的 `qemu` 一起關
fn kill(child: &mut Child) {
    let mut command = Command::new("/bin/kill");
    command.args(["-s", "KILL", "--", &format!("-{}", child.id())]);
    drop(run::bytes(command, QUICK));
    drop(child.kill());
    drop(child.wait());
}

/// 那個序號上跑的 AVD
fn name_of(program: &Path, serial: &str) -> Option<String> {
    let mut command = adb(program, serial);
    command.args(["emu", "avd", "name"]);
    run::text(command, QUICK).ok().and_then(|text| names(&text).next().map(str::to_owned))
}

/// 開好了，而且這個序號上的就是剛開的那台（連接埠可能剛好被別台占走）
fn ready(program: &Path, serial: &str, name: &str) -> bool {
    let mut command = adb(program, serial);
    command.args(["shell", "getprop", "sys.boot_completed"]);
    run::text(command, QUICK).is_ok_and(|said| said.trim() == "1") && name_of(program, serial).as_deref() == Some(name)
}

pub fn boot(program: &Path, emulator: &Path, name: &str, port: u16, log: &Path, limit: Duration) -> Result<(), String> {
    let unwritable = |error| trf!("Could not write {file}: {error}", file = log.display(), error);
    let output = File::create(log).map_err(unwritable)?;
    let errors = output.try_clone().map_err(unwritable)?;
    let mut command = paths::command(emulator);
    command
        .args(["-avd", name, "-port", &port.to_string()])
        .stdin(Stdio::null())
        .stdout(output)
        .stderr(errors)
        // 要活得比這個行程久，停止 session 時也不跟著被關
        .process_group(0);
    let mut child =
        command.spawn().map_err(|error| trf!("Could not run {program}: {error}", program = "emulator", error))?;
    let serial = format!("emulator-{port}");
    let started = Instant::now();
    loop {
        if let Ok(Some(_)) = child.try_wait() {
            let said = run::tail(&String::from_utf8_lossy(&fs::read(log).unwrap_or_default()));
            kill(&mut child);
            return Err(trf!("The emulator stopped while starting: {said}", said));
        }
        if ready(program, &serial, name) {
            // 之後它結束時收掉，不留下殭屍行程
            drop(thread::spawn(move || drop(child.wait())));
            return Ok(());
        }
        if started.elapsed() >= limit {
            kill(&mut child);
            return Err(trf!("The emulator was not ready in {seconds} seconds", seconds = limit.as_secs()));
        }
        thread::sleep(STEP);
    }
}

pub fn shutdown(program: &Path, serial: &str) -> Result<(), String> {
    let mut command = adb(program, serial);
    command.args(["emu", "kill"]);
    run::bytes(command, QUICK).map(drop)
}

/// 有些失敗結束碼還是 0，要看它說什麼
fn checked(command: Command, limit: Duration, marks: &[&str]) -> Result<(), String> {
    let said = run::text(command, limit)?;
    if marks.iter().any(|mark| said.contains(mark)) {
        return Err(format!("adb: {}", run::tail(&said)));
    }
    Ok(())
}

pub fn install(program: &Path, serial: &str, apk: &Path) -> Result<(), String> {
    let mut command = adb(program, serial);
    command.args(["install", "-r"]).arg(apk);
    checked(command, SLOW, &["Failure ["])
}

/// `adb shell` 把參數接起來交給裝置上的 shell 執行，每個值都要加引號
fn quoted(text: &str) -> String {
    format!("'{}'", text.replace('\'', r"'\''"))
}

pub fn launch(program: &Path, serial: &str, app: &str) -> Result<(), String> {
    let mut command = adb(program, serial);
    command.args(["shell", "monkey", "-p", &quoted(app), "-c", "android.intent.category.LAUNCHER", "1"]);
    checked(command, QUICK, &["No activities found", "Error:"])
}

pub fn open_url(program: &Path, serial: &str, url: &str) -> Result<(), String> {
    let mut command = adb(program, serial);
    command.args(["shell", "am", "start", "-a", "android.intent.action.VIEW", "-d", &quoted(url)]);
    checked(command, QUICK, &["Error:"])
}

pub fn screenshot(program: &Path, serial: &str) -> Result<Vec<u8>, String> {
    let mut command = adb(program, serial);
    command.args(["exec-out", "screencap", "-p"]);
    run::bytes(command, QUICK)
}

pub fn show() -> Result<(), String> {
    let mut command = paths::command("osascript");
    command.args(["-e", FRONT]);
    run::bytes(command, QUICK).map(drop).map_err(|error| {
        format!("{} ({error})", tr("Could not bring the emulator window forward; switch to it from the Dock"))
    })
}

#[cfg(test)]
mod tests {
    use super::{names, quoted, serials};

    #[test]
    fn only_emulators_and_clean_names_are_read() {
        let listed = "List of devices attached\nemulator-5554\tdevice\n0A1B2C\tdevice\nemulator-5556\toffline\n\n";
        assert_eq!(serials(listed), ["emulator-5554", "emulator-5556"]);
        assert_eq!(names("INFO    | Storing crashdata\nPixel_7\r\nOK\n").collect::<Vec<_>>(), ["Pixel_7"]);
        assert_eq!(quoted("a'b&c"), r"'a'\''b&c'");
    }
}
