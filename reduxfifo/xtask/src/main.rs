use std::path::{Path, PathBuf};

use anyhow::anyhow;
use clap::Parser as _;
use maven_utils::{Target, build_maven_zip, locate_systemcore_toolchain};

use crate::maven_utils::ReduxFIFOBuild;
#[cfg(all(target_os = "linux", not(target_arch = "aarch64")))]
use crate::maven_utils::locate_aarch64_toolchain;

pub mod firmware_utils;
pub mod maven_utils;
pub mod wasm_utils;

const GROUP_ID: &str = "com.reduxrobotics.frc";
const ARTIFACT_ID: &str = "ReduxLib-fifo";

#[derive(clap::Parser)]
#[command(version, about, long_about = None)]
struct Cli {
    #[arg(num_args = 1..)]
    targets: Vec<Compileable>,
    #[arg(
        long = "skip-configurator",
        help = "Skip (re)building configurator WASM"
    )]
    skip_configurator: bool,
    #[arg(
        long = "skip-firmware",
        help = "Skip fetching bundled firmware for configurator-server"
    )]
    skip_firmware: bool,
    #[arg(
        long = "workspace-root",
        help = "ReduxFIFO workspace root",
        default_value = "."
    )]
    workspace_root: PathBuf,
    #[arg(
        last = true,
        num_args = 1..,
        help = "args to pass through to Cargo"
    )]
    cargo_flags: Vec<String>,
}

impl Cli {
    fn into_build(self) -> anyhow::Result<ReduxFIFOBuild> {
        let workspace_root = self.workspace_root.to_path_buf();
        let cargo_flags = self.cargo_flags;
        let skip_configurator = self.skip_configurator;
        let skip_firmware = self.skip_firmware;
        let manifest = cargo_toml::Manifest::from_path(workspace_root.join("Cargo.toml"))?;
        let version = manifest
            .workspace
            .as_ref()
            .ok_or(anyhow!("ReduxFIFO Cargo.toml isn't a workspace"))?
            .package
            .as_ref()
            .ok_or(anyhow!("ReduxFIFO Cargo.toml lacks top-level package"))?
            .version
            .clone()
            .ok_or(anyhow!(
                "ReduxFIFO Cargo.toml is not in 'year-semver' format"
            ))?;
        let year = version.major;
        let target_dir = workspace_root.join("target");

        Ok(ReduxFIFOBuild {
            workspace_root,
            target_dir,
            manifest,
            version,
            year,
            cargo_flags,
            skip_configurator,
            skip_firmware,
            targets: self.targets,
        })
    }
}

#[derive(clap::ValueEnum, Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Compileable {
    #[value(name = "configurator")]
    Configurator,
    #[value(name = "configurator-server")]
    ConfiguratorServer,
    #[value(name = "fetch-firmware")]
    FetchFirmware,
    #[value(name = "linuxsystemcore")]
    LinuxSystemCore,
    #[value(name = "linuxx86-64")]
    LinuxX86_64,
    #[value(name = "linuxarm64")]
    LinuxArm64,
    #[value(name = "windowsx86-64")]
    WindowsX86_64,
    #[value(name = "windowsarm64")]
    WindowsArm64,
    #[value(name = "osxuniversal")]
    OsxUniversal,
    #[value(name = "headers")]
    Headers,
    #[value(name = "desktop")]
    Desktop,
    #[default]
    #[value(name = "auto")]
    Auto,
}

fn main() -> anyhow::Result<()> {
    let ci = Cli::try_parse()?.into_build()?;
    for target in &ci.targets {
        match target {
            Compileable::Configurator => wasm_utils::build_configurator(&ci)?,
            Compileable::ConfiguratorServer => wasm_utils::build_configurator_server(&ci)?,
            Compileable::FetchFirmware => {
                firmware_utils::fetch_firmware_bundle(&ci)?;
            }
            Compileable::LinuxX86_64 => build_maven(&ci, Target::LinuxX86_64)?,
            Compileable::LinuxArm64 => build_maven(&ci, Target::LinuxArm64)?,
            Compileable::LinuxSystemCore => build_maven(&ci, Target::LinuxSystemCore)?,
            Compileable::WindowsX86_64 => build_maven(&ci, Target::WindowsX86_64)?,
            Compileable::WindowsArm64 => build_maven(&ci, Target::WindowsArm64)?,
            Compileable::OsxUniversal => build_maven(&ci, Target::OsxUniversal)?,
            Compileable::Headers => {
                build_maven_zip(&ci, Path::new("include"), GROUP_ID, ARTIFACT_ID, "headers")?;
            }
            Compileable::Desktop => {
                build_maven_desktop(&ci)?;
            }
            Compileable::Auto => {
                // always build headers
                build_maven_zip(&ci, Path::new("include"), GROUP_ID, ARTIFACT_ID, "headers")?;
                // always build systemcore if possible
                if locate_systemcore_toolchain(ci.year).is_ok() {
                    build_maven(&ci, Target::LinuxSystemCore)?;
                }

                // build platform-dependent targets
                build_maven_desktop(&ci)?;

                // build extra targets if applicable
                #[cfg(all(target_os = "linux", not(target_arch = "aarch64")))]
                if locate_aarch64_toolchain(ci.year).is_ok() {
                    build_maven(&ci, Target::LinuxArm64)?;
                }

                #[cfg(all(target_os = "windows", not(target_arch = "aarch64")))]
                build_maven(&ci, Target::WindowsArm64)?
            }
        }
    }
    Ok(())
}

fn build_maven_desktop(crate_info: &ReduxFIFOBuild) -> anyhow::Result<()> {
    build_maven(&crate_info, Target::host())
}

fn build_maven(crate_info: &ReduxFIFOBuild, target: Target) -> anyhow::Result<()> {
    wasm_utils::build_configurator(crate_info)?;
    maven_utils::build_maven(crate_info, target, GROUP_ID, ARTIFACT_ID)?;
    maven_utils::build_maven_pom(crate_info, GROUP_ID, ARTIFACT_ID)?;
    maven_utils::build_maven_metadata(crate_info, GROUP_ID, ARTIFACT_ID)?;
    Ok(())
}
