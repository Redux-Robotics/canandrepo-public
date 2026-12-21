#!/bin/bash
set -eux
if [ $# -ne 1 ]; then
    echo "Usage: $0 <zipfile>"
    exit 1
fi
ZIP="$1"
rm -rf work || true
unzip "$ZIP" -d work
# rewrite the maven xmls to be accurate
uv run python3 ./rewrite_metadata.py

echo "This script is now going to upload the vendordep to the Maven repo."
read -p "Press Enter to continue or Ctrl-C to abort." confirm

rclone --config ../rclone.conf copy -v work/maven/ r2:maven
rclone --config ../rclone.conf copy -v "$ZIP" r2:vendordep/offline/
rclone --config ../rclone.conf copy -v work/vendordeps/ReduxLib_*.json r2:vendordep/
