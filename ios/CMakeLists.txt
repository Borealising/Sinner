cmake_minimum_required(VERSION 3.24)
project(OpenFayth LANGUAGES C OBJC)
set(SINNER_UI
    Options.m GlassFocus.m Touch.m Spatial.m PlayClock.m SettingsFile.m
    SaveLibrary.m SaveFolders.m SavePanels.m SaveTransfers.m GraphicsProfiles.m GraphicsPanels.m
    ButtonPrompts.m ControllerLayout.m ControllerPanels.m ProfilePanels.m)
add_executable(OpenFayth MACOSX_BUNDLE main.m ${SINNER_UI})
option(SINNER_PORTABLE "Game-free iPad importer and PAL interpreter" OFF)
set(PLAYER_DISPLAY_NAME "OpenFayth")
if(SINNER_PORTABLE)
 set(PLAYER_DISPLAY_NAME "Sinner")
 target_sources(OpenFayth PRIVATE DiscImport.m DiscInstaller.m)
 set_source_files_properties(DiscImport.m DiscInstaller.m PROPERTIES COMPILE_FLAGS "-fobjc-arc")
 target_compile_definitions(OpenFayth PRIVATE SINNER_PORTABLE=1)
endif()
set_source_files_properties(${SINNER_UI} PROPERTIES COMPILE_FLAGS "-fobjc-arc")
set_target_properties(OpenFayth PROPERTIES
 XCODE_ATTRIBUTE_PLAYER_DISPLAY_NAME "${PLAYER_DISPLAY_NAME}"
 XCODE_ATTRIBUTE_PRODUCT_BUNDLE_IDENTIFIER "${BUNDLE}"
 XCODE_ATTRIBUTE_DEVELOPMENT_TEAM "${TEAM}"
 XCODE_ATTRIBUTE_CODE_SIGN_STYLE Automatic
 XCODE_ATTRIBUTE_TARGETED_DEVICE_FAMILY "2"
 MACOSX_BUNDLE_INFO_PLIST "${CMAKE_CURRENT_SOURCE_DIR}/Info.plist"
 XCODE_ATTRIBUTE_DEAD_CODE_STRIPPING NO
 XCODE_ATTRIBUTE_STRIP_INSTALLED_PRODUCT NO)
target_link_options(OpenFayth PRIVATE "-Wl,-force_load,${CMAKE_CURRENT_SOURCE_DIR}/../../sdlbuild/libSDL2.a" "-Wl,-export_dynamic" "-Wl,-stack_size,0x1000000")
 target_link_libraries(OpenFayth PRIVATE "${CMAKE_CURRENT_SOURCE_DIR}/../game/target/aarch64-apple-ios/quick/libmain.a")
foreach(f UniformTypeIdentifiers CoreVideo CoreAudio AudioToolbox AVFoundation CoreBluetooth CoreGraphics CoreMotion Foundation GameController MetalFX Metal OpenGLES QuartzCore UIKit CoreHaptics Security SystemConfiguration)
 target_link_libraries(OpenFayth PRIVATE "-framework ${f}")
endforeach()
