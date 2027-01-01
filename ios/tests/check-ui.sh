#!/bin/sh
# Type-check the same Objective-C sources and ARC settings as the portable iPad target.
# No Rust library, SDL checkout, signing identity, simulator or disc is required.
set -eu
cd "$(dirname "$0")/.."
sdk="$(xcrun --sdk iphoneos --show-sdk-path)"
plutil -lint Info.plist
set -- -target arm64-apple-ios17.0 -isysroot "$sdk" -DSINNER_PORTABLE=1 -fsyntax-only \
    -Werror=implicit-function-declaration -Werror=incompatible-pointer-types -Werror=return-type
xcrun --sdk iphoneos clang "$@" main.m
for source in ./*.m; do
    [ "$source" = ./main.m ] || set -- "$@" "$source"
done
xcrun --sdk iphoneos clang "$@" -fobjc-arc
