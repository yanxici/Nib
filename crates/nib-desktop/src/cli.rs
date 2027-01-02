use std::ffi::{OsStr, OsString};
use std::path::{Component, Path, PathBuf};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CliConfig {
    pub initial_paths: Vec<PathBuf>,
    pub open_sample: bool,
    pub open_welcome: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CliOutcome {
    Launch(CliConfig),
    ExitSuccess(String),
    ExitError { code: u8, message: String },
}

pub fn help_text() -> String {
    format!(
        "Nib {}\nNative Rust GPUI Markdown & text workbench\n\n\
         USAGE:\n  Nib [OPTIONS] [--] [PATH...]\n\n\
         OPTIONS:\n  \
         -h, --help       Print help information\n  \
         -V, --version    Print version information\n  \
             --sample     Open the built-in writing guide\n  \
             --welcome    Start on the welcome view\n",
        env!("CARGO_PKG_VERSION")
    )
}

pub fn version_text() -> String {
    format!("Nib {}", env!("CARGO_PKG_VERSION"))
}

fn normalize_lexical(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => match out.components().next_back() {
                Some(Component::Normal(_)) => {
                    out.pop();
                }
                Some(Component::RootDir | Component::Prefix(_)) => {}
                None | Some(Component::ParentDir) => {
                    out.push(Component::ParentDir.as_os_str());
                }
                Some(Component::CurDir) => unreachable!("CurDir is never pushed"),
            },
            other => out.push(other.as_os_str()),
        }
    }
    if out.as_os_str().is_empty() {
        PathBuf::from(".")
    } else {
        out
    }
}

pub fn resolve_cli_path(raw: &OsStr, cwd: Option<&Path>) -> PathBuf {
    let path = Path::new(raw);
    if path.is_absolute() {
        return normalize_lexical(path);
    }
    #[cfg(windows)]
    if path.components().any(|c| matches!(c, Component::Prefix(_))) {
        // Resolve Windows drive-relative paths (e.g. `D:foo.md`) via GetFullPathNameW.
        return std::path::absolute(path)
            .map(|p| normalize_lexical(&p))
            .unwrap_or_else(|_| normalize_lexical(path));
    }
    if let Some(base) = cwd {
        normalize_lexical(&base.join(path))
    } else {
        normalize_lexical(path)
    }
}

