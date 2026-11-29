//! Moteur en mémoire : regroupement par personne, puis comptage des signatures.
//!
//! - **Phase 1**, pendant le flux : chaque personne (hash de son identifiant)
//!   accumule sa signature, la somme modulo 2¹²⁸ des hash de ses n-uplets de
//!   quasi-identifiants. Elle ne dépend pas de l'ordre des lignes. En mode
//!   `set`, un n-uplet déjà vu pour la personne n'est pas recompté.
//! - Une ligne sans identifiant (ou sans identifiant configuré) forme une unité
//!   à elle seule, dont la signature est le hash de son n-uplet.
//! - **Phase 2**, en fin de flux : on compte les unités par signature, avec un
//!   compteur bloqué à T, puis on en tire le spectre f₁ … f_{T−1}, f_{≥T}.
//!
//! Le hash d'un n-uplet, et donc la signature, fait toujours 128 bits : une
//! collision de signature fusionnerait deux classes et minorerait le risque.
//! Seul le hash de l'identifiant peut passer à 64 bits (`--hash-bits 64`) :
//! une collision y fusionne deux personnes en une unité presque sûrement
//! unique, ce qui ne peut qu'augmenter le risque mesuré.

use std::collections::{HashMap, HashSet};
use std::hash::{BuildHasherDefault, Hasher};

use crate::config::{Config, HashBits, MissingIdentifier, Signature};
use crate::hash::Keys;
use crate::input::{Record, Scalar};

/// Les clés des tables sont déjà des hash uniformes : inutile de les rehacher.
#[derive(Default)]
struct IdentityHasher(u64);

impl Hasher for IdentityHasher {
    fn finish(&self) -> u64 {
        self.0
    }

    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 = self.0.rotate_left(8) ^ u64::from(b);
        }
    }

    fn write_u128(&mut self, n: u128) {
        self.0 = n as u64 ^ (n >> 64) as u64;
    }
}

type Table<V> = HashMap<u128, V, BuildHasherDefault<IdentityHasher>>;
type Set = HashSet<u128, BuildHasherDefault<IdentityHasher>>;

/// Signature en cours d'accumulation pour une personne.
enum Person {
    Multiset(u128),
    Set { sum: u128, seen: Set },
}

/// Erreur du moteur : code de sortie 1.
#[derive(Debug, PartialEq, Eq)]
pub enum EngineError {
    /// Ligne sans identifiant avec `--missing-identifier fail`.
    MissingIdentifier {
        /// Numéro de ligne.
        line: u64,
    },
}

impl EngineError {
    /// Code de l'événement de log.
    pub fn code(&self) -> &'static str {
        match self {
            EngineError::MissingIdentifier { .. } => "MISSING_IDENTIFIER",
        }
    }

    /// Champs de l'événement de log.
    pub fn fields(&self) -> Vec<(&'static str, String)> {
        match self {
            EngineError::MissingIdentifier { line } => vec![("line", line.to_string())],
        }
    }
}

/// Résultat du calcul.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Summary {
    /// Seuil T.
    pub threshold: u32,
    /// `spectrum[k]` = nombre de classes de taille k, pour 1 ≤ k < T ;
    /// `spectrum[T]` = nombre de classes de taille ≥ T ; `spectrum[0]` vaut 0.
    pub spectrum: Vec<u64>,
    /// Lignes valides traitées.
    pub records: u64,
    /// Unités : personnes distinctes et lignes isolées faute d'identifiant.
    pub persons: u64,
    /// Lignes sans identifiant (avec un identifiant configuré).
    pub missing_identifier: u64,
    /// Par quasi-identifiant, nombre de lignes où il est absent ou `null`.
    pub nulls: Vec<u64>,
}

impl Summary {
    /// Nombre de signatures distinctes.
    pub fn classes(&self) -> u64 {
        self.spectrum.iter().sum()
    }

    /// Nombre de classes de taille k < K, et nombre d'unités qu'elles contiennent.
    pub fn below(&self, k_max: u32) -> (u64, u64) {
        let end = (k_max as usize).min(self.threshold as usize);
        (1..end).fold((0, 0), |(classes, persons), k| {
            (
                classes + self.spectrum[k],
                persons + k as u64 * self.spectrum[k],
            )
        })
    }

    /// Unités dans une classe de taille k < T : Σ k·f_k.
    pub fn persons_at_risk(&self) -> u64 {
        self.below(self.threshold).1
    }
}

