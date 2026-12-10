//! Resource-compilation decisions shared by `build.rs` and the packaging tests.
//!
//! `build.rs` is not a test target, so the decisions it makes live here:
//! which resource compiler a target environment needs, the exact command line
//! for each, where the compiler is looked up, and the warning a missing
//! compiler must produce instead of an error. `tests/packaging.rs` includes
//! this module through `#[path]`, so the gating is exercised by `cargo test`
//! on any host.

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

/// The resource compiler a Windows target needs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResourceCompiler {
    /// `rc.exe` from the Windows SDK, for MSVC targets.
    Msvc,
    /// `windres` from binutils-mingw, for GNU targets.
    Gnu,
}

impl ResourceCompiler {
    /// The compiler for a `CARGO_CFG_TARGET_ENV` value, if resources apply.
    pub fn for_target_env(target_env: &str) -> Option<Self> {
        match target_env {
            "msvc" => Some(Self::Msvc),
            "gnu" => Some(Self::Gnu),
            _ => None,
        }
    }

    /// The executable name looked up in `PATH`.
    pub fn program(self) -> &'static str {
        match self {
            Self::Msvc => "rc",
            Self::Gnu => "windres",
        }
    }

    /// The environment variable that overrides this compiler's path.
    ///
    /// They are distinct on purpose: a Visual Studio prompt exports `RC` as
    /// `rc.exe`, and feeding that to the GNU argument style would turn the
    /// documented warning path into a hard build failure.
    pub fn override_env(self) -> &'static str {
        match self {
            Self::Msvc => "RC",
            Self::Gnu => "WINDRES",
        }
    }

    /// The compiled resource object written to `OUT_DIR`.
    pub fn output_name(self) -> &'static str {
        match self {
            Self::Msvc => "kern.res",
            Self::Gnu => "kern-resource.o",
        }
    }

    /// Arguments that compile `kern.rc` into a COFF resource object.
    ///
    /// `include_dirs` holds the `windows/` directory (the `.rc` references
    /// `assets/kern.ico` relative to it) and `OUT_DIR` (the generated
    /// `kern-version.h` and `KernApp.manifest`). For GNU targets the windres
    /// BFD target is pinned from `target_arch` so a 32-bit windres cannot emit
    /// an object the 64-bit linker rejects.
    pub fn compile_args(
        self,
        rc: &Path,
        include_dirs: &[&Path],
        output: &Path,
        target_arch: &str,
    ) -> Vec<OsString> {
        match self {
            Self::Msvc => {
                let mut args: Vec<OsString> = vec!["/nologo".into(), "/fo".into(), output.into()];
                for dir in include_dirs {
                    args.push(format!("/I{}", dir.display()).into());
                }
                args.push(rc.into());
                args
            }
            Self::Gnu => {
                let mut args: Vec<OsString> = vec![
                    "--input".into(),
                    rc.into(),
                    "--output".into(),
                    output.into(),
                    "--output-format=coff".into(),
                ];
                for dir in include_dirs {
                    args.push("--include-dir".into());
                    args.push((*dir).into());
                }
                if let Some(target) = windres_target(target_arch) {
                    args.push(format!("--target={target}").into());
                }
                args
            }
        }
    }

    /// Arguments the linker needs to take the compiled resources.
    ///
    /// MSVC also disables link.exe's own manifest generation: the manifest is
    /// already a resource in the `.res`, and letting the linker merge its
    /// default manifest on top can fail the merge.
    pub fn linker_args(self, output: &Path) -> Vec<OsString> {
        match self {
            Self::Msvc => vec![output.into(), "/MANIFEST:NO".into()],
            Self::Gnu => vec![output.into()],
        }
    }

    /// The warning printed when the compiler is not installed.
    ///
    /// The build must still succeed: the Linux GNU cross-check has no
    /// `windres`, and only the Windows package actually needs the resources.
    pub fn missing_warning(self, target: &str) -> String {
        format!(
            "kern-shell: no `{}` resource compiler found for {target}; \
             building without icon, version info and manifest. \
             Install it or set {} to its path.",
            self.program(),
            self.override_env()
        )
    }
}

/// The windres BFD target for a rustc architecture.
///
/// `None` means unknown: windres then falls back to its own default, which is
/// what the previous behaviour was.
pub fn windres_target(target_arch: &str) -> Option<&'static str> {
    match target_arch {
        "x86_64" => Some("pe-x86-64"),
        "x86" => Some("pe-i386"),
        "aarch64" => Some("pe-aarch64"),
        _ => None,
    }
}

