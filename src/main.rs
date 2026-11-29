//! Point d'entrée en ligne de commande de `kspectrum`.
//!
//! Le binaire reste une fine couche au-dessus de la bibliothèque : il branche
//! les flux standard et traduit le résultat en code de sortie.

use std::io::Write;
use std::process::ExitCode;

fn main() -> ExitCode {
    let stdout = std::io::stdout();
    let stderr = std::io::stderr();
    let mut out = stdout.lock();
    let code = kspectrum::run(
        std::env::args_os(),
        &mut std::io::stdin().lock(),
        &mut out,
        &mut stderr.lock(),
    );
    let _ = out.flush();
    ExitCode::from(code)
}
