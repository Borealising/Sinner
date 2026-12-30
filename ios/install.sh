#!/bin/bash
# Install in place. Leave the existing disc and user data alone on updates.
set -eu
if [ "$#" -gt 0 ]; then set -- "$(realpath "$1")"; fi
cd "$(dirname "$0")/../.."
xcrun devicectl device install app --device "$DEVICE" apple/Release-iphoneos/OpenFayth.app
if [ "$#" -gt 0 ]; then
 args=(--device "$DEVICE" --domain-type appDataContainer --domain-identifier "$BUNDLE")
 tmp=$(mktemp)
 trap 'rm -f "$tmp"' EXIT
 xcrun devicectl device info files "${args[@]}" --subdirectory Documents --json-output "$tmp"
 python3 - "$tmp" <<'PY'
import json,sys
if any(x['name']=='game.iso' for x in json.load(open(sys.argv[1]))['result']['files']):
    sys.exit('A disc already exists. Run install.sh without an ISO to update the app.')
PY
 xcrun devicectl device copy to "${args[@]}" --source "$1" --destination Documents/game.iso
fi
xcrun devicectl device process launch --device "$DEVICE" "$BUNDLE"
