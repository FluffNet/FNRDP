cmake_minimum_required(VERSION 3.25)
project(FNRDPMouseLab LANGUAGES CXX)
set(CMAKE_CXX_STANDARD 20)
set(CMAKE_AUTOMOC ON)
find_package(Qt6 6.8 REQUIRED COMPONENTS Gui Qml Quick QuickControls2)
find_program(RUSTC rustc REQUIRED)
set(CORE ${CMAKE_CURRENT_BINARY_DIR}/libmouse_lab.a)
add_custom_command(OUTPUT ${CORE}
    COMMAND ${RUSTC} --edition=2024 --crate-type=staticlib -C opt-level=2 -C panic=abort
        ${CMAKE_CURRENT_SOURCE_DIR}/camera.rs -o ${CORE}
    DEPENDS camera.rs ../../src/json.rs ../../src/pointer_lock.rs ../../src/shortcuts.rs VERBATIM)
add_custom_target(mouse_core DEPENDS ${CORE})
add_executable(fnrdp-mouse-lab bridge.cpp)
add_dependencies(fnrdp-mouse-lab mouse_core)
target_compile_definitions(fnrdp-mouse-lab PRIVATE MOUSE_LAB_QML="${CMAKE_CURRENT_SOURCE_DIR}/MouseLab.qml")
target_link_libraries(fnrdp-mouse-lab PRIVATE Qt6::Gui Qt6::Qml Qt6::Quick Qt6::QuickControls2
    ${CORE} wayland-client json-c dl pthread)
enable_testing()
add_test(NAME camera_model COMMAND ${CMAKE_COMMAND} -E env
    ${RUSTC} --edition=2024 --test ${CMAKE_CURRENT_SOURCE_DIR}/camera.rs
    -o ${CMAKE_CURRENT_BINARY_DIR}/camera-tests)
add_test(NAME camera_checks COMMAND ${CMAKE_CURRENT_BINARY_DIR}/camera-tests --test-threads=1)
set_tests_properties(camera_checks PROPERTIES DEPENDS camera_model)

# Optional compatibility fixture for games which use the SDL2 ABI, including
# SDL2-to-SDL3 compatibility libraries. This adds no FNRDP runtime dependency.
find_library(SDL2_LIBRARY NAMES SDL2)
find_library(SOURCE_GL_LIBRARY NAMES GL)
if(SDL2_LIBRARY AND SOURCE_GL_LIBRARY)
    add_custom_command(OUTPUT ${CMAKE_CURRENT_BINARY_DIR}/fnrdp-source-motion
        COMMAND ${RUSTC} --edition=2024 -D warnings -C opt-level=2
            ${CMAKE_CURRENT_SOURCE_DIR}/source_motion.rs
            -L native=$<PATH:GET_PARENT_PATH,${SDL2_LIBRARY}>
            -o ${CMAKE_CURRENT_BINARY_DIR}/fnrdp-source-motion
        DEPENDS source_motion.rs VERBATIM)
    add_custom_target(source_motion ALL DEPENDS ${CMAKE_CURRENT_BINARY_DIR}/fnrdp-source-motion)
    add_test(NAME source_motion_build_checks COMMAND ${RUSTC} --edition=2024 -D warnings
        --test ${CMAKE_CURRENT_SOURCE_DIR}/source_motion.rs
        -L native=$<PATH:GET_PARENT_PATH,${SDL2_LIBRARY}>
        -o ${CMAKE_CURRENT_BINARY_DIR}/source-motion-tests)
    add_test(NAME source_motion_checks COMMAND ${CMAKE_CURRENT_BINARY_DIR}/source-motion-tests)
    set_tests_properties(source_motion_checks PROPERTIES DEPENDS source_motion_build_checks)
endif()
