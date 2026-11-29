//! Configuration : fichier YAML (`-c`) et flags, fusionnés avec la priorité
//! flags > YAML > défauts, puis validés.
//!
//! Une liste donnée en flag remplace celle du YAML, sans fusion.

use std::fmt;
use std::path::{Path, PathBuf};
use std::str::FromStr;

use clap::ValueEnum;
use serde::Deserialize;

use crate::cli::Cli;
use crate::log::LogLevel;

/// Seuil de troncature par défaut.
pub const DEFAULT_THRESHOLD: u32 = 10;
/// Seuil maximal : le rapport détaille chaque k < T (environ 250 Ko à 10 000),
/// et les compteurs du moteur tiennent sur 16 bits.
pub const MAX_THRESHOLD: u32 = 10_000;
/// Nombre de tranches de déversement par défaut.
pub const DEFAULT_PARTITIONS: u32 = 16;
/// Budget mémoire minimal accepté, en octets (1 KiB).
pub const MIN_MEMORY_BYTES: u64 = 1024;

/// Construction de la signature d'une personne.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, ValueEnum, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Signature {
    /// Multiensemble des n-uplets : le nombre de lignes par personne compte.
    #[default]
    Multiset,
    /// Ensemble des n-uplets : les répétitions sont ignorées.
    Set,
}

/// Traitement d'une ligne sans identifiant.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, ValueEnum, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MissingIdentifier {
    /// La ligne forme une unité à elle seule.
    #[default]
    Isolate,
    /// L'exécution échoue.
    Fail,
}

/// Taille des hash (la signature est toujours sur 128 bits).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HashBits {
    /// 64 bits.
    #[default]
    B64,
    /// 128 bits.
    B128,
}

impl HashBits {
    /// Nombre de bits.
    pub fn bits(self) -> u32 {
        match self {
            HashBits::B64 => 64,
            HashBits::B128 => 128,
        }
    }
}

impl TryFrom<u32> for HashBits {
    type Error = String;

    fn try_from(bits: u32) -> Result<Self, String> {
        match bits {
            64 => Ok(HashBits::B64),
            128 => Ok(HashBits::B128),
            other => Err(format!("hash bits must be 64 or 128, got {other}")),
        }
    }
}

/// Budget mémoire M.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MemoryBudget {
    /// 50 % du minimum entre la limite du cgroup et la mémoire disponible.
    #[default]
    Auto,
    /// Aucune limite : jamais de déversement.
    Unlimited,
    /// Budget explicite, en octets.
    Bytes(u64),
}

impl FromStr for MemoryBudget {
    type Err = String;

    /// `auto`, `unlimited` ou un entier suivi d'une unité : B, KiB, MiB, GiB.
    fn from_str(s: &str) -> Result<Self, String> {
        match s {
            "auto" => return Ok(MemoryBudget::Auto),
            "unlimited" => return Ok(MemoryBudget::Unlimited),
            _ => {}
        }
        let invalid = || {
            format!(
                "invalid memory budget {s:?}: expected auto, unlimited or a size such as 512MiB (units: B, KiB, MiB, GiB)"
            )
        };
        let digits = s.bytes().take_while(u8::is_ascii_digit).count();
        let (number, unit) = s.split_at(digits);
        let multiplier: u64 = match unit {
            "B" => 1,
            "KiB" => 1 << 10,
            "MiB" => 1 << 20,
            "GiB" => 1 << 30,
            _ => return Err(invalid()),
        };
        let bytes = number
            .parse::<u64>()
            .ok()
            .and_then(|n| n.checked_mul(multiplier))
            .ok_or_else(invalid)?;
        if bytes < MIN_MEMORY_BYTES {
            return Err(format!("memory budget {s} is below the minimum of 1KiB"));
        }
        Ok(MemoryBudget::Bytes(bytes))
    }
}

/// Destination du rapport.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Output {
    /// Sortie standard (`-`).
    #[default]
    Stdout,
    /// Fichier.
    File(PathBuf),
}