/// Calcul exact du spectre, en mémoire.
pub struct Engine {
    keys: Keys,
    threshold: u32,
    signature: Signature,
    missing: MissingIdentifier,
    has_identifier: bool,
    hash_bits: HashBits,
    persons: Table<Person>,
    /// Unités par signature, compteur bloqué à T (≤ 10 000 : un `u16` suffit).
    classes: Table<u16>,
    records: u64,
    isolated: u64,
    missing_identifier: u64,
    nulls: Vec<u64>,
    buf: Vec<u8>,
}

impl Engine {
    /// Moteur pour cette configuration, avec ces clés de hachage.
    pub fn new(config: &Config, keys: Keys) -> Engine {
        assert!(
            config.threshold <= u32::from(u16::MAX),
            "seuil validé par la configuration"
        );
        Engine {
            keys,
            threshold: config.threshold,
            signature: config.signature,
            missing: config.missing_identifier,
            has_identifier: !config.identifier.is_empty(),
            hash_bits: config.hash_bits,
            persons: Table::default(),
            classes: Table::default(),
            records: 0,
            isolated: 0,
            missing_identifier: 0,
            nulls: vec![0; config.quasi_identifiers.len()],
            buf: Vec::new(),
        }
    }

    /// Prend en compte un enregistrement.
    pub fn add(&mut self, record: &Record) -> Result<(), EngineError> {
        self.records += 1;
        for (count, value) in self.nulls.iter_mut().zip(&record.quasi) {
            if *value == Scalar::Null {
                *count += 1;
            }
        }
        let tuple = self.keys.tuple(&record.quasi, &mut self.buf);
        let identifier = match (&record.identifier, self.has_identifier) {
            (_, false) => None,
            (Some(id), true) => Some(id),
            (None, true) => {
                if self.missing == MissingIdentifier::Fail {
                    return Err(EngineError::MissingIdentifier { line: record.line });
                }
                self.missing_identifier += 1;
                None
            }
        };
        match identifier {
            None => {
                self.isolated += 1;
                self.count(tuple);
            }
            Some(id) => {
                let key = self.keys.identifier(id, self.hash_bits, &mut self.buf);
                let signature = self.signature;
                let person = self.persons.entry(key).or_insert_with(|| match signature {
                    Signature::Multiset => Person::Multiset(0),
                    Signature::Set => Person::Set {
                        sum: 0,
                        seen: Set::default(),
                    },
                });
                match person {
                    Person::Multiset(sum) => *sum = sum.wrapping_add(tuple),
                    Person::Set { sum, seen } => {
                        if seen.insert(tuple) {
                            *sum = sum.wrapping_add(tuple);
                        }
                    }
                }
            }
        }
        Ok(())
    }

    fn count(&mut self, signature: u128) {
        let threshold = self.threshold as u16;
        let count = self.classes.entry(signature).or_insert(0);
        if *count < threshold {
            *count += 1;
        }
    }

