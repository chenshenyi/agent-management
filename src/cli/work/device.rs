//! 模擬器的命令，跟右側欄「裝置」分頁同一組動作。

use std::env;
use std::path::{Path, PathBuf};
use std::time::Duration;

use am_device::{Device, Platform};
use clap::{Args, Subcommand, ValueEnum};
use serde_json::{Value, json};

use crate::actions::Context;
use crate::actions::plugins;
use crate::actions::worktree::device::{self, BOOT_LIMIT, Listed};
use crate::cli::output::Output;
use am_core::locale::tr;
use am_core::problem::{Outcome, Problem};
use am_core::trf;

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum Which {
    Ios,
    Android,
}

impl Which {
    pub const fn platform(self) -> Platform {
        match self {
            Self::Ios => Platform::Ios,
            Self::Android => Platform::Android,
        }
    }
}

#[derive(Debug, Args)]
pub struct Where {
    /// Guessed from the folder and the device this worktree uses when omitted
    #[arg(long, value_enum)]
    pub platform: Option<Which>,
    /// The current folder when omitted
    #[arg(long)]
    dir: Option<PathBuf>,
}

#[derive(Debug, Subcommand)]
pub enum Devices {
    /// List the iOS simulators and Android emulators, and which worktree uses each
    List(Where),
    /// Start a device for this worktree and wait until it is ready; without an id, the one it used before or a free one
    Boot {
        /// Id from `list`
        id: Option<String>,
        /// How many seconds to wait at most
        #[arg(long)]
        timeout: Option<u64>,
        #[command(flatten)]
        place: Where,
    },
    /// Install an app (`.app` for iOS, `.apk` for Android) on the device of this worktree
    Install {
        app: PathBuf,
        #[command(flatten)]
        place: Where,
    },
    /// Start an installed app (bundle id or package name)
    Launch {
        app: String,
        #[command(flatten)]
        place: Where,
    },
    /// Show the simulator's own window (starting it if needed), and open a link on it
    Open {
        url: Option<String>,
        /// Open what an acceptance card asks to test, on the device of the worktree that proposed it
        #[arg(long, conflicts_with_all = ["url", "platform", "dir"])]
        card: Option<String>,
        /// Only bring the window of this running device to the front, without taking it for this worktree
        #[arg(long, value_name = "ID", conflicts_with_all = ["url", "card", "dir"])]
        only: Option<String>,
        #[command(flatten)]
        place: Where,
    },
    /// Save a screenshot of the running device of this worktree and print where it is
    Screenshot(Where),
    /// Shut down the device of this worktree, only if this app started it
    Shutdown(Where),
}

impl Devices {
    /// 要用到的 plugin；沒指定平台時兩個都行，由動作自己挑在用的
    pub fn owner(&self) -> Option<&'static str> {
        match self {
            // 讀的是核可卡片
            Self::Open { card: Some(_), .. } => Some("approval"),
            Self::List(place)
            | Self::Boot { place, .. }
            | Self::Install { place, .. }
            | Self::Launch { place, .. }
            | Self::Open { place, .. }
            | Self::Screenshot(place)
            | Self::Shutdown(place) => place.platform.map(|one| one.platform().plugin()),
        }
    }
}

fn directory(dir: Option<&Path>) -> Outcome<PathBuf> {
    dir.map_or_else(
        || {
            env::current_dir()
                .map_err(|error| Problem::Fatal(trf!("Could not read the current folder: {error}", error)))
        },
        |one| Ok(one.to_path_buf()),
    )
}

/// 資料夾與平台
fn resolve(context: &Context, place: &Where, hint: Option<Platform>) -> Outcome<(PathBuf, Platform)> {
    let folder = directory(place.dir.as_deref())?;
    let wanted = place.platform.map(Which::platform).or(hint);
    let platform = device::platform(context, &folder, wanted)?;
    Ok((folder, platform))
}

fn value(one: &Device) -> Value {
    json!({
        "platform": one.platform.name(),
        "id": one.id,
        "name": one.name,
        "system": one.system,
        "booted": one.booted,
    })
}