/// Contenu d'un fichier de configuration YAML. Toutes les clés sont facultatives ;
/// une clé inconnue est refusée.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct ConfigFile {
    /// Chemins pointés des quasi-identifiants.
    pub quasi_identifiers: Option<Vec<String>>,
    /// Chemins pointés des attributs de l'identifiant.
    pub identifier: Option<Vec<String>>,
    /// Seuil de troncature T.
    pub threshold: Option<u32>,
    /// Construction de la signature.
    pub signature: Option<Signature>,
    /// Budget mémoire M.
    pub max_memory: Option<String>,
    /// Nombre de tranches de déversement P.
    pub partitions: Option<u32>,
    /// Répertoire des fichiers temporaires.
    pub spill_dir: Option<PathBuf>,
    /// Traitement d'une ligne sans identifiant.
    pub missing_identifier: Option<MissingIdentifier>,
    /// Taille des hash.
    pub hash_bits: Option<u32>,
    /// Seuil K de `--min-k`.
    pub min_k: Option<u32>,
    /// Ignorer les lignes invalides.
    pub skip_invalid: Option<bool>,
    /// Destination du rapport.
    pub output: Option<PathBuf>,
    /// Niveau de log.
    pub log_level: Option<LogLevel>,
}

impl ConfigFile {
    /// Lit et analyse un fichier YAML. Un fichier vide équivaut à aucune clé.
    pub fn load(path: &Path) -> Result<ConfigFile, String> {
        let text = std::fs::read_to_string(path)
            .map_err(|e| format!("cannot read config file {}: {e}", path.display()))?;
        Self::parse(&text).map_err(|e| format!("invalid config file {}: {e}", path.display()))
    }

    /// Analyse le texte d'un fichier YAML.
    pub fn parse(text: &str) -> Result<ConfigFile, String> {
        if text.trim().is_empty() {
            return Ok(ConfigFile::default());
        }
        serde_saphyr::from_str(text).map_err(|e| first_line(&e.to_string()))
    }
}

/// Première ligne d'un message d'erreur, sans le préfixe `error: `.
fn first_line(message: &str) -> String {
    let line = message
        .lines()
        .find(|l| !l.trim().is_empty())
        .unwrap_or(message);
    line.trim().trim_start_matches("error: ").to_owned()
}

/// Paramètres validés d'une exécution.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    /// Chemins pointés des quasi-identifiants (au moins un).
    pub quasi_identifiers: Vec<String>,
    /// Chemins pointés des attributs de l'identifiant (vide : comptage par lignes).
    pub identifier: Vec<String>,
    /// Seuil de troncature T ≥ 2.
    pub threshold: u32,
    /// Construction de la signature.
    pub signature: Signature,
    /// Budget mémoire M.
    pub max_memory: MemoryBudget,
    /// Nombre de tranches de déversement P ≥ 2.
    pub partitions: u32,
    /// Répertoire des fichiers temporaires (`None` : répertoire temporaire du système).
    pub spill_dir: Option<PathBuf>,
    /// Traitement d'une ligne sans identifiant.
    pub missing_identifier: MissingIdentifier,
    /// Taille des hash.
    pub hash_bits: HashBits,
    /// Seuil K, avec 1 ≤ K ≤ T.
    pub min_k: Option<u32>,
    /// Ignorer les lignes invalides (avec alerte).
    pub skip_invalid: bool,
    /// Destination du rapport.
    pub output: Output,
    /// Niveau de log.
    pub log_level: LogLevel,
}

/// Erreur d'usage ou de configuration : code de sortie 2.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsageError(pub String);

impl fmt::Display for UsageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl From<String> for UsageError {
    fn from(message: String) -> Self {
        UsageError(message)
    }
}

