1. Make a valid rclone.conf file using an api key.
2. Download an offline vdep zip from Github Actions CI to the zips folder (we need it to do mac builds)
3. Edit `rewrite_metadata.py` with your new version.
4. Run `./upload_vdep.sh zips/{YOUR_ZIP_HERE}.zip`, which will deploy the vdep everywhere.