fn heading(one: &Device) -> String {
    let state = if one.booted { tr("Running") } else { tr("Off") };
    format!("{}  {}  {}  {}  {state}", one.platform.name(), one.id, one.name, one.system)
}

fn emit(output: Output, one: &Device) {
    output.emit(&value(one), &[heading(one)]);
}

fn listed(one: &Listed) -> (Value, String) {
    let mut all = value(&one.device);
    if let Some(fields) = all.as_object_mut() {
        fields.insert("mine".to_owned(), one.mine.into());
        fields.insert("started".to_owned(), one.started.into());
        fields.insert("worktree".to_owned(), one.taken.as_ref().map(|path| path.display().to_string()).into());
    }
    let mut line = heading(&one.device);
    if one.mine {
        line = format!("{line}  {}", tr("This worktree"));
    } else if let Some(other) = &one.taken {
        line = format!("{line}  {}", other.display());
    }
    (all, line)
}

fn list(context: &Context, output: Output, place: &Where) -> Outcome {
    let folder = directory(place.dir.as_deref())?;
    let platforms = place.platform.map_or_else(|| device::enabled(context), |one| vec![one.platform()]);
    // 兩個都移除時，照移除的說法拒絕
    let required = if platforms.is_empty() { Platform::ALL.to_vec() } else { platforms.clone() };
    required.iter().try_for_each(|one| plugins::require(context, one.plugin()))?;
    let survey = device::list(context, &device::toolbox(context), Some(&folder), &platforms)?;
    let (devices, mut lines): (Vec<Value>, Vec<String>) = survey.devices.iter().map(listed).unzip();
    lines.extend(survey.problems.iter().cloned());
    output.emit(&json!({ "devices": devices, "problems": survey.problems }), &lines);
    Ok(())
}

pub fn run(context: &Context, output: Output, action: Devices) -> Outcome {
    match action {
        Devices::List(place) => list(context, output, &place)?,
        Devices::Boot { id, timeout, place } => {
            let listing = id.as_deref().filter(|_| place.platform.is_none());
            let hint = listing.and_then(|wanted| device::platform_listing(context, wanted));
            let (folder, platform) = resolve(context, &place, hint)?;
            let limit = timeout.map_or(BOOT_LIMIT, Duration::from_secs);
            emit(output, &device::boot(context, &folder, platform, id.as_deref(), limit)?);
        }
        Devices::Install { app, place } => {
            let hint = app.extension().and_then(|one| match one.to_str()? {
                "app" => Some(Platform::Ios),
                "apk" => Some(Platform::Android),
                _ => None,
            });
            let (folder, platform) = resolve(context, &place, hint)?;
            emit(output, &device::install(context, &folder, platform, &app)?);
        }
        Devices::Launch { app, place } => {
            let (folder, platform) = resolve(context, &place, None)?;
            emit(output, &device::launch(context, &folder, platform, &app)?);
        }
        Devices::Open { card: Some(card), .. } => emit(output, &device::open_card(context, &card)?),
        Devices::Open { only: Some(id), place, .. } => {
            let known = place.platform.map(Which::platform).or_else(|| device::platform_listing(context, &id));
            let (_, platform) = resolve(context, &place, known)?;
            emit(output, &device::show(context, platform, &id)?);
        }
        Devices::Open { url, card: None, only: None, place } => {
            let (folder, platform) = resolve(context, &place, None)?;
            emit(output, &device::open(context, &folder, platform, url.as_deref())?);
        }
        Devices::Screenshot(place) => {
            let (folder, platform) = resolve(context, &place, None)?;
            let file = device::screenshot(context, &folder, platform)?;
            output.emit(&json!({ "path": file }), &[file.display().to_string()]);
        }
        Devices::Shutdown(place) => {
            let (folder, platform) = resolve(context, &place, None)?;
            let message = device::shutdown(context, &folder, platform)?;
            output.emit(&json!({ "message": message }), &[message]);
        }
    }
    Ok(())
}
