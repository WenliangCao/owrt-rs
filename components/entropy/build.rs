//! The only linked C object is the clock-sensitive Jitter RNG. No host
//! library lookup, generated sampler, network download or optimized core.
use std::{env, path::PathBuf, process::Command};

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=platform/jitter.c");
    println!("cargo:rerun-if-changed=platform/vendor");
    println!("cargo:rerun-if-env-changed=CC");
    println!("cargo:rerun-if-env-changed=RUSTC_LINKER");
    if env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("musl") {
        // Like components/uci: static musl, direct libc entry, outline atomics.
        println!("cargo:rustc-link-arg-bins=-Wl,-u,getauxval");
    }
    let obj = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("jitter.o");
    // All actual links require this object, even if a check-only build had
    // no target compiler. Never substitute a dummy or a host object.
    println!("cargo:rustc-link-arg-bins={}", obj.display());
    let cc = if env::var("HOST") == env::var("TARGET") {
        env::var_os("CC").unwrap_or_else(|| "cc".into())
    } else {
        // cargo check --target uses a freestanding clang without musl
        // headers. Only SDK links have the target compiler driver.
        let Some(linker) = env::var_os("RUSTC_LINKER") else {
            println!("cargo:warning=no target C driver; check only (cannot link urngd)");
            return;
        };
        linker
    };
    let status = Command::new(cc)
        .args([
            "-std=gnu99",
            "-O0",
            "-U_FORTIFY_SOURCE",
            "-fno-lto",
            "-fno-strict-aliasing",
            "-fPIC",
            "-Wall",
            "-Wextra",
            "-Werror",
            "-Wno-unused-parameter",
            "-c",
            "platform/jitter.c",
            "-o",
        ])
        .arg(&obj)
        .status()
        .expect("target C compiler");
    assert!(status.success(), "failed to compile the pinned Jitter RNG");
    // An object at the very end of a static link still needs libc.
    println!("cargo:rustc-link-arg-bins=-lc");
}
