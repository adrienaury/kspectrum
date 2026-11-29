//! Rapport JSON (schéma de l'onglet Tests, partie de l'API publique).
//!
//! Les clés sortent dans l'ordre du schéma. Le rapport est entièrement
//! déterministe : ni horodatage ni durée, qui vont dans les logs.

use serde::Serialize;

use crate::config::{Config, MissingIdentifier, Signature};
use crate::engine::Summary;
use crate::hash;
use crate::log::LogLevel;

/// Le rapport.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    /// f_k pour k de 1 à T−1, zéros compris, puis le seau `kMin` = T.
    pub spectrum: Vec<SpectrumEntry>,
    /// Lignes valides traitées.
    pub records: u64,
    /// Unités : personnes distinctes et lignes isolées faute d'identifiant.
    pub persons: u64,
    /// Signatures distinctes.
    pub classes: u64,
    /// Σ_{k<T} k·f_k.
    pub persons_at_risk: u64,
    /// Alertes, triées par code.
    pub alerts: Vec<Alert>,
    /// Paramètres et empreinte.
    pub meta: Meta,
}

/// Une ligne du spectre.
#[derive(Debug, Serialize)]
#[serde(untagged)]
pub enum SpectrumEntry {
    /// Classes de taille exactement k.
    K {
        /// Taille.
        k: u32,
        /// Nombre de classes.
        classes: u64,
    },
    /// Classes de taille au moins `kMin` (= T).
    KMin {
        /// Seuil T.
        #[serde(rename = "kMin")]
        k_min: u32,
        /// Nombre de classes.
        classes: u64,
    },
}

/// Une alerte : figure dans le rapport et est loguée (en `warn`, sauf
/// `MIN_K_VIOLATED` en `error`).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "code", rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Alert {
    /// Aucune ligne valide.
    EmptyInput,
    /// Lignes invalides ignorées (`--skip-invalid`).
    InvalidLineSkipped {
        /// Nombre de lignes ignorées.
        lines: u64,
    },
    /// Des classes ont k < K (`--min-k`).
    MinKViolated {
        /// Seuil K.
        #[serde(rename = "minK")]
        min_k: u32,
        /// Classes de taille k < K.
        classes: u64,
        /// Unités dans ces classes.
        persons: u64,
    },
    /// Lignes sans identifiant, isolées.
    MissingIdentifier {
        /// Nombre de lignes.
        records: u64,
        /// Part des lignes valides.
        rate: f64,
    },
    /// Aucun identifiant configuré : chaque ligne est une unité, et le risque
    /// est possiblement sous-estimé.
    NoIdentifier,
    /// Quasi-identifiant absent ou `null`, conservé comme une valeur.
    NullQuasiIdentifier {
        /// Chemin du champ.
        field: String,
        /// Nombre de lignes.
        records: u64,
    },
}

impl Alert {
    /// Code de l'alerte.
    pub fn code(&self) -> &'static str {
        match self {
            Alert::EmptyInput => "EMPTY_INPUT",
            Alert::InvalidLineSkipped { .. } => "INVALID_LINE_SKIPPED",
            Alert::MinKViolated { .. } => "MIN_K_VIOLATED",
            Alert::MissingIdentifier { .. } => "MISSING_IDENTIFIER",
            Alert::NoIdentifier => "NO_IDENTIFIER",
            Alert::NullQuasiIdentifier { .. } => "NULL_QUASI_IDENTIFIER",
        }
    }

    /// Niveau de log de l'alerte.
    pub fn level(&self) -> LogLevel {
        match self {
            Alert::MinKViolated { .. } => LogLevel::Error,
            _ => LogLevel::Warn,
        }
    }

    /// Champs de l'alerte, dans l'ordre de l'objet JSON (sans le code).
    pub fn fields(&self) -> Vec<(&'static str, String)> {
        match self {
            Alert::EmptyInput | Alert::NoIdentifier => vec![],
            Alert::InvalidLineSkipped { lines } => vec![("lines", lines.to_string())],
            Alert::MinKViolated {
                min_k,
                classes,
                persons,
            } => vec![
                ("minK", min_k.to_string()),
                ("classes", classes.to_string()),
                ("persons", persons.to_string()),
            ],
            Alert::MissingIdentifier { records, rate } => vec![
                ("records", records.to_string()),
                // Même écriture que dans le JSON.
                ("rate", serde_json::to_string(rate).unwrap_or_default()),
            ],
            Alert::NullQuasiIdentifier { field, records } => {
                vec![("field", field.clone()), ("records", records.to_string())]
            }
        }
    }
}

/// Métadonnées du rapport.
#[derive(Debug, Serialize)]
pub struct Meta {
    /// Empreinte des paramètres de mesure.
    pub fingerprint: String,
    /// Le calcul a-t-il déversé sur disque ?
    pub spilled: bool,
    /// Paramètres de mesure (ni la mémoire, ni les tranches, ni le
    /// répertoire de déversement, ni `minK` : ils ne changent pas le résultat).
    pub params: Params,
}