pub fn parse_cli_args(args: &[OsString], cwd: Option<&Path>) -> CliOutcome {
    let mut config = CliConfig::default();
    let mut end_of_options = false;

    for arg in args {
        if arg.is_empty() {
            continue;
        }
        if end_of_options {
            config.initial_paths.push(resolve_cli_path(arg, cwd));
            continue;
        }
        match arg.to_str() {
            Some("--") => {
                end_of_options = true;
            }
            Some("-h" | "--help") => {
                return CliOutcome::ExitSuccess(help_text());
            }
            Some("-V" | "--version") => {
                return CliOutcome::ExitSuccess(version_text());
            }
            Some("--sample") => {
                config.open_sample = true;
            }
            Some("--welcome") => {
                config.open_welcome = true;
            }
            _ if arg.as_encoded_bytes().starts_with(b"-") => {
                let candidate = resolve_cli_path(arg, cwd);
                if candidate.exists() {
                    config.initial_paths.push(candidate);
                } else {
                    return CliOutcome::ExitError {
                        code: 2,
                        message: format!(
                            "Unknown option: {}\nRun `Nib --help` for usage information.",
                            arg.to_string_lossy()
                        ),
                    };
                }
            }
            _ => {
                config.initial_paths.push(resolve_cli_path(arg, cwd));
            }
        }
    }

    CliOutcome::Launch(config)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static TEST_COUNTER: AtomicUsize = AtomicUsize::new(0);

    fn temp_dir() -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "nib_cli_test_{}_{}",
            std::process::id(),
            TEST_COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn help_and_version_flags_return_exit_success() {
        for flag in ["-h", "--help"] {
            let out = parse_cli_args(&[flag.into()], None);
            match out {
                CliOutcome::ExitSuccess(msg) => {
                    assert!(msg.contains("USAGE:"));
                    assert!(msg.contains("--sample"));
                }
                other => panic!("expected ExitSuccess for {flag}, got {other:?}"),
            }
        }
        for flag in ["-V", "--version"] {
            let out = parse_cli_args(&[flag.into()], None);
            assert_eq!(out, CliOutcome::ExitSuccess(version_text()));
        }
    }

    #[test]
    fn unknown_flag_returns_exit_code_2() {
        let out = parse_cli_args(&["--definitely-unknown".into()], None);
        match out {
            CliOutcome::ExitError { code, message } => {
                assert_eq!(code, 2);
                assert!(message.contains("--definitely-unknown"));
            }
            other => panic!("expected ExitError, got {other:?}"),
        }
    }

    #[test]
    fn double_dash_treats_dash_prefixed_names_as_paths() {
        let cwd = temp_dir();
        let out = parse_cli_args(&["--".into(), "-notes.md".into()], Some(&cwd));
        assert_eq!(
            out,
            CliOutcome::Launch(CliConfig {
                initial_paths: vec![cwd.join("-notes.md")],
                open_sample: false,
                open_welcome: false,
            })
        );
        let _ = fs::remove_dir_all(&cwd);
    }

    #[test]
    fn existing_dash_prefixed_file_without_double_dash_is_opened() {
        let cwd = temp_dir();
        let dash_file = cwd.join("-existing.md");
        fs::write(&dash_file, "# hello").unwrap();

        let out = parse_cli_args(&["-existing.md".into()], Some(&cwd));
        assert_eq!(
            out,
            CliOutcome::Launch(CliConfig {
                initial_paths: vec![dash_file],
                open_sample: false,
                open_welcome: false,
            })
        );
        let _ = fs::remove_dir_all(&cwd);
    }

    #[test]
    fn relative_paths_are_absolutized_against_cwd_and_keep_parent() {
        let cwd = temp_dir();
        let out = parse_cli_args(&["README.md".into(), "./sub/../note.md".into()], Some(&cwd));
        match out {
            CliOutcome::Launch(cfg) => {
                assert_eq!(cfg.initial_paths.len(), 2);
                assert_eq!(cfg.initial_paths[0], cwd.join("README.md"));
                assert_eq!(cfg.initial_paths[1], cwd.join("note.md"));
                assert_eq!(cfg.initial_paths[0].parent(), Some(cwd.as_path()));
            }
            other => panic!("expected Launch, got {other:?}"),
        }
        let _ = fs::remove_dir_all(&cwd);
    }

    #[test]
    fn sample_and_welcome_preserve_initial_paths() {
        let cwd = temp_dir();
        let out = parse_cli_args(
            &["--sample".into(), "--welcome".into(), "doc.md".into()],
            Some(&cwd),
        );
        assert_eq!(
            out,
            CliOutcome::Launch(CliConfig {
                initial_paths: vec![cwd.join("doc.md")],
                open_sample: true,
                open_welcome: true,
            })
        );
        let _ = fs::remove_dir_all(&cwd);
    }

    #[test]
    fn leading_parent_dir_preserved_without_cwd() {
        let out = parse_cli_args(&["../notes.md".into(), "../../a/../b.md".into()], None);
        assert_eq!(
            out,
            CliOutcome::Launch(CliConfig {
                initial_paths: vec![PathBuf::from("../notes.md"), PathBuf::from("../../b.md")],
                open_sample: false,
                open_welcome: false,
            })
        );
    }

    #[test]
    fn empty_args_are_ignored_before_and_after_double_dash() {
        let cwd = temp_dir();
        let out = parse_cli_args(
            &[
                "".into(),
                "a.md".into(),
                "--".into(),
                "".into(),
                "-b.md".into(),
            ],
            Some(&cwd),
        );
        assert_eq!(
            out,
            CliOutcome::Launch(CliConfig {
                initial_paths: vec![cwd.join("a.md"), cwd.join("-b.md")],
                open_sample: false,
                open_welcome: false,
            })
        );
        let _ = fs::remove_dir_all(&cwd);
    }

    #[cfg(windows)]
    #[test]
    fn unpaired_surrogate_arg_is_preserved_without_panic() {
        use std::os::windows::ffi::OsStringExt;

        let cwd = temp_dir();
        let bad = OsString::from_wide(&[0xD800, b'.' as u16, b'm' as u16, b'd' as u16]);
        let out = parse_cli_args(std::slice::from_ref(&bad), Some(&cwd));
        assert_eq!(
            out,
            CliOutcome::Launch(CliConfig {
                initial_paths: vec![cwd.join(&bad)],
                open_sample: false,
                open_welcome: false,
            })
        );
        let _ = fs::remove_dir_all(&cwd);
    }

    #[cfg(windows)]
    #[test]
    fn drive_relative_path_is_absolutized() {
        let cwd = std::env::current_dir().unwrap();
        let Some(Component::Prefix(prefix)) = cwd.components().next() else {
            return;
        };
        let mut raw = OsString::from(prefix.as_os_str());
        raw.push("foo.md");
        let resolved = resolve_cli_path(&raw, None);
        assert!(
            resolved.is_absolute(),
            "expected absolute path, got {resolved:?}"
        );
        assert_eq!(resolved.file_name(), Some(OsStr::new("foo.md")));
    }
}
