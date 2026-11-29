//! Table agrégée à mémoire bornée, avec déversement sur disque par tranches de
//! hash (*hybrid hash*).
//!
//! Les clés sont des hash uniformes, vus comme des nombres en base P : le
//! chiffre de rang `l` désigne la tranche au niveau `l`. Quand la table sature :
//!
//! 1. on passe au niveau suivant : les entrées dont le chiffre de ce niveau
//!    n'est pas 0 sont écrites dans le fichier de leur tranche, puis retirées ;
//! 2. pour la suite du flux, une clé de la tranche 0 reste en mémoire, les autres
//!    vont dans leur fichier sous forme de contributions `(clé, valeur)` ;
//! 3. en fin de flux, chaque fichier est relu dans une table neuve, qui
//!    peut elle-même redécouper sa tranche. Les tranches étant disjointes, les
//!    résultats s'additionnent exactement.
//!
//! Les fichiers sont anonymes (`tempfile_in`) : créés en 0600 sous Unix,
//! supprimés par le système à leur fermeture, même si le processus s'arrête
//! brutalement. Leur contenu n'est fait que de hash à clé éphémère.

use std::collections::HashMap;
use std::fs::File;
use std::hash::BuildHasherDefault;
use std::io::{self, BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::PathBuf;
use std::rc::Rc;

use crate::budget::{self, Meter};
use crate::engine::IdentityHasher;

/// Nombre d'entrées toujours admises, pour garantir la progression même quand
/// le budget est déjà occupé ailleurs.
const MIN_ENTRIES: usize = 4;

/// Taille d'une contribution sur disque : clé et valeur, 16 octets chacune.
const RECORD_BYTES: usize = 32;

/// Comment une valeur s'accumule.
pub trait Accumulator: Clone {
    /// Valeur accumulée pour une clé.
    type Value;
    /// Valeur d'une clé nouvelle.
    fn create(&self) -> Self::Value;
    /// Ajoute une contribution.
    fn add(&self, value: &mut Self::Value, contribution: u128);
    /// Contributions équivalentes à la valeur, pour la déverser.
    fn spill(
        &self,
        value: &Self::Value,
        out: &mut dyn FnMut(u128) -> io::Result<()>,
    ) -> io::Result<()>;
    /// Octets alloués par la valeur hors de la table.
    fn extra_bytes(&self, _value: &Self::Value) -> u64 {
        0
    }
    /// Valeur finale.
    fn finish(&self, value: Self::Value) -> u128;
}

/// Erreur d'entrée-sortie sur les fichiers de déversement.
#[derive(Debug)]
pub struct SpillError {
    /// Répertoire de déversement.
    pub dir: PathBuf,
    /// Erreur d'origine.
    pub source: io::Error,
}

/// Contexte partagé par les tables d'une exécution.
#[derive(Debug)]
pub struct SpillContext {
    /// Compteur de mémoire.
    pub meter: Meter,
    /// Répertoire des fichiers temporaires.
    pub dir: PathBuf,
    spilled: std::cell::Cell<bool>,
}

impl SpillContext {
    /// Contexte pour ce budget et ce répertoire.
    pub fn new(budget: Option<u64>, dir: PathBuf) -> Rc<SpillContext> {
        Rc::new(SpillContext {
            meter: Meter::new(budget),
            dir,
            spilled: std::cell::Cell::new(false),
        })
    }

    /// Un déversement a-t-il eu lieu ?
    pub fn spilled(&self) -> bool {
        self.spilled.get()
    }

    fn error(&self, source: io::Error) -> SpillError {
        SpillError {
            dir: self.dir.clone(),
            source,
        }
    }
}

struct SpillFile {
    level: u32,
    writer: BufWriter<File>,
}

type Table<V> = HashMap<u128, V, BuildHasherDefault<IdentityHasher>>;

/// Table agrégée qui déverse sur disque au-delà du budget.
pub struct Spillable<A: Accumulator> {
    acc: A,
    ctx: Rc<SpillContext>,
    table: Table<A::Value>,
    /// Octets comptés pour cette table (cases et valeurs).
    bytes: u64,
    extra: u64,
    partitions: u128,
    /// Chiffres déjà fixés par la tranche que traite cette table.
    base: u32,
    /// Chiffres `base..depth` : 0 pour les clés en mémoire.
    depth: u32,
    max_depth: u32,
    files: HashMap<(u32, u128), SpillFile>,
}

impl<A: Accumulator> Spillable<A> {
    /// Table vide pour des clés de `key_bits` bits, découpées en `partitions` tranches.
    pub fn new(acc: A, ctx: Rc<SpillContext>, partitions: u32, key_bits: u32) -> Self {
        Self::at_level(
            acc,
            ctx,
            u128::from(partitions),
            max_depth(partitions, key_bits),
            0,
        )
    }

    fn at_level(
        acc: A,
        ctx: Rc<SpillContext>,
        partitions: u128,
        max_depth: u32,
        base: u32,
    ) -> Self {
        Spillable {
            acc,
            ctx,
            table: Table::default(),
            bytes: 0,
            extra: 0,
            partitions,
            base,
            depth: base,
            max_depth,
            files: HashMap::new(),
        }
    }

    fn slot() -> usize {
        std::mem::size_of::<(u128, A::Value)>()
    }

    fn digit(&self, key: u128, level: u32) -> u128 {
        (key / self.partitions.pow(level)) % self.partitions
    }

    /// Ajoute une contribution pour une clé.
    pub fn add(&mut self, key: u128, contribution: u128) -> Result<(), SpillError> {
        for level in self.base..self.depth {
            let digit = self.digit(key, level);
            if digit != 0 {
                return self.write(level, digit, key, contribution);
            }
        }
        if let Some(value) = self.table.get_mut(&key) {
            let before = self.acc.extra_bytes(value);
            self.acc.add(value, contribution);
            let after = self.acc.extra_bytes(value);
            self.set_extra(self.extra - before + after);
            if self.ctx.meter.over() && self.can_split() {
                self.split()?;
            }
            return Ok(());
        }
        while self.needs_room() && self.can_split() {
            self.split()?;
            let level = self.depth - 1;
            let digit = self.digit(key, level);
            if digit != 0 {
                return self.write(level, digit, key, contribution);
            }
        }
        let mut value = self.acc.create();
        self.acc.add(&mut value, contribution);
        let extra = self.acc.extra_bytes(&value);
        self.table.insert(key, value);
        self.set_extra(self.extra + extra);
        self.sync_bytes();
        Ok(())
    }

    /// Une entrée nouvelle ferait-elle dépasser le budget ?
    fn needs_room(&self) -> bool {
        if self.table.len() < MIN_ENTRIES {
            return false;
        }
        let growth = if self.table.len() < self.table.capacity() {
            0
        } else {
            // Pendant l'agrandissement, l'ancienne et la nouvelle table coexistent.
            budget::grown_table_bytes(self.table.capacity(), Self::slot())
        };
        !self.ctx.meter.fits(growth)
    }

    fn can_split(&self) -> bool {
        self.depth < self.max_depth && self.table.len() >= MIN_ENTRIES
    }

    /// Passe au niveau suivant : déverse les entrées dont le chiffre n'est pas 0.
    fn split(&mut self) -> Result<(), SpillError> {
        let level = self.depth;
        self.depth += 1;
        let moving: Vec<u128> = self
            .table
            .keys()
            .copied()
            .filter(|&k| self.digit(k, level) != 0)
            .collect();
        for key in moving {
            let value = self.table.remove(&key).expect("clé présente");
            let digit = self.digit(key, level);
            self.extra -= self.acc.extra_bytes(&value);
            let acc = self.acc.clone();
            let mut contributions = Vec::new();
            acc.spill(&value, &mut |c| {
                contributions.push(c);
                Ok(())
            })
            .map_err(|e| self.ctx.error(e))?;
            for c in contributions {
                self.write(level, digit, key, c)?;
            }
        }
        self.table.shrink_to_fit();
        self.set_extra(self.extra);
        self.sync_bytes();
        Ok(())
    }

    fn write(
        &mut self,
        level: u32,
        digit: u128,
        key: u128,
        contribution: u128,
    ) -> Result<(), SpillError> {
        let ctx = Rc::clone(&self.ctx);
        let file = match self.files.entry((level, digit)) {
            std::collections::hash_map::Entry::Occupied(e) => e.into_mut(),
            std::collections::hash_map::Entry::Vacant(e) => {
                let file = tempfile::tempfile_in(&ctx.dir).map_err(|err| ctx.error(err))?;
                ctx.spilled.set(true);
                e.insert(SpillFile {
                    level,
                    writer: BufWriter::new(file),
                })
            }
        };
        let mut record = [0u8; RECORD_BYTES];
        record[..16].copy_from_slice(&key.to_le_bytes());
        record[16..].copy_from_slice(&contribution.to_le_bytes());
        file.writer.write_all(&record).map_err(|e| ctx.error(e))
    }

    fn set_extra(&mut self, extra: u64) {
        let before = self.bytes;
        self.extra = extra;
        self.bytes = budget::table_bytes(self.table.capacity(), Self::slot()) + extra;
        self.ctx.meter.update(before, self.bytes);
    }

    fn sync_bytes(&mut self) {
        self.set_extra(self.extra);
    }

    /// Vide la table : chaque clé et sa valeur finale passent à `sink`, d'abord
    /// celles en mémoire, puis celles de chaque fichier, relu récursivement.
    pub fn drain(
        mut self,
        sink: &mut dyn FnMut(u128, u128) -> Result<(), SpillError>,
    ) -> Result<(), SpillError> {
        let table = std::mem::take(&mut self.table);
        for (key, value) in table {
            sink(key, self.acc.finish(value))?;
        }
        self.extra = 0;
        self.sync_bytes();

        let mut files: Vec<((u32, u128), SpillFile)> = self.files.drain().collect();
        files.sort_by_key(|(slot, _)| *slot);
        for (_, file) in files {
            let mut child = Spillable::at_level(
                self.acc.clone(),
                Rc::clone(&self.ctx),
                self.partitions,
                self.max_depth,
                file.level + 1,
            );
            let mut reader = rewind(file.writer).map_err(|e| self.ctx.error(e))?;
            let mut record = [0u8; RECORD_BYTES];
            loop {
                match reader.read_exact(&mut record) {
                    Ok(()) => {}
                    Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => break,
                    Err(e) => return Err(self.ctx.error(e)),
                }
                let key = u128::from_le_bytes(record[..16].try_into().expect("16 octets"));
                let contribution = u128::from_le_bytes(record[16..].try_into().expect("16 octets"));
                child.add(key, contribution)?;
            }
            // Le fichier est fermé, donc supprimé, avant le traitement de la tranche.
            drop(reader);
            child.drain(sink)?;
        }
        Ok(())
    }
}

impl<A: Accumulator> Drop for Spillable<A> {
    fn drop(&mut self) {
        self.ctx.meter.update(self.bytes, 0);
        self.bytes = 0;
    }
}

fn rewind(writer: BufWriter<File>) -> io::Result<BufReader<File>> {
    let mut file = writer.into_inner().map_err(|e| e.into_error())?;
    file.seek(SeekFrom::Start(0))?;
    Ok(BufReader::new(file))
}

/// Nombre de niveaux utiles : tant que P^niveau reste sous 2^key_bits.
fn max_depth(partitions: u32, key_bits: u32) -> u32 {
    let p = u128::from(partitions);
    let limit = if key_bits >= 128 {
        u128::MAX
    } else {
        (1u128 << key_bits) - 1
    };
    let mut depth = 0;
    let mut power: u128 = 1;
    while let Some(next) = power.checked_mul(p) {
        if next > limit {
            break;
        }
        power = next;
        depth += 1;
    }
    depth
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    #[derive(Clone)]
    struct Sum;

    impl Accumulator for Sum {
        type Value = u128;
        fn create(&self) -> u128 {
            0
        }
        fn add(&self, value: &mut u128, c: u128) {
            *value = value.wrapping_add(c);
        }
        fn spill(
            &self,
            value: &u128,
            out: &mut dyn FnMut(u128) -> io::Result<()>,
        ) -> io::Result<()> {
            out(*value)
        }
        fn finish(&self, value: u128) -> u128 {
            value
        }
    }

    fn keys(n: u64) -> impl Iterator<Item = u128> {
        (0..n).map(|i| {
            let h = blake3::hash(&i.to_le_bytes());
            u128::from_le_bytes(h.as_bytes()[..16].try_into().unwrap())
        })
    }

    fn run(budget: Option<u64>, partitions: u32, key_bits: u32) -> (BTreeMap<u128, u128>, bool) {
        let dir = tempfile::tempdir().unwrap();
        let ctx = SpillContext::new(budget, dir.path().to_owned());
        let mut table = Spillable::new(Sum, Rc::clone(&ctx), partitions, key_bits);
        let mask = if key_bits >= 128 {
            u128::MAX
        } else {
            (1u128 << key_bits) - 1
        };
        for (i, key) in keys(500).enumerate() {
            for rep in 0..(i % 3 + 1) {
                table.add(key & mask, (i * 10 + rep) as u128).unwrap();
            }
        }
        let mut out = BTreeMap::new();
        table
            .drain(&mut |k, v| {
                assert!(out.insert(k, v).is_none(), "clé rendue deux fois");
                Ok(())
            })
            .unwrap();
        assert_eq!(ctx.meter.used(), 0, "mémoire non rendue");
        assert_eq!(
            std::fs::read_dir(dir.path()).unwrap().count(),
            0,
            "fichiers restants"
        );
        (out, ctx.spilled())
    }

    #[test]
    fn spilling_gives_the_same_result() {
        let (reference, spilled) = run(None, 16, 128);
        assert!(!spilled);
        assert_eq!(reference.len(), 500);
        for (budget, partitions, bits) in [
            (1024, 2, 128),
            (1024, 3, 128),
            (4096, 4, 128),
            (2048, 16, 128),
            (1024, 2, 64),
        ] {
            let (out, spilled) = run(Some(budget), partitions, bits);
            assert!(spilled, "{budget} {partitions}");
            if bits == 128 {
                assert_eq!(out, reference, "{budget} {partitions}");
            } else {
                assert_eq!(out.len(), 500);
            }
        }
    }

    #[test]
    fn max_depth_follows_key_width() {
        assert_eq!(max_depth(2, 128), 127);
        assert_eq!(max_depth(2, 64), 63);
        assert_eq!(max_depth(16, 64), 15);
        assert_eq!(max_depth(3, 64), 40);
    }

    #[test]
    fn unusable_directory() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("not-a-dir");
        std::fs::write(&file, "").unwrap();
        let ctx = SpillContext::new(Some(1024), file.clone());
        let mut table = Spillable::new(Sum, ctx, 2, 128);
        let err = keys(200).try_for_each(|k| table.add(k, 1)).unwrap_err();
        assert_eq!(err.dir, file);
    }
}