impl Config {
    /// Fusionne flags, YAML et défauts, puis valide le résultat.
    pub fn resolve(cli: &Cli, file: ConfigFile) -> Result<Config, UsageError> {
        let list = |flag: &[String], yaml: Option<Vec<String>>| {
            if flag.is_empty() {
                yaml.unwrap_or_default()
            } else {
                flag.to_vec()
            }
        };
        let quasi_identifiers = list(&cli.quasi_identifiers, file.quasi_identifiers);
        let identifier = list(&cli.identifier, file.identifier);
        let threshold = cli
            .threshold
            .or(file.threshold)
            .unwrap_or(DEFAULT_THRESHOLD);
        let max_memory = match cli.max_memory.as_deref().or(file.max_memory.as_deref()) {
            Some(text) => text.parse()?,
            None => MemoryBudget::default(),
        };
        let partitions = cli
            .partitions
            .or(file.partitions)
            .unwrap_or(DEFAULT_PARTITIONS);
        let hash_bits = match cli.hash_bits.or(file.hash_bits) {
            Some(bits) => HashBits::try_from(bits)?,
            None => HashBits::default(),
        };
        let min_k = cli.min_k.or(file.min_k);
        let output = match cli.output.clone().or(file.output) {
            Some(path) if path.as_os_str() != "-" => Output::File(path),
            _ => Output::Stdout,
        };

        if quasi_identifiers.is_empty() {
            return Err("at least one quasi-identifier is required (-q)"
                .to_owned()
                .into());
        }
        check_paths("quasi-identifier", &quasi_identifiers)?;
        check_paths("identifier", &identifier)?;
        if !(2..=MAX_THRESHOLD).contains(&threshold) {
            return Err(format!(
                "threshold must be between 2 and {MAX_THRESHOLD}, got {threshold}"
            )
            .into());
        }
        if partitions < 2 {
            return Err(format!("partitions must be at least 2, got {partitions}").into());
        }
        if let Some(k) = min_k
            && !(1..=threshold).contains(&k)
        {
            return Err(format!(
                "min-k must be between 1 and the threshold ({threshold}), got {k}"
            )
            .into());
        }

        Ok(Config {
            quasi_identifiers,
            identifier,
            threshold,
            signature: cli.signature.or(file.signature).unwrap_or_default(),
            max_memory,
            partitions,
            spill_dir: cli.spill_dir.clone().or(file.spill_dir),
            missing_identifier: cli
                .missing_identifier
                .or(file.missing_identifier)
                .unwrap_or_default(),
            hash_bits,
            min_k,
            skip_invalid: cli.skip_invalid || file.skip_invalid.unwrap_or(false),
            output,
            log_level: cli.log_level.or(file.log_level).unwrap_or_default(),
        })
    }
}

