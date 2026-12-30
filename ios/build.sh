#!/bin/bash
set -eu
cd "$(dirname "$0")"
cmake -S . -B ../../apple -G Xcode -DCMAKE_SYSTEM_NAME=iOS -DCMAKE_OSX_DEPLOYMENT_TARGET=17.0 -DTEAM="$TEAM" -DBUNDLE="$BUNDLE"
cd ../../apple
xcodebuild -project OpenFayth.xcodeproj -scheme OpenFayth -configuration Release -destination "id=$DEVICE" -allowProvisioningUpdates build
