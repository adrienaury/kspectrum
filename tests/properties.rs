//! Tests de propriétés du calcul (proptest), sur des entrées aléatoires :
//!
//! - le déversement ne change pas le résultat, quels que soient M et P ;
//! - l'ordre des lignes ne change pas le résultat ;
//! - `personsAtRisk` vaut Σ k·f_k ;
//! - aucun fichier de déversement ne reste sur le disque.

use proptest::prelude::*;
use serde_json::Value;

/// Une ligne : identifiant (absent si `None`) et deux quasi-identifiants.
type Row = (Option<u8>, u8, u8);

fn jsonl(rows: &[Row]) -> String {
    rows.iter()
        .map(|(id, a, b)| match id {
            Some(id) => format!("{{\"id\":\"p{id}\",\"a\":{a},\"b\":\"v{b}\"}}\n"),
            None => format!("{{\"a\":{a},\"b\":\"v{b}\"}}\n"),
        })
        .collect()
}

/// Exécute kspectrum en processus ; renvoie le code et le rapport.
fn run(input: &str, args: &[String]) -> (u8, Value) {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = kspectrum::run(
        std::iter::once("kspectrum".to_owned()).chain(args.iter().cloned()),
        &mut input.as_bytes(),
        &mut out,
        &mut err,
    );
    let report = serde_json::from_slice(&out).unwrap_or_else(|e| {
        panic!(
            "rapport illisible ({e}) ; stderr : {}",
            String::from_utf8_lossy(&err)
        )
    });
    (code, report)
}

fn args(base: &[&str], extra: &[String]) -> Vec<String> {
    base.iter()
        .map(|s| (*s).to_owned())
        .chain(extra.iter().cloned())
        .collect()
}

fn rows() -> impl Strategy<Value = Vec<Row>> {
    prop::collection::vec(
        (prop::option::weighted(0.9, any::<u8>()), 0u8..4, 0u8..3),
        0..600,
    )
}

fn variant() -> impl Strategy<Value = Vec<String>> {
    (
        prop::bool::ANY,
        prop::bool::ANY,
        prop::bool::ANY,
        prop::sample::select(vec![2u32, 3, 5, 10]),
    )
        .prop_map(|(identifier, set, wide, t)| {
            let mut a = vec![
                "-q".into(),
                "a".into(),
                "-q".into(),
                "b".into(),
                "-t".into(),
                t.to_string(),
            ];
            if identifier {
                a.extend(["-i".into(), "id".into()]);
            }
            if set {
                a.extend(["--signature".into(), "set".into()]);
            }
            if wide {
                a.extend(["--hash-bits".into(), "128".into()]);
            }
            a
        })
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    #[test]
    fn spilling_never_changes_the_result(
        rows in rows(),
        variant in variant(),
        kib in 1u32..4,
        partitions in 2u32..9,
    ) {
        let input = jsonl(&rows);
        let (code, reference) = run(&input, &args(&["-m", "unlimited"], &variant));
        prop_assert_eq!(code, 0);
        prop_assert_eq!(&reference["meta"]["spilled"], &Value::Bool(false));

        let dir = tempfile::tempdir().unwrap();
        let spill = [
            "-m".to_owned(), format!("{kib}KiB"),
            "-p".to_owned(), partitions.to_string(),
            "--spill-dir".to_owned(), dir.path().display().to_string(),
        ];
        let (code, mut spilled) = run(&input, &args(&[], &[variant.clone(), spill.to_vec()].concat()));
        prop_assert_eq!(code, 0);
        prop_assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0, "fichiers restants");
        spilled["meta"]["spilled"] = Value::Bool(false);
        prop_assert_eq!(spilled, reference);
    }

    #[test]
    fn row_order_does_not_matter(rows in rows(), variant in variant(), seed in any::<u64>()) {
        let mut shuffled = rows.clone();
        // Mélange déterministe (Fisher-Yates sur un générateur congruentiel).
        let mut state = seed | 1;
        for i in (1..shuffled.len()).rev() {
            state = state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            shuffled.swap(i, (state >> 33) as usize % (i + 1));
        }
        let (_, a) = run(&jsonl(&rows), &variant);
        let (_, b) = run(&jsonl(&shuffled), &variant);
        prop_assert_eq!(a, b);
    }

    #[test]
    fn persons_at_risk_is_the_weighted_sum(rows in rows(), variant in variant()) {
        let (_, report) = run(&jsonl(&rows), &variant);
        let weighted: u64 = report["spectrum"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|e| Some(e.get("k")?.as_u64()? * e["classes"].as_u64()?))
            .sum();
        prop_assert_eq!(report["personsAtRisk"].as_u64().unwrap(), weighted);
        let classes: u64 = report["spectrum"].as_array().unwrap().iter().map(|e| e["classes"].as_u64().unwrap()).sum();
        prop_assert_eq!(report["classes"].as_u64().unwrap(), classes);
    }
}
