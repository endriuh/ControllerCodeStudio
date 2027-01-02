# The build system of AVR projects, made by ControllerCodeStudio.
#
# The main CMakeLists.txt of a project includes this file before project(). The folder `main` and every folder in `components` has its own
# CMakeLists.txt, which calls avr_component_register().

set(AVR_MCU "atmega328p" CACHE STRING "The chip, as in the -mmcu option of avr-gcc")
set(AVR_F_CPU "16000000" CACHE STRING "The clock of the chip in hertz")
set(AVR_SDK_DIR "${CMAKE_CURRENT_LIST_DIR}")

set(CMAKE_SYSTEM_NAME Generic)
set(CMAKE_SYSTEM_PROCESSOR avr)
# The compiler cannot link a test program before the chip is known.
set(CMAKE_TRY_COMPILE_TARGET_TYPE STATIC_LIBRARY)
find_program(CMAKE_C_COMPILER avr-gcc REQUIRED)
find_program(CMAKE_CXX_COMPILER avr-g++ REQUIRED)
find_program(CMAKE_ASM_COMPILER avr-gcc REQUIRED)
find_program(AVR_OBJCOPY avr-objcopy REQUIRED)
set(CMAKE_EXPORT_COMPILE_COMMANDS ON)
set(CMAKE_EXECUTABLE_SUFFIX_C ".elf")
set(CMAKE_EXECUTABLE_SUFFIX_CXX ".elf")
set(CMAKE_EXECUTABLE_SUFFIX_ASM ".elf")
# The functions from <util/delay.h> are exact only with optimization, so there is no build type without it.
set(CMAKE_BUILD_TYPE "" CACHE STRING "" FORCE)

# Registers the sources and the header folders of a component. The header folders are visible in the whole project, so REQUIRES is not needed
# and is accepted only for compatibility.
function(avr_component_register)
    cmake_parse_arguments(ARG "" "" "SRCS;SRC_DIRS;EXCLUDE_SRCS;INCLUDE_DIRS;PRIV_INCLUDE_DIRS;REQUIRES;PRIV_REQUIRES" ${ARGN})
    if(ARG_UNPARSED_ARGUMENTS)
        message(FATAL_ERROR "avr_component_register: unknown arguments: ${ARG_UNPARSED_ARGUMENTS}")
    endif()
    set(sources ${ARG_SRCS})
    foreach(dir ${ARG_SRC_DIRS})
        file(GLOB found CONFIGURE_DEPENDS RELATIVE "${CMAKE_CURRENT_SOURCE_DIR}" "${dir}/*.c" "${dir}/*.cpp" "${dir}/*.cc" "${dir}/*.cxx" "${dir}/*.S")
        list(APPEND sources ${found})
    endforeach()
    if(ARG_EXCLUDE_SRCS)
        list(REMOVE_ITEM sources ${ARG_EXCLUDE_SRCS})
    endif()
    foreach(dir ${ARG_INCLUDE_DIRS})
        get_filename_component(dir "${dir}" ABSOLUTE)
        set_property(TARGET avr_common APPEND PROPERTY INTERFACE_INCLUDE_DIRECTORIES "${dir}")
    endforeach()
    if(NOT sources)
        return()
    endif()
    get_filename_component(name "${CMAKE_CURRENT_SOURCE_DIR}" NAME)
    # Object files and not a library: the linker would skip a library file that contains only interrupt handlers.
    add_library(component_${name} OBJECT ${sources})
    target_link_libraries(component_${name} PRIVATE avr_common)
    target_include_directories(component_${name} PRIVATE ${ARG_PRIV_INCLUDE_DIRS})
    set_property(GLOBAL APPEND PROPERTY AVR_OBJECTS "$<TARGET_OBJECTS:component_${name}>")
endfunction()

macro(project name)
    _project(${name} C CXX ASM)
    avr_project(${name})
endmacro()

function(avr_project name)
    if(NOT EXISTS "${CMAKE_SOURCE_DIR}/main/CMakeLists.txt")
        message(FATAL_ERROR "The project has no main/CMakeLists.txt file")
    endif()
    add_library(avr_common INTERFACE)
    target_compile_options(avr_common INTERFACE
        -mmcu=${AVR_MCU} -DF_CPU=${AVR_F_CPU}UL -Os -g -Wall -fdiagnostics-color=always
        $<$<COMPILE_LANGUAGE:C,CXX>:-ffunction-sections>
        $<$<COMPILE_LANGUAGE:C,CXX>:-fdata-sections>
        $<$<COMPILE_LANGUAGE:C>:-std=gnu11>
        $<$<COMPILE_LANGUAGE:CXX>:-std=gnu++17>
        $<$<COMPILE_LANGUAGE:CXX>:-fno-exceptions>
        $<$<COMPILE_LANGUAGE:CXX>:-fno-threadsafe-statics>)

    file(GLOB components CONFIGURE_DEPENDS "${CMAKE_SOURCE_DIR}/components/*/CMakeLists.txt")
    foreach(file "${CMAKE_SOURCE_DIR}/main/CMakeLists.txt" ${components})
        get_filename_component(dir "${file}" DIRECTORY)
        get_filename_component(component "${dir}" NAME)
        add_subdirectory("${dir}" "${CMAKE_BINARY_DIR}/parts/${component}")
    endforeach()

    get_property(objects GLOBAL PROPERTY AVR_OBJECTS)
    add_executable(app ${objects} "${AVR_SDK_DIR}/cxx.cpp")
    target_link_libraries(app PRIVATE avr_common m)
    target_link_options(app PRIVATE -mmcu=${AVR_MCU} -Wl,--gc-sections "-Wl,-Map=${CMAKE_BINARY_DIR}/${name}.map")
    set_target_properties(app PROPERTIES OUTPUT_NAME "${name}" RUNTIME_OUTPUT_DIRECTORY "${CMAKE_BINARY_DIR}"
        ADDITIONAL_CLEAN_FILES "${name}.map;${name}.hex;${name}.eep")
    add_custom_command(TARGET app POST_BUILD
        COMMAND "${AVR_OBJCOPY}" -O ihex -R .eeprom -R .fuse -R .lock -R .signature -R .user_signatures "${name}.elf" "${name}.hex"
        COMMAND "${AVR_OBJCOPY}" -O ihex -j .eeprom --set-section-flags=.eeprom=alloc,load --no-change-warnings --change-section-lma .eeprom=0
                "${name}.elf" "${name}.eep"
        WORKING_DIRECTORY "${CMAKE_BINARY_DIR}" VERBATIM)
    # The same names as in ESP-IDF.
    file(WRITE "${CMAKE_BINARY_DIR}/project_description.json"
        "{\"project_name\": \"${name}\", \"app_elf\": \"${name}.elf\", \"app_bin\": \"${name}.hex\", \"target\": \"${AVR_MCU}\"}\n")
endfunction()