/// `name` and `name.exe` in every `PATH` entry, in order.
pub fn path_candidates(path: Option<&OsStr>, name: &str) -> Vec<PathBuf> {
    let Some(path) = path else {
        return Vec::new();
    };
    let mut candidates = Vec::new();
    for dir in std::env::split_paths(path) {
        candidates.push(dir.join(name));
        candidates.push(dir.join(format!("{name}.exe")));
    }
    candidates
}

/// The first candidate accepted by `exists`, in priority order.
pub fn first_existing(
    candidates: Vec<PathBuf>,
    mut exists: impl FnMut(&Path) -> bool,
) -> Option<PathBuf> {
    candidates.into_iter().find(|candidate| exists(candidate))
}

/// `rc.exe` candidates from a Windows SDK install, in priority order.
///
/// `sdk_versions` are the directory names under `Windows Kits\10\bin`; they
/// are ordered numerically (see [`newest_sdk_first`]), not lexicographically.
pub fn msvc_rc_candidates(
    sdk_dir: Option<&OsStr>,
    sdk_version: Option<&OsStr>,
    program_files_x86: Option<&OsStr>,
    sdk_versions: &[String],
) -> Vec<PathBuf> {
    let mut candidates = Vec::new();
    if let Some(sdk_dir) = sdk_dir {
        // A developer prompt exports both; WindowsSDKVersion usually ends in `\`.
        candidates.push(
            PathBuf::from(sdk_dir)
                .join("bin")
                .join(sdk_version.unwrap_or_default())
                .join("x64")
                .join("rc.exe"),
        );
    }
    if let Some(program_files_x86) = program_files_x86 {
        let kits = PathBuf::from(program_files_x86)
            .join("Windows Kits")
            .join("10")
            .join("bin");
        for version in newest_sdk_first(sdk_versions) {
            candidates.push(kits.join(version).join("x64").join("rc.exe"));
        }
    }
    candidates
}

/// SDK version directory names, newest first, compared numerically.
///
/// Lexicographic order would rank `10.0.9999.0` above `10.0.22621.0`.
pub fn newest_sdk_first(versions: &[String]) -> Vec<String> {
    let mut sorted: Vec<String> = versions.to_vec();
    sorted.sort_by_key(|version| version_key(version));
    sorted.reverse();
    sorted
}

