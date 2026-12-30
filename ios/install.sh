#!/bin/bash
# Install in place. Leave the existing disc and user data alone on updates.
set -eu
if [ "$#" -gt 1 ]; then
 echo "Usage: ios/install.sh [PAL.iso]" >&2
 exit 1
fi
: "${DEVICE:?Set DEVICE to the target iPad identifier}"
: "${BUNDLE:?Set BUNDLE to the target app identifier}"
root="$(cd "$(dirname "$0")/.." && pwd -P)"
app="$root/../apple/Release-iphoneos/OpenFayth.app"
# The Xcode output folder is shared by both configurations. Verify the
# actual product before installing, copying a disc or launching a bundle.
python3 - "$root/game/generated/GENERATED.json" "$app" "$BUNDLE" "$#" <<'PY'
import json, plistlib, subprocess, sys
from pathlib import Path

stamp, directory, bundle, count = sys.argv[1:]
app = Path(directory)
try:
    kind = json.loads(Path(stamp).read_text())["kind"]
    info = plistlib.loads((app / "Info.plist").read_bytes())
except (OSError, ValueError, KeyError, plistlib.InvalidFileException):
    sys.exit("Missing or invalid build. Run ios/prepare.sh before installing.")
if kind not in ("portable", "game"):
    sys.exit("Prepare a portable or translated build first.")
if info.get("CFBundleIdentifier") != bundle or info.get("CFBundleExecutable") != "OpenFayth":
    sys.exit("Unexpected app or bundle identifier. Rebuild for the requested BUNDLE.")
if kind == "portable" and int(count):
    sys.exit("Install this build without a disc. Select the ISO in Files on the iPad.")
if subprocess.run(["codesign", "--verify", "--strict", str(app)]).returncode:
    sys.exit("A valid signed development build is required.")
symbols = subprocess.check_output(["xcrun", "nm", "-gjU", str(app / "OpenFayth")]).splitlines()
if b"_openfayth_run" not in symbols or (b"_sinner_portable" in symbols) != (kind == "portable"):
    sys.exit("The app and generated runtime disagree. Rebuild before installing.")
PY
if [ "$#" -gt 0 ]; then
 set -- "$(realpath "$1")"
 [ -f "$1" ] && [ -r "$1" ] || { echo "The disc must be a readable file." >&2; exit 1; }
fi
xcrun devicectl device install app --device "$DEVICE" "$app"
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
