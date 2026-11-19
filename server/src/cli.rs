use std::{ffi::OsString, fmt, process::ExitCode};

use crate::config::{
    ConfigCheckStatus,
    loader::{ConfigLoadOptions, resolve_config},
    paths::ConfigPaths,
    spec::ConfigSpec,
};

pub const USAGE: &str = "Usage:
  cyder-api
  cyder-api serve
  cyder-api check config [--format human|json]
  cyder-api config example [--full]
  cyder-api --help
";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    Serve,
    Help,
    CheckConfig { format: OutputFormat },
    ConfigExample { full: bool },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutputFormat {
    Human,
    Json,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CliError {
    message: &'static str,
}

impl CliError {
    fn new(message: &'static str) -> Self {
        Self { message }
    }
}

impl fmt::Display for CliError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.message)
    }
}

impl std::error::Error for CliError {}

pub fn parse_args(args: impl IntoIterator<Item = OsString>) -> Result<Command, CliError> {
    let args = args
        .into_iter()
        .map(|argument| {
            argument
                .into_string()
                .map_err(|_| CliError::new("arguments must be valid Unicode"))
        })
        .collect::<Result<Vec<_>, _>>()?;
    let args = args.iter().map(String::as_str).collect::<Vec<_>>();
    match args.as_slice() {
        [] => Ok(Command::Serve),
        ["serve"] => Ok(Command::Serve),
        ["-h" | "--help"] => Ok(Command::Help),
        ["config", "example"] => Ok(Command::ConfigExample { full: false }),
        ["config", "example", "--full"] => Ok(Command::ConfigExample { full: true }),
        ["check", "config"] => Ok(Command::CheckConfig {
            format: OutputFormat::Human,
        }),
        ["check", "config", "--format", value] => Ok(Command::CheckConfig {
            format: parse_format(value)?,
        }),
        ["check", "config", value] if value.starts_with("--format=") => Ok(Command::CheckConfig {
            format: parse_format(&value["--format=".len()..])?,
        }),
        ["check"] | ["config"] | ["check", "config", "--format"] => {
            Err(CliError::new("command is incomplete"))
        }
        _ => Err(CliError::new(
            "unknown, duplicate, or extra command argument",
        )),
    }
}

fn parse_format(value: &str) -> Result<OutputFormat, CliError> {
    match value {
        "human" => Ok(OutputFormat::Human),
        "json" => Ok(OutputFormat::Json),
        _ => Err(CliError::new("format must be 'human' or 'json'")),
    }
}

pub fn run_offline(command: Command) -> Option<OfflineResult> {
    match command {
        Command::Serve => None,
        Command::Help => Some(OfflineResult::success(USAGE.to_string())),
        Command::ConfigExample { full } => Some(OfflineResult::success(ConfigSpec::example(full))),
        Command::CheckConfig { format } => Some(match ConfigPaths::current() {
            Ok(paths) => check_config(&paths, format),
            Err(error) => OfflineResult {
                stdout: String::new(),
                stderr: format!("cannot locate config.yaml: {error}\n"),
                exit_code: 2,
            },
        }),
    }
}

pub fn usage_error(error: &CliError) -> OfflineResult {
    OfflineResult {
        stdout: String::new(),
        stderr: format!("error: {error}\n\n{USAGE}"),
        exit_code: 2,
    }
}

