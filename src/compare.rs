//! Sous-commande `compare` : réduction de risque entre deux passages.
//!
//! `kspectrum compare <avant.json> <après.json>` ne lit rien sur stdin. Elle
//! refuse deux rapports dont l'empreinte des paramètres de mesure diffère
//! (code 2), puis écrit le différentiel : le spectre ligne à ligne (`before`,
//! `after`, `delta`), `personsAtRisk` avec `reduction` = 1 − after/before
//! (`null` si before = 0), `persons`, les alertes et l'empreinte commune.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::log::LogLevel;

/// Rapport `kspectrum` tel que relu : seuls les champs utiles sont lus.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct InputReport {
    spectrum: Vec<InputEntry>,
    persons: u64,
    persons_at_risk: u64,
    meta: InputMeta,
}

#[derive(Debug, Deserialize)]
struct InputEntry {
    k: Option<u32>,
    #[serde(rename = "kMin")]
    k_min: Option<u32>,
    classes: u64,
}

#[derive(Debug, Deserialize)]
struct InputMeta {
    fingerprint: String,
}

/// Le différentiel.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Comparison {
    /// Spectre ligne à ligne.
    pub spectrum: Vec<EntryDiff>,
    /// Personnes à risque avant et après.
    pub persons_at_risk: RiskDiff,
    /// Unités avant et après.
    pub persons: Pair,
    /// Alertes, triées par code.
    pub alerts: Vec<CompareAlert>,
    /// Empreinte commune.
    pub meta: CompareMeta,
}

/// Une ligne du spectre comparé.
#[derive(Debug, Serialize)]
#[serde(untagged)]
pub enum EntryDiff {
    /// Classes de taille exactement k.
    K {
        /// Taille.
        k: u32,
        /// Avant.
        before: u64,
        /// Après.
        after: u64,
        /// Après − avant.
        delta: i64,
    },
    /// Classes de taille au moins T.
    KMin {
        /// Seuil T.
        #[serde(rename = "kMin")]
        k_min: u32,
        /// Avant.
        before: u64,
        /// Après.
        after: u64,
        /// Après − avant.
        delta: i64,
    },
}

/// Personnes à risque, avant et après.
#[derive(Debug, Serialize)]
pub struct RiskDiff {
    /// Avant.
    pub before: u64,
    /// Après.
    pub after: u64,
    /// Après − avant.
    pub delta: i64,
    /// 1 − after/before, `null` si before = 0.
    pub reduction: Option<f64>,
}

/// Valeur avant et après.
#[derive(Debug, Serialize)]
pub struct Pair {
    /// Avant.
    pub before: u64,
    /// Après.
    pub after: u64,
}

/// Alerte de la comparaison.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "code", rename_all = "SCREAMING_SNAKE_CASE")]
pub enum CompareAlert {
    /// Les deux passages ne portent pas sur le même nombre d'unités : la
    /// correspondance identifiant direct → pseudonyme n'est probablement pas
    /// bijective.
    PersonsMismatch {
        /// Avant.
        before: u64,
        /// Après.
        after: u64,
    },
}

impl CompareAlert {
    /// Code de l'alerte.
    pub fn code(&self) -> &'static str {
        match self {
            CompareAlert::PersonsMismatch { .. } => "PERSONS_MISMATCH",
        }
    }

    /// Niveau de log.
    pub fn level(&self) -> LogLevel {
        LogLevel::Warn
    }

    /// Champs de l'alerte, dans l'ordre de l'objet JSON (sans le code).
    pub fn fields(&self) -> Vec<(&'static str, String)> {
        match self {
            CompareAlert::PersonsMismatch { before, after } => {
                vec![("before", before.to_string()), ("after", after.to_string())]
            }
        }
    }
}

/// Métadonnées du différentiel.
#[derive(Debug, Serialize)]
pub struct CompareMeta {
    /// Empreinte des paramètres de mesure, commune aux deux rapports.
    pub fingerprint: String,
}

/// Échec de la comparaison.
#[derive(Debug, PartialEq, Eq)]
pub enum CompareError {
    /// Fichier illisible (code 1).
    Io {
        /// Fichier.
        path: PathBuf,
        /// Erreur d'origine.
        message: String,
    },
    /// Fichier qui n'est pas un rapport `kspectrum` (code 1).
    InvalidReport {
        /// Fichier.
        path: PathBuf,
        /// Raison, loguée en `debug`.
        message: String,
    },
    /// Paramètres de mesure différents : comparaison refusée (code 2).
    FingerprintMismatch,
}

