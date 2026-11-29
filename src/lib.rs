//! Moteur de `kspectrum` : calcul exact du spectre des cardinalités de classes k
//! sur un flux JSON Lines, avec une mémoire bornée et un déversement sur disque.

pub mod cli;
pub mod config;
pub mod exit;
pub mod input;
pub mod log;

use std::ffi::OsString;
use std::io::{BufRead, Write};

use clap::Parser;
use clap::error::ErrorKind;

use crate::cli::{Cli, Command};
use crate::config::{Config, ConfigFile, UsageError};
use crate::input::{InputSpec, Reader};
use crate::log::{LogLevel, Logger};

/// Exécute `kspectrum` avec ces arguments (le premier est le nom du programme)
/// sur ces flux, et renvoie le code de sortie.
pub fn run<I, T>(
    args: I,
    stdin: &mut dyn BufRead,
    stdout: &mut dyn Write,
    stderr: &mut dyn Write,
) -> u8
where
    I: IntoIterator<Item = T>,
    T: Into<OsString> + Clone,
{
    let cli = match Cli::try_parse_from(args) {
        Ok(cli) => cli,
        Err(err) => {
            return match err.kind() {
                ErrorKind::DisplayHelp | ErrorKind::DisplayVersion => {
                    let _ = write!(stdout, "{}", err.render());
                    exit::SUCCESS
                }
                _ => usage_error(stderr, &UsageError(clap_message(&err))),
            };
        }
    };

    match &cli.command {
        Some(Command::Compare { .. }) => {
            let mut log = Logger::new(cli.log_level.unwrap_or_default(), stderr);
            not_implemented(&mut log, "compare")
        }
        None => {
            let config = match load_config(&cli) {
                Ok(config) => config,
                Err(err) => return usage_error(stderr, &err),
            };
            let mut log = Logger::new(config.log_level, stderr);
            let mut reader = Reader::new(stdin, InputSpec::from_config(&config));
            for record in &mut reader {
                if let Err(err) = record {
                    let fields = err.fields();
                    let fields: Vec<(&str, &str)> =
                        fields.iter().map(|(k, v)| (*k, v.as_str())).collect();
                    log.log(LogLevel::Error, err.code(), &fields);
                    return exit::RUNTIME_ERROR;
                }
            }
            not_implemented(&mut log, "report")
        }
    }
}

fn load_config(cli: &Cli) -> Result<Config, UsageError> {
    let file = match &cli.config {
        Some(path) => ConfigFile::load(path)?,
        None => ConfigFile::default(),
    };
    Config::resolve(cli, file)
}

/// Écrit l'erreur d'usage sur une ligne (toujours visible : niveau error).
fn usage_error(stderr: &mut dyn Write, err: &UsageError) -> u8 {
    Logger::new(LogLevel::Error, stderr).log(LogLevel::Error, "USAGE", &[("message", &err.0)]);
    exit::USAGE_ERROR
}

fn not_implemented(log: &mut Logger<&mut dyn Write>, what: &str) -> u8 {
    let message = format!("{what} is not implemented yet");
    log.log(LogLevel::Error, "NOT_IMPLEMENTED", &[("message", &message)]);
    exit::RUNTIME_ERROR
}

/// Message d'une erreur clap ramené à une ligne, sans le préfixe `error: `.
fn clap_message(err: &clap::Error) -> String {
    let rendered = err.render().to_string();
    let line = rendered
        .lines()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("invalid arguments");
    line.trim().trim_start_matches("error: ").to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run_args(args: &[&str]) -> (u8, String, String) {
        run_with_stdin(args, "")
    }

    fn run_with_stdin(args: &[&str], stdin: &str) -> (u8, String, String) {
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = run(
            std::iter::once("kspectrum").chain(args.iter().copied()),
            &mut stdin.as_bytes(),
            &mut out,
            &mut err,
        );
        (
            code,
            String::from_utf8(out).unwrap(),
            String::from_utf8(err).unwrap(),
        )
    }

    #[test]
    fn usage_errors_are_one_logfmt_line_on_stderr() {
        for args in [
            &["-q", "age", "--foo"][..],
            &["-q", "age", "-l", "verbose"],
            &["-q", "age", "-t", "abc"],
            &["-i", "id"],
            &["-q", "age", "-c", "absent.yaml"],
        ] {
            let (code, out, err) = run_args(args);
            assert_eq!(code, exit::USAGE_ERROR, "{args:?}");
            assert!(out.is_empty(), "{args:?}");
            assert_eq!(err.lines().count(), 1, "{args:?}: {err}");
            assert!(
                err.starts_with("level=error code=USAGE message="),
                "{args:?}: {err}"
            );
        }
    }

    #[test]
    fn version_and_help_go_to_stdout() {
        let (code, out, err) = run_args(&["--version"]);
        assert_eq!(
            (code, out.as_str(), err.as_str()),
            (0, "kspectrum 0.1.0\n", "")
        );
        let (code, out, _) = run_args(&["--help"]);
        assert_eq!(code, 0);
        assert!(out.contains("--quasi-identifier"));
    }

    #[test]
    fn input_errors_exit_with_code_1_and_one_line() {
        let (code, out, err) = run_with_stdin(&["-q", "cp"], "{\"cp\":\"a\"}\n{\"cp\":\n");
        assert_eq!((code, out.as_str()), (exit::RUNTIME_ERROR, ""));
        assert_eq!(err, "level=error code=INVALID_JSON line=2\n");
    }

    #[test]
    fn compare_takes_two_files() {
        assert_eq!(run_args(&["compare", "a.json"]).0, exit::USAGE_ERROR);
        assert_eq!(
            run_args(&["compare", "a.json", "b.json", "-q", "x"]).0,
            exit::USAGE_ERROR
        );
    }
}
