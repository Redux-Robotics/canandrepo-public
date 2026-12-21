#!/usr/bin/env python3
"""
Rewrites Maven maven-metadata.xml (and checksum files) under work/maven to include
all published versions listed in versions.toml.
"""

import datetime
import hashlib
import sys
import tomllib
from pathlib import Path

MAVEN_DIR = Path(__file__).resolve().parent
WORK_GROUP_DIR = MAVEN_DIR / "work/maven/com/reduxrobotics/frc"
VERSIONS_TOML = MAVEN_DIR / "versions.toml"


def load_versions(path: Path) -> dict[str, list[str]]:
    with open(path, "rb") as f:
        data = tomllib.load(f)

    for key in ("reduxcore", "reduxfifo"):
        if key not in data or not isinstance(data[key], list):
            raise ValueError(f"{path} must define a '{key}' list")

    return data


def validate_versions(versions: list[str], dirpath: Path, artifact_type: str) -> None:
    if not versions:
        raise ValueError(f"Version list for ReduxLib-{artifact_type} is empty")

    seen: set[str] = set(versions)
    dupes = [v for v in versions if v in seen or seen.add(v)]
    if dupes:
        raise ValueError(f"Duplicate version(s) for ReduxLib-{artifact_type}: {dupes}")

    present_versions = sorted(
        entry.name for entry in dirpath.iterdir() if entry.is_dir()
    )
    missing = [v for v in present_versions if v not in seen]
    if missing:
        raise ValueError(
            f"Version(s) {missing} found in {dirpath} are not listed in {VERSIONS_TOML.name}"
        )


def create_maven_xml(versions: list[str], artifact_type: str) -> None:
    dirpath = WORK_GROUP_DIR / f"ReduxLib-{artifact_type}"
    if not dirpath.is_dir():
        raise FileNotFoundError(f"Expected artifact directory does not exist: {dirpath}")

    validate_versions(versions, dirpath, artifact_type)

    fmtversion = "\n".join(f"      <version>{v}</version>" for v in versions)
    latest = versions[-1]
    stable_versions = [v for v in versions if "-" not in v]
    release = stable_versions[-1] if stable_versions else latest
    last_updated = datetime.datetime.now(datetime.timezone.utc).strftime("%Y%m%d%H%M%S")

    data = (
        '<?xml version="1.0" encoding="UTF-8"?>\n'
        "<metadata>\n"
        "  <groupId>com.reduxrobotics.frc</groupId>\n"
        f"  <artifactId>ReduxLib-{artifact_type}</artifactId>\n"
        "  <versioning>\n"
        f"    <latest>{latest}</latest>\n"
        f"    <release>{release}</release>\n"
        "    <versions>\n"
        f"{fmtversion}\n"
        "    </versions>\n"
        f"    <lastUpdated>{last_updated}</lastUpdated>\n"
        "  </versioning>\n"
        "</metadata>\n"
    ).encode("utf-8")

    print(data.decode("utf-8"))

    metadata_path = dirpath / "maven-metadata.xml"
    metadata_path.write_bytes(data)

    # why do all the maven hashes suck so much?
    # it doesn't really matter given they're not signed anyway
    hashes = {
        "sha1": hashlib.sha1(usedforsecurity=False),
        "md5": hashlib.md5(usedforsecurity=False),
        "sha256": hashlib.sha256(usedforsecurity=False),
        "sha512": hashlib.sha512(usedforsecurity=False),
    }
    for suffix, hasher in hashes.items():
        hasher.update(data)
        (dirpath / f"maven-metadata.xml.{suffix}").write_text(
            hasher.hexdigest(), encoding="utf-8"
        )


def main() -> int:
    cfg = load_versions(VERSIONS_TOML)
    reduxcore_versions: list[str] = cfg["reduxcore"]
    reduxfifo_versions: list[str] = cfg["fifo_versions"]
    all_versions = reduxcore_versions + reduxfifo_versions

    create_maven_xml(all_versions, "java")
    create_maven_xml(all_versions, "cpp")
    create_maven_xml(reduxfifo_versions, "fifo")

    return 0


if __name__ == "__main__":
    try:
        sys.exit(main())
    except Exception as exc:
        print(f"Error: {exc}", file=sys.stderr)
        sys.exit(1)
