//! Firmware manifest types and version/serial matching helpers.

use core::cmp::Ordering;

use serial_numer::SerialNumer;

/// Bundled firmware manifest metadata served from `/firmware/schema.json` and `manifest.json`.
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize, serde::Serialize, Default)]
pub struct FwManifest {
    pub last_updated: String,
    pub devices: Vec<FwDevice>,
}

/// Device entry in [`FwManifest`].
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
pub struct FwDevice {
    pub name: String,
    pub product_id: u8,
    pub min_rev_id: u8,
    pub max_rev_id: u8,
    pub tags: Vec<String>,
    pub firmwares: Vec<FwEntry>,
}

/// Firmware artifact entry in [`FwDevice`].
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
pub struct FwEntry {
    pub version: String,
    pub sha256: String,
    pub path: String,
}

impl FwEntry {
    /// Compares two firmware entries by version (oldest to newest).
    pub fn cmp_version(&self, other: &Self) -> Ordering {
        compare_fw_version(&self.version, &other.version)
    }
}

impl FwDevice {
    /// Returns whether this firmware device entry matches the given serial number.
    pub fn matches_serial(&self, serial: SerialNumer) -> bool {
        !serial.is_zero()
            && !serial.is_unset()
            && self.min_rev_id <= self.max_rev_id
            && (self.min_rev_id..=self.max_rev_id).contains(&serial.revision_id())
            && u8::from(serial.product_id()) == self.product_id
    }
}

impl FwManifest {
    /// Returns all device entries matching `serial`.
    pub fn matching_devices(&self, serial: SerialNumer) -> impl Iterator<Item = &FwDevice> {
        self.devices
            .iter()
            .filter(move |dev| dev.matches_serial(serial))
    }

    /// Returns all matching `(device, firmware)` pairs for `serial`, sorted from newest to oldest.
    pub fn matching_firmwares_with_device(&self, serial: SerialNumer) -> Vec<(&FwDevice, &FwEntry)> {
        let mut entries: Vec<(&FwDevice, &FwEntry)> = self
            .matching_devices(serial)
            .flat_map(|dev| dev.firmwares.iter().map(move |fw| (dev, fw)))
            .collect();
        entries.sort_by(|(_, a), (_, b)| b.cmp_version(a));
        entries
    }

    /// Returns all matching firmware entries for `serial`, sorted from newest to oldest.
    pub fn matching_firmwares(&self, serial: SerialNumer) -> Vec<&FwEntry> {
        self.matching_firmwares_with_device(serial)
            .into_iter()
            .map(|(_, fw)| fw)
            .collect()
    }
}

/// Compares two firmware version strings from oldest to newest.
///
/// Supports semver-style numeric dot segments (`2025.10.0 > 2025.2.0`), optional leading `v`,
/// and prerelease tags (`2026.0.0 > 2026.0.0-beta-1 > 2026.0.0-alpha-10 > 2026.0.0-alpha-2`).
pub fn compare_fw_version(a: &str, b: &str) -> Ordering {
    let (a_main, a_pre) = split_version(a);
    let (b_main, b_pre) = split_version(b);

    let a_nums: Vec<Option<u64>> = a_main.split('.').map(|s| s.parse::<u64>().ok()).collect();
    let b_nums: Vec<Option<u64>> = b_main.split('.').map(|s| s.parse::<u64>().ok()).collect();
    let a_strs: Vec<&str> = a_main.split('.').collect();
    let b_strs: Vec<&str> = b_main.split('.').collect();

    let max_len = a_strs.len().max(b_strs.len());
    for i in 0..max_len {
        let ord = match (
            a_nums.get(i).copied().flatten(),
            b_nums.get(i).copied().flatten(),
        ) {
            (Some(x), Some(y)) => x.cmp(&y),
            (Some(x), None) if i >= b_strs.len() => x.cmp(&0),
            (None, Some(y)) if i >= a_strs.len() => 0.cmp(&y),
            _ => a_strs
                .get(i)
                .copied()
                .unwrap_or("")
                .cmp(b_strs.get(i).copied().unwrap_or("")),
        };
        if ord != Ordering::Equal {
            return ord;
        }
    }

    let pre_ord = match (a_pre, b_pre) {
        (None, None) => Ordering::Equal,
        (None, Some(_)) => Ordering::Greater,
        (Some(_), None) => Ordering::Less,
        (Some(pa), Some(pb)) => compare_prerelease(pa, pb),
    };
    if pre_ord != Ordering::Equal {
        return pre_ord;
    }

    a.cmp(b)
}

fn split_version(v: &str) -> (&str, Option<&str>) {
    let v = v.trim();
    let v = v
        .strip_prefix('v')
        .or_else(|| v.strip_prefix('V'))
        .unwrap_or(v);
    let v = v.split_once('+').map_or(v, |(before, _)| before);
    match v.split_once('-') {
        Some((main, pre)) => (main, Some(pre)),
        None => (v, None),
    }
}

