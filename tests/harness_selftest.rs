//! Tests unitaires du harnais de non-régression (`tests/spec/`).
//!
//! Le harnais est compilé sans le harnais de test standard (`harness = false`),
//! qui n'exécuterait pas de `#[test]` : ses modules sont donc inclus ici, avec
//! leurs tests unitaires.

#[path = "spec/compare.rs"]
mod compare;

#[path = "spec/generators.rs"]
mod generators;

mod compare_tests {
    use crate::compare::*;
    use serde_json::json;

    #[test]
    fn subset_ignores_extra_keys() {
        let e = json!({"a": 1, "m": {"t": 3}});
        let a = json!({"a": 1, "b": 2, "m": {"t": 3, "u": 4}});
        assert!(check_json(&e, &a, JsonMode::Subset).is_ok());
        assert!(check_json(&e, &a, JsonMode::Exact).is_err());
    }

    #[test]
    fn exact_reports_missing_and_extra_keys() {
        let err = check_json(
            &json!({"a": 1, "c": 3}),
            &json!({"a": 1, "b": 2}),
            JsonMode::Exact,
        )
        .unwrap_err();
        assert!(err.contains("$.c : clé absente"), "{err}");
        assert!(err.contains("$.b : clé en trop"), "{err}");
    }

    #[test]
    fn exact_is_recursive() {
        let e = json!({"meta": {"params": {"t": 3}}});
        let a = json!({"meta": {"params": {"t": 3, "x": 1}}});
        assert!(check_json(&e, &a, JsonMode::Exact).is_err());
    }

    #[test]
    fn arrays_are_compared_whole_and_in_order() {
        let e = json!({"s": [{"k": 1, "c": 0}, {"k": 2, "c": 1}]});
        assert!(
            check_json(
                &e,
                &json!({"s": [{"k": 1, "c": 0}, {"k": 2, "c": 1}]}),
                JsonMode::Subset
            )
            .is_ok()
        );
        assert!(
            check_json(
                &e,
                &json!({"s": [{"k": 2, "c": 1}, {"k": 1, "c": 0}]}),
                JsonMode::Subset
            )
            .is_err()
        );
        assert!(check_json(&e, &json!({"s": [{"k": 1, "c": 0}]}), JsonMode::Subset).is_err());
        // Les éléments d'un tableau n'acceptent pas de clé en plus, même en mode sous-ensemble.
        assert!(
            check_json(
                &e,
                &json!({"s": [{"k": 1, "c": 0, "x": 9}, {"k": 2, "c": 1}]}),
                JsonMode::Subset
            )
            .is_err()
        );
    }

    #[test]
    fn empty_array_expected() {
        assert!(
            check_json(
                &json!({"alerts": []}),
                &json!({"alerts": []}),
                JsonMode::Subset
            )
            .is_ok()
        );
        assert!(
            check_json(
                &json!({"alerts": []}),
                &json!({"alerts": [{"code": "X"}]}),
                JsonMode::Subset
            )
            .is_err()
        );
    }

    #[test]
    fn numbers_compare_numerically() {
        assert!(check_json(&json!({"r": 1}), &json!({"r": 1.0}), JsonMode::Exact).is_ok());
        assert!(check_json(&json!({"r": 0.5}), &json!({"r": 0.5}), JsonMode::Exact).is_ok());
        assert!(check_json(&json!({"r": -3}), &json!({"r": -3}), JsonMode::Exact).is_ok());
        assert!(check_json(&json!({"r": 1}), &json!({"r": 2}), JsonMode::Exact).is_err());
    }

    #[test]
    fn types_are_not_coerced() {
        assert!(check_json(&json!({"v": 1}), &json!({"v": "1"}), JsonMode::Subset).is_err());
        assert!(check_json(&json!({"v": null}), &json!({"v": 0}), JsonMode::Subset).is_err());
        assert!(check_json(&json!({"v": null}), &json!({"v": null}), JsonMode::Subset).is_ok());
    }

