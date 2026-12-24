//! 每個 worktree 的模擬器：列出、開機、安裝、啟動、開連結、截圖、關機。視窗與命令列都呼叫這裡。
//! 都要跑外部指令，視窗在背景執行緒叫。

use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use am_device::{Device, Platform, Toolbox, checked_app, checked_url, project};
use uuid::Uuid;

use crate::actions::{Context, approval, plugins};
use crate::model::device::Claim;
use am_core::locale::tr;
use am_core::lock::Held;
use am_core::problem::{Outcome, Problem};
use am_core::trf;

/// 開機最多等多久（`--timeout` 可以改）
pub const BOOT_LIMIT: Duration = Duration::from_secs(180);

#[derive(Debug, Clone)]
pub struct Listed {
    pub device: Device,
    /// 這個 worktree 的
    pub mine: bool,
    /// 本程式開的機
    pub started: bool,
    /// 正在用它的別的 worktree
    pub taken: Option<PathBuf>,
}

#[derive(Debug, Clone, Default)]
pub struct Survey {
    pub devices: Vec<Listed>,
    /// 列不出來的平台與原因
    pub problems: Vec<String>,
}

fn refused<T>(reason: impl Into<String>) -> Outcome<T> {
    Err(Problem::Refused(reason.into()))
}

/// 在用的平台
pub fn enabled(context: &Context) -> Vec<Platform> {
    Platform::ALL.into_iter().filter(|one| context.enabled(one.plugin())).collect()
}

pub fn toolbox(context: &Context) -> Toolbox {
    Toolbox::find(&context.local.home)
}

/// 找工具要問 `xcrun`：視窗定時重看資料夾時用這個，找到的留一陣子
static FOUND: Mutex<Option<(Instant, Toolbox)>> = Mutex::new(None);
const REMEMBERED: Duration = Duration::from_secs(60);

pub fn cached_toolbox(context: &Context) -> Toolbox {
    let mut found = FOUND.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some((at, tools)) = found.as_ref()
        && at.elapsed() < REMEMBERED
    {
        return tools.clone();
    }
    let tools = toolbox(context);
    *found = Some((Instant::now(), tools.clone()));
    tools
}

/// 下次重新找（使用者剛裝好工具）
pub fn forget_toolbox() {
    *FOUND.lock().unwrap_or_else(PoisonError::into_inner) = None;
}

/// 這個資料夾看得出是哪些平台的專案、而且電腦有工具、extension 也在用：有任一個才有「裝置」分頁
pub fn usable(context: &Context, directory: &Path) -> Vec<Platform> {
    let mut found = project::platforms(directory);
    found.retain(|one| context.enabled(one.plugin()));
    if !found.is_empty() {
        let tools = cached_toolbox(context);
        found.retain(|one| tools.has(*one));
    }
    found
}

/// 用哪台是記在 worktree 上的：repo 裡是它的最上層，不然是資料夾自己
pub fn worktree(directory: &Path) -> Outcome<PathBuf> {
    let full = fs::canonicalize(directory).map_err(|error| Problem::io(tr("open"), directory, &error))?;
    Ok(am_git::toplevel(&full).unwrap_or(full))
}

/// 沒指定平台時看這裡要哪一個：worktree 已經在用的、專案看得出來的、只剩一個在用的
pub fn platform(context: &Context, directory: &Path, wanted: Option<Platform>) -> Outcome<Platform> {
    let enabled = enabled(context);
    // 兩個都移除時，照移除的說法拒絕
    let required = wanted.or_else(|| enabled.is_empty().then_some(Platform::Ios));
    if let Some(one) = required {
        plugins::require(context, one.plugin())?;
        return Ok(one);
    }
    let worktree = worktree(directory)?;
    let claims = context.devices.load()?;
    let claimed = enabled.iter().copied().filter(|one| claims.find(&worktree, one.name()).is_some()).collect();
    let mut detected = project::platforms(directory);
    detected.retain(|one| enabled.contains(one));
    for found in [claimed, detected, enabled] {
        if let [one] = Vec::as_slice(&found) {
            return Ok(*one);
        }
    }
    refused(tr("Say which one: --platform ios or --platform android"))
}

