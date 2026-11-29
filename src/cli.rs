//! Interface en ligne de commande (clap).
//!
//! Chaque option est facultative ici : sa valeur par défaut, éventuellement
//! fournie par le fichier YAML, est appliquée par [`crate::config::Config::resolve`].

use std::path::PathBuf;

use clap::{Parser, Subcommand};

use crate::config::{MissingIdentifier, Signature};
use crate::log::LogLevel;

/// Exact spectrum of k-anonymity class sizes, computed in streaming.
///
/// Reads JSON Lines on stdin, writes the JSON report on stdout and logs on stderr.
#[derive(Debug, Parser)]
#[command(
    name = "kspectrum",
    version,
    about,
    args_conflicts_with_subcommands = true
)]
pub struct Cli {
    /// Subcommand (none: compute a report)
    #[command(subcommand)]
    pub command: Option<Command>,

    /// YAML configuration file (unknown keys are rejected)
    #[arg(short = 'c', long, value_name = "FILE")]
    pub config: Option<PathBuf>,

    /// Quasi-identifier, as a dotted path (repeatable)
    #[arg(short = 'q', long = "quasi-identifier", value_name = "PATH")]
    pub quasi_identifiers: Vec<String>,

    /// Direct identifier attribute, as a dotted path (repeatable: composite identifier)
    #[arg(short = 'i', long = "identifier", value_name = "PATH")]
    pub identifier: Vec<String>,

    /// Truncation threshold T, at least 2 [default: 10]
    #[arg(short = 't', long, value_name = "T")]
    pub threshold: Option<u32>,

    /// How a person's signature is built [default: multiset]
    #[arg(long, value_enum)]
    pub signature: Option<Signature>,

    /// Memory budget: auto, unlimited or a size (B, KiB, MiB, GiB; at least 1KiB) [default: auto]
    #[arg(short = 'm', long = "max-memory", value_name = "SIZE")]
    pub max_memory: Option<String>,

    /// Number of spill partitions P, at least 2 [default: 16]
    #[arg(short = 'p', long, value_name = "P")]
    pub partitions: Option<u32>,

    /// Directory for temporary spill files [default: system temporary directory]
    #[arg(long = "spill-dir", value_name = "DIR")]
    pub spill_dir: Option<PathBuf>,

    /// What to do with a line without identifier [default: isolate]
    #[arg(long = "missing-identifier", value_enum)]
    pub missing_identifier: Option<MissingIdentifier>,

    /// Hash size in bits: 64 or 128 (the signature is always 128 bits) [default: 64]
    #[arg(long = "hash-bits", value_name = "BITS")]
    pub hash_bits: Option<u32>,

    /// Exit with code 3 if a class has k < K (1 ≤ K ≤ T)
    #[arg(long = "min-k", value_name = "K")]
    pub min_k: Option<u32>,

    /// Skip invalid lines and non-object lines, with an alert
    #[arg(long = "skip-invalid")]
    pub skip_invalid: bool,

    /// Report destination, - for stdout [default: -]
    #[arg(short = 'o', long, value_name = "FILE")]
    pub output: Option<PathBuf>,

    /// Log level on stderr [default: warn]
    #[arg(short = 'l', long = "log-level", value_enum, global = true)]
    pub log_level: Option<LogLevel>,
}

/// Subcommands.
#[derive(Debug, Subcommand)]
pub enum Command {
    /// Compare two reports computed with the same measurement parameters
    Compare {
        /// Report before transformation (pass 1)
        before: PathBuf,
        /// Report after transformation (pass 2)
        after: PathBuf,
    },
}
