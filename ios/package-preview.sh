#!/bin/bash
# Make a local, unsigned development preview. The player selects their own ISO.
set -euo pipefail
umask 077
cd "$(dirname "$0")/.."
export SINNER_UNSIGNED=1
ios/prepare.sh --portable
app=../apple/Release-iphoneos/OpenFayth.app
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
out="$tmp/Payload/Sinner.app"
mkdir -p "$out"
# Discard debug references to the build machine and omit development signing data.
cp "$app/Info.plist" "$app/PkgInfo" "$app/OpenFayth" "$out/"
xcrun strip -S -x "$out/OpenFayth"
chmod 755 "$tmp/Payload" "$out" "$out/OpenFayth"
chmod 644 "$out/Info.plist" "$out/PkgInfo"
python3 - "$out" <<'PY'
import json, os, plistlib, subprocess, sys
from pathlib import Path
app = Path(sys.argv[1])
if json.loads(Path("game/generated/GENERATED.json").read_text())["kind"] != "portable":
    sys.exit("Expected the portable game-free configuration")
meta = plistlib.loads((app / "Info.plist").read_bytes())
if meta.get("CFBundleIdentifier") != "dev.borealising.sinner.preview":
    sys.exit("Wrong bundle for the unsigned preview")
symbols = subprocess.check_output(["xcrun", "nm", "-gj", str(app / "OpenFayth")]).splitlines()
if b"_sinner_portable" not in symbols:
    sys.exit("The portable runtime is missing")
for path in app.iterdir():
    data = path.read_bytes()
    if any(part and part in data for part in [b"/Users/", b"/private/var/", os.fsencode(Path.home()), os.fsencode(Path.cwd().parent),
                                    os.fsencode(str(Path.cwd().parent).removeprefix(str(Path.home())))]):
        sys.exit("Local build path found in " + path.name)
PY
(cd "$tmp" && /usr/bin/zip -q -X preview.ipa Payload/Sinner.app/{OpenFayth,Info.plist,PkgInfo})
mv "$tmp/preview.ipa" ../Sinner-Preview.ipa
echo 'Unsigned test package created in the parent folder.'