fn tools(context: &Context, platform: Platform) -> Outcome<Toolbox> {
    plugins::require(context, platform.plugin())?;
    let found = toolbox(context);
    if found.has(platform) { Ok(found) } else { refused(Toolbox::missing(platform)) }
}

fn boot_file(context: &Context, platform: Platform, id: &str, extension: &str) -> PathBuf {
    // 代號還沒檢查過時也只取安全的字，不會跑出這個資料夾
    let safe: String = id.chars().filter(|one| one.is_ascii_alphanumeric() || matches!(one, '-' | '_')).collect();
    context.local.state().join("devices").join(format!("{}-{safe}.{extension}", platform.name()))
}

/// 開機中的鎖；`None` 是別的行程正在開這台
fn boot_lock(context: &Context, platform: Platform, id: &str) -> Outcome<Option<Held>> {
    let path = boot_file(context, platform, id, "lock");
    let failed = |error| Problem::io(tr("lock"), &path, &error);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(failed)?;
    }
    let file = File::options().create(true).truncate(false).write(true).open(&path).map_err(failed)?;
    Held::acquire(file, 1).map_err(failed)
}

/// 看到關著的，之後再開就不算本程式開的
fn settle(context: &Context, platform: Platform, devices: &[Device]) -> Outcome {
    let claims = context.devices.load()?.claims;
    let mut off = Vec::new();
    for claim in claims.iter().filter(|one| one.platform == platform.name() && one.started) {
        let shut = devices.iter().any(|one| one.id == claim.device && !one.booted);
        if shut && boot_lock(context, platform, &claim.device)?.is_some() {
            off.push(claim.device.clone());
        }
    }
    if off.is_empty() {
        return Ok(());
    }
    context.devices.update(|all| {
        for device in &off {
            all.switched_off(platform.name(), device);
        }
        Ok(())
    })
}

/// `platforms` 的裝置；`directory` 有給時標出它用的那台
pub fn list(context: &Context, tools: &Toolbox, directory: Option<&Path>, platforms: &[Platform]) -> Outcome<Survey> {
    let worktree = directory.map(worktree).transpose()?.unwrap_or_default();
    let mut survey = Survey::default();
    for &platform in platforms {
        let devices = match tools.list(platform) {
            Ok(devices) => devices,
            Err(problem) => {
                survey.problems.push(format!("{}: {problem}", platform.label()));
                continue;
            }
        };
        settle(context, platform, &devices)?;
        let claims = context.devices.load()?;
        for device in devices {
            let claim = claims.find(&worktree, platform.name()).filter(|one| one.device == device.id);
            let other = claims.holder(&worktree, platform.name(), &device.id);
            let started = claims
                .claims
                .iter()
                .any(|one| one.platform == platform.name() && one.device == device.id && one.started);
            survey.devices.push(Listed {
                mine: claim.is_some(),
                started,
                taken: other.map(|one| one.worktree.clone()),
                device,
            });
        }
    }
    Ok(survey)
}

fn listed(tools: &Toolbox, platform: Platform) -> Outcome<Vec<Device>> {
    tools.list(platform).map_err(Problem::Fatal)
}

/// 開著的模擬器占掉的連接埠
fn busy_ports(devices: &[Device]) -> Vec<u16> {
    let serials = devices.iter().filter_map(|one| one.serial.as_deref());
    serials.filter_map(|one| one.strip_prefix("emulator-")?.parse().ok()).collect()
}

