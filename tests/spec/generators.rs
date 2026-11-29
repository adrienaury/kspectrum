//! Générateurs de jeux de données volumineux (G1, G2).
//!
//! La définition de référence est la commande `jq` de `tests/cases/fixtures.yaml` :
//! la sortie produite ici doit lui être identique octet pour octet. Les écrire
//! en Rust évite de dépendre de `jq` (absent par défaut sous Windows).

use std::fmt::Write as _;

/// Produit le flux d'un générateur, ou `None` s'il est inconnu.
pub fn generate(name: &str) -> Option<Vec<u8>> {
    match name {
        "G1" => Some(g1()),
        "G2" => Some(g2()),
        _ => None,
    }
}

/// `seq 1 1000 | jq -c '{id: "p\(.)", g: (if . <= 100 then "u\(.)" else "g\(. % 50)" end)}'`
fn g1() -> Vec<u8> {
    let mut out = String::new();
    for n in 1..=1000u32 {
        if n <= 100 {
            writeln!(out, r#"{{"id":"p{n}","g":"u{n}"}}"#).unwrap();
        } else {
            writeln!(out, r#"{{"id":"p{n}","g":"g{}"}}"#, n % 50).unwrap();
        }
    }
    out.into_bytes()
}

/// `seq 0 2999 | jq -c '{id: "p\(. % 1000)", cp: "c\(. % 7)"}'`
fn g2() -> Vec<u8> {
    let mut out = String::new();
    for n in 0..3000u32 {
        writeln!(out, r#"{{"id":"p{}","cp":"c{}"}}"#, n % 1000, n % 7).unwrap();
    }
    out.into_bytes()
}