/// Un chemin pointé n'a pas de segment vide ; une liste n'a pas de doublon.
fn check_paths(what: &str, paths: &[String]) -> Result<(), UsageError> {
    for (i, path) in paths.iter().enumerate() {
        if path.split('.').any(str::is_empty) {
            return Err(format!("invalid {what} path {path:?}: empty segment").into());
        }
        if paths[..i].contains(path) {
            return Err(format!("duplicate {what} {path:?}").into());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;

    fn cli(args: &[&str]) -> Cli {
        Cli::try_parse_from(std::iter::once("kspectrum").chain(args.iter().copied())).unwrap()
    }

    fn resolve(args: &[&str], yaml: &str) -> Result<Config, UsageError> {
        Config::resolve(&cli(args), ConfigFile::parse(yaml).unwrap())
    }

    #[test]
    fn defaults() {
        let c = resolve(&["-q", "age"], "").unwrap();
        assert_eq!(c.quasi_identifiers, ["age"]);
        assert!(c.identifier.is_empty());
        assert_eq!(c.threshold, 10);
        assert_eq!(c.signature, Signature::Multiset);
        assert_eq!(c.max_memory, MemoryBudget::Auto);
        assert_eq!(c.partitions, 16);
        assert_eq!(c.spill_dir, None);
        assert_eq!(c.missing_identifier, MissingIdentifier::Isolate);
        assert_eq!(c.hash_bits, HashBits::B64);
        assert_eq!(c.min_k, None);
        assert!(!c.skip_invalid);
        assert_eq!(c.output, Output::Stdout);
        assert_eq!(c.log_level, LogLevel::Warn);
    }

    #[test]
    fn yaml_then_flags_take_priority() {
        let yaml = "quasiIdentifiers: [age, cp]\nidentifier: [id]\nthreshold: 5\nlogLevel: info\n";
        let c = resolve(&[], yaml).unwrap();
        assert_eq!(
            (c.quasi_identifiers.len(), c.threshold, c.log_level),
            (2, 5, LogLevel::Info)
        );
        let c = resolve(&["-t", "3", "-l", "error"], yaml).unwrap();
        assert_eq!((c.threshold, c.log_level), (3, LogLevel::Error));
        assert_eq!(c.identifier, ["id"]);
    }

    #[test]
    fn a_list_flag_replaces_the_yaml_list() {
        let c = resolve(&["-q", "age"], "quasiIdentifiers: [age, cp]\n").unwrap();
        assert_eq!(c.quasi_identifiers, ["age"]);
    }

    #[test]
    fn every_yaml_key_is_accepted() {
        let yaml = "\
quasiIdentifiers: [age]
identifier: [nom, naissance]
threshold: 4
signature: set
maxMemory: 64MiB
partitions: 8
spillDir: /tmp/x
missingIdentifier: fail
hashBits: 128
minK: 2
skipInvalid: true
output: out.json
logLevel: debug
";
        let c = resolve(&[], yaml).unwrap();
        assert_eq!(c.signature, Signature::Set);
        assert_eq!(c.max_memory, MemoryBudget::Bytes(64 << 20));
        assert_eq!(c.partitions, 8);
        assert_eq!(c.spill_dir, Some(PathBuf::from("/tmp/x")));
        assert_eq!(c.missing_identifier, MissingIdentifier::Fail);
        assert_eq!(c.hash_bits, HashBits::B128);
        assert_eq!(c.min_k, Some(2));
        assert!(c.skip_invalid);
        assert_eq!(c.output, Output::File(PathBuf::from("out.json")));
        assert_eq!(c.log_level, LogLevel::Debug);
    }

    #[test]
    fn yaml_is_strict() {
        let err = ConfigFile::parse("quasiIdentifiers: [age]\ntreshold: 3\n").unwrap_err();
        assert!(err.contains("treshold"), "{err}");
        assert!(ConfigFile::parse("quasiIdentifiers: [age").is_err());
        assert!(ConfigFile::parse("threshold: ten\n").is_err());
        assert!(ConfigFile::parse("signature: bag\n").is_err());
        assert!(
            !ConfigFile::parse("quasiIdentifiers: [age")
                .unwrap_err()
                .contains('\n')
        );
    }

    #[test]
    fn validation_errors() {
        let err = |args: &[&str]| resolve(args, "").unwrap_err().0;
        assert!(err(&["-i", "id"]).contains("quasi-identifier"));
        assert!(err(&["-q", "age", "-t", "1"]).contains("threshold"));
        assert!(err(&["-q", "age", "-t", "10001"]).contains("threshold"));
        assert!(resolve(&["-q", "age", "-t", "10000"], "").is_ok());
        assert!(err(&["-q", "age", "--hash-bits", "32"]).contains("64 or 128"));
        assert!(err(&["-q", "age", "-t", "3", "--min-k", "4"]).contains("min-k"));
        assert!(err(&["-q", "age", "--min-k", "0"]).contains("min-k"));
        assert!(err(&["-q", "age", "-p", "1"]).contains("partitions"));
        assert!(err(&["-q", "a..b"]).contains("empty segment"));
        assert!(err(&["-q", "age", "-q", "age"]).contains("duplicate"));
        assert!(err(&["-q", "age", "-m", "512B"]).contains("minimum"));
        assert!(err(&["-q", "age", "-m", "abc"]).contains("invalid memory budget"));
        assert!(resolve(&["-q", "age", "-t", "3", "--min-k", "3"], "").is_ok());
    }

    #[test]
    fn memory_budget_parsing() {
        assert_eq!("auto".parse(), Ok(MemoryBudget::Auto));
        assert_eq!("unlimited".parse(), Ok(MemoryBudget::Unlimited));
        assert_eq!("1KiB".parse(), Ok(MemoryBudget::Bytes(1024)));
        assert_eq!("1024B".parse(), Ok(MemoryBudget::Bytes(1024)));
        assert_eq!("4KiB".parse(), Ok(MemoryBudget::Bytes(4096)));
        assert_eq!("2MiB".parse(), Ok(MemoryBudget::Bytes(2 << 20)));
        assert_eq!("3GiB".parse(), Ok(MemoryBudget::Bytes(3 << 30)));
        for bad in [
            "",
            "abc",
            "1023B",
            "512B",
            "4kib",
            "4 KiB",
            "4KB",
            "-1KiB",
            "1.5MiB",
            "KiB",
            "99999999999999GiB",
        ] {
            assert!(bad.parse::<MemoryBudget>().is_err(), "{bad:?} accepté");
        }
    }

    #[test]
    fn dash_output_is_stdout() {
        assert_eq!(
            resolve(&["-q", "a", "-o", "-"], "").unwrap().output,
            Output::Stdout
        );
    }
}