fn version_key(version: &str) -> Vec<u64> {
    version
        .split('.')
        .map(|part| part.parse().unwrap_or(0))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn args(args: Vec<OsString>) -> Vec<String> {
        args.into_iter()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect()
    }

    #[test]
    fn target_env_selects_the_resource_compiler() {
        assert_eq!(
            ResourceCompiler::for_target_env("msvc"),
            Some(ResourceCompiler::Msvc)
        );
        assert_eq!(
            ResourceCompiler::for_target_env("gnu"),
            Some(ResourceCompiler::Gnu)
        );
    }

    #[test]
    fn non_windows_and_unknown_envs_mean_no_resources() {
        for env in ["", "musl", "uwp", "msvc-gnu"] {
            assert_eq!(
                ResourceCompiler::for_target_env(env),
                None,
                "target env {env:?} must not try to compile resources"
            );
        }
    }

    #[test]
    fn each_compiler_has_its_own_program_output_and_override() {
        assert_eq!(ResourceCompiler::Msvc.program(), "rc");
        assert_eq!(ResourceCompiler::Gnu.program(), "windres");
        assert_ne!(
            ResourceCompiler::Msvc.output_name(),
            ResourceCompiler::Gnu.output_name()
        );
        assert_eq!(ResourceCompiler::Msvc.override_env(), "RC");
        assert_eq!(ResourceCompiler::Gnu.override_env(), "WINDRES");
        // A VS prompt's RC=rc.exe must never be fed windres arguments.
        assert_ne!(ResourceCompiler::Gnu.override_env(), "RC");
    }

    #[test]
    fn msvc_compiles_with_rc_and_disables_the_linker_manifest() {
        let rc = Path::new(r"C:\repo\windows\kern.rc");
        let include = Path::new(r"C:\repo\windows");
        let out_dir = Path::new(r"C:\build\out");
        let output = Path::new(r"C:\build\kern.res");
        let compile =
            args(ResourceCompiler::Msvc.compile_args(rc, &[include, out_dir], output, "x86_64"));
        assert_eq!(
            compile,
            vec![
                "/nologo",
                "/fo",
                r"C:\build\kern.res",
                r"/IC:\repo\windows",
                r"/IC:\build\out",
                r"C:\repo\windows\kern.rc",
            ]
        );
        let link = args(ResourceCompiler::Msvc.linker_args(output));
        assert_eq!(link, vec![r"C:\build\kern.res", "/MANIFEST:NO"]);
    }

    #[test]
    fn gnu_compiles_with_windres_and_links_the_object() {
        let rc = Path::new("/repo/windows/kern.rc");
        let include = Path::new("/repo/windows");
        let out_dir = Path::new("/build/out");
        let output = Path::new("/build/kern-resource.o");
        let compile =
            args(ResourceCompiler::Gnu.compile_args(rc, &[include, out_dir], output, "x86_64"));
        assert_eq!(
            compile,
            vec![
                "--input",
                "/repo/windows/kern.rc",
                "--output",
                "/build/kern-resource.o",
                "--output-format=coff",
                "--include-dir",
                "/repo/windows",
                "--include-dir",
                "/build/out",
                "--target=pe-x86-64",
            ]
        );
        assert_eq!(
            args(ResourceCompiler::Gnu.linker_args(output)),
            vec!["/build/kern-resource.o"]
        );
    }

    #[test]
    fn windres_target_is_pinned_to_the_rustc_architecture() {
        assert_eq!(windres_target("x86_64"), Some("pe-x86-64"));
        assert_eq!(windres_target("x86"), Some("pe-i386"));
        assert_eq!(windres_target("aarch64"), Some("pe-aarch64"));
        assert_eq!(windres_target("riscv64"), None);
        // An unknown architecture keeps windres' own default instead of failing.
        let args = args(ResourceCompiler::Gnu.compile_args(
            Path::new("kern.rc"),
            &[],
            Path::new("kern-resource.o"),
            "riscv64",
        ));
        assert!(
            !args.iter().any(|arg| arg.starts_with("--target=")),
            "{args:?}"
        );
    }

    #[test]
    fn path_candidates_check_name_and_exe_per_entry_in_order() {
        let path = std::env::join_paths(["/one", "/two"]).expect("join");
        assert_eq!(
            path_candidates(Some(&path), "rc"),
            vec![
                PathBuf::from("/one/rc"),
                PathBuf::from("/one/rc.exe"),
                PathBuf::from("/two/rc"),
                PathBuf::from("/two/rc.exe"),
            ]
        );
        assert!(path_candidates(None, "rc").is_empty());
    }

    #[test]
    fn sdk_versions_sort_numerically_not_lexicographically() {
        let versions = vec![
            "10.0.9999.0".to_string(),
            "10.0.19041.0".to_string(),
            "10.0.22621.0".to_string(),
        ];
        assert_eq!(
            newest_sdk_first(&versions),
            vec![
                "10.0.22621.0".to_string(),
                "10.0.19041.0".to_string(),
                "10.0.9999.0".to_string(),
            ]
        );
    }

    #[test]
    fn msvc_rc_candidates_prefer_the_sdk_env_then_the_newest_kit() {
        let sdk_dir = OsStr::new(r"C:\Program Files (x86)\Windows Kits\10");
        let sdk_version = OsStr::new("10.0.19041.0");
        let program_files = OsStr::new(r"C:\Program Files (x86)");
        let versions = vec!["10.0.19041.0".to_string(), "10.0.22621.0".to_string()];
        let candidates = msvc_rc_candidates(
            Some(sdk_dir),
            Some(sdk_version),
            Some(program_files),
            &versions,
        );
        // Compare component tails: path separators are host-specific.
        let expected = ["10.0.19041.0", "10.0.22621.0", "10.0.19041.0"];
        for (candidate, version) in candidates.iter().take(3).zip(expected) {
            assert!(
                candidate.ends_with(Path::new(version).join("x64").join("rc.exe")),
                "{candidate:?}"
            );
        }
        assert!(msvc_rc_candidates(None, None, None, &[]).is_empty());
    }

    #[test]
    fn first_existing_takes_the_first_match() {
        let candidates = vec![PathBuf::from("/a/rc"), PathBuf::from("/b/rc")];
        assert_eq!(
            first_existing(candidates.clone(), |path| path.ends_with("b/rc")),
            Some(PathBuf::from("/b/rc"))
        );
        assert_eq!(first_existing(candidates, |_| false), None);
        assert_eq!(first_existing(Vec::new(), |_| true), None);
    }

    #[test]
    fn missing_compiler_warns_with_its_own_override_variable() {
        let gnu = ResourceCompiler::Gnu.missing_warning("x86_64-pc-windows-gnu");
        assert!(gnu.contains("windres"), "{gnu}");
        assert!(gnu.contains("x86_64-pc-windows-gnu"), "{gnu}");
        assert!(gnu.contains("without"), "{gnu}");
        assert!(gnu.contains("WINDRES"), "{gnu}");
        assert!(!gnu.contains("error"), "{gnu}");
        let msvc = ResourceCompiler::Msvc.missing_warning("x86_64-pc-windows-msvc");
        assert!(msvc.contains("rc"), "{msvc}");
        assert!(msvc.contains("RC"), "{msvc}");
    }
}