fn compare_prerelease(a: &str, b: &str) -> Ordering {
    let mut a_it = a.split(['.', '-']);
    let mut b_it = b.split(['.', '-']);
    loop {
        match (a_it.next(), b_it.next()) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(ta), Some(tb)) => {
                let ord = compare_natural_token(ta, tb);
                if ord != Ordering::Equal {
                    return ord;
                }
            }
        }
    }
}

/// Compares two prerelease tokens by splitting each into alternating numeric and text runs
/// (e.g. `"7p1"` -> `[7, "p", 1]`), so `"10" > "7p1" > "7"`.
fn compare_natural_token(mut a: &str, mut b: &str) -> Ordering {
    while !a.is_empty() && !b.is_empty() {
        let a_digit = a.as_bytes()[0].is_ascii_digit();
        let b_digit = b.as_bytes()[0].is_ascii_digit();
        let a_end = a
            .find(|c: char| c.is_ascii_digit() != a_digit)
            .unwrap_or(a.len());
        let b_end = b
            .find(|c: char| c.is_ascii_digit() != b_digit)
            .unwrap_or(b.len());

        let (a_run, a_rest) = a.split_at(a_end);
        let (b_run, b_rest) = b.split_at(b_end);
        a = a_rest;
        b = b_rest;

        let ord = match (a_digit, b_digit) {
            (true, true) => match (a_run.parse::<u64>(), b_run.parse::<u64>()) {
                (Ok(na), Ok(nb)) => na.cmp(&nb),
                _ => a_run.cmp(b_run),
            },
            (true, false) => Ordering::Less,
            (false, true) => Ordering::Greater,
            (false, false) => a_run.cmp(b_run),
        };
        if ord != Ordering::Equal {
            return ord;
        }
    }
    a.is_empty().cmp(&b.is_empty()).reverse()
}

#[cfg(test)]
mod tests {
    use serial_numer::{LifecycleFlag, ProductId, SerialNumer};

    use super::*;

    fn sample_manifest() -> FwManifest {
        FwManifest {
            last_updated: "2026-12-13T00:00:00Z".into(),
            devices: vec![
                FwDevice {
                    name: "canandmag".into(),
                    product_id: 1,
                    min_rev_id: 0,
                    max_rev_id: 3,
                    tags: vec!["esp32".into()],
                    firmwares: vec![FwEntry {
                        version: "2024.2.0".into(),
                        sha256: "aaa".into(),
                        path: "canandmag/canandmag-v2024.2.0.rdxfw".into(),
                    }],
                },
                FwDevice {
                    name: "canandgyro".into(),
                    product_id: 2,
                    min_rev_id: 0,
                    max_rev_id: 1,
                    tags: vec!["usb".into(), "can".into()],
                    firmwares: vec![
                        FwEntry {
                            version: "2024.0.1".into(),
                            sha256: "bbb".into(),
                            path: "canandgyro/canandgyro-v2024.0.1.rdxfw".into(),
                        },
                        FwEntry {
                            version: "2025.10.0".into(),
                            sha256: "ddd".into(),
                            path: "canandgyro/canandgyro-v2025.10.0.rdxfw".into(),
                        },
                        FwEntry {
                            version: "2025.2.0".into(),
                            sha256: "ccc".into(),
                            path: "canandgyro/canandgyro-v2025.2.0.rdxfw".into(),
                        },
                    ],
                },
            ],
        }
    }

    #[test]
    fn matching_firmwares_sorts_newest_to_oldest() {
        let manifest = sample_manifest();
        let gyro_serial = SerialNumer::build(ProductId::Gyro, 1, 0, 1, LifecycleFlag::Production);

        let fws = manifest.matching_firmwares(gyro_serial);
        let versions: Vec<&str> = fws.iter().map(|f| f.version.as_str()).collect();
        assert_eq!(versions, vec!["2025.10.0", "2025.2.0", "2024.0.1"]);
    }

    #[test]
    fn matching_firmwares_respects_revision_bounds_and_invalid_serials() {
        let manifest = sample_manifest();
        let out_of_range = SerialNumer::build(ProductId::Gyro, 2, 0, 1, LifecycleFlag::Production);
        assert!(manifest.matching_firmwares(out_of_range).is_empty());

        assert!(manifest.matching_firmwares(SerialNumer::new([0; 6])).is_empty());
        assert!(manifest.matching_firmwares(SerialNumer::new([0xff; 6])).is_empty());
    }

    #[test]
    fn compare_versions_handles_prereleases_and_prefix() {
        let mut versions = vec![
            "2026.0.0-alpha-2",
            "2026.0.0",
            "2026.0.0-alpha-10",
            "2026.0.0-beta-1",
            "v2025.0.0",
            "2026.0.0-alpha-7",
            "2026.0.0-alpha-7p1",
        ];
        versions.sort_by(|a, b| compare_fw_version(b, a));
        assert_eq!(
            versions,
            vec![
                "2026.0.0",
                "2026.0.0-beta-1",
                "2026.0.0-alpha-10",
                "2026.0.0-alpha-7p1",
                "2026.0.0-alpha-7",
                "2026.0.0-alpha-2",
                "v2025.0.0",
            ]
        );
    }
}
