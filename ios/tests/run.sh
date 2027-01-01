#!/bin/sh
# Run the iPad data-model tests on macOS without signing, a disc or a device.
set -eu
cd "$(dirname "$0")"
build="$(mktemp -d)"
trap 'rm -rf "$build"' EXIT
xcrun --sdk macosx clang -fobjc-arc -Wall -Wextra -Werror -I.. -framework Foundation \
    ../DiscInstaller.m DiscInstallerTests.m -o "$build/disc"
"$build/disc" "$build"
xcrun --sdk macosx clang -fobjc-arc -Wall -Wextra -Werror -I.. -framework Foundation \
    ../SaveLibrary.m SaveLibraryTests.m -o "$build/saves"
"$build/saves" "$build"
xcrun --sdk macosx clang -fobjc-arc -Wall -Wextra -Werror -I.. -framework Foundation \
    ../GraphicsProfiles.m GraphicsProfileTests.m -o "$build/graphics"
"$build/graphics"
xcrun --sdk macosx clang -fobjc-arc -Wall -Wextra -Werror -I.. -framework Foundation \
    ../ControllerLayout.m ControllerLayoutTests.m -o "$build/controller"
"$build/controller"
xcrun --sdk macosx clang -Wall -Wextra -Werror -I.. -framework CoreGraphics \
    TouchControlsTests.c -o "$build/touch"
"$build/touch"
xcrun --sdk macosx clang -fobjc-arc -Wall -Wextra -Werror -I.. -framework Foundation \
    ../PlayClock.m PlayClockTests.m -o "$build/clock"
"$build/clock"
xcrun --sdk macosx clang -fobjc-arc -Wall -Wextra -Werror -I.. -framework Foundation \
    ../GraphicsProfiles.m ../ControllerLayout.m ../SettingsFile.m SettingsFileTests.m -o "$build/settings"
"$build/settings" "$build"
xcrun --sdk macosx clang -fobjc-arc -Wall -Wextra -Werror -I.. -framework Foundation \
    ../SaveLibrary.m ../SaveFolders.m SaveFolderTests.m -o "$build/folders"
"$build/folders" "$build"
