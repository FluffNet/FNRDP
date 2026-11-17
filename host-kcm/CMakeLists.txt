find_package(KF6 REQUIRED COMPONENTS KCMUtils CoreAddons I18n)
set(BUILD_SHARED_LIBS ON)
set(CMAKE_LIBRARY_OUTPUT_DIRECTORY ${CMAKE_CURRENT_BINARY_DIR}/plugins)
kcmutils_add_qml_kcm(kcm_fnrdphost)
set_target_properties(kcm_fnrdphost PROPERTIES PREFIX "")
target_sources(kcm_fnrdphost PRIVATE bridge.cpp)
target_link_libraries(kcm_fnrdphost PRIVATE Qt6::Core Qt6::Qml KF6::KCMUtils KF6::CoreAddons KF6::I18n)

target_sources(kcm_fnrdphost PRIVATE ../native/localization.cpp)
target_include_directories(kcm_fnrdphost PRIVATE ../native)
link_rust_backend(kcm_fnrdphost)

target_compile_definitions(kcm_fnrdphost PRIVATE FNRDP_VERSION="${FNRDP_PACKAGE_VERSION}")
