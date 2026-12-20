use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context as _, bail};
use flate2::Compression;
use flate2::write::GzEncoder;
use tar::{Builder, EntryType, Header};
use walkdir::WalkDir;

use crate::firmware_utils;
use crate::maven_utils::{self, ReduxFIFOBuild, Target, locate_systemcore_toolchain};

const CONFIGURATOR_PACKAGE: &str = "reduxlib-configurator";

pub fn build_configurator(crate_info: &ReduxFIFOBuild) -> anyhow::Result<()> {
    if crate_info.skip_configurator {
        eprintln!("Skipping configurator build...");
        return Ok(());
    }

    let configurator_path = crate_info.workspace_root.join("configurator");
    eprintln!("Building configurator WASM");
    maven_utils::cargo_build(
        &configurator_path,
        "wasm32-unknown-unknown",
        None,
        core::iter::empty::<String>(),
    )?;

    let wasm_file =
        configurator_path.join("target/wasm32-unknown-unknown/release/configurator.wasm");
    let out_dir = crate_info.workspace_root.join("canandmiddleware/src/wasm");

    eprintln!("Running wasm-bindgen");
    let status = Command::new("wasm-bindgen")
        .args([
            "--target",
            "web",
            "--out-dir",
            out_dir.to_str().unwrap(),
            "--no-typescript",
            wasm_file.to_str().unwrap(),
        ])
        .status()?;
    anyhow::ensure!(status.success(), "wasm-bindgen failed!");

    Ok(())
}

pub fn build_configurator_server(crate_info: &ReduxFIFOBuild) -> anyhow::Result<()> {
    build_configurator(crate_info)?;

    if crate_info.skip_firmware {
        eprintln!("Skipping firmware bundle fetch...");
    } else {
        firmware_utils::fetch_firmware_bundle(crate_info)?;
    }

    let toolchain = locate_systemcore_toolchain(crate_info.year)?;
    let triple = Target::LinuxSystemCore.info().triple;
    maven_utils::cargo_build(
        crate_info.workspace_root.as_path(),
        triple,
        Some(&toolchain),
        ["-p", CONFIGURATOR_PACKAGE],
    )?;

    eprintln!("Building configurator IPK");
    let ipk = build_configurator_ipk(crate_info, triple)?;
    eprintln!("Built {}", ipk.display());
    Ok(())
}

/// Packages the compiled configurator server as an installable IPK.
///
/// The gzipped tar archives are assembled in memory; the outer `ar` archive is
/// streamed to a temporary file next to the destination and renamed into place.
fn build_configurator_ipk(crate_info: &ReduxFIFOBuild, triple: &str) -> anyhow::Result<PathBuf> {
    let package_dir = crate_info.workspace_root.join(CONFIGURATOR_PACKAGE);
    let bin = crate_info
        .target_dir
        .join(triple)
        .join("release")
        .join(CONFIGURATOR_PACKAGE);
    anyhow::ensure!(
        bin.is_file(),
        "configurator binary not found at {}",
        bin.display()
    );

    let control = write_control_archive(crate_info, &package_dir)?;
    let data = write_data_archive(&package_dir, &bin)?;

    let out_dir = crate_info.target_dir.join("ipk");
    std::fs::create_dir_all(&out_dir).with_context(|| format!("creating {}", out_dir.display()))?;
    let out = out_dir.join(format!("{CONFIGURATOR_PACKAGE}_{}.ipk", crate_info.version));
    write_ipk(&out, &control, &data)?;
    Ok(out)
}

