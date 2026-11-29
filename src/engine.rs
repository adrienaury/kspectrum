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

use std::collections::HashSet;
use std::hash::{BuildHasherDefault, Hasher};
use std::io;
use std::path::PathBuf;
use std::rc::Rc;

use crate::budget;
use crate::config::{Config, HashBits, MissingIdentifier, Signature};
use crate::hash::Keys;
use crate::input::{Record, Scalar};
use crate::spill::{Accumulator, SpillContext, SpillError, Spillable};

/// Les clés des tables sont déjà des hash uniformes : un simple mélange suffit.
///
/// Le mélange compte : les clés en mémoire d'une table qui a déversé partagent
/// leurs chiffres de poids faible (tranche 0), et hashbrown indexe ses cases
/// par les bits de poids faible du hash.
#[derive(Default)]
pub(crate) struct IdentityHasher(u64);

impl Hasher for IdentityHasher {
    fn finish(&self) -> u64 {
        let h = self.0.wrapping_mul(0x9E37_79B9_7F4A_7C15);
        h ^ (h >> 29)
    }

    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 = self.0.rotate_left(8) ^ u64::from(b);
        }
    }

    fn write_u128(&mut self, n: u128) {
        self.0 = (n as u64) ^ ((n >> 64) as u64).rotate_left(32);
    }
}

type Set = HashSet<u128, BuildHasherDefault<IdentityHasher>>;

/// Signature d'une personne en multiensemble : somme des hash de ses n-uplets.
#[derive(Clone)]
struct MultisetAcc;

impl Accumulator for MultisetAcc {
    type Value = u128;
    fn create(&self) -> u128 {
        0
    }
    fn add(&self, sum: &mut u128, tuple: u128) {
        *sum = sum.wrapping_add(tuple);
    }
    /// Une somme partielle s'ajoute comme une contribution.
    fn spill(&self, sum: &u128, out: &mut dyn FnMut(u128) -> io::Result<()>) -> io::Result<()> {
        out(*sum)
    }
    fn finish(&self, sum: u128) -> u128 {
        sum
    }
}

/// Signature d'une personne en ensemble : somme des hash de ses n-uplets distincts.
#[derive(Clone)]
struct SetAcc;

impl Accumulator for SetAcc {
    type Value = (u128, Set);
    fn create(&self) -> (u128, Set) {
        (0, Set::default())
    }
    fn add(&self, (sum, seen): &mut (u128, Set), tuple: u128) {
        if seen.insert(tuple) {
            *sum = sum.wrapping_add(tuple);
        }
    }
    /// Chaque n-uplet distinct est déversé : la relecture les dédoublonne.
    fn spill(
        &self,
        (_, seen): &(u128, Set),
        out: &mut dyn FnMut(u128) -> io::Result<()>,
    ) -> io::Result<()> {
        seen.iter().try_for_each(|&t| out(t))
    }
    fn extra_bytes(&self, (_, seen): &(u128, Set)) -> u64 {
        budget::table_bytes(seen.capacity(), 16)
    }
    fn finish(&self, (sum, _): (u128, Set)) -> u128 {
        sum
    }
}

/// Unités par signature, compteur bloqué à T (≤ 10 000 : un `u16` suffit).
#[derive(Clone)]
struct CountAcc {
    threshold: u16,
}

impl Accumulator for CountAcc {
    type Value = u16;
    fn create(&self) -> u16 {
        0
    }
    fn add(&self, count: &mut u16, units: u128) {
        let total = u128::from(*count) + units;
        *count = total.min(u128::from(self.threshold)) as u16;
    }
    fn spill(&self, count: &u16, out: &mut dyn FnMut(u128) -> io::Result<()>) -> io::Result<()> {
        out(u128::from(*count))
    }
    fn finish(&self, count: u16) -> u128 {
        u128::from(count)
    }
}

/// Table des personnes, selon la construction de la signature.
enum Persons {
    Multiset(Spillable<MultisetAcc>),
    Set(Spillable<SetAcc>),
}

impl Persons {
    fn add(&mut self, key: u128, tuple: u128) -> Result<(), SpillError> {
        match self {
            Persons::Multiset(t) => t.add(key, tuple),
            Persons::Set(t) => t.add(key, tuple),
        }
    }

    fn drain(
        self,
        sink: &mut dyn FnMut(u128, u128) -> Result<(), SpillError>,
    ) -> Result<(), SpillError> {
        match self {
            Persons::Multiset(t) => t.drain(sink),
            Persons::Set(t) => t.drain(sink),
        }
    }
}

