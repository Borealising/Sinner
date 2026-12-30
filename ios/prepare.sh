#!/bin/bash
set -eu
umask 077
iso="$(realpath "${1:?Pass the PAL disc image path}")"
cd "$(dirname "$0")/.."
python3 tools/generate.py --check-iso "$iso"
rustup target add aarch64-apple-ios
if [ ! -d ../SDL ]; then
 git clone --depth 1 --branch release-2.32.10 https://github.com/libsdl-org/SDL.git ../SDL
fi
test "$(git -C ../SDL rev-parse HEAD)" = 5d249570393f7a37e037abf22cd6012a4cc56a71
if ! git -C ../SDL apply --reverse --check "$PWD/ios/sdl-scene.patch" 2>/dev/null; then git -C ../SDL apply "$PWD/ios/sdl-scene.patch"; fi
cmake -S ../SDL -B ../sdlbuild -DCMAKE_SYSTEM_NAME=iOS -DCMAKE_OSX_SYSROOT=iphoneos -DCMAKE_OSX_ARCHITECTURES=arm64 -DCMAKE_OSX_DEPLOYMENT_TARGET=17.0 -DCMAKE_BUILD_TYPE=Release -DSDL_SHARED=OFF -DSDL_STATIC=ON -DSDL_TEST=OFF
cmake --build ../sdlbuild -j "${JOBS:-4}"
python3 tools/generate.py --iso "$iso"
ios/compile.sh
ios/build.sh