pub fn check_config(paths: &ConfigPaths, format: OutputFormat) -> OfflineResult {
    let resolution = match resolve_config(paths, ConfigLoadOptions::default()) {
        Ok(resolution) => resolution,
        Err(_) => {
            return OfflineResult {
                stdout: String::new(),
                stderr: "configuration checker failed internally\n".to_string(),
                exit_code: 2,
            };
        }
    };
    let report = resolution.report();
    let valid = report.status == ConfigCheckStatus::Valid;
    let stdout = match format {
        OutputFormat::Human => report.render_human(),
        OutputFormat::Json => match serde_json::to_string_pretty(&report) {
            Ok(mut output) => {
                output.push('\n');
                output
            }
            Err(_) => {
                return OfflineResult {
                    stdout: String::new(),
                    stderr: "configuration checker failed to render JSON\n".to_string(),
                    exit_code: 2,
                };
            }
        },
    };
    OfflineResult {
        stdout,
        stderr: String::new(),
        exit_code: if valid { 0 } else { 1 },
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OfflineResult {
    pub stdout: String,
    pub stderr: String,
    pub exit_code: u8,
}

impl OfflineResult {
    fn success(stdout: String) -> Self {
        Self {
            stdout,
            stderr: String::new(),
            exit_code: 0,
        }
    }

    pub fn process_exit_code(&self) -> ExitCode {
        ExitCode::from(self.exit_code)
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use crate::config::test_support::{TEST_ENCRYPTION_KEY, TEST_JWT_SECRET};

    use super::*;

    #[test]
    fn parser_accepts_only_the_fixed_command_grammar() {
        let cases = [
            (vec![], Command::Serve),
            (vec!["serve"], Command::Serve),
            (vec!["-h"], Command::Help),
            (vec!["--help"], Command::Help),
            (
                vec!["config", "example"],
                Command::ConfigExample { full: false },
            ),
            (
                vec!["check", "config"],
                Command::CheckConfig {
                    format: OutputFormat::Human,
                },
            ),
            (
                vec!["check", "config", "--format", "human"],
                Command::CheckConfig {
                    format: OutputFormat::Human,
                },
            ),
            (
                vec!["check", "config", "--format=human"],
                Command::CheckConfig {
                    format: OutputFormat::Human,
                },
            ),
            (
                vec!["check", "config", "--format", "json"],
                Command::CheckConfig {
                    format: OutputFormat::Json,
                },
            ),
            (
                vec!["check", "config", "--format=json"],
                Command::CheckConfig {
                    format: OutputFormat::Json,
                },
            ),
        ];
        for (args, expected) in cases {
            assert_eq!(
                parse_args(args.into_iter().map(OsString::from)).unwrap(),
                expected
            );
        }
    }

    #[test]
    fn parser_rejects_incomplete_unknown_duplicate_and_extra_arguments() {
        for args in [
            vec!["check"],
            vec!["config"],
            vec!["check", "config", "--format"],
            vec!["check", "config", "--format", "yaml"],
            vec!["check", "config", "--format=yaml"],
            vec!["check", "config", "--format", "json", "extra"],
            vec!["check", "config", "--format=json", "--format=human"],
            vec!["serve", "extra"],
            vec!["--version"],
            vec!["help"],
            vec!["config", "example", "extra"],
        ] {
            let error = parse_args(args.into_iter().map(OsString::from))
                .expect_err("unsupported arguments must fail");
            let output = usage_error(&error);
            assert_eq!(output.exit_code, 2);
            assert!(output.stdout.is_empty());
            assert!(output.stderr.contains(USAGE));
        }
    }

    #[cfg(unix)]
    #[test]
    fn parser_rejects_non_unicode_without_formatting_raw_bytes() {
        use std::os::unix::ffi::OsStringExt;

        let error = parse_args([OsString::from_vec(vec![0xff, b'x'])])
            .expect_err("non-Unicode arguments must fail");
        assert_eq!(error.to_string(), "arguments must be valid Unicode");
        assert!(!format!("{error:?}").contains("\\xff"));
    }

    #[test]
    fn example_is_exact_and_independent_from_runtime_paths() {
        let result =
            run_offline(Command::ConfigExample { full: false }).expect("example is offline");
        assert_eq!(result.exit_code, 0);
        assert!(result.stderr.is_empty());
        assert_eq!(result.stdout, include_str!("../../config.example.yaml"));
    }

    #[test]
    fn check_human_and_json_share_status_and_default_human_output() {
        let temp_dir = tempfile::tempdir().expect("temporary directory should be created");
        let paths = ConfigPaths::new(temp_dir.path().join("config.yaml"));
        fs::write(
            &paths.user_config_path,
            format!(
                "db_url: test.sqlite\njwt_secret: '{TEST_JWT_SECRET}'\nsecret_encryption:\n  encryption_key: '{TEST_ENCRYPTION_KEY}'\n"
            ),
        )
        .unwrap();

        let default = check_config(&paths, OutputFormat::Human);
        let human = check_config(&paths, OutputFormat::Human);
        let json = check_config(&paths, OutputFormat::Json);
        assert_eq!(default, human);
        assert_eq!(human.exit_code, 0);
        assert!(human.stderr.is_empty());
        assert!(human.stdout.starts_with("Summary\n"));
        assert_eq!(json.exit_code, 0);
        assert!(json.stderr.is_empty());
        let document: serde_json::Value = serde_json::from_str(&json.stdout).unwrap();

        assert_eq!(document["status"], "valid");
    }

    #[test]
    fn invalid_check_still_writes_a_report_to_stdout_with_exit_one() {
        let temp_dir = tempfile::tempdir().expect("temporary directory should be created");
        let paths = ConfigPaths::new(temp_dir.path().join("missing.yaml"));
        let result = check_config(&paths, OutputFormat::Json);
        assert_eq!(result.exit_code, 1);
        assert!(result.stderr.is_empty());
        let document: serde_json::Value = serde_json::from_str(&result.stdout).unwrap();

        assert_eq!(document["status"], "invalid");
        assert!(document["effective_config"].is_null());
    }

    #[test]
    fn shutdown_cross_field_violation_makes_check_config_exit_one() {
        let temp_dir = tempfile::tempdir().expect("temporary directory should be created");
        let paths = ConfigPaths::new(temp_dir.path().join("config.yaml"));
        fs::write(
            &paths.user_config_path,
            format!(
                "db_url: test.sqlite\njwt_secret: '{TEST_JWT_SECRET}'\nsecret_encryption:\n  encryption_key: '{TEST_ENCRYPTION_KEY}'\nshutdown:\n  request_grace_seconds: 20\n  force_cancel_grace_seconds: 10\n  total_timeout_seconds: 30\n"
            ),
        )
        .unwrap();

        let result = check_config(&paths, OutputFormat::Json);
        assert_eq!(result.exit_code, 1);
        assert!(result.stderr.is_empty());
        let document: serde_json::Value = serde_json::from_str(&result.stdout).unwrap();
        assert_eq!(document["status"], "invalid");
        assert!(document["effective_config"].is_null());
        assert!(
            document["diagnostics"]
                .as_array()
                .unwrap()
                .iter()
                .any(|item| {
                    item["field"] == "shutdown.total_timeout_seconds"
                        && item["message"].as_str().is_some_and(|message| {
                            message
                                .contains("must be greater than the sum of request_grace_seconds")
                        })
                })
        );
    }
}
