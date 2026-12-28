# Shared tool paths (sourced by the build scripts). Set these in your environment:
#   ANDROID_NDK_HOME  Android NDK (the authors use r27c)
#   ANDROID_HOME      Android SDK with platforms;android-34 and build-tools;34.0.0
#   SDL2_SRC          unpacked source of SDL2 (the authors use 2.30.11)
#   JAVA_HOME         optional: a JDK (the authors use 21); otherwise the one in PATH
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT="$(cd "$HERE/.." && pwd)"
NDK="${ANDROID_NDK_HOME:?set ANDROID_NDK_HOME to the Android NDK}"
NDK_BIN="$NDK/toolchains/llvm/prebuilt/linux-x86_64/bin"
[ -z "${JAVA_HOME:-}" ] || export PATH="$JAVA_HOME/bin:$PATH"
BUILD="$ROOT/build/android"
