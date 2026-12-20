cmake_minimum_required(VERSION 3.22)
project(RustSenseClient LANGUAGES CXX)

find_package(Qt6 6.2 REQUIRED COMPONENTS Widgets)
find_program(CARGO_EXECUTABLE NAMES cargo HINTS "$ENV{USERPROFILE}/.cargo/bin" "$ENV{HOME}/.cargo/bin" REQUIRED)
set(CARGO_OUTPUT "${CMAKE_CURRENT_BINARY_DIR}/cargo")
set(RUST_LIBRARY "${CARGO_OUTPUT}/release/${CMAKE_STATIC_LIBRARY_PREFIX}rustsense${CMAKE_STATIC_LIBRARY_SUFFIX}")

add_custom_target(rustsense_core
    COMMAND "${CMAKE_COMMAND}" -E env "CARGO_TARGET_DIR=${CARGO_OUTPUT}"
            "${CARGO_EXECUTABLE}" build --release --locked
    WORKING_DIRECTORY "${CMAKE_CURRENT_SOURCE_DIR}"
    BYPRODUCTS "${RUST_LIBRARY}"
    VERBATIM
)
qt_add_executable(RustSenseClient WIN32
    qt/main.cpp
    qt/window.cpp
    qt/controller.cpp
    qt/controls.cpp
    qt/profiles.cpp
    qt/physical_input.cpp
    qt/diagnostics.cpp
    qt/forza_page.cpp
    qt/forza_preferences.cpp
    qt/profile_store.cpp
)
qt_add_resources(RustSenseClient "fonts"
    PREFIX "/"
    BASE "qt/fonts"
    FILES qt/fonts/InstrumentSans.ttf
)
add_dependencies(RustSenseClient rustsense_core)
target_compile_features(RustSenseClient PRIVATE cxx_std_17)
target_link_libraries(RustSenseClient PRIVATE Qt6::Widgets "${RUST_LIBRARY}")

if(WIN32)
    target_link_libraries(RustSenseClient PRIVATE
        ws2_32 userenv bcrypt ntdll advapi32 cfgmgr32 hid setupapi ole32 propsys)
elseif(CMAKE_SYSTEM_NAME STREQUAL "Linux")
    find_package(PkgConfig REQUIRED)
    pkg_check_modules(UDEV REQUIRED IMPORTED_TARGET libudev)
    pkg_check_modules(ALSA REQUIRED IMPORTED_TARGET alsa)
    find_package(Threads REQUIRED)
    target_link_libraries(RustSenseClient PRIVATE PkgConfig::UDEV PkgConfig::ALSA Threads::Threads ${CMAKE_DL_LIBS} m)
endif()

install(TARGETS RustSenseClient RUNTIME DESTINATION bin)

include(CTest)
if(BUILD_TESTING)
    add_executable(forza_preferences_test qt/tests/forza_preferences.cpp qt/forza_page.cpp qt/forza_preferences.cpp qt/profile_store.cpp)
    target_compile_features(forza_preferences_test PRIVATE cxx_std_17)
    target_include_directories(forza_preferences_test PRIVATE qt)
    target_link_libraries(forza_preferences_test PRIVATE Qt6::Widgets)
    add_test(NAME forza_preferences COMMAND forza_preferences_test)
endif()
