#!/bin/bash
set -eu
cd "$(dirname "$0")"
kind="$(python3 -c 'import json;print(json.load(open("../game/generated/GENERATED.json"))["kind"])')"
case "$kind" in
 portable) portable=ON ;;
 game) portable=OFF ;;
 *) echo "Prepare an on-device or translated build first." >&2; exit 1 ;;
esac
if [ "${SINNER_UNSIGNED:-0}" = 1 ]; then
 [ "$portable" = ON ] || { echo "Unsigned preview requires --portable." >&2; exit 1; }
 TEAM=""
 BUNDLE="dev.borealising.sinner.preview"
fi
cmake -DSINNER_PORTABLE="$portable" -S . -B ../../apple -G Xcode -DCMAKE_SYSTEM_NAME=iOS -DCMAKE_OSX_DEPLOYMENT_TARGET=17.0 -DTEAM="$TEAM" -DBUNDLE="$BUNDLE"
cd ../../apple
if [ "${SINNER_UNSIGNED:-0}" = 1 ]; then
 exec xcodebuild -project OpenFayth.xcodeproj -scheme OpenFayth -configuration Release -destination 'generic/platform=iOS' CODE_SIGNING_ALLOWED=NO CODE_SIGNING_REQUIRED=NO "OTHER_CFLAGS=-ffile-prefix-map=\"$(cd .. && pwd -P)=/src\"" build
fi
xcodebuild -project OpenFayth.xcodeproj -scheme OpenFayth -configuration Release -destination "id=$DEVICE" -allowProvisioningUpdates build