    /// Termine le calcul : phase 2 sur les personnes, puis le spectre.
    pub fn finish(mut self) -> Summary {
        let persons = std::mem::take(&mut self.persons);
        let distinct = persons.len() as u64;
        for person in persons.into_values() {
            let signature = match person {
                Person::Multiset(sum) | Person::Set { sum, .. } => sum,
            };
            self.count(signature);
        }
        let mut spectrum = vec![0u64; self.threshold as usize + 1];
        for count in self.classes.values() {
            spectrum[*count as usize] += 1;
        }
        Summary {
            threshold: self.threshold,
            spectrum,
            records: self.records,
            persons: distinct + self.isolated,
            missing_identifier: self.missing_identifier,
            nulls: self.nulls,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::Cli;
    use crate::config::ConfigFile;
    use crate::input::{InputSpec, Reader};
    use clap::Parser;

    fn summary(args: &[&str], input: &str) -> Result<Summary, EngineError> {
        let cli =
            Cli::try_parse_from(std::iter::once("kspectrum").chain(args.iter().copied())).unwrap();
        let config = crate::config::Config::resolve(&cli, ConfigFile::default()).unwrap();
        let mut engine = Engine::new(&config, Keys::from_seed(&[7; 32]));
        for record in Reader::new(input.as_bytes(), InputSpec::from_config(&config)) {
            engine.add(&record.unwrap())?;
        }
        Ok(engine.finish())
    }

    const S1: &str = r#"{"id":"p1","age":30,"cp":"44000"}
{"id":"p2","age":30,"cp":"44000"}
{"id":"p3","age":30,"cp":"44000"}
{"id":"p4","age":41,"cp":"44100"}
{"id":"p5","age":41,"cp":"44100"}
{"id":"p6","age":52,"cp":"44200"}
"#;

    #[test]
    fn spectrum_of_s1() {
        let s = summary(&["-q", "age", "-q", "cp", "-i", "id", "-t", "3"], S1).unwrap();
        assert_eq!(s.spectrum, [0, 1, 1, 1]);
        assert_eq!(
            (s.records, s.persons, s.classes(), s.persons_at_risk()),
            (6, 6, 3, 3)
        );
        let s = summary(&["-q", "age", "-q", "cp", "-i", "id"], S1).unwrap();
        assert_eq!(s.spectrum, [0, 1, 1, 1, 0, 0, 0, 0, 0, 0, 0]);
        assert_eq!(s.persons_at_risk(), 6);
    }

    #[test]
    fn counters_saturate_at_the_threshold() {
        let input: String = (0..25)
            .map(|i| format!("{{\"id\":\"p{i}\",\"g\":\"x\"}}\n"))
            .collect();
        let s = summary(&["-q", "g", "-i", "id", "-t", "3"], &input).unwrap();
        assert_eq!(s.spectrum, [0, 0, 0, 1]);
        assert_eq!(s.persons, 25);
    }

    #[test]
    fn linked_rows_form_one_signature_independent_of_order() {
        let a = summary(
            &["-q", "cp", "-i", "id", "-t", "3"],
            "{\"id\":\"a\",\"cp\":\"1\"}\n{\"id\":\"b\",\"cp\":\"2\"}\n{\"id\":\"b\",\"cp\":\"1\"}\n{\"id\":\"a\",\"cp\":\"2\"}\n",
        )
        .unwrap();
        assert_eq!(a.spectrum, [0, 0, 1, 0]);
        assert_eq!((a.records, a.persons), (4, 2));
    }

    #[test]
    fn multiset_versus_set() {
        let input = "{\"id\":\"a\",\"cp\":\"1\"}\n{\"id\":\"a\",\"cp\":\"1\"}\n{\"id\":\"b\",\"cp\":\"1\"}\n";
        let multiset = summary(&["-q", "cp", "-i", "id", "-t", "3"], input).unwrap();
        assert_eq!(multiset.spectrum, [0, 2, 0, 0]);
        let set = summary(
            &["-q", "cp", "-i", "id", "-t", "3", "--signature", "set"],
            input,
        )
        .unwrap();
        assert_eq!(set.spectrum, [0, 0, 1, 0]);
    }

    #[test]
    fn missing_identifier_isolate_and_fail() {
        let input = "{\"id\":\"p1\",\"cp\":\"1\"}\n{\"cp\":\"1\"}\n{\"id\":null,\"cp\":\"2\"}\n{\"id\":\"p2\",\"cp\":\"2\"}\n";
        let s = summary(&["-q", "cp", "-i", "id", "-t", "3"], input).unwrap();
        assert_eq!(s.spectrum, [0, 0, 2, 0]);
        assert_eq!((s.persons, s.missing_identifier), (4, 2));
        let err = summary(
            &["-q", "cp", "-i", "id", "--missing-identifier", "fail"],
            input,
        );
        assert_eq!(err, Err(EngineError::MissingIdentifier { line: 2 }));
    }

    #[test]
    fn without_identifier_each_row_is_a_unit() {
        let s = summary(
            &["-q", "cp", "-t", "3"],
            "{\"cp\":\"1\"}\n{\"cp\":\"1\"}\n{\"cp\":\"2\"}\n",
        )
        .unwrap();
        assert_eq!(s.spectrum, [0, 1, 1, 0]);
        assert_eq!((s.persons, s.missing_identifier), (3, 0));
    }

    #[test]
    fn nulls_are_counted_per_field() {
        let s = summary(
            &["-q", "age", "-q", "cp", "-i", "id"],
            "{\"id\":\"a\",\"age\":30,\"cp\":null}\n{\"id\":\"b\",\"age\":30}\n{\"id\":\"c\",\"cp\":\"1\"}\n",
        )
        .unwrap();
        assert_eq!(s.nulls, [1, 2]);
    }

    #[test]
    fn below_min_k() {
        let s = summary(&["-q", "age", "-q", "cp", "-i", "id", "-t", "3"], S1).unwrap();
        assert_eq!(s.below(2), (1, 1));
        assert_eq!(s.below(3), (2, 3));
        assert_eq!(s.below(1), (0, 0));
    }

    #[test]
    fn empty_input() {
        let s = summary(&["-q", "age", "-i", "id", "-t", "3"], "").unwrap();
        assert_eq!(s.spectrum, [0, 0, 0, 0]);
        assert_eq!((s.records, s.persons, s.classes()), (0, 0, 0));
    }
}
