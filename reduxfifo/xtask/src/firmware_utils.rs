use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path, PathBuf};

use anyhow::{Context as _, bail};
use rdxota_manifest::FwManifest;
use sha2::{Digest as _, Sha256};
use walkdir::WalkDir;

use crate::maven_utils::ReduxFIFOBuild;

pub const FIRMWARE_BASE_URL: &str = "https://firmware.reduxrobotics.com";
const FIRMWARE_PACKAGE_REL_DIR: &str = "reduxlib-configurator/data/usr/lib/redux/firmware";
const MAX_FIRMWARE_BYTES: u64 = 64 * 1024 * 1024;

#[derive(Debug, Default, PartialEq, Eq)]
pub struct FirmwareSyncReport {
    pub downloaded: Vec<PathBuf>,
    pub cached: Vec<PathBuf>,
    pub orphan_files: Vec<PathBuf>,
    pub orphan_dirs: Vec<PathBuf>,
}

pub fn fetch_firmware_bundle(crate_info: &ReduxFIFOBuild) -> anyhow::Result<FirmwareSyncReport> {
    let firmware_dir = crate_info.workspace_root.join(FIRMWARE_PACKAGE_REL_DIR);
    sync_firmware_bundle(&firmware_dir, FIRMWARE_BASE_URL)
}

pub fn sync_firmware_bundle(
    firmware_dir: &Path,
    base_url: &str,
) -> anyhow::Result<FirmwareSyncReport> {
    let agent = ureq::Agent::new_with_defaults();
    sync_firmware_with_fetcher(firmware_dir, base_url, |url| {
        let resp = agent
            .get(url)
            .call()
            .with_context(|| format!("HTTP GET {url} failed"))?;
        let bytes = resp
            .into_body()
            .with_config()
            .limit(MAX_FIRMWARE_BYTES)
            .read_to_vec()
            .with_context(|| format!("reading HTTP response body from {url}"))?;
        Ok(bytes)
    })
}

