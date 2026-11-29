//! Lecture du flux JSON Lines, ligne à ligne.
//!
//! Chaque ligne non vide doit être un objet JSON. Pour chaque enregistrement,
//! on extrait la valeur de chaque quasi-identifiant et de chaque attribut de
//! l'identifiant, désignés par des chemins pointés (`adresse.cp`).
//!
//! - Une ligne vide ou faite d'espaces est ignorée, sans alerte ; les numéros de
//!   ligne restent ceux du fichier.
//! - Les scalaires gardent leur type et, pour les nombres, leur forme lexicale :
//!   `75`, `"75"` et `75.0` sont trois valeurs distinctes. Aucune normalisation.
//! - Une clé absente, un objet intermédiaire sans la clé, ou un intermédiaire qui
//!   n'est pas un objet donnent `null`.
//! - Une valeur non scalaire (objet, tableau) est une erreur.
//! - Une ligne qui n'est pas du JSON valide, ou pas un objet, est une erreur,
//!   sauf avec `--skip-invalid` : elle est alors comptée et ignorée.

use std::collections::HashMap;
use std::io::{self, BufRead};

use serde::de::IgnoredAny;
use serde_json::value::RawValue;

use crate::config::Config;

/// Valeur scalaire d'un champ, telle qu'écrite dans le flux.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Scalar {
    /// `null`, ou champ absent.
    Null,
    /// `true` ou `false`.
    Bool(bool),
    /// Nombre, dans sa forme lexicale d'origine (`75.0` reste `75.0`).
    Number(String),
    /// Chaîne, échappements JSON décodés.
    String(String),
}

/// Chemin pointé vers un champ (`adresse.cp`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FieldPath {
    text: String,
    segments: Vec<String>,
}

impl FieldPath {
    /// Découpe un chemin sur les points (déjà validé : aucun segment vide).
    pub fn new(text: &str) -> FieldPath {
        FieldPath {
            text: text.to_owned(),
            segments: text.split('.').map(str::to_owned).collect(),
        }
    }

    /// Le chemin tel qu'il a été donné.
    pub fn as_str(&self) -> &str {
        &self.text
    }
}

/// Un enregistrement lu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Record {
    /// Numéro de la ligne dans le flux (à partir de 1).
    pub line: u64,
    /// Valeurs des quasi-identifiants, dans l'ordre des paramètres.
    pub quasi: Vec<Scalar>,
    /// Valeurs des attributs de l'identifiant. `None` si l'un d'eux est absent
    /// ou `null`, ou si aucun identifiant n'est configuré.
    pub identifier: Option<Vec<Scalar>>,
}

/// Erreur de lecture : code de sortie 1.
#[derive(Debug)]
pub enum InputError {
    /// Lecture de l'entrée standard impossible.
    Io(io::Error),
    /// Ligne qui n'est pas du JSON valide (ou pas de l'UTF-8).
    InvalidJson {
        /// Numéro de ligne.
        line: u64,
    },
    /// Ligne JSON valide qui n'est pas un objet.
    NotAnObject {
        /// Numéro de ligne.
        line: u64,
    },
    /// Champ dont la valeur est un objet ou un tableau.
    NonScalarValue {
        /// Chemin du champ.
        field: String,
        /// Numéro de ligne.
        line: u64,
    },
}

impl InputError {
    /// Code de l'événement de log.
    pub fn code(&self) -> &'static str {
        match self {
            InputError::Io(_) => "IO_ERROR",
            InputError::InvalidJson { .. } => "INVALID_JSON",
            InputError::NotAnObject { .. } => "NOT_AN_OBJECT",
            InputError::NonScalarValue { .. } => "NON_SCALAR_VALUE",
        }
    }

    /// Champs de l'événement de log, dans l'ordre.
    pub fn fields(&self) -> Vec<(&'static str, String)> {
        match self {
            InputError::Io(e) => vec![("message", format!("cannot read input: {e}"))],
            InputError::InvalidJson { line } | InputError::NotAnObject { line } => {
                vec![("line", line.to_string())]
            }
            InputError::NonScalarValue { field, line } => {
                vec![("field", field.clone()), ("line", line.to_string())]
            }
        }
    }
}