fn write_ipk(path: &Path, control: &[u8], data: &[u8]) -> anyhow::Result<()> {
    let tmp = path.with_extension("ipk.tmp");
    let result: anyhow::Result<()> = (|| {
        let file = File::create(&tmp).with_context(|| format!("creating {}", tmp.display()))?;
        let mut ar = ar::Builder::new(file);
        append_ar_entry(&mut ar, "control.tar.gz", control)?;
        append_ar_entry(&mut ar, "data.tar.gz", data)?;
        drop(ar.into_inner()?);

        // std::fs::rename does not replace an existing file on Windows.
        if path.exists() {
            std::fs::remove_file(path).with_context(|| format!("replacing {}", path.display()))?;
        }
        std::fs::rename(&tmp, path)
            .with_context(|| format!("moving {} to {}", tmp.display(), path.display()))?;
        Ok(())
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

fn append_ar_entry<W: Write>(ar: &mut ar::Builder<W>, name: &str, data: &[u8]) -> io::Result<()> {
    eprintln!("Adding {name} -> ar");
    let mut header = ar::Header::new(name.as_bytes().to_vec(), data.len() as u64);
    header.set_mode(0o644);
    header.set_mtime(0);
    header.set_uid(0);
    header.set_gid(0);
    ar.append(&header, data)
}

fn write_control_archive(
    crate_info: &ReduxFIFOBuild,
    package_dir: &Path,
) -> anyhow::Result<Vec<u8>> {
    let control = std::fs::read_to_string(package_dir.join("control/control"))?
        .replace("@VERSION@", &crate_info.version.to_string());

    let mut tar = Tarchive::new(Vec::new());
    tar.append_dir(".")?;
    tar.append_data("./control", control.as_bytes(), 0o644)?;
    for script in ["postinst", "prerm", "postrm"] {
        tar.append_file(
            &format!("./{script}"),
            &package_dir.join("control").join(script),
            0o755,
        )?;
    }
    Ok(tar.finish()?)
}

fn write_data_archive(package_dir: &Path, bin: &Path) -> anyhow::Result<Vec<u8>> {
    let data_dir = package_dir.join("data");
    let mut dirs = BTreeSet::new();
    dirs.insert(String::new());
    let mut files: BTreeMap<String, (PathBuf, u32)> = BTreeMap::new();

    for entry in WalkDir::new(&data_dir).sort_by_file_name() {
        let entry = entry?;
        let path = entry.path();
        if path == data_dir {
            continue;
        }

        let relative = path.strip_prefix(&data_dir)?;
        let relative = relative
            .to_str()
            .with_context(|| format!("non-UTF-8 path in package data: {}", relative.display()))?
            .replace('\\', "/");

        if entry.file_type().is_dir() {
            dirs.insert(relative);
        } else if entry.file_type().is_file() {
            files.insert(relative, (path.to_path_buf(), 0o644));
        } else {
            bail!("unsupported file type in package data: {}", path.display());
        }
    }

    // The compiled binary is not part of the source data tree.
    dirs.insert("usr".to_string());
    dirs.insert("usr/local".to_string());
    dirs.insert("usr/local/bin".to_string());
    files.insert(
        "usr/local/bin/reduxlib-configurator".to_string(),
        (bin.to_path_buf(), 0o755),
    );

    let mut tar = Tarchive::new(Vec::new());
    for dir in &dirs {
        if dir.is_empty() {
            tar.append_dir(".")?;
        } else {
            tar.append_dir(&format!("./{dir}/"))?;
        }
    }
    for (name, (path, mode)) in &files {
        tar.append_file(&format!("./{name}"), path, *mode)?;
    }
    Ok(tar.finish()?)
}

struct Tarchive<W: Write>(Builder<GzEncoder<W>>);
impl<W: Write> Tarchive<W> {
    fn new(writer: W) -> Self {
        Self(Builder::new(GzEncoder::new(writer, Compression::best())))
    }

    fn append_dir(&mut self, name: &str) -> std::io::Result<()> {
        eprintln!("Adding directory {name}");
        self.0.append_data(
            &mut tar_header(EntryType::Directory, 0o755, 0),
            name,
            std::io::empty(),
        )
    }

    fn append_data(&mut self, name: &str, data: &[u8], mode: u32) -> std::io::Result<()> {
        eprintln!("Adding <{} bytes> -> {name}", data.len());
        self.0.append_data(
            &mut tar_header(EntryType::Regular, mode, data.len() as u64),
            name,
            data,
        )?;
        Ok(())
    }

    fn append_file(&mut self, name: &str, path: &Path, mode: u32) -> anyhow::Result<()> {
        let mut file = File::open(path).with_context(|| format!("reading {}", path.display()))?;
        let len = file.metadata()?.len();
        eprintln!("Adding file {} -> {name}", path.display());
        self.0.append_data(
            &mut tar_header(EntryType::Regular, mode, len),
            name,
            &mut file,
        )?;
        Ok(())
    }

    fn finish(self) -> std::io::Result<W> {
        self.0.into_inner()?.finish()
    }
}

fn tar_header(entry: EntryType, mode: u32, size: u64) -> Header {
    let mut header = Header::new_gnu();
    header.set_entry_type(entry);
    header.set_mode(mode);
    header.set_uid(0);
    header.set_gid(0);
    header.set_mtime(0);
    header.set_size(size);
    header
}