pub fn sync_firmware_with_fetcher(
    firmware_dir: &Path,
    base_url: &str,
    fetch: impl Fn(&str) -> anyhow::Result<Vec<u8>>,
) -> anyhow::Result<FirmwareSyncReport> {
    let base_url = base_url.trim_end_matches('/');
    let manifest_url = format!("{base_url}/manifest.json");
    eprintln!("Fetching firmware manifest from {manifest_url}");

    let manifest_bytes =
        fetch(&manifest_url).with_context(|| format!("fetching {manifest_url}"))?;
    let manifest: FwManifest = serde_json::from_slice(&manifest_bytes)
        .with_context(|| format!("parsing firmware manifest from {manifest_url}"))?;

    // Validate all manifest entry paths upfront before modifying the filesystem.
    // Maps normalized relative PathBuf -> (url_path, expected_sha256).
    let mut unique_entries: BTreeMap<PathBuf, (String, String)> = BTreeMap::new();
    for device in &manifest.devices {
        for fw in &device.firmwares {
            let (rel_path, url_path) = sanitize_rel_path(&fw.path).with_context(|| {
                format!(
                    "invalid firmware path {:?} for {} v{}",
                    fw.path, device.name, fw.version
                )
            })?;
            if let Some((_, existing_sha)) = unique_entries.get(&rel_path) {
                anyhow::ensure!(
                    existing_sha.eq_ignore_ascii_case(&fw.sha256),
                    "manifest lists conflicting sha256 hashes for {}: {} vs {}",
                    url_path,
                    existing_sha,
                    fw.sha256
                );
            } else {
                unique_entries.insert(rel_path, (url_path, fw.sha256.clone()));
            }
        }
    }

    std::fs::create_dir_all(firmware_dir)
        .with_context(|| format!("creating {}", firmware_dir.display()))?;
    write_atomic(&firmware_dir.join("manifest.json"), &manifest_bytes)?;

    let mut expected_files: BTreeSet<PathBuf> = BTreeSet::new();
    expected_files.insert(PathBuf::from("manifest.json"));
    let mut expected_dirs: BTreeSet<PathBuf> = BTreeSet::new();

    let mut report = FirmwareSyncReport::default();

    for (rel_path, (url_path, expected_sha)) in &unique_entries {
        expected_files.insert(rel_path.clone());
        let mut ancestor = rel_path.parent();
        while let Some(dir) = ancestor {
            if dir.as_os_str().is_empty() {
                break;
            }
            expected_dirs.insert(dir.to_path_buf());
            ancestor = dir.parent();
        }

        let dest = firmware_dir.join(rel_path);
        if let Some(parent) = dest.parent() {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("creating {}", parent.display()))?;
        }

        let mut needs_download = true;
        if dest.is_file() {
            let existing =
                std::fs::read(&dest).with_context(|| format!("reading {}", dest.display()))?;
            let existing_sha = sha256_hex(&existing);
            if existing_sha.eq_ignore_ascii_case(expected_sha) {
                eprintln!("Using cached firmware {url_path}");
                report.cached.push(rel_path.clone());
                needs_download = false;
            } else {
                eprintln!(
                    "WARNING: cached firmware {} has mismatched sha256 (expected {}, got {}); re-downloading",
                    dest.display(),
                    expected_sha,
                    existing_sha
                );
            }
        } else if dest.exists() {
            bail!(
                "firmware destination {} exists and is not a regular file",
                dest.display()
            );
        }

        if needs_download {
            let url = format!("{base_url}/{url_path}");
            eprintln!("Fetching firmware {url}");
            let bytes = fetch(&url).with_context(|| format!("fetching {url}"))?;
            let got_sha = sha256_hex(&bytes);
            anyhow::ensure!(
                got_sha.eq_ignore_ascii_case(expected_sha),
                "sha256 mismatch for {url_path}: expected {expected_sha}, got {got_sha}"
            );
            write_atomic(&dest, &bytes)?;
            report.downloaded.push(rel_path.clone());
        }
    }

    // Warn about stale/orphan files and subdirectories under firmware_dir.
    for entry in WalkDir::new(firmware_dir).sort_by_file_name() {
        let entry = entry?;
        let path = entry.path();
        if path == firmware_dir {
            continue;
        }
        let rel = path.strip_prefix(firmware_dir)?;
        if entry.file_type().is_dir() {
            if !expected_dirs.contains(rel) {
                eprintln!(
                    "WARNING: stale/orphan firmware directory not in manifest: {}",
                    path.display()
                );
                report.orphan_dirs.push(rel.to_path_buf());
            }
        } else if entry.file_type().is_file() {
            if !expected_files.contains(rel) {
                eprintln!(
                    "WARNING: stale/orphan firmware file not in manifest: {}",
                    path.display()
                );
                report.orphan_files.push(rel.to_path_buf());
            }
        } else {
            eprintln!(
                "WARNING: unexpected non-file entry in firmware directory: {}",
                path.display()
            );
            report.orphan_files.push(rel.to_path_buf());
        }
    }

    Ok(report)
}

fn sanitize_rel_path(raw: &str) -> anyhow::Result<(PathBuf, String)> {
    let mut rel_path = PathBuf::new();
    let mut url_parts: Vec<String> = Vec::new();
    for comp in Path::new(raw).components() {
        match comp {
            Component::Normal(part) => {
                let s = part
                    .to_str()
                    .with_context(|| format!("non-UTF-8 component in path {raw:?}"))?;
                rel_path.push(s);
                url_parts.push(s.to_owned());
            }
            Component::CurDir => {}
            Component::Prefix(_) | Component::RootDir | Component::ParentDir => {
                bail!("path traversal or absolute path is not allowed: {raw:?}");
            }
        }
    }
    anyhow::ensure!(!url_parts.is_empty(), "firmware path must not be empty");
    let url_path = url_parts.join("/");
    anyhow::ensure!(
        url_path != "manifest.json",
        "firmware path must not overwrite manifest.json"
    );
    Ok((rel_path, url_path))
}