/// Ce qu'il faut extraire de chaque ligne.
#[derive(Debug, Clone)]
pub struct InputSpec {
    /// Chemins des quasi-identifiants.
    pub quasi: Vec<FieldPath>,
    /// Chemins des attributs de l'identifiant (vide : pas d'identifiant).
    pub identifier: Vec<FieldPath>,
    /// Ignorer les lignes invalides ou non objets au lieu d'échouer.
    pub skip_invalid: bool,
}

impl InputSpec {
    /// Spécification tirée de la configuration.
    pub fn from_config(config: &Config) -> InputSpec {
        InputSpec {
            quasi: config
                .quasi_identifiers
                .iter()
                .map(|p| FieldPath::new(p))
                .collect(),
            identifier: config
                .identifier
                .iter()
                .map(|p| FieldPath::new(p))
                .collect(),
            skip_invalid: config.skip_invalid,
        }
    }
}

/// Itérateur sur les enregistrements d'un flux JSON Lines.
pub struct Reader<R: BufRead> {
    input: R,
    spec: InputSpec,
    buf: Vec<u8>,
    line: u64,
    records: u64,
    skipped: u64,
    failed: bool,
}

impl<R: BufRead> Reader<R> {
    /// Lit `input` selon `spec`.
    pub fn new(input: R, spec: InputSpec) -> Reader<R> {
        Reader {
            input,
            spec,
            buf: Vec::new(),
            line: 0,
            records: 0,
            skipped: 0,
            failed: false,
        }
    }

    /// Nombre d'enregistrements valides lus jusqu'ici.
    pub fn records(&self) -> u64 {
        self.records
    }

    /// Nombre de lignes invalides ignorées (`--skip-invalid`).
    pub fn skipped(&self) -> u64 {
        self.skipped
    }

    fn next_record(&mut self) -> Option<Result<Record, InputError>> {
        loop {
            self.buf.clear();
            match self.input.read_until(b'\n', &mut self.buf) {
                Ok(0) => return None,
                Ok(_) => {}
                Err(e) => return Some(Err(InputError::Io(e))),
            }
            self.line += 1;
            let mut bytes = self.buf.as_slice();
            if self.line == 1 {
                bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
            }
            if bytes.iter().all(u8::is_ascii_whitespace) {
                continue;
            }
            match parse_line(bytes, self.line, &self.spec) {
                Ok(record) => {
                    self.records += 1;
                    return Some(Ok(record));
                }
                Err(InputError::InvalidJson { .. } | InputError::NotAnObject { .. })
                    if self.spec.skip_invalid =>
                {
                    self.skipped += 1;
                }
                Err(e) => return Some(Err(e)),
            }
        }
    }
}

impl<R: BufRead> Iterator for Reader<R> {
    type Item = Result<Record, InputError>;

    /// Après une erreur, l'itération s'arrête.
    fn next(&mut self) -> Option<Self::Item> {
        if self.failed {
            return None;
        }
        let item = self.next_record();
        if matches!(item, Some(Err(_))) {
            self.failed = true;
        }
        item
    }
}

type Object<'a> = HashMap<String, &'a RawValue>;

fn parse_line(bytes: &[u8], line: u64, spec: &InputSpec) -> Result<Record, InputError> {
    let text = std::str::from_utf8(bytes).map_err(|_| InputError::InvalidJson { line })?;
    let object: Object<'_> = match serde_json::from_str(text) {
        Ok(object) => object,
        // Distinguer une ligne invalide d'un JSON valide qui n'est pas un objet.
        Err(_) => {
            return Err(match serde_json::from_str::<IgnoredAny>(text) {
                Ok(_) => InputError::NotAnObject { line },
                Err(_) => InputError::InvalidJson { line },
            });
        }
    };
    let quasi = spec
        .quasi
        .iter()
        .map(|path| extract(&object, path, line))
        .collect::<Result<Vec<_>, _>>()?;
    let identifier = if spec.identifier.is_empty() {
        None
    } else {
        let parts = spec
            .identifier
            .iter()
            .map(|path| extract(&object, path, line))
            .collect::<Result<Vec<_>, _>>()?;
        // Un identifiant composé est absent dès qu'un de ses attributs l'est.
        (!parts.contains(&Scalar::Null)).then_some(parts)
    };
    Ok(Record {
        line,
        quasi,
        identifier,
    })
}

