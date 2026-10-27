use std::path::PathBuf;
use std::process::Command;

fn main() {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let wasm_crate_dir = manifest_dir.parent().unwrap().join("configurator");
    let out_dir = PathBuf::from(std::env::var("OUT_DIR").unwrap());

    let wasm_file = wasm_crate_dir.join("target/wasm32-unknown-unknown/release/configurator.wasm");
    println!("cargo:rerun-if-changed={}", wasm_file.display());
    if !wasm_file.exists() {
        panic!(
            "configurator not found at {}, try doing `cargo xtask configurator` to build it",
            wasm_file.display()
        );
    }

    let status = Command::new("wasm-bindgen")
        .args([
            "--target",
            "web",
            "--out-dir",
            out_dir.to_str().unwrap(),
            "--no-typescript",
            wasm_file.to_str().unwrap(),
        ])
        .status()
        .expect("failed to run wasm-bindgen; is wasm-bindgen-cli installed?");

    assert!(status.success(), "wasm-bindgen failed");
}
