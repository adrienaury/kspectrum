//! Moteur de comparaison entre sortie attendue et sortie obtenue.
//!
//! Règles (voir `tests/cases/README.md`) :
//! - JSON : sous-ensemble récursif par défaut, ou égalité exacte des clés ;
//!   tableaux comparés entiers et dans l'ordre ; nombres comparés
//!   numériquement ; la chaîne `<hex16>` accepte 16 hexadécimaux minuscules.
//! - stderr : liste de lignes, exacte ou contenue dans l'ordre, avec `*` pour
//!   n'importe quelle suite de caractères.

use serde_json::Value;

/// Motif qui accepte une empreinte de 16 caractères hexadécimaux minuscules.
pub const HEX16: &str = "<hex16>";

/// Mode de comparaison d'un objet JSON.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JsonMode {
    /// Chaque clé attendue doit être égale ; les autres sont libres.
    Subset,
    /// Aucune clé en plus ni en moins, à tous les niveaux.
    Exact,
}

/// Compare `actual` à `expected` ; renvoie la liste des écarts trouvés.
pub fn check_json(expected: &Value, actual: &Value, mode: JsonMode) -> Result<(), String> {
    let mut errors = Vec::new();
    walk(expected, actual, mode, "$", &mut errors);
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors.join("\n"))
    }
}

fn walk(expected: &Value, actual: &Value, mode: JsonMode, path: &str, errors: &mut Vec<String>) {
    match (expected, actual) {
        (Value::String(e), Value::String(a)) if e == HEX16 => {
            if !is_hex16(a) {
                errors.push(format!("{path} : attendu {HEX16}, obtenu {actual}"));
            }
        }
        (Value::Object(e), Value::Object(a)) => {
            for (key, ev) in e {
                let sub = format!("{path}.{key}");
                match a.get(key) {
                    Some(av) => walk(ev, av, mode, &sub, errors),
                    None => errors.push(format!("{sub} : clé absente (attendu {ev})")),
                }
            }
            if mode == JsonMode::Exact {
                for key in a.keys().filter(|k| !e.contains_key(*k)) {
                    errors.push(format!("{path}.{key} : clé en trop"));
                }
            }
        }
        (Value::Array(e), Value::Array(a)) => {
            if e.len() != a.len() {
                errors.push(format!(
                    "{path} : {} éléments attendus, {} obtenus\n  attendu : {expected}\n  obtenu  : {actual}",
                    e.len(),
                    a.len()
                ));
                return;
            }
            // Un tableau se compare entier : ses éléments, en mode exact.
            for (i, (ev, av)) in e.iter().zip(a).enumerate() {
                walk(ev, av, JsonMode::Exact, &format!("{path}[{i}]"), errors);
            }
        }
        (Value::Number(e), Value::Number(a)) => {
            if !numbers_equal(e, a) {
                errors.push(format!("{path} : attendu {e}, obtenu {a}"));
            }
        }
        _ => {
            if expected != actual {
                errors.push(format!("{path} : attendu {expected}, obtenu {actual}"));
            }
        }
    }
}

fn numbers_equal(e: &serde_json::Number, a: &serde_json::Number) -> bool {
    if let (Some(x), Some(y)) = (e.as_i64(), a.as_i64()) {
        return x == y;
    }
    if let (Some(x), Some(y)) = (e.as_u64(), a.as_u64()) {
        return x == y;
    }
    match (e.as_f64(), a.as_f64()) {
        (Some(x), Some(y)) => x == y,
        _ => false,
    }
}

fn is_hex16(s: &str) -> bool {
    s.len() == 16
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// Fusion profonde : les clés de `patch` remplacent celles de `base`,
/// récursivement pour les objets.
pub fn deep_merge(base: &mut Value, patch: &Value) {
    match (base, patch) {
        (Value::Object(b), Value::Object(p)) => {
            for (key, pv) in p {
                match b.get_mut(key) {
                    Some(bv) => deep_merge(bv, pv),
                    None => {
                        b.insert(key.clone(), pv.clone());
                    }
                }
            }
        }
        (b, p) => *b = p.clone(),
    }
}

/// `*` remplace n'importe quelle suite de caractères (y compris vide).
pub fn glob_match(pattern: &str, text: &str) -> bool {
    let parts: Vec<&str> = pattern.split('*').collect();
    if parts.len() == 1 {
        return pattern == text;
    }
    let (first, last) = (parts[0], parts[parts.len() - 1]);
    if text.len() < first.len() + last.len() || !text.starts_with(first) || !text.ends_with(last) {
        return false;
    }
    let mut rest = &text[first.len()..text.len() - last.len()];
    for part in &parts[1..parts.len() - 1] {
        match rest.find(part) {
            Some(i) => rest = &rest[i + part.len()..],
            None => return false,
        }
    }
    true
}

/// Mode de comparaison de stderr.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinesMode {
    /// Exactement ces lignes, dans cet ordre.
    Exact,
    /// Ces lignes dans cet ordre ; d'autres peuvent s'intercaler.
    Contains,
}

/// Découpe une sortie en lignes (`\n`, avec un `\r` final toléré).
pub fn lines(bytes: &[u8]) -> Vec<String> {
    String::from_utf8_lossy(bytes)
        .lines()
        .map(|l| l.strip_suffix('\r').unwrap_or(l).to_owned())
        .collect()
}

/// Compare les lignes obtenues aux motifs attendus.
pub fn check_lines(expected: &[String], actual: &[String], mode: LinesMode) -> Result<(), String> {
    let ok = match mode {
        LinesMode::Exact => {
            expected.len() == actual.len()
                && expected.iter().zip(actual).all(|(e, a)| glob_match(e, a))
        }
        LinesMode::Contains => {
            let mut remaining = actual.iter();
            expected
                .iter()
                .all(|e| remaining.by_ref().any(|a| glob_match(e, a)))
        }
    };
    if ok {
        Ok(())
    } else {
        Err(format!(
            "lignes attendues ({mode:?}) :\n{}\nlignes obtenues :\n{}",
            indent(expected),
            indent(actual)
        ))
    }
}

fn indent(lines: &[String]) -> String {
    if lines.is_empty() {
        return "  (aucune)".to_owned();
    }
    lines
        .iter()
        .map(|l| format!("  {l}"))
        .collect::<Vec<_>>()
        .join("\n")
}