/// 讓 `directory` 的 worktree 有一台開著的裝置：`id` 指定哪台，不給是原本那台或一台沒人用的
pub fn boot(
    context: &Context,
    directory: &Path,
    platform: Platform,
    id: Option<&str>,
    limit: Duration,
) -> Outcome<Device> {
    let tools = tools(context, platform)?;
    let worktree = worktree(directory)?;
    let devices = listed(&tools, platform)?;
    settle(context, platform, &devices)?;
    let available: Vec<(&str, bool)> = devices.iter().map(|one| (one.id.as_str(), one.booted)).collect();
    let mut claim = Claim::default();
    let mut port = None;
    context.devices.update(|all| {
        claim = all.claim(&worktree, platform.name(), &available, id).map_err(Problem::Refused)?;
        let off = available.iter().any(|(one, booted)| *one == claim.device && !booted);
        if off && platform == Platform::Android {
            port = all.reserve_port(&worktree, platform.name(), &busy_ports(&devices));
        }
        Ok(())
    })?;
    let starting = || Problem::Refused(tr("It is still starting; try again in a moment").to_owned());
    let held = boot_lock(context, platform, &claim.device)?.ok_or_else(starting)?;
    // 拿到鎖之後再看一次：剛剛可能有人開好了
    let mut device = listed(&tools, platform)?
        .into_iter()
        .find(|one| one.id == claim.device)
        .ok_or_else(|| Problem::Refused(trf!("No device “{id}”; see them with `device list`", id = claim.device)))?;
    if device.booted {
        return Ok(device);
    }
    let log = boot_file(context, platform, &device.id, "log");
    let booted = match port {
        // 沒有連接埠就認不出開起來的是哪一台，等下去只會逾時
        None if platform == Platform::Android => Err(tr("no free port for the emulator").to_owned()),
        port => tools.boot(&device, port.unwrap_or_default(), &log, limit),
    };
    drop(held);
    if let Err(problem) = booted {
        context.devices.update(|all| {
            all.switched_off(platform.name(), &claim.device);
            Ok(())
        })?;
        return Err(Problem::Fatal(trf!("Could not start {name}: {problem}", name = device.name, problem)));
    }
    device.booted = true;
    device.serial = (platform == Platform::Android).then(|| format!("emulator-{}", port.unwrap_or_default()));
    Ok(device)
}

/// 指定了代號、沒指定平台時：哪一家列出這台
pub fn platform_listing(context: &Context, id: &str) -> Option<Platform> {
    let tools = toolbox(context);
    let lists = |platform: &Platform| tools.list(*platform).is_ok_and(|all| all.iter().any(|one| one.id == id));
    enabled(context).into_iter().find(lists)
}

/// 這個 worktree 開著的那台
fn bound(context: &Context, directory: &Path, platform: Platform) -> Outcome<(Toolbox, Device)> {
    let tools = tools(context, platform)?;
    let worktree = worktree(directory)?;
    let claims = context.devices.load()?;
    let none = tr("This worktree has no running device; run `device boot` first");
    let Some(claim) = claims.find(&worktree, platform.name()) else {
        return refused(none);
    };
    let found = listed(&tools, platform)?.into_iter().find(|one| one.id == claim.device && one.booted);
    found.map_or_else(|| refused(none), |device| Ok((tools, device)))
}

pub fn install(context: &Context, directory: &Path, platform: Platform, app: &Path) -> Outcome<Device> {
    let (tools, device) = bound(context, directory, platform)?;
    tools.install(&device, app).map_err(Problem::Fatal)?;
    Ok(device)
}

pub fn launch(context: &Context, directory: &Path, platform: Platform, app: &str) -> Outcome<Device> {
    let app = checked_app(app).map_err(Problem::Refused)?;
    let (tools, device) = bound(context, directory, platform)?;
    tools.launch(&device, app).map_err(Problem::Fatal)?;
    Ok(device)
}

