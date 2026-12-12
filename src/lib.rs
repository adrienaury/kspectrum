//! Moteur de `kspectrum` : calcul exact du spectre des cardinalités de classes k
//! sur un flux JSON Lines, avec une mémoire bornée et un déversement sur disque.

pub mod budget;
pub mod cli;
pub mod compare;
pub mod config;
pub mod engine;
pub mod exit;
pub mod hash;
pub mod input;
pub mod log;
pub mod report;
pub mod spill;

use std::ffi::OsString;
use std::io::{BufRead, Write};
use std::time::Instant;

use clap::Parser;
use clap::error::ErrorKind;

use crate::cli::{Cli, Command};
use crate::config::{Config, ConfigFile, Output, UsageError};
use crate::engine::{Engine, EngineError};
use crate::hash::Keys;
use crate::input::{InputSpec, Reader};
use crate::log::{LogLevel, Logger};
use crate::report::Report;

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
        Some(Command::Compare { before, after }) => {
            let mut log = Logger::new(cli.log_level.unwrap_or_default(), stderr);
            compare_reports(before, after, stdout, &mut log)
        }
        None => {
            let config = match load_config(&cli) {
                Ok(config) => config,
                Err(err) => return usage_error(stderr, &err),
            };
            let mut log = Logger::new(config.log_level, stderr);
            report(&config, stdin, stdout, &mut log)
        }
    }
}

/// Calcule le rapport et l'écrit ; renvoie le code de sortie.
fn report(
    config: &Config,
    stdin: &mut dyn BufRead,
    stdout: &mut dyn Write,
    log: &mut Logger<&mut dyn Write>,
) -> u8 {
    let started = Instant::now();
    let keys = match Keys::ephemeral() {
        Ok(keys) => keys,
        Err(message) => return fail(log, "RANDOM_ERROR", &[("message", message)]),
    };
    let budget = budget::resolve(config.max_memory);
    let budget_text = budget
        .bytes
        .map_or_else(|| "unlimited".to_owned(), |b| b.to_string());
    log.log(
        LogLevel::Info,
        "MEMORY_BUDGET",
        &[("bytes", &budget_text), ("source", budget.source)],
    );
    let mut engine = Engine::new(config, keys, budget.bytes);
    let mut reader = Reader::new(stdin, InputSpec::from_config(config));
    for record in &mut reader {
        let added = match record {
            Ok(record) => engine.add(&record),
            Err(err) => return fail(log, err.code(), &err.fields()),
        };
        if let Err(err) = added {
            return engine_error(log, &err);
        }
    }
    let skipped = reader.skipped();
    let summary = match engine.finish() {
        Ok(summary) => summary,
        Err(err) => return engine_error(log, &err),
    };
    let report = Report::build(config, &summary, skipped, summary.spilled);

    for alert in &report.alerts {
        let fields = alert.fields();
        log.log(alert.level(), alert.code(), &as_refs(&fields));
    }
    let json = report.to_json();
    match &config.output {
        Output::Stdout => {
            if let Err(e) = stdout
                .write_all(json.as_bytes())
                .and_then(|()| stdout.flush())
            {
                return fail(
                    log,
                    "OUTPUT_IO_ERROR",
                    &[("path", "-".into()), ("message", e.to_string())],
                );
            }
        }
        Output::File(path) => {
            if let Err(e) = std::fs::write(path, json) {
                return fail(
                    log,
                    "OUTPUT_IO_ERROR",
                    &[
                        ("path", path.display().to_string()),
                        ("message", e.to_string()),
                    ],
                );
            }
        }
    }
    log.log(
        LogLevel::Info,
        "DONE",
        &[
            ("records", &report.records.to_string()),
            ("persons", &report.persons.to_string()),
            ("durationMs", &started.elapsed().as_millis().to_string()),
        ],
    );
    if report.min_k_violated() {
        exit::MIN_K_VIOLATED
    } else {
        exit::SUCCESS
    }
}

/// Logue une erreur du moteur (avec son détail en `debug`) et renvoie le code 1.
fn engine_error(log: &mut Logger<&mut dyn Write>, err: &EngineError) -> u8 {
    if let Some(detail) = err.detail() {
        log.log(LogLevel::Debug, err.code(), &[("message", detail)]);
    }
    fail(log, err.code(), &err.fields())
}

/// Logue une erreur d'exécution et renvoie le code 1.
fn fail(log: &mut Logger<&mut dyn Write>, code: &str, fields: &[(&str, String)]) -> u8 {
    log.log(LogLevel::Error, code, &as_refs(fields));
    exit::RUNTIME_ERROR
}

fn as_refs<'a>(fields: &'a [(&'a str, String)]) -> Vec<(&'a str, &'a str)> {
    fields.iter().map(|(k, v)| (*k, v.as_str())).collect()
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

/// Sous-commande `compare` ; renvoie le code de sortie.
fn compare_reports(
    before: &std::path::Path,
    after: &std::path::Path,
    stdout: &mut dyn Write,
    log: &mut Logger<&mut dyn Write>,
) -> u8 {
    let comparison = match compare::compare(before, after) {
        Ok(comparison) => comparison,
        Err(err) => {
            if let Some(detail) = err.detail() {
                log.log(LogLevel::Debug, err.code(), &[("message", detail)]);
            }
            log.log(LogLevel::Error, err.code(), &as_refs(&err.fields()));
            return err.exit_code();
        }
    };
    for alert in &comparison.alerts {
        log.log(alert.level(), alert.code(), &as_refs(&alert.fields()));
    }
    if let Err(e) = stdout
        .write_all(comparison.to_json().as_bytes())
        .and_then(|()| stdout.flush())
    {
        return fail(
            log,
            "OUTPUT_IO_ERROR",
            &[("path", "-".into()), ("message", e.to_string())],
        );
    }
    exit::SUCCESS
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
        let expected = format!("kspectrum {}\n", env!("CARGO_PKG_VERSION"));
        assert_eq!(
            (code, out.as_str(), err.as_str()),
            (0, expected.as_str(), "")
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