/// Erreur du moteur : code de sortie 1.
#[derive(Debug, PartialEq, Eq)]
pub enum EngineError {
    /// Ligne sans identifiant avec `--missing-identifier fail`.
    MissingIdentifier {
        /// Numéro de ligne.
        line: u64,
    },
    /// Répertoire de déversement inutilisable.
    SpillIo {
        /// Répertoire.
        dir: PathBuf,
        /// Erreur d'origine, loguée en `debug`.
        message: String,
    },
}

impl From<SpillError> for EngineError {
    fn from(err: SpillError) -> Self {
        EngineError::SpillIo {
            dir: err.dir,
            message: err.source.to_string(),
        }
    }
}

impl EngineError {
    /// Code de l'événement de log.
    pub fn code(&self) -> &'static str {
        match self {
            EngineError::MissingIdentifier { .. } => "MISSING_IDENTIFIER",
            EngineError::SpillIo { .. } => "SPILL_IO_ERROR",
        }
    }

    /// Champs de l'événement de log.
    pub fn fields(&self) -> Vec<(&'static str, String)> {
        match self {
            EngineError::MissingIdentifier { line } => vec![("line", line.to_string())],
            EngineError::SpillIo { dir, .. } => vec![("path", dir.display().to_string())],
        }
    }

    /// Détail de l'erreur, pour le niveau `debug`.
    pub fn detail(&self) -> Option<&str> {
        match self {
            EngineError::SpillIo { message, .. } => Some(message),
            EngineError::MissingIdentifier { .. } => None,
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
    /// Le calcul a-t-il déversé sur disque ?
    pub spilled: bool,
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

/// Calcul exact du spectre, en mémoire bornée.
pub struct Engine {
    keys: Keys,
    threshold: u32,
    missing: MissingIdentifier,
    has_identifier: bool,
    hash_bits: HashBits,
    ctx: Rc<SpillContext>,
    persons: Persons,
    classes: Spillable<CountAcc>,
    records: u64,
    isolated: u64,
    missing_identifier: u64,
    nulls: Vec<u64>,
    buf: Vec<u8>,
}

impl Engine {
    /// Moteur pour cette configuration, avec ces clés de hachage et ce budget
    /// mémoire en octets (`None` : illimité).
    pub fn new(config: &Config, keys: Keys, budget: Option<u64>) -> Engine {
        assert!(
            config.threshold <= u32::from(u16::MAX),
            "seuil validé par la configuration"
        );
        let dir = config.spill_dir.clone().unwrap_or_else(std::env::temp_dir);
        let ctx = SpillContext::new(budget, dir);
        let id_bits = config.hash_bits.bits();
        let persons = match config.signature {
            Signature::Multiset => Persons::Multiset(Spillable::new(
                MultisetAcc,
                Rc::clone(&ctx),
                config.partitions,
                id_bits,
            )),
            Signature::Set => Persons::Set(Spillable::new(
                SetAcc,
                Rc::clone(&ctx),
                config.partitions,
                id_bits,
            )),
        };
        let classes = Spillable::new(
            CountAcc {
                threshold: config.threshold as u16,
            },
            Rc::clone(&ctx),
            config.partitions,
            128,
        );
        Engine {
            keys,
            threshold: config.threshold,
            missing: config.missing_identifier,
            has_identifier: !config.identifier.is_empty(),
            hash_bits: config.hash_bits,
            ctx,
            persons,
            classes,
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
                self.classes.add(tuple, 1)?;
            }
            Some(id) => {
                let key = self.keys.identifier(id, self.hash_bits, &mut self.buf);
                self.persons.add(key, tuple)?;
            }
        }
        Ok(())
    }

    /// Termine le calcul : phase 2 sur les personnes, puis le spectre.
    pub fn finish(self) -> Result<Summary, EngineError> {
        let Engine {
            threshold,
            ctx,
            persons,
            mut classes,
            records,
            isolated,
            missing_identifier,
            nulls,
            ..
        } = self;
        let mut distinct = 0u64;
        persons.drain(&mut |_, signature| {
            distinct += 1;
            classes.add(signature, 1)
        })?;
        let mut spectrum = vec![0u64; threshold as usize + 1];
        classes.drain(&mut |_, count| {
            spectrum[count as usize] += 1;
            Ok(())
        })?;
        Ok(Summary {
            threshold,
            spectrum,
            records,
            persons: distinct + isolated,
            missing_identifier,
            nulls,
            spilled: ctx.spilled(),
        })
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
        let mut engine = Engine::new(&config, Keys::from_seed(&[7; 32]), None);
        for record in Reader::new(input.as_bytes(), InputSpec::from_config(&config)) {
            engine.add(&record.unwrap())?;
        }
        engine.finish()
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