/// 截圖存在本程式的 cache，回傳檔案位置。只截這個 worktree 開著的那台，不會開機；
/// 位置不能指定：背景的 agent 不必問就能跑它
pub fn screenshot(context: &Context, directory: &Path, platform: Platform) -> Outcome<PathBuf> {
    let (tools, device) = bound(context, directory, platform)?;
    let folder = context.local.cache().join("screenshots");
    fs::create_dir_all(&folder).map_err(|error| Problem::io(tr("create"), &folder, &error))?;
    let name: String = Uuid::new_v4().simple().to_string().chars().take(8).collect();
    let file = folder.join(format!("{}-{name}.png", platform.name()));
    tools.screenshot(&device, &file).map_err(Problem::Fatal)?;
    Ok(file)
}

/// 只把開著的那台的視窗叫到前面：不開機，也不當成哪個 worktree 的
pub fn show(context: &Context, platform: Platform, id: &str) -> Outcome<Device> {
    let tools = tools(context, platform)?;
    let found = listed(&tools, platform)?.into_iter().find(|one| one.id == id);
    let device = found.ok_or_else(|| Problem::Refused(trf!("No device “{id}”; see them with `device list`", id)))?;
    if !device.booted {
        return refused(tr("The emulator is not running"));
    }
    tools.show(&device).map_err(Problem::Fatal)?;
    Ok(device)
}

/// 叫出模擬器的視窗（沒開機先開）；`target` 是要打開的網址
pub fn open(context: &Context, directory: &Path, platform: Platform, target: Option<&str>) -> Outcome<Device> {
    let url = target.map(|one| checked_url(one).map_err(Problem::Refused)).transpose()?;
    let device = boot(context, directory, platform, None, BOOT_LIMIT)?;
    let tools = tools(context, platform)?;
    if let Some(url) = url {
        tools.open_url(&device, url).map_err(Problem::Fatal)?;
    }
    tools.show(&device).map_err(Problem::Fatal)?;
    Ok(device)
}

/// 核可卡片的分類是哪個平台的
pub fn card_platform(kind: &str) -> Option<Platform> {
    kind.strip_prefix("acceptance:").and_then(Platform::named)
}

/// 驗收卡片的「在裝置上打開」：在提出它的 worktree 的裝置上開卡片寫的 App 或網址
pub fn open_card(context: &Context, id: &str) -> Outcome<Device> {
    let item = approval::get(context, id)?;
    let Some(platform) = card_platform(&item.kind) else {
        return refused(tr("Only iOS and Android acceptance cards can be opened on a device"));
    };
    let target = item.content.target.as_str();
    // App 代號沒有冒號，網址一定有
    if target.is_empty() || target.contains(':') {
        return open(context, &item.directory, platform, Some(target).filter(|one| !one.is_empty()));
    }
    let device = boot(context, &item.directory, platform, None, BOOT_LIMIT)?;
    let tools = tools(context, platform)?;
    tools.launch(&device, target).map_err(Problem::Fatal)?;
    tools.show(&device).map_err(Problem::Fatal)?;
    Ok(device)
}

/// 只關本程式開的
pub fn shutdown(context: &Context, directory: &Path, platform: Platform) -> Outcome<String> {
    plugins::require(context, platform.plugin())?;
    let worktree = worktree(directory)?;
    let claims = context.devices.load()?;
    let Some(claim) = claims.find(&worktree, platform.name()).cloned() else {
        return refused(trf!("This worktree has no {platform} device", platform = platform.label()));
    };
    let theirs = trf!("{device} was not started by this app, so it is left running", device = claim.device);
    if !claim.started {
        return refused(theirs);
    }
    let tools = tools(context, platform)?;
    let devices = listed(&tools, platform)?;
    settle(context, platform, &devices)?;
    let Some(device) = devices.iter().find(|one| one.id == claim.device && one.booted) else {
        return Ok(tr("It is already shut down").to_owned());
    };
    tools.shutdown(device).map_err(Problem::Fatal)?;
    context.devices.update(|all| {
        all.switched_off(platform.name(), &claim.device);
        Ok(())
    })?;
    Ok(trf!("Shut down {name}", name = device.name))
}
