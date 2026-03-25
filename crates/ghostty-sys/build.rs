use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=wrapper.h");
    println!("cargo:rerun-if-env-changed=GHOSTTY_ZIG");
    println!("cargo:rerun-if-env-changed=ZIG");
    println!("cargo:rerun-if-env-changed=GHOSTTY_DOCS_ONLY");

    let manifest_dir =
        PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("missing CARGO_MANIFEST_DIR"));
    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("missing OUT_DIR"));
    let docs_bindings = manifest_dir.join("bindings/bindings-docs.rs");
    println!("cargo:rerun-if-changed={}", docs_bindings.display());
    if env::var_os("GHOSTTY_DOCS_ONLY").is_some() {
        fs::copy(&docs_bindings, out_dir.join("bindings.rs"))
            .expect("failed to copy docs bindings");
        return;
    }

    let workspace_root = manifest_dir
        .parent()
        .and_then(Path::parent)
        .expect("ghostty-sys must live under crates/");
    let vendor_dir = workspace_root.join("vendor/ghostty");
    if !vendor_dir.exists() {
        panic!(
            "vendored Ghostty source is missing at {}",
            vendor_dir.display()
        );
    }

    emit_rerun_for_dir(&vendor_dir.join("include"));
    emit_rerun_for_dir(&vendor_dir.join("src"));
    println!(
        "cargo:rerun-if-changed={}",
        vendor_dir.join("build.zig").display()
    );
    println!(
        "cargo:rerun-if-changed={}",
        vendor_dir.join("build.zig.zon").display()
    );

    let host = env::var("HOST").expect("missing HOST");
    let target = env::var("TARGET").expect("missing TARGET");
    if host != target {
        panic!("cross-compilation is not supported yet; host={host} target={target}");
    }

    let zig = env::var("GHOSTTY_ZIG")
        .ok()
        .filter(|value| !value.is_empty())
        .or_else(|| env::var("ZIG").ok().filter(|value| !value.is_empty()))
        .unwrap_or_else(|| "zig".to_owned());

    let install_dir = out_dir.join("ghostty-install");
    let local_cache_dir = out_dir.join("zig-local-cache");
    let global_cache_dir = out_dir.join("zig-global-cache");

    let status = Command::new(&zig)
        .current_dir(&vendor_dir)
        .args([
            "build",
            "-Demit-lib-vt=true",
            "-Dversion-string=0.0.0",
            "-Doptimize=ReleaseSafe",
            "-Dsimd=false",
            "--prefix",
        ])
        .arg(&install_dir)
        .args(["--cache-dir"])
        .arg(&local_cache_dir)
        .args(["--global-cache-dir"])
        .arg(&global_cache_dir)
        .status()
        .expect("failed to invoke zig");
    if !status.success() {
        panic!("zig build failed with status {status}");
    }

    let include_dir = vendor_dir.join("include");
    let bindings = bindgen::Builder::default()
        .header(
            manifest_dir
                .join("wrapper.h")
                .to_string_lossy()
                .into_owned(),
        )
        .clang_arg(format!("-I{}", include_dir.display()))
        .allowlist_function("ghostty_.*")
        .allowlist_type("Ghostty.*")
        .allowlist_var("GHOSTTY_.*")
        .rustified_enum("Ghostty.*")
        .derive_default(true)
        .size_t_is_usize(true)
        .parse_callbacks(Box::new(bindgen::CargoCallbacks::new()))
        .generate()
        .expect("failed to generate bindings");
    bindings
        .write_to_file(out_dir.join("bindings.rs"))
        .expect("failed to write bindings");

    println!(
        "cargo:rustc-link-search=native={}",
        install_dir.join("lib").display()
    );
    println!("cargo:rustc-link-lib=static=ghostty-vt");
}

fn emit_rerun_for_dir(dir: &Path) {
    if !dir.exists() {
        return;
    }

    let mut stack = vec![dir.to_path_buf()];
    while let Some(path) = stack.pop() {
        let entries = fs::read_dir(&path).unwrap_or_else(|error| {
            panic!("failed to read {}: {error}", path.display());
        });

        for entry in entries {
            let entry = entry.unwrap_or_else(|error| {
                panic!("failed to read {} entry: {error}", path.display());
            });
            let entry_path = entry.path();
            if entry_path.is_dir() {
                stack.push(entry_path);
            } else {
                println!("cargo:rerun-if-changed={}", entry_path.display());
            }
        }
    }
}
