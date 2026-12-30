cmake_minimum_required(VERSION 3.24)
project(OpenFayth LANGUAGES C OBJC)
add_executable(OpenFayth MACOSX_BUNDLE main.m Options.m Touch.m Spatial.m)
set_source_files_properties(Options.m Touch.m Spatial.m PROPERTIES COMPILE_FLAGS "-fobjc-arc")
set_target_properties(OpenFayth PROPERTIES
 XCODE_ATTRIBUTE_PRODUCT_BUNDLE_IDENTIFIER "${BUNDLE}"
 XCODE_ATTRIBUTE_DEVELOPMENT_TEAM "${TEAM}"
 XCODE_ATTRIBUTE_CODE_SIGN_STYLE Automatic
 XCODE_ATTRIBUTE_TARGETED_DEVICE_FAMILY "2"
 MACOSX_BUNDLE_INFO_PLIST "${CMAKE_CURRENT_SOURCE_DIR}/Info.plist"
 XCODE_ATTRIBUTE_DEAD_CODE_STRIPPING NO
 XCODE_ATTRIBUTE_STRIP_INSTALLED_PRODUCT NO)
target_link_options(OpenFayth PRIVATE "-Wl,-force_load,${CMAKE_CURRENT_SOURCE_DIR}/../../sdlbuild/libSDL2.a" "-Wl,-export_dynamic" "-Wl,-stack_size,0x1000000")
 target_link_libraries(OpenFayth PRIVATE "${CMAKE_CURRENT_SOURCE_DIR}/../game/target/aarch64-apple-ios/quick/libmain.a")
foreach(f CoreVideo CoreAudio AudioToolbox AVFoundation CoreBluetooth CoreGraphics CoreMotion Foundation GameController MetalFX Metal OpenGLES QuartzCore UIKit CoreHaptics Security SystemConfiguration)
 target_link_libraries(OpenFayth PRIVATE "-framework ${f}")
endforeach()
