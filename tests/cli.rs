//! Tests de fumée du binaire.
//!
//! Le binaire testé est celui de `cargo` par défaut, ou celui désigné par la
//! variable `KSPECTRUM_BIN` (utilisée par le workflow de release pour rejouer
//! les tests sur chaque binaire produit).

use std::path::PathBuf;
use std::process::Command;

fn bin() -> PathBuf {
    std::env::var_os("KSPECTRUM_BIN")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_BIN_EXE_kspectrum")))
}

#[test]
fn version_prints_name_and_version() {
    let out = Command::new(bin()).arg("--version").output().unwrap();
    assert!(out.status.success(), "exit: {:?}", out.status);
    assert_eq!(
        String::from_utf8(out.stdout).unwrap(),
        format!("kspectrum {}\n", env!("CARGO_PKG_VERSION"))
    );
    assert!(out.stderr.is_empty());
}

#[test]
fn unknown_flag_is_a_usage_error() {
    let out = Command::new(bin()).arg("--foo").output().unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert!(out.stdout.is_empty());
}
