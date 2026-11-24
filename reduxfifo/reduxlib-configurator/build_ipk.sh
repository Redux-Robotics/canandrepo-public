#!/bin/sh
# Builds a SystemCore .ipk for the socket-activated ReduxLib configurator.
#
# The binary is expected to already be compiled, for example:
#   cargo xtask configurator-server
#
# Overridable: TARGET, PROFILE, VERSION, OUT_DIR.
# No external packaging dependencies are used; ar/tar/gzip come with base binutils/coreutils.

set -eux

PACKAGE=reduxlib-configurator
TARGET=aarch64-unknown-linux-gnu
PROFILE=release
OUT_DIR=${OUT_DIR-dist}

script_dir=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
workspace_dir=$(CDPATH= cd -- "$script_dir/.." && pwd)

if [ -z "${VERSION:-}" ]; then
    VERSION=$(cargo pkgid --manifest-path "$workspace_dir/Cargo.toml" -p "$PACKAGE" |
        sed 's/.*[#@]//')
fi

if [ -n "$TARGET" ]; then
    bin="$workspace_dir/target/$TARGET/$PROFILE/$PACKAGE"
else
    bin="$workspace_dir/target/$PROFILE/$PACKAGE"
fi

if [ ! -f "$bin" ]; then
    echo "error: $bin not found; build it first" >&2
    exit 1
fi

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT HUP INT TERM

# data/ is the literal root filesystem payload; the compiled binary is added to it.
mkdir -p "$work/data/usr/local/bin"
cp -R "$script_dir/data/." "$work/data/"
cp "$bin" "$work/data/usr/local/bin/$PACKAGE"
find "$work/data" -type f -exec chmod 0644 {} +
chmod 0755 "$work/data/usr/local/bin/$PACKAGE"

# control/ is the package metadata and maintainer-script directory.
mkdir -p "$work/control"
sed -e "s/@VERSION@/$VERSION/g" "$script_dir/control/control" > "$work/control/control"
for script in postinst prerm postrm; do
    cp "$script_dir/control/$script" "$work/control/$script"
    chmod 0755 "$work/control/$script"
done

# Deterministic tarballs: sorted entries, root ownership, fixed timestamps.
tar_flags="--sort=name --owner=0 --group=0 --numeric-owner --mtime=@0"
( cd "$work/control" && tar $tar_flags -cf - . | gzip -9n > "$work/control.tar.gz" )
( cd "$work/data" && tar $tar_flags -cf - . | gzip -9n > "$work/data.tar.gz" )

mkdir -p "$OUT_DIR"
out_dir=$(CDPATH= cd -- "$OUT_DIR" && pwd)
out="$out_dir/${PACKAGE}_${VERSION}.ipk"

rm -f "$out"
( cd "$work" && ar rc "$out" control.tar.gz data.tar.gz )

echo "built $out"
