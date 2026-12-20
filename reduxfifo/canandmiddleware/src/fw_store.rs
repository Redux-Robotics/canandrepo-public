use std::path::{Component, Path, PathBuf};

pub use rdxota_manifest::{FwDevice, FwEntry, FwManifest};
use serial_numer::SerialNumer;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FwStore {
    path: Option<PathBuf>,
    manifest: FwManifest,
}

impl FwStore {
    pub fn from_fs() -> Self {
        let path = std::env::var("REDUXFIFO_FIRMWARE_DIR")
            .map_or_else(|_| PathBuf::from("/usr/lib/redux/firmware"), PathBuf::from);
        Self::from_path(path)
    }

    pub fn from_path(path: PathBuf) -> Self {
        if !path.is_dir() {
            crate::log::log_warn!(
                "Could not find firmware folder at {}; try specifying one with the REDUXFIFO_FIRMWARE_DIR env variable",
                path.display()
            );

            return Self {
                path: None,
                manifest: FwManifest::default(),
            };
        }

        let manifest_path = path.join("manifest.json");
        let manifest: FwManifest =
            match std::fs::read(&manifest_path).map(|v| serde_json::from_slice(&v)) {
                Ok(Ok(m)) => m,
                Ok(Err(e)) => {
                    crate::log::log_error!(
                        "Error(fw-store): {} exists but is invalid: {e}",
                        manifest_path.display()
                    );
                    FwManifest::default()
                }
                Err(e) => {
                    crate::log::log_warn!(
                        "(fw-store): cannot read {}: {e}",
                        manifest_path.display()
                    );
                    FwManifest::default()
                }
            };

        Self {
            path: Some(path),
            manifest,
        }
    }

    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    pub fn manifest(&self) -> &FwManifest {
        &self.manifest
    }

    pub fn matching_firmwares(&self, serial: SerialNumer) -> Vec<&FwEntry> {
        self.manifest.matching_firmwares(serial)
    }

    /// Safely resolves a relative path within the firmware directory, rejecting traversal or symlinks escaping it.
    pub fn resolve_path(&self, rel_path: &str) -> Option<PathBuf> {
        let base = self.path.as_ref()?;
        let mut clean = PathBuf::new();
        for comp in Path::new(rel_path).components() {
            match comp {
                Component::Normal(part) => clean.push(part),
                Component::CurDir => {}
                Component::Prefix(_) | Component::RootDir | Component::ParentDir => return None,
            }
        }
        if clean.as_os_str().is_empty() {
            return None;
        }

        let base_canon = std::fs::canonicalize(base).ok()?;
        let full_canon = std::fs::canonicalize(base_canon.join(&clean)).ok()?;
        if full_canon.starts_with(&base_canon) && full_canon.is_file() {
            Some(full_canon)
        } else {
            None
        }
    }

    pub fn read_firmware(&self, path: &str) -> Option<Vec<u8>> {
        let resolved = self.resolve_path(path)?;
        match std::fs::read(&resolved) {
            Ok(o) => Some(o),
            Err(e) => {
                crate::log::log_error!("Could not read {}: {e}", resolved.display());
                None
            }
        }
    }
}