fn sha256_hex(data: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(data);
    let digest = h.finalize();
    let mut out = String::with_capacity(digest.len() * 2);
    for b in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

fn write_atomic(dest: &Path, data: &[u8]) -> anyhow::Result<()> {
    let mut tmp_name = dest
        .file_name()
        .context("destination has no filename")?
        .to_os_string();
    tmp_name.push(".tmp");
    let tmp = dest.with_file_name(tmp_name);

    let result: anyhow::Result<()> = (|| {
        std::fs::write(&tmp, data).with_context(|| format!("writing {}", tmp.display()))?;
        // std::fs::rename does not replace an existing file on Windows.
        if dest.exists() {
            std::fs::remove_file(dest).with_context(|| format!("replacing {}", dest.display()))?;
        }
        std::fs::rename(&tmp, dest)
            .with_context(|| format!("moving {} to {}", tmp.display(), dest.display()))?;
        Ok(())
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use rdxota_manifest::{FwDevice, FwEntry, FwManifest};

    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "xtask-fw-sync-test-{}-{name}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn sync_downloads_constructs_subdirs_caches_and_warns_orphans() {
        let dir = temp_dir("full");

        // Pre-populate a stale/orphan file and an orphan directory.
        std::fs::create_dir_all(dir.join("canandcolor")).unwrap();
        std::fs::write(
            dir.join("canandcolor/canandcolor-v2024.2.0.rdxfw"),
            b"old-orphan",
        )
        .unwrap();
        std::fs::create_dir_all(dir.join("legacy_unused")).unwrap();
        std::fs::write(dir.join("legacy_unused/old.rdxfw"), b"old").unwrap();

        let gyro_bytes = b"gyro-fw-2025".to_vec();
        let color_bytes = b"color-fw-2024".to_vec();
        let manifest = FwManifest {
            last_updated: "2026-12-20T00:00:00Z".into(),
            devices: vec![
                FwDevice {
                    name: "canandgyro".into(),
                    product_id: 2,
                    min_rev_id: 0,
                    max_rev_id: 1,
                    tags: vec!["can".into()],
                    firmwares: vec![FwEntry {
                        version: "2025.0.0".into(),
                        sha256: sha256_hex(&gyro_bytes),
                        path: "canandgyro/canandgyro-v2025.0.0.rdxfw".into(),
                    }],
                },
                FwDevice {
                    name: "canandcolor".into(),
                    product_id: 4,
                    min_rev_id: 0,
                    max_rev_id: 1,
                    tags: vec!["can".into()],
                    firmwares: vec![FwEntry {
                        version: "2024.0.0".into(),
                        sha256: sha256_hex(&color_bytes),
                        path: "canandcolor/canandcolor-v2024.0.0.rdxfw".into(),
                    }],
                },
            ],
        };
        let manifest_bytes = serde_json::to_vec_pretty(&manifest).unwrap();

        let mut responses: HashMap<String, Vec<u8>> = HashMap::new();
        responses.insert(
            "https://example.test/manifest.json".into(),
            manifest_bytes.clone(),
        );
        responses.insert(
            "https://example.test/canandgyro/canandgyro-v2025.0.0.rdxfw".into(),
            gyro_bytes.clone(),
        );
        responses.insert(
            "https://example.test/canandcolor/canandcolor-v2024.0.0.rdxfw".into(),
            color_bytes.clone(),
        );

        let fetch_calls = AtomicUsize::new(0);
        let report = sync_firmware_with_fetcher(&dir, "https://example.test/", |url| {
            fetch_calls.fetch_add(1, Ordering::Relaxed);
            responses
                .get(url)
                .cloned()
                .ok_or_else(|| anyhow::anyhow!("unexpected URL {url}"))
        })
        .unwrap();

        assert_eq!(fetch_calls.load(Ordering::Relaxed), 3);
        assert_eq!(
            report.downloaded,
            vec![
                PathBuf::from("canandcolor/canandcolor-v2024.0.0.rdxfw"),
                PathBuf::from("canandgyro/canandgyro-v2025.0.0.rdxfw"),
            ]
        );
        assert!(report.cached.is_empty());
        assert_eq!(
            report.orphan_files,
            vec![
                PathBuf::from("canandcolor/canandcolor-v2024.2.0.rdxfw"),
                PathBuf::from("legacy_unused/old.rdxfw"),
            ]
        );
        assert_eq!(report.orphan_dirs, vec![PathBuf::from("legacy_unused")]);
        assert_eq!(
            std::fs::read(dir.join("canandgyro/canandgyro-v2025.0.0.rdxfw")).unwrap(),
            gyro_bytes
        );
        assert_eq!(
            std::fs::read(dir.join("manifest.json")).unwrap(),
            manifest_bytes
        );

        // Second sync should reuse both cached firmware files and only fetch manifest.json.
        fetch_calls.store(0, Ordering::Relaxed);
        let report2 = sync_firmware_with_fetcher(&dir, "https://example.test", |url| {
            fetch_calls.fetch_add(1, Ordering::Relaxed);
            responses
                .get(url)
                .cloned()
                .ok_or_else(|| anyhow::anyhow!("unexpected URL {url}"))
        })
        .unwrap();

        assert_eq!(fetch_calls.load(Ordering::Relaxed), 1);
        assert!(report2.downloaded.is_empty());
        assert_eq!(
            report2.cached,
            vec![
                PathBuf::from("canandcolor/canandcolor-v2024.0.0.rdxfw"),
                PathBuf::from("canandgyro/canandgyro-v2025.0.0.rdxfw"),
            ]
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn sync_rejects_path_traversal_and_bad_sha256() {
        let dir = temp_dir("reject");

        // Path traversal rejected
        let bad_manifest = FwManifest {
            last_updated: "2026-12-20T00:00:00Z".into(),
            devices: vec![FwDevice {
                name: "evil".into(),
                product_id: 1,
                min_rev_id: 0,
                max_rev_id: 1,
                tags: vec![],
                firmwares: vec![FwEntry {
                    version: "1.0.0".into(),
                    sha256: "00".into(),
                    path: "../escape.rdxfw".into(),
                }],
            }],
        };
        let bad_bytes = serde_json::to_vec(&bad_manifest).unwrap();
        let err = sync_firmware_with_fetcher(&dir, "https://example.test", |_| {
            Ok(bad_bytes.clone())
        })
        .unwrap_err();
        assert!(format!("{err:#}").contains("path traversal"));

        // SHA256 mismatch rejected
        let hash_manifest = FwManifest {
            last_updated: "2026-12-20T00:00:00Z".into(),
            devices: vec![FwDevice {
                name: "canandmag".into(),
                product_id: 1,
                min_rev_id: 0,
                max_rev_id: 1,
                tags: vec![],
                firmwares: vec![FwEntry {
                    version: "2024.2.0".into(),
                    sha256: "0000000000000000000000000000000000000000000000000000000000000000"
                        .into(),
                    path: "canandmag/canandmag-v2024.2.0.rdxfw".into(),
                }],
            }],
        };
        let hash_manifest_bytes = serde_json::to_vec(&hash_manifest).unwrap();
        let err = sync_firmware_with_fetcher(&dir, "https://example.test", |url| {
            if url.ends_with("manifest.json") {
                Ok(hash_manifest_bytes.clone())
            } else {
                Ok(b"corrupted".to_vec())
            }
        })
        .unwrap_err();
        assert!(format!("{err:#}").contains("sha256 mismatch"));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
