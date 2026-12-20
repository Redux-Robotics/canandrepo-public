#!/bin/sh

set -eux

script_dir=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
firmware_dir="${script_dir}/data/usr/lib/redux/firmware"

mkdir -p $firmware_dir
cd $firmware_dir

curl https://firmware.reduxrobotics.com/redux-firmware.zip -o redux-firmware.zip
unzip redux-firmware.zip
rm redux-firmware.zip