impl CompareError {
    /// Code de l'événement de log.
    pub fn code(&self) -> &'static str {
        match self {
            CompareError::Io { .. } => "IO_ERROR",
            CompareError::InvalidReport { .. } => "INVALID_REPORT",
            CompareError::FingerprintMismatch => "FINGERPRINT_MISMATCH",
        }
    }

    /// Champs de l'événement de log.
    pub fn fields(&self) -> Vec<(&'static str, String)> {
        match self {
            CompareError::Io { path, message } => vec![
                ("path", path.display().to_string()),
                ("message", message.clone()),
            ],
            CompareError::InvalidReport { path, .. } => vec![("path", path.display().to_string())],
            CompareError::FingerprintMismatch => vec![],
        }
    }

    /// Détail pour le niveau `debug`.
    pub fn detail(&self) -> Option<&str> {
        match self {
            CompareError::InvalidReport { message, .. } => Some(message),
            _ => None,
        }
    }

    /// Code de sortie.
    pub fn exit_code(&self) -> u8 {
        match self {
            CompareError::FingerprintMismatch => crate::exit::USAGE_ERROR,
            _ => crate::exit::RUNTIME_ERROR,
        }
    }
}

/// Spectre validé d'un rapport : `classes[i]` pour k = i + 1, le dernier étant `kMin`.
struct Loaded {
    classes: Vec<u64>,
    persons: u64,
    persons_at_risk: u64,
    fingerprint: String,
}

fn load(path: &Path) -> Result<Loaded, CompareError> {
    let bytes = std::fs::read(path).map_err(|e| CompareError::Io {
        path: path.to_owned(),
        message: e.to_string(),
    })?;
    let invalid = |message: String| CompareError::InvalidReport {
        path: path.to_owned(),
        message,
    };
    let report: InputReport = serde_json::from_slice(&bytes).map_err(|e| invalid(e.to_string()))?;
    let n = report.spectrum.len();
    if n < 2 {
        return Err(invalid("spectrum must have at least two entries".into()));
    }
    let mut classes = Vec::with_capacity(n);
    for (i, entry) in report.spectrum.iter().enumerate() {
        let expected = (i + 1) as u32;
        let ok = if i + 1 < n {
            entry.k == Some(expected) && entry.k_min.is_none()
        } else {
            entry.k_min == Some(expected) && entry.k.is_none()
        };
        if !ok {
            return Err(invalid(format!(
                "unexpected spectrum entry at position {i}"
            )));
        }
        classes.push(entry.classes);
    }
    Ok(Loaded {
        classes,
        persons: report.persons,
        persons_at_risk: report.persons_at_risk,
        fingerprint: report.meta.fingerprint,
    })
}

fn delta(before: u64, after: u64) -> i64 {
    after as i64 - before as i64
}

/// Compare deux rapports.
pub fn compare(before: &Path, after: &Path) -> Result<Comparison, CompareError> {
    let a = load(before)?;
    let b = load(after)?;
    if a.fingerprint != b.fingerprint {
        return Err(CompareError::FingerprintMismatch);
    }
    // Même empreinte, donc même T : les spectres ont la même longueur.
    if a.classes.len() != b.classes.len() {
        return Err(CompareError::InvalidReport {
            path: after.to_owned(),
            message: "spectrum length differs from the first report".into(),
        });
    }
    let last = a.classes.len() - 1;
    let spectrum = a
        .classes
        .iter()
        .zip(&b.classes)
        .enumerate()
        .map(|(i, (&x, &y))| {
            let k = (i + 1) as u32;
            if i < last {
                EntryDiff::K {
                    k,
                    before: x,
                    after: y,
                    delta: delta(x, y),
                }
            } else {
                EntryDiff::KMin {
                    k_min: k,
                    before: x,
                    after: y,
                    delta: delta(x, y),
                }
            }
        })
        .collect();
    let reduction =
        (a.persons_at_risk > 0).then(|| 1.0 - b.persons_at_risk as f64 / a.persons_at_risk as f64);
    let mut alerts = Vec::new();
    if a.persons != b.persons {
        alerts.push(CompareAlert::PersonsMismatch {
            before: a.persons,
            after: b.persons,
        });
    }
    alerts.sort_by_key(CompareAlert::code);
    Ok(Comparison {
        spectrum,
        persons_at_risk: RiskDiff {
            before: a.persons_at_risk,
            after: b.persons_at_risk,
            delta: delta(a.persons_at_risk, b.persons_at_risk),
            reduction,
        },
        persons: Pair {
            before: a.persons,
            after: b.persons,
        },
        alerts,
        meta: CompareMeta {
            fingerprint: a.fingerprint,
        },
    })
}

