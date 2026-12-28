cmake_minimum_required(VERSION 3.25)
project(NetGoAppleBridge LANGUAGES CXX)
set(CMAKE_CXX_STANDARD 17)
get_filename_component(NETGO_ROOT "${CMAKE_CURRENT_SOURCE_DIR}/../../.." ABSOLUTE)
# Xcode links this archive and the Rust SDK separately.
add_library(netgo-apple STATIC bridge.cpp)
target_include_directories(netgo-apple PUBLIC . "${NETGO_ROOT}/crates/sdk/include")
