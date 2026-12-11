# CMake toolchain for cross-compiling Windows x86_64 MSVC static C/C++/MASM libraries
# (RandomX) on Linux using clang-cl, llvm-ml, llvm-lib, and xwin CRT/SDK headers.
set(CMAKE_SYSTEM_NAME Windows)
set(CMAKE_SYSTEM_PROCESSOR AMD64)
set(CMAKE_TRY_COMPILE_TARGET_TYPE STATIC_LIBRARY)

set(XWIN_DIR "/xwin")
set(MSVC_FLAGS "-m64 --target=x86_64-pc-windows-msvc /MT /imsvc ${XWIN_DIR}/crt/include /imsvc ${XWIN_DIR}/sdk/include/ucrt /imsvc ${XWIN_DIR}/sdk/include/um /imsvc ${XWIN_DIR}/sdk/include/shared")

set(CMAKE_C_COMPILER /usr/bin/clang-cl)
set(CMAKE_CXX_COMPILER /usr/bin/clang-cl)
set(CMAKE_ASM_MASM_COMPILER /work/bin/masm-wrapper)
set(CMAKE_AR /usr/bin/llvm-lib)
set(CMAKE_LINKER /usr/bin/lld-link)

set(CMAKE_C_FLAGS_INIT "${MSVC_FLAGS}")
set(CMAKE_CXX_FLAGS_INIT "${MSVC_FLAGS}")
set(CMAKE_C_FLAGS_RELEASE "/MT /O2 /Ob2 /DNDEBUG" CACHE STRING "" FORCE)
set(CMAKE_CXX_FLAGS_RELEASE "/MT /EHsc /O2 /Ob2 /DNDEBUG" CACHE STRING "" FORCE)
set(CMAKE_ASM_MASM_FLAGS_INIT "-m64")
set(CMAKE_MSVC_RUNTIME_LIBRARY "MultiThreaded")

# Enforce static CRT (/MT) even on older CMakeLists (CMP0091 OLD), enable
# standard MSVC C++ exceptions (/EHsc), guard MSVC-internal intrin macros
# omitted by clang's builtin <intrin.h> (clang already provides __int128
# mulh/smulh), and enable SSSE3/AES-NI intrinsics for clang-cl.
add_compile_options(
    $<$<OR:$<COMPILE_LANGUAGE:C>,$<COMPILE_LANGUAGE:CXX>>:/MT>
    $<$<COMPILE_LANGUAGE:CXX>:/EHsc>
    "$<$<COMPILE_LANGUAGE:CXX>:/D__MACHINEARM64_X64(x)=>"
    "$<$<COMPILE_LANGUAGE:CXX>:/D__MACHINEX64(x)=>"
    $<$<OR:$<COMPILE_LANGUAGE:C>,$<COMPILE_LANGUAGE:CXX>>:/clang:-maes>
    $<$<COMPILE_LANGUAGE:C>:/clang:-mssse3>
)