/// Paramètres de mesure.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Params {
    /// Chemins des quasi-identifiants.
    pub quasi_identifiers: Vec<String>,
    /// Chemins des attributs de l'identifiant.
    pub identifier: Vec<String>,
    /// Seuil T.
    pub threshold: u32,
    /// `multiset` ou `set`.
    pub signature: &'static str,
    /// `isolate` ou `fail`.
    pub missing_identifier: &'static str,
    /// 64 ou 128.
    pub hash_bits: u32,
}

impl Report {
    /// Assemble le rapport d'un calcul.
    pub fn build(config: &Config, summary: &Summary, skipped_lines: u64, spilled: bool) -> Report {
        let t = summary.threshold;
        let mut spectrum: Vec<SpectrumEntry> = (1..t)
            .map(|k| SpectrumEntry::K {
                k,
                classes: summary.spectrum[k as usize],
            })
            .collect();
        spectrum.push(SpectrumEntry::KMin {
            k_min: t,
            classes: summary.spectrum[t as usize],
        });

        let mut alerts = Vec::new();
        if summary.records == 0 {
            alerts.push(Alert::EmptyInput);
        }
        if skipped_lines > 0 {
            alerts.push(Alert::InvalidLineSkipped {
                lines: skipped_lines,
            });
        }
        if let Some(min_k) = config.min_k {
            let (classes, persons) = summary.below(min_k);
            if classes > 0 {
                alerts.push(Alert::MinKViolated {
                    min_k,
                    classes,
                    persons,
                });
            }
        }
        if config.identifier.is_empty() {
            alerts.push(Alert::NoIdentifier);
        } else if summary.missing_identifier > 0 {
            alerts.push(Alert::MissingIdentifier {
                records: summary.missing_identifier,
                rate: summary.missing_identifier as f64 / summary.records as f64,
            });
        }
        for (field, &records) in config.quasi_identifiers.iter().zip(&summary.nulls) {
            if records > 0 {
                alerts.push(Alert::NullQuasiIdentifier {
                    field: field.clone(),
                    records,
                });
            }
        }
        // Tri stable : à code égal, l'ordre des paramètres est conservé.
        alerts.sort_by_key(Alert::code);

        let signature = match config.signature {
            Signature::Multiset => "multiset",
            Signature::Set => "set",
        };
        let missing_identifier = match config.missing_identifier {
            MissingIdentifier::Isolate => "isolate",
            MissingIdentifier::Fail => "fail",
        };
        let hash_bits = config.hash_bits.bits();
        Report {
            spectrum,
            records: summary.records,
            persons: summary.persons,
            classes: summary.classes(),
            persons_at_risk: summary.persons_at_risk(),
            alerts,
            meta: Meta {
                fingerprint: hash::fingerprint(t, signature, missing_identifier, hash_bits),
                spilled,
                params: Params {
                    quasi_identifiers: config.quasi_identifiers.clone(),
                    identifier: config.identifier.clone(),
                    threshold: t,
                    signature,
                    missing_identifier,
                    hash_bits,
                },
            },
        }
    }

    /// `--min-k` franchi ?
    pub fn min_k_violated(&self) -> bool {
        self.alerts
            .iter()
            .any(|a| matches!(a, Alert::MinKViolated { .. }))
    }

    /// Le rapport en JSON compact sur une ligne, terminé par un retour à la ligne.
    pub fn to_json(&self) -> String {
        let mut json = serde_json::to_string(self).expect("rapport sérialisable");
        json.push('\n');
        json
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn alerts_serialize_with_the_code_first() {
        let alert = Alert::MinKViolated {
            min_k: 2,
            classes: 1,
            persons: 1,
        };
        assert_eq!(
            serde_json::to_string(&alert).unwrap(),
            r#"{"code":"MIN_K_VIOLATED","minK":2,"classes":1,"persons":1}"#
        );
        assert_eq!(
            serde_json::to_string(&Alert::EmptyInput).unwrap(),
            r#"{"code":"EMPTY_INPUT"}"#
        );
        let alert = Alert::MissingIdentifier {
            records: 2,
            rate: 0.5,
        };
        assert_eq!(
            serde_json::to_string(&alert).unwrap(),
            r#"{"code":"MISSING_IDENTIFIER","records":2,"rate":0.5}"#
        );
        assert_eq!(
            alert.fields(),
            [("records", "2".to_owned()), ("rate", "0.5".to_owned())]
        );
    }

    #[test]
    fn spectrum_entries() {
        assert_eq!(
            serde_json::to_string(&SpectrumEntry::K { k: 1, classes: 3 }).unwrap(),
            r#"{"k":1,"classes":3}"#
        );
        assert_eq!(
            serde_json::to_string(&SpectrumEntry::KMin {
                k_min: 10,
                classes: 0
            })
            .unwrap(),
            r#"{"kMin":10,"classes":0}"#
        );
    }
}