    #[test]
    fn hex16_pattern() {
        let e = json!({"f": HEX16});
        assert!(check_json(&e, &json!({"f": "0123456789abcdef"}), JsonMode::Exact).is_ok());
        assert!(check_json(&e, &json!({"f": "0123456789ABCDEF"}), JsonMode::Exact).is_err());
        assert!(check_json(&e, &json!({"f": "0123456789abcde"}), JsonMode::Exact).is_err());
        assert!(check_json(&e, &json!({"f": 12}), JsonMode::Exact).is_err());
    }

    #[test]
    fn deep_merge_overrides_nested_keys() {
        let mut base = json!({"meta": {"spilled": false, "params": {"t": 3}}, "classes": 3});
        deep_merge(&mut base, &json!({"meta": {"spilled": true}}));
        assert_eq!(
            base,
            json!({"meta": {"spilled": true, "params": {"t": 3}}, "classes": 3})
        );
    }

    #[test]
    fn glob() {
        assert!(glob_match(
            "level=error code=USAGE message=*",
            "level=error code=USAGE message=\"oups\""
        ));
        assert!(glob_match(
            "level=error code=USAGE message=*",
            "level=error code=USAGE message="
        ));
        assert!(!glob_match(
            "level=error code=USAGE message=*",
            "level=error code=USAGE"
        ));
        assert!(glob_match("a * b *", "a 1 b 2"));
        assert!(glob_match("x*y*z", "xyz"));
        assert!(!glob_match("x*y*z", "xzy"));
        assert!(glob_match("exact", "exact"));
        assert!(!glob_match("exact", "exact!"));
        assert!(glob_match("*", ""));
    }

    #[test]
    fn lines_exact_and_contains() {
        let exp = vec![
            "level=info code=A *".to_owned(),
            "level=info code=B n=*".to_owned(),
        ];
        let act = lines(b"level=info code=A x=1\nlevel=debug code=Z\nlevel=info code=B n=3\n");
        assert!(check_lines(&exp, &act, LinesMode::Contains).is_ok());
        assert!(check_lines(&exp, &act, LinesMode::Exact).is_err());
        let reversed: Vec<String> = act.iter().rev().cloned().collect();
        assert!(check_lines(&exp, &reversed, LinesMode::Contains).is_err());
        assert!(check_lines(&[], &lines(b""), LinesMode::Exact).is_ok());
        assert!(check_lines(&[], &lines(b"level=info code=X\n"), LinesMode::Exact).is_err());
    }

    #[test]
    fn crlf_is_tolerated() {
        assert_eq!(lines(b"a\r\nb\r\n"), vec!["a", "b"]);
    }
}

mod generators_tests {
    use crate::generators::generate;

    fn lines(name: &str) -> Vec<String> {
        String::from_utf8(generate(name).unwrap())
            .unwrap()
            .lines()
            .map(str::to_owned)
            .collect()
    }

    // Tailles et lignes relevées sur la sortie de la commande jq de référence.
    #[test]
    fn g1_matches_jq_reference() {
        assert_eq!(generate("G1").unwrap().len(), 23_705);
        let l = lines("G1");
        assert_eq!(l.len(), 1000);
        assert_eq!(l[0], r#"{"id":"p1","g":"u1"}"#);
        assert_eq!(l[99], r#"{"id":"p100","g":"u100"}"#);
        assert_eq!(l[100], r#"{"id":"p101","g":"g1"}"#);
        assert_eq!(l[999], r#"{"id":"p1000","g":"g0"}"#);
    }

    #[test]
    fn g2_matches_jq_reference() {
        assert_eq!(generate("G2").unwrap().len(), 71_670);
        let l = lines("G2");
        assert_eq!(l.len(), 3000);
        assert_eq!(l[0], r#"{"id":"p0","cp":"c0"}"#);
        assert_eq!(l[2999], r#"{"id":"p999","cp":"c3"}"#);
    }

    #[test]
    fn unknown_generator() {
        assert!(generate("G3").is_none());
    }
}
