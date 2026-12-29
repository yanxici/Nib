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
            Component::ParentDir => {
                if !matches!(
                    out.components().next_back(),
                    None | Some(Component::RootDir | Component::Prefix(_))
                ) {
                    out.pop();
                }
            }
            other => out.push(other.as_os_str()),
        }
    }
    if out.as_os_str().is_empty() {
        PathBuf::from(".")
    } else {
        out
    }
}

pub fn resolve_cli_path(raw: &str, cwd: Option<&Path>) -> PathBuf {
    let path = Path::new(raw);
    if path.is_absolute() {
        normalize_lexical(path)
    } else if let Some(base) = cwd {
        normalize_lexical(&base.join(path))
    } else {
        normalize_lexical(path)
    }
}

pub fn parse_cli_args(args: &[String], cwd: Option<&Path>) -> CliOutcome {
    let mut config = CliConfig::default();
    let mut end_of_options = false;

    for arg in args {
        if end_of_options {
            config.initial_paths.push(resolve_cli_path(arg, cwd));
            continue;
        }
        match arg.as_str() {
            "--" => {
                end_of_options = true;
            }
            "-h" | "--help" => {
                return CliOutcome::ExitSuccess(help_text());
            }
            "-V" | "--version" => {
                return CliOutcome::ExitSuccess(version_text());
            }
            "--sample" => {
                config.open_sample = true;
            }
            "--welcome" => {
                config.open_welcome = true;
            }
            _ if arg.starts_with('-') => {
                let candidate = resolve_cli_path(arg, cwd);
                if candidate.exists() {
                    config.initial_paths.push(candidate);
                } else {
                    return CliOutcome::ExitError {
                        code: 2,
                        message: format!(
                            "Unknown option: {arg}\nRun `Nib --help` for usage information."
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
}
