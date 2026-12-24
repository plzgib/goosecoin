// Builds RandomX (C++, cmake) and mldsa-native (C, cc) from the pinned submodules.
// No network, no prebuilt binaries, no system copies, no -march=native.
use std::path::{Path, PathBuf};

fn main() {
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let vendor = manifest.join("../../vendor");
    let randomx = vendor.join("randomx");
    let mldsa = vendor.join("mldsa-native/mldsa");
    for (dir, probe) in [(&randomx, "CMakeLists.txt"), (&mldsa, "mldsa_native.c")] {
        if !dir.join(probe).exists() {
            panic!(
                "{} is missing: run `git submodule update --init` (see node/README.md)",
                dir.join(probe).display()
            );
        }
    }
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=c/goose_mldsa44.c");
    println!("cargo:rerun-if-changed=../../vendor/PINS");

    build_randomx(&randomx);
    build_mldsa(&mldsa);
}

fn build_randomx(src: &Path) {
    let target_os = std::env::var("CARGO_CFG_TARGET_OS").unwrap();
    let target_env = std::env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();

    let mut cfg = cmake::Config::new(src);
    cfg.build_target("randomx") // just the library, not the tests or the benchmark
        .profile("Release") // RandomX is unusably slow unoptimised, and MSVC needs the release CRT
        .define("ARCH", "default") // portable: hardware AES / JIT are chosen at run time
        .define("CMAKE_POSITION_INDEPENDENT_CODE", "ON");
    // CMake's own release flags for MSVC (/EHsc is one of its general flags): left alone, the cmake crate puts a set without
    // any /O in their place.
    // The C runtime (/MT or /MD) stays with the crate, which puts it in CMAKE_C_FLAGS and CMAKE_CXX_FLAGS.
    if target_env == "msvc" {
        cfg.define("CMAKE_C_FLAGS_RELEASE", "/O2 /Ob2 /DNDEBUG")
            .define("CMAKE_CXX_FLAGS_RELEASE", "/EHsc /O2 /Ob2 /DNDEBUG");
    }
    let dst = cfg.build();

    // Makefile/Ninja put the library in build/, Visual Studio generators in build/Release/.
    let build = dst.join("build");
    println!("cargo:rustc-link-search=native={}", build.display());
    println!("cargo:rustc-link-search=native={}", build.join("Release").display());
    println!("cargo:rustc-link-lib=static=randomx");

    // RandomX is C++: link the C++ runtime (MSVC links its own automatically).
    match (target_os.as_str(), target_env.as_str()) {
        ("macos" | "ios" | "freebsd" | "openbsd", _) => println!("cargo:rustc-link-lib=c++"),
        (_, "msvc") => {}
        _ => println!("cargo:rustc-link-lib=stdc++"),
    }
    // RandomX's large-page code calls OpenProcessToken and friends, which live in advapi32.
    if target_os == "windows" {
        println!("cargo:rustc-link-lib=advapi32");
    }
    println!("cargo:rerun-if-changed=../../vendor/randomx/src");
}

fn build_mldsa(mldsa: &Path) {
    cc::Build::new()
        .file("c/goose_mldsa44.c")
        .include(mldsa)
        .include(mldsa.join("src"))
        .opt_level(2) // not 0/1: cc's default would follow the Rust profile
        .warnings(false)
        .compile("goose_mldsa44");
    println!("cargo:rerun-if-changed=../../vendor/mldsa-native/mldsa");
}