impl Comparison {
    /// Le différentiel en JSON compact sur une ligne, terminé par un retour à la ligne.
    pub fn to_json(&self) -> String {
        let mut json = serde_json::to_string(self).expect("différentiel sérialisable");
        json.push('\n');
        json
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn report(spectrum: &str, persons: u64, at_risk: u64, fingerprint: &str) -> String {
        format!(
            r#"{{"spectrum":{spectrum},"records":{persons},"persons":{persons},"classes":0,"personsAtRisk":{at_risk},"alerts":[],"meta":{{"fingerprint":"{fingerprint}","spilled":false,"params":{{}}}}}}"#
        )
    }

    fn files(a: &str, b: &str) -> (tempfile::TempDir, PathBuf, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let (pa, pb) = (dir.path().join("a.json"), dir.path().join("b.json"));
        std::fs::write(&pa, a).unwrap();
        std::fs::write(&pb, b).unwrap();
        (dir, pa, pb)
    }

    const S1: &str = r#"[{"k":1,"classes":1},{"k":2,"classes":1},{"kMin":3,"classes":1}]"#;
    const SX: &str = r#"[{"k":1,"classes":0},{"k":2,"classes":0},{"kMin":3,"classes":2}]"#;

    #[test]
    fn differential() {
        let (_d, a, b) = files(&report(S1, 6, 3, "00ff"), &report(SX, 6, 0, "00ff"));
        let c = compare(&a, &b).unwrap();
        assert_eq!(
            c.to_json(),
            concat!(
                r#"{"spectrum":[{"k":1,"before":1,"after":0,"delta":-1},{"k":2,"before":1,"after":0,"delta":-1},"#,
                r#"{"kMin":3,"before":1,"after":2,"delta":1}],"personsAtRisk":{"before":3,"after":0,"delta":-3,"reduction":1.0},"#,
                r#""persons":{"before":6,"after":6},"alerts":[],"meta":{"fingerprint":"00ff"}}"#,
                "\n"
            )
        );
    }

    #[test]
    fn reduction_is_null_without_persons_at_risk_before() {
        let (_d, a, b) = files(&report(SX, 6, 0, "x"), &report(S1, 6, 3, "x"));
        let c = compare(&a, &b).unwrap();
        assert_eq!(c.persons_at_risk.reduction, None);
        assert_eq!(c.persons_at_risk.delta, 3);
    }

    #[test]
    fn partial_reduction() {
        let (_d, a, b) = files(&report(S1, 6, 4, "x"), &report(S1, 6, 1, "x"));
        assert_eq!(
            compare(&a, &b).unwrap().persons_at_risk.reduction,
            Some(0.75)
        );
    }

    #[test]
    fn persons_mismatch_alert() {
        let (_d, a, b) = files(&report(S1, 6, 3, "x"), &report(S1, 10, 3, "x"));
        let c = compare(&a, &b).unwrap();
        assert_eq!(
            c.alerts,
            [CompareAlert::PersonsMismatch {
                before: 6,
                after: 10
            }]
        );
        assert_eq!(
            c.alerts[0].fields(),
            [("before", "6".to_owned()), ("after", "10".to_owned())]
        );
    }

    #[test]
    fn fingerprint_mismatch_is_refused() {
        let (_d, a, b) = files(&report(S1, 6, 3, "aaaa"), &report(S1, 6, 3, "bbbb"));
        let err = compare(&a, &b).unwrap_err();
        assert_eq!(err, CompareError::FingerprintMismatch);
        assert_eq!(err.exit_code(), crate::exit::USAGE_ERROR);
    }

    #[test]
    fn invalid_reports() {
        for bad in [
            r#"{"foo":1}"#,
            "pas du json",
            &report(r#"[{"kMin":2,"classes":1}]"#, 1, 0, "x"),
            &report(r#"[{"k":1,"classes":1},{"k":2,"classes":1}]"#, 1, 0, "x"),
            &report(r#"[{"k":2,"classes":1},{"kMin":3,"classes":1}]"#, 1, 0, "x"),
        ] {
            let (_d, a, b) = files(&report(S1, 6, 3, "x"), bad);
            let err = compare(&a, &b).unwrap_err();
            assert_eq!(err.code(), "INVALID_REPORT", "{bad}");
            assert_eq!(err.fields(), [("path", b.display().to_string())]);
            assert_eq!(err.exit_code(), crate::exit::RUNTIME_ERROR);
        }
    }

    #[test]
    fn unreadable_file() {
        let (_d, a, _) = files(&report(S1, 6, 3, "x"), "");
        let err = compare(&a, Path::new("absent.json")).unwrap_err();
        assert_eq!(err.code(), "IO_ERROR");
    }
}
