# Probe programs that print the reference values luna-physics' tests pin, built against a Jolt
# Physics checkout. Use build.sh, which configures the Jolt variants the probes need.
cmake_minimum_required(VERSION 3.20)
project(jolt_reference CXX)
set(CMAKE_CXX_STANDARD 17)

set(JOLT_DIR "$ENV{JOLT_DIR}" CACHE PATH "Jolt Physics checkout (the directory holding Build/ and Jolt/)")
if(NOT EXISTS "${JOLT_DIR}/Build/CMakeLists.txt")
	message(FATAL_ERROR "Set JOLT_DIR to a Jolt Physics checkout")
endif()

foreach(option TARGET_UNIT_TESTS TARGET_HELLO_WORLD TARGET_PERFORMANCE_TEST TARGET_SAMPLES TARGET_VIEWER ENABLE_INSTALL
		DEBUG_RENDERER_IN_DEBUG_AND_RELEASE PROFILER_IN_DEBUG_AND_RELEASE)
	set(${option} OFF CACHE BOOL "" FORCE)
endforeach()
add_subdirectory("${JOLT_DIR}/Build" jolt)

file(GLOB probes CONFIGURE_DEPENDS "${CMAKE_CURRENT_SOURCE_DIR}/probes/*.cpp")
foreach(probe ${probes})
	get_filename_component(name "${probe}" NAME_WE)
	add_executable(${name} "${probe}")
	target_link_libraries(${name} Jolt)
endforeach()
# Jolt is built without RTTI, so classes derived from its classes must be too
target_compile_options(user_classes PRIVATE -fno-rtti)
