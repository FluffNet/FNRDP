cmake_minimum_required(VERSION 3.25)
project(FNRDPPointer LANGUAGES CXX)
set(CMAKE_AUTOMOC ON)
find_package(Qt6 REQUIRED COMPONENTS Qml)
find_program(RUSTC rustc REQUIRED)
set(CORE ${CMAKE_CURRENT_BINARY_DIR}/libpointer.a)
add_custom_command(OUTPUT ${CORE}
    COMMAND ${RUSTC} --edition=2024 --crate-type=staticlib -D warnings -C opt-level=2 -C panic=abort
        ${CMAKE_CURRENT_SOURCE_DIR}/../src/wayland_observer.rs -o ${CORE}
    DEPENDS ../src/wayland_observer.rs VERBATIM)
add_custom_target(pointer_core DEPENDS ${CORE})
add_library(fnrdp_pointer_qml MODULE bridge.cpp)
add_dependencies(fnrdp_pointer_qml pointer_core)
target_link_libraries(fnrdp_pointer_qml PRIVATE Qt6::Qml ${CORE} wayland-server pthread dl)
set_target_properties(fnrdp_pointer_qml PROPERTIES LIBRARY_OUTPUT_DIRECTORY ${CMAKE_CURRENT_BINARY_DIR}/native)
# KWin keeps its QML engine for the whole login. Give each adapter build its
# own module identity so an upgrade can load without restarting that desktop.
file(SHA256 ${CMAKE_CURRENT_SOURCE_DIR}/../src/wayland_observer.rs RUST_HASH)
file(SHA256 ${CMAKE_CURRENT_SOURCE_DIR}/bridge.cpp BRIDGE_HASH)
file(SHA256 ${CMAKE_CURRENT_SOURCE_DIR}/main.qml QML_HASH)
string(SHA256 ADAPTER_HASH "${RUST_HASH}${BRIDGE_HASH}${QML_HASH}")
string(SUBSTRING ${ADAPTER_HASH} 0 16 ADAPTER_HASH)
set(POINTER_MODULE "com.flufflinux.fnrdp.pointer.b${ADAPTER_HASH}")
set(POINTER_PLUGIN "fnrdp_pointer_qml_${ADAPTER_HASH}")
set_target_properties(fnrdp_pointer_qml PROPERTIES OUTPUT_NAME ${POINTER_PLUGIN})
set_target_properties(fnrdp_pointer_qml PROPERTIES CXX_VISIBILITY_PRESET hidden VISIBILITY_INLINES_HIDDEN YES)
target_link_options(fnrdp_pointer_qml PRIVATE "-Wl,--exclude-libs,ALL")
configure_file(qmldir native/qmldir @ONLY)
configure_file(main.qml main.qml COPYONLY)
set(POINTER_DESTINATION share/fnrdp/pointer/b${ADAPTER_HASH})
file(GENERATE OUTPUT ${CMAKE_CURRENT_BINARY_DIR}/entrypoint CONTENT "b${ADAPTER_HASH}/main.qml\n")
install(TARGETS fnrdp_pointer_qml LIBRARY DESTINATION ${POINTER_DESTINATION}/native)
install(FILES ${CMAKE_CURRENT_BINARY_DIR}/native/qmldir DESTINATION ${POINTER_DESTINATION}/native)
install(FILES main.qml DESTINATION ${POINTER_DESTINATION})
install(FILES ${CMAKE_CURRENT_BINARY_DIR}/entrypoint DESTINATION share/fnrdp/pointer)

# Explicit opt-in: this starts only a private, software-rendered virtual KWin.
# It does not open RDP, install files or touch the user's compositor/services.
find_program(DBUS_RUN_SESSION dbus-run-session)
if(DBUS_RUN_SESSION)
    add_custom_target(check_pointer_adapter
        COMMAND ${RUSTC} --edition=2024 -D warnings
            ${CMAKE_CURRENT_SOURCE_DIR}/../tests/pointer-adapter/regression.rs
            -o ${CMAKE_CURRENT_BINARY_DIR}/pointer-adapter-regression
        COMMAND ${DBUS_RUN_SESSION} -- ${CMAKE_CURRENT_BINARY_DIR}/pointer-adapter-regression
            ${CMAKE_CURRENT_BINARY_DIR}
        DEPENDS fnrdp_pointer_qml
        USES_TERMINAL VERBATIM)
endif()
