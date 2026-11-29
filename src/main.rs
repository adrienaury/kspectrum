//! Point d'entrée en ligne de commande de `kspectrum`.
//!
//! Le binaire reste une fine couche au-dessus de la bibliothèque : il lit les
//! paramètres, appelle le moteur et traduit le résultat en code de sortie.

use clap::Parser;

/// Spectre exact des cardinalités de classes k, calculé en streaming.
#[derive(Debug, Parser)]
#[command(name = "kspectrum", version, about)]
struct Cli {}

fn main() {
    let _cli = Cli::parse();
}
