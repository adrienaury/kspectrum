//! Harnais des tests de non-régression de `kspectrum`.
//!
//! Chaque cas de `tests/cases/<G>.yaml` devient un test nommé par son
//! identifiant, filtrable comme un test ordinaire :
//!
//! ```sh
//! cargo test --test spec -- N-01
//! cargo test --test spec -- --include-ignored   # exécute aussi les cas pending
//! ```
//!
//! Un cas `status: pending` est ignoré : il décrit un comportement pas encore
//! implémenté. Le test `harness::cases-valid` vérifie la cohérence des cas.
//! Le format est décrit dans `tests/cases/README.md`.

mod cases;
mod compare;
mod generators;
mod runner;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use libtest_mimic::{Arguments, Trial};
use serde_json::Value;

use crate::cases::{Case, Expected, Status, Suite};
use crate::compare::{JsonMode, check_json, check_lines, deep_merge, lines};
use crate::runner::Runner;

fn main() {
    let args = Arguments::from_args();
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("cases");
    let suite = match Suite::load(&dir) {
        Ok(suite) => Arc::new(suite),
        Err(e) => {
            eprintln!("chargement des cas impossible : {e}");
            std::process::exit(101);
        }
    };
    let runner = Arc::new(Runner::new(Arc::clone(&suite), binary()));

    let errors = suite.validate();
    let mut trials = vec![Trial::test("harness::cases-valid", move || {
        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors.join("\n").into())
        }
    })];
    for case in &suite.cases {
        let runner = Arc::clone(&runner);
        let id = case.id.clone();
        trials.push(
            Trial::test(case.id.clone(), move || {
                let case = runner.suite.get(&id).expect("cas chargé");
                check_case(&runner, case).map_err(Into::into)
            })
            .with_kind(case.group())
            .with_ignored_flag(case.status == Status::Pending),
        );
    }

    report_progress(&suite);
    libtest_mimic::run(&args, trials).exit();
}

/// Binaire testé : `KSPECTRUM_BIN` s'il est défini (binaires de release), sinon celui de cargo.
fn binary() -> PathBuf {
    std::env::var_os("KSPECTRUM_BIN")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_BIN_EXE_kspectrum")))
}

/// Affiche l'avancement (cas actifs / pending), et l'ajoute au résumé du job en CI.
fn report_progress(suite: &Suite) {
    let total = suite.cases.len();
    let pending = suite
        .cases
        .iter()
        .filter(|c| c.status == Status::Pending)
        .count();
    let line = format!(
        "kspectrum spec : {} cas actifs sur {total}, {pending} pending",
        total - pending
    );
    eprintln!("{line}");
    if let Some(path) = std::env::var_os("GITHUB_STEP_SUMMARY") {
        use std::io::Write as _;
        if let Ok(mut f) = std::fs::OpenOptions::new().append(true).open(path) {
            let _ = writeln!(f, "**{line}**");
        }
    }
}

fn check_case(runner: &Runner, case: &Case) -> Result<(), String> {
    let out = runner.output_of(&case.id)?;
    let mut errors = Vec::new();

    for run in 2..=case.runs {
        let again = runner.run_case(case)?;
        if again.stdout != out.stdout {
            errors.push(format!("exécution {run} : stdout différent de la première"));
        }
    }
    if out.code != Some(case.exit) {
        errors.push(format!(
            "exit : attendu {}, obtenu {:?}",
            case.exit, out.code
        ));
    }
    if let Err(e) = check_output(
        runner,
        &case.stdout,
        case.stdout_mode.json_mode(),
        &out.stdout,
    ) {
        errors.push(format!("stdout : {e}"));
    }
    for (name, expected) in &case.output_files {
        match out.output_files.get(name) {
            Some(Some(bytes)) => {
                if let Err(e) = check_output(runner, expected, JsonMode::Subset, bytes) {
                    errors.push(format!("{name} : {e}"));
                }
            }
            _ => errors.push(format!("{name} : fichier non créé")),
        }
    }
    if let Err(e) = check_lines(
        &case.stderr,
        &lines(&out.stderr),
        case.stderr_mode.lines_mode(),
    ) {
        errors.push(format!("stderr : {e}"));
    }
    if !out.leftovers.is_empty() {
        errors.push(format!(
            "fichiers temporaires non nettoyés : {}",
            out.leftovers.join(", ")
        ));
    }

    if errors.is_empty() {
        return Ok(());
    }
    Err(format!(
        "{} — {}\n{}\n\n--- stdout ---\n{}\n--- stderr ---\n{}",
        case.id,
        case.but,
        errors.join("\n"),
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    ))
}

fn check_output(
    runner: &Runner,
    expected: &Value,
    mode: JsonMode,
    actual: &[u8],
) -> Result<(), String> {
    match Expected::parse(expected)? {
        Expected::Empty => {
            if actual.is_empty() {
                Ok(())
            } else {
                Err("sortie vide attendue".into())
            }
        }
        Expected::SameAs(same) => {
            let reference = runner.output_of(&same.id)?;
            // Garde-fou : deux sorties vides seraient « identiques » sans rien prouver.
            if reference.stdout.is_empty() {
                return Err(format!("le stdout de référence {} est vide", same.id));
            }
            match &same.except {
                None if actual == reference.stdout.as_slice() => Ok(()),
                None => Err(format!("diffère octet pour octet du stdout de {}", same.id)),
                Some(patch) => {
                    let mut wanted = parse_json(&reference.stdout)
                        .map_err(|e| format!("stdout de {} : {e}", same.id))?;
                    deep_merge(&mut wanted, patch);
                    check_json(&wanted, &parse_json(actual)?, JsonMode::Exact)
                }
            }
        }
        Expected::Json(wanted) => check_json(&wanted, &parse_json(actual)?, mode),
    }
}

fn parse_json(bytes: &[u8]) -> Result<Value, String> {
    serde_json::from_slice(bytes).map_err(|e| format!("JSON invalide ({e})"))
}
