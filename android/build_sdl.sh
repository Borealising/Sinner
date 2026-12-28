#!/usr/bin/env bash
# Builds libSDL2.so for arm64-v8a (minSdk 26), stripped, 16 KB page aligned.
set -euo pipefail
source "$(dirname "${BASH_SOURCE[0]}")/env.sh"
SDL_SRC="${SDL2_SRC:?set SDL2_SRC to the unpacked SDL2 source folder}"
[ -f "$SDL_SRC/Android.mk" ] || { echo "build_sdl: no Android.mk in $SDL_SRC" >&2; exit 1; }

"$NDK/ndk-build" -j2 -C "$SDL_SRC" \
    NDK_PROJECT_PATH=null APP_BUILD_SCRIPT="$SDL_SRC/Android.mk" \
    APP_ABI=arm64-v8a APP_PLATFORM=android-26 APP_OPTIM=release APP_STL=c++_static \
    NDK_OUT="$BUILD/sdl-obj" NDK_LIBS_OUT="$BUILD/sdl-libs" \
    APP_LDFLAGS="-Wl,-z,max-page-size=16384" APP_MODULES=SDL2
mkdir -p "$BUILD/libs/arm64-v8a"
"$NDK_BIN/llvm-strip" --strip-unneeded -o "$BUILD/libs/arm64-v8a/libSDL2.so" "$BUILD/sdl-libs/arm64-v8a/libSDL2.so"
echo "Built $BUILD/libs/arm64-v8a/libSDL2.so"
