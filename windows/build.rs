//! Links version information and a manifest into the Windows app or agent.

use std::path::PathBuf;
use std::process::Command;
use std::{env, fs};

fn main() {
    println!("cargo:rerun-if-changed=../../windows");
    if env::var_os("CARGO_CFG_WINDOWS").is_none() {
        return;
    }
    let out = PathBuf::from(env::var("OUT_DIR").unwrap());
    let (manifest, manifest_id, file_type, filename, link_target) = match env!("CARGO_PKG_NAME") {
        "belt-app" => (
            include_str!("app.manifest"),
            "1",
            "1",
            "utilitybelt.exe",
            "bins",
        ),
        "belt-agent" => (
            include_str!("agent.manifest"),
            "2",
            "2",
            "UtilityBelt.asi",
            "cdylib",
        ),
        package => panic!("unexpected package: {package}"),
    };

    let version = env::var("CARGO_PKG_VERSION").unwrap();
    let release = version.split(['-', '+']).next().unwrap();
    let windows_version = format!("{release}.0");
    fs::write(
        out.join("utilitybelt.manifest"),
        manifest.replace("ASSEMBLY_VERSION", &windows_version),
    )
    .unwrap();
    let text = include_str!("utilitybelt.rc")
        .replace("MANIFEST_ID", manifest_id)
        .replace("FILE_TYPE", file_type)
        .replace("ORIGINAL_FILENAME", filename)
        .replace("VERSION_NUMBERS", &windows_version.replace('.', ","))
        .replace("VERSION_TEXT", &version);
    let script = out.join("utilitybelt.rc");
    fs::write(&script, text).unwrap();

    // llvm-rc looks for the manifest in its working directory.
    let resource = out.join("utilitybelt.res");
    let mut compiler = Command::new("llvm-rc");
    compiler.current_dir(&out).arg("/no-preprocess");
    let status = compiler.arg("/fo").arg(&resource).arg(&script).status();
    let status = status.expect("llvm-rc must be on PATH");
    assert!(status.success(), "llvm-rc failed");
    // The linker takes a .res file as an input.
    println!("cargo:rustc-link-arg-{link_target}={}", resource.display());
}
