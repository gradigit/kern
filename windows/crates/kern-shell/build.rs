//! Embed `windows/kern.rc` (icon, version info and application manifest) into
//! the Windows executable.
//!
//! Resources are optional on purpose: the Linux cross-check for
//! `x86_64-pc-windows-gnu` has no `windres`, and that build must still succeed
//! with a `cargo:warning` explaining what is missing. Only a build that finds
//! the resource compiler embeds anything; non-Windows targets skip resources
//! entirely.
//!
//! The version-dependent inputs (`kern-version.h`, the manifest identity) are
//! generated from `CARGO_PKG_VERSION` here, never hand-maintained.

#[path = "build_support/resource.rs"]
mod resource;
#[path = "build_support/version.rs"]
mod version;

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use resource::ResourceCompiler;

fn main() {
    let crate_dir = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let windows_dir = crate_dir
        .ancestors()
        .nth(2)
        .map(Path::to_path_buf)
        .unwrap_or_else(|| crate_dir.clone());

    for watched in [
        PathBuf::from("build.rs"),
        PathBuf::from("build_support/resource.rs"),
        PathBuf::from("build_support/version.rs"),
        windows_dir.join("kern.rc"),
        windows_dir.join("AppManifest.xml"),
        windows_dir.join("assets/kern.ico"),
    ] {
        println!("cargo:rerun-if-changed={}", watched.display());
    }
    // A resource compiler installed or exported after a warning must rerun
    // this script, not reuse the cached decision.
    println!("cargo:rerun-if-env-changed=RC");
    println!("cargo:rerun-if-env-changed=WINDRES");
    println!("cargo:rerun-if-env-changed=WindowsSdkDir");
    println!("cargo:rerun-if-env-changed=WindowsSDKVersion");
    println!("cargo:rerun-if-env-changed=ProgramFiles(x86)");

    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let target = env::var("TARGET").unwrap_or_default();
    let target_arch = env::var("CARGO_CFG_TARGET_ARCH").unwrap_or_default();
    let out_dir = PathBuf::from(env::var_os("OUT_DIR").expect("OUT_DIR"));

    // Render the version-dependent resource inputs. A version that cannot be
    // represented in a Windows resource is a hard error: the resources must
    // never silently carry a truncated version.
    let version = env::var("CARGO_PKG_VERSION").unwrap_or_default();
    let header =
        version::version_header(&version).unwrap_or_else(|error| panic!("kern-shell: {error}"));
    fs::write(out_dir.join("kern-version.h"), header).expect("write kern-version.h");
    let template =
        fs::read_to_string(windows_dir.join("AppManifest.xml")).expect("read AppManifest.xml");
    let manifest = version::render_manifest(&template, &version)
        .unwrap_or_else(|error| panic!("kern-shell: {error}"));
    fs::write(out_dir.join("KernApp.manifest"), manifest).expect("write KernApp.manifest");

    let target_env = env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    let Some(compiler) = ResourceCompiler::for_target_env(&target_env) else {
        println!(
            "cargo:warning=kern-shell: unsupported Windows target env `{target_env}`; \
             building without resources"
        );
        return;
    };

    let Some(program) = find_resource_compiler(compiler) else {
        println!("cargo:warning={}", compiler.missing_warning(&target));
        return;
    };

    let output = out_dir.join(compiler.output_name());
    let rc = windows_dir.join("kern.rc");
    let include_dirs = [windows_dir.as_path(), out_dir.as_path()];
    let status = Command::new(&program)
        .args(compiler.compile_args(&rc, &include_dirs, &output, &target_arch))
        .current_dir(&windows_dir)
        .status();
    match status {
        Ok(status) if status.success() => {}
        Ok(status) => panic!(
            "kern-shell: `{}` failed compiling {} ({status})",
            program.display(),
            rc.display()
        ),
        Err(error) => {
            // A tool that vanished between the lookup and the spawn is the
            // same as a missing one: warn, do not fail the build.
            println!("cargo:warning={}", compiler.missing_warning(&target));
            println!(
                "cargo:warning=kern-shell: could not run `{}`: {error}",
                program.display()
            );
            return;
        }
    }

    for arg in compiler.linker_args(&output) {
        println!("cargo:rustc-link-arg-bins={}", arg.to_string_lossy());
    }
}

/// Explicit override first, then `PATH`, then - for MSVC - the Windows SDK,
/// because rustc finds `link.exe` through the Visual Studio registry while a
/// build script only sees the environment.
fn find_resource_compiler(compiler: ResourceCompiler) -> Option<PathBuf> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Some(overridden) = env::var_os(compiler.override_env()).filter(|value| !value.is_empty())
    {
        candidates.push(PathBuf::from(overridden));
    }
    candidates.extend(resource::path_candidates(
        env::var_os("PATH").as_deref(),
        compiler.program(),
    ));
    if compiler == ResourceCompiler::Msvc {
        let sdk_versions = sdk_version_dirs();
        candidates.extend(resource::msvc_rc_candidates(
            env::var_os("WindowsSdkDir").as_deref(),
            env::var_os("WindowsSDKVersion").as_deref(),
            env::var_os("ProgramFiles(x86)").as_deref(),
            &sdk_versions,
        ));
    }
    resource::first_existing(candidates, |candidate| candidate.is_file())
}

/// The installed Windows SDK version directory names, if any.
fn sdk_version_dirs() -> Vec<String> {
    let Some(program_files_x86) = env::var_os("ProgramFiles(x86)") else {
        return Vec::new();
    };
    let kits = PathBuf::from(program_files_x86)
        .join("Windows Kits")
        .join("10")
        .join("bin");
    let Ok(entries) = fs::read_dir(kits) else {
        return Vec::new();
    };
    entries
        .filter_map(|entry| entry.ok())
        .filter(|entry| entry.path().is_dir())
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect()
}
