#!/bin/bash
set -eu
umask 077
mode="${1:?Pass --portable or the PAL disc image path}"
if [ "$mode" != --portable ]; then iso="$(realpath "$mode")"; fi
cd "$(dirname "$0")/.."
if [ "$mode" = --portable ]; then
 python3 tools/generate.py --portable
else
 python3 tools/generate.py --check-iso "$iso"
fi
rustup target add aarch64-apple-ios
if [ ! -d ../SDL ]; then
 git clone --depth 1 --branch release-2.32.10 https://github.com/libsdl-org/SDL.git ../SDL
fi
test "$(git -C ../SDL rev-parse HEAD)" = 5d249570393f7a37e037abf22cd6012a4cc56a71
for patch in "$PWD/ios/sdl-scene.patch" "$PWD/ios/sdl-controller.patch"; do
 if ! git -C ../SDL apply --reverse --check "$patch" 2>/dev/null; then
  git -C ../SDL apply "$patch"
 fi
done
sdl_flags="-O3 -DNDEBUG -ffile-prefix-map=\"$(cd .. && pwd -P)=/src\""
cmake -S ../SDL -B ../sdlbuild -DCMAKE_C_FLAGS_RELEASE="$sdl_flags" -DCMAKE_OBJC_FLAGS_RELEASE="$sdl_flags" -DCMAKE_SYSTEM_NAME=iOS -DCMAKE_OSX_SYSROOT=iphoneos -DCMAKE_OSX_ARCHITECTURES=arm64 -DCMAKE_OSX_DEPLOYMENT_TARGET=17.0 -DCMAKE_BUILD_TYPE=Release -DSDL_SHARED=OFF -DSDL_STATIC=ON -DSDL_TEST=OFF
cmake --build ../sdlbuild -j "${JOBS:-4}"
if [ "$mode" != --portable ]; then python3 tools/generate.py --iso "$iso"; fi
ios/compile.sh
ios/build.sh