fn extract(object: &Object<'_>, path: &FieldPath, line: u64) -> Result<Scalar, InputError> {
    let (last, parents) = path.segments.split_last().expect("chemin non vide");
    let mut nested: Object<'_>;
    let mut current = object;
    for segment in parents {
        let Some(raw) = current.get(segment) else {
            return Ok(Scalar::Null);
        };
        // Un intermédiaire qui n'est pas un objet ne contient pas la clé.
        match serde_json::from_str::<Object<'_>>(raw.get()) {
            Ok(object) => nested = object,
            Err(_) => return Ok(Scalar::Null),
        }
        current = &nested;
    }
    match current.get(last) {
        None => Ok(Scalar::Null),
        Some(raw) => scalar(raw).ok_or_else(|| InputError::NonScalarValue {
            field: path.text.clone(),
            line,
        }),
    }
}

/// Valeur scalaire d'un JSON brut, ou `None` pour un objet ou un tableau.
fn scalar(raw: &RawValue) -> Option<Scalar> {
    let text = raw.get();
    match text.as_bytes().first()? {
        b'{' | b'[' => None,
        b'"' => serde_json::from_str(text).ok().map(Scalar::String),
        b't' => Some(Scalar::Bool(true)),
        b'f' => Some(Scalar::Bool(false)),
        b'n' => Some(Scalar::Null),
        _ => Some(Scalar::Number(text.to_owned())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(quasi: &[&str], identifier: &[&str], skip_invalid: bool) -> InputSpec {
        InputSpec {
            quasi: quasi.iter().map(|p| FieldPath::new(p)).collect(),
            identifier: identifier.iter().map(|p| FieldPath::new(p)).collect(),
            skip_invalid,
        }
    }

    fn read(input: &str, spec: InputSpec) -> Vec<Result<Record, String>> {
        Reader::new(input.as_bytes(), spec)
            .map(|r| r.map_err(|e| format!("{} {:?}", e.code(), e.fields())))
            .collect()
    }

    fn s(v: &str) -> Scalar {
        Scalar::String(v.to_owned())
    }

    fn n(v: &str) -> Scalar {
        Scalar::Number(v.to_owned())
    }

    #[test]
    fn extracts_quasi_identifiers_and_identifier() {
        let out = read(
            "{\"id\":\"p1\",\"age\":30,\"cp\":\"44000\"}\n",
            spec(&["age", "cp"], &["id"], false),
        );
        assert_eq!(
            out,
            [Ok(Record {
                line: 1,
                quasi: vec![n("30"), s("44000")],
                identifier: Some(vec![s("p1")]),
            })]
        );
    }

    #[test]
    fn scalars_keep_type_and_lexical_form() {
        let out = read(
            "{\"v\":75}\n{\"v\":\"75\"}\n{\"v\":75.0}\n{\"v\":7.5e1}\n{\"v\":true}\n{\"v\":null}\n{\"v\":\"\\u00e9\"}\n",
            spec(&["v"], &[], false),
        );
        let values: Vec<Scalar> = out
            .into_iter()
            .map(|r| r.unwrap().quasi.remove(0))
            .collect();
        assert_eq!(
            values,
            [
                n("75"),
                s("75"),
                n("75.0"),
                n("7.5e1"),
                Scalar::Bool(true),
                Scalar::Null,
                s("é")
            ]
        );
    }

    #[test]
    fn dotted_paths_and_missing_values() {
        let out = read(
            concat!(
                "{\"a\":{\"cp\":\"44000\",\"ville\":\"Nantes\"}}\n",
                "{\"a\":{}}\n",
                "{}\n",
                "{\"a\":\"pas un objet\"}\n",
                "{\"a\":null}\n",
                "{\"a\":{\"cp\":null}}\n",
            ),
            spec(&["a.cp"], &[], false),
        );
        let values: Vec<Scalar> = out
            .into_iter()
            .map(|r| r.unwrap().quasi.remove(0))
            .collect();
        assert_eq!(
            values,
            [
                s("44000"),
                Scalar::Null,
                Scalar::Null,
                Scalar::Null,
                Scalar::Null,
                Scalar::Null
            ]
        );
    }

    #[test]
    fn deep_path() {
        let out = read("{\"a\":{\"b\":{\"c\":1}}}\n", spec(&["a.b.c"], &[], false));
        assert_eq!(out[0].as_ref().unwrap().quasi, [n("1")]);
    }

    #[test]
    fn composite_identifier_is_missing_if_any_part_is() {
        let out = read(
            concat!(
                "{\"nom\":\"MARTIN\",\"naissance\":\"1980-01-01\"}\n",
                "{\"nom\":\"MARTIN\"}\n",
                "{\"nom\":\"MARTIN\",\"naissance\":null}\n",
            ),
            spec(&["nom"], &["nom", "naissance"], false),
        );
        let ids: Vec<_> = out.into_iter().map(|r| r.unwrap().identifier).collect();
        assert_eq!(ids, [Some(vec![s("MARTIN"), s("1980-01-01")]), None, None]);
    }

    #[test]
    fn no_identifier_configured() {
        let out = read("{\"cp\":\"44000\"}\n", spec(&["cp"], &[], false));
        assert_eq!(out[0].as_ref().unwrap().identifier, None);
    }

    #[test]
    fn blank_lines_are_skipped_and_numbering_is_physical() {
        let out = read(
            "{\"cp\":\"a\"}\n\n   \n\t\n{\"cp\":\"b\"}",
            spec(&["cp"], &[], false),
        );
        let lines: Vec<u64> = out.into_iter().map(|r| r.unwrap().line).collect();
        assert_eq!(lines, [1, 5]);
    }

    #[test]
    fn crlf_and_bom_are_accepted() {
        let out = read(
            "\u{feff}{\"cp\":\"a\"}\r\n{\"cp\":\"b\"}\r\n",
            spec(&["cp"], &[], false),
        );
        assert_eq!(out.len(), 2);
        assert!(out.iter().all(Result::is_ok));
    }

    #[test]
    fn invalid_json_stops_with_its_line_number() {
        let out = read(
            "{\"cp\":\"a\"}\n{\"cp\":\n{\"cp\":\"c\"}\n",
            spec(&["cp"], &[], false),
        );
        assert_eq!(out.len(), 2);
        assert_eq!(out[1], Err("INVALID_JSON [(\"line\", \"2\")]".to_owned()));
    }

    #[test]
    fn valid_json_that_is_not_an_object() {
        for line in ["[1,2]", "42", "\"x\"", "null", "true"] {
            let out = read(
                &format!("{{\"cp\":\"a\"}}\n{line}\n"),
                spec(&["cp"], &[], false),
            );
            assert_eq!(
                out[1],
                Err("NOT_AN_OBJECT [(\"line\", \"2\")]".to_owned()),
                "{line}"
            );
        }
    }

    #[test]
    fn invalid_utf8_is_invalid_json() {
        let input: &[u8] = b"{\"cp\":\"\xFF\"}\n";
        let err = Reader::new(input, spec(&["cp"], &[], false))
            .next()
            .unwrap()
            .unwrap_err();
        assert_eq!(err.code(), "INVALID_JSON");
    }

    #[test]
    fn non_scalar_values_are_errors() {
        let out = read(
            "{\"id\":\"a\",\"cp\":[\"44000\"]}\n",
            spec(&["cp"], &["id"], false),
        );
        assert_eq!(
            out[0],
            Err("NON_SCALAR_VALUE [(\"field\", \"cp\"), (\"line\", \"1\")]".to_owned())
        );
        let out = read(
            "{\"id\":{\"v\":1},\"cp\":\"x\"}\n",
            spec(&["cp"], &["id"], false),
        );
        assert_eq!(
            out[0],
            Err("NON_SCALAR_VALUE [(\"field\", \"id\"), (\"line\", \"1\")]".to_owned())
        );
        let out = read("{\"a\":{\"cp\":{}}}\n", spec(&["a.cp"], &[], true));
        assert!(out[0].as_ref().unwrap_err().starts_with("NON_SCALAR_VALUE"));
    }

    #[test]
    fn skip_invalid_counts_and_ignores_bad_lines() {
        let input = "{\"cp\":\"a\"}\n{\"cp\":\n42\n{\"cp\":\"b\"}\n";
        let mut reader = Reader::new(input.as_bytes(), spec(&["cp"], &[], true));
        let lines: Vec<u64> = reader.by_ref().map(|r| r.unwrap().line).collect();
        assert_eq!(lines, [1, 4]);
        assert_eq!((reader.records(), reader.skipped()), (2, 1 + 1));
    }

    #[test]
    fn iteration_stops_after_an_error() {
        let mut reader = Reader::new(
            "[1]\n{\"cp\":\"a\"}\n".as_bytes(),
            spec(&["cp"], &[], false),
        );
        assert!(reader.next().unwrap().is_err());
        assert!(reader.next().is_none());
    }
}
