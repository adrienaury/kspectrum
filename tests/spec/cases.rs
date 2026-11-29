//! Modèle des cas de non-régression et chargement de `tests/cases/`.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;

use serde::Deserialize;
use serde_json::Value;

use crate::compare::{JsonMode, LinesMode};
use crate::generators;

/// Groupes de cas, dans l'ordre de l'onglet Tests : un fichier `<G>.yaml` chacun.
pub const GROUPS: [&str; 9] = ["N", "P", "I", "Q", "E", "C", "L", "M", "X"];

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    #[default]
    Active,
    Pending,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StdoutMode {
    #[default]
    Subset,
    Exact,
}

impl StdoutMode {
    pub fn json_mode(self) -> JsonMode {
        match self {
            StdoutMode::Subset => JsonMode::Subset,
            StdoutMode::Exact => JsonMode::Exact,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StderrMode {
    #[default]
    Exact,
    Contains,
}

impl StderrMode {
    pub fn lines_mode(self) -> LinesMode {
        match self {
            StderrMode::Exact => LinesMode::Exact,
            StderrMode::Contains => LinesMode::Contains,
        }
    }
}

/// Contenu d'un fichier créé avant l'exécution.
#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
pub enum FileSpec {
    /// Le même fichier (même nom) que dans le cas cité.
    SameAs {
        #[serde(rename = "sameAs")]
        same_as: String,
    },
    /// Un rapport de `fixtures.yaml` (section `reports`).
    Report { report: String },
    /// Contenu littéral.
    Text(String),
}

/// Contenu d'un fichier une fois les `sameAs` suivis.
#[derive(Debug, Clone)]
pub enum ResolvedFile {
    Text(String),
    /// Nom et source du rapport.
    Report(String, ReportSpec),
}

/// Un cas : `{stdin, params} ⇒ {exit, stdout, stderr}`.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Case {
    pub id: String,
    pub but: String,
    #[serde(default)]
    pub status: Status,
    pub stdin: Option<String>,
    pub stdin_cmd: Option<String>,
    #[serde(default)]
    pub files: BTreeMap<String, FileSpec>,
    pub params: String,
    #[serde(default = "one")]
    pub runs: u32,
    pub exit: i32,
    #[serde(default)]
    pub stdout_mode: StdoutMode,
    pub stdout: Value,
    #[serde(default)]
    pub output_files: BTreeMap<String, Value>,
    #[serde(default)]
    pub stderr_mode: StderrMode,
    pub stderr: Vec<String>,
}

fn one() -> u32 {
    1
}

impl Case {
    /// Groupe du cas (`N` pour `N-01`).
    pub fn group(&self) -> &str {
        self.id.split('-').next().unwrap_or("")
    }
}

/// Source d'un rapport partagé.
#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
pub enum ReportSpec {
    /// Le stdout d'un cas.
    StdoutOf {
        #[serde(rename = "stdoutOf")]
        stdout_of: String,
    },
    /// Une exécution dédiée, sans fichier.
    Run { stdin: String, params: String },
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Fixtures {
    pub stdin: BTreeMap<String, String>,
    pub generators: BTreeMap<String, String>,
    pub reports: BTreeMap<String, ReportSpec>,
}

/// Référence vers un autre cas contenue dans un attendu (`{sameAs: …}`).
#[derive(Debug, Clone)]
pub struct SameAs {
    pub id: String,
    pub except: Option<Value>,
}

/// Forme d'un attendu de sortie (stdout ou fichier produit).
#[derive(Debug, Clone)]
pub enum Expected {
    /// Sortie vide (`""`).
    Empty,
    /// Identique au stdout d'un autre cas, sauf les clés de `except`.
    SameAs(SameAs),
    /// JSON comparé selon le mode du cas.
    Json(Value),
}

impl Expected {
    pub fn parse(value: &Value) -> Result<Expected, String> {
        match value {
            Value::String(s) if s.is_empty() => Ok(Expected::Empty),
            Value::Object(map) if map.contains_key("sameAs") => {
                if let Some(key) = map.keys().find(|k| *k != "sameAs" && *k != "except") {
                    return Err(format!("clé inattendue `{key}` à côté de sameAs"));
                }
                let id = map["sameAs"]
                    .as_str()
                    .ok_or("sameAs doit être un identifiant de cas")?
                    .to_owned();
                Ok(Expected::SameAs(SameAs {
                    id,
                    except: map.get("except").cloned(),
                }))
            }
            Value::Object(_) => Ok(Expected::Json(value.clone())),
            other => Err(format!("attendu invalide : {other}")),
        }
    }
}

/// L'ensemble des cas et des fixtures.
#[derive(Debug)]
pub struct Suite {
    pub fixtures: Fixtures,
    pub cases: Vec<Case>,
    index: HashMap<String, usize>,
}

impl Suite {
    /// Charge `fixtures.yaml` puis chaque `<G>.yaml` (documents séparés par `---`).
    pub fn load(dir: &Path) -> Result<Suite, String> {
        let read = |name: &str| {
            std::fs::read_to_string(dir.join(name))
                .map_err(|e| format!("{}: {e}", dir.join(name).display()))
        };
        let fixtures: Fixtures = serde_saphyr::from_str(&read("fixtures.yaml")?)
            .map_err(|e| format!("fixtures.yaml : {e}"))?;
        let mut cases = Vec::new();
        for group in GROUPS {
            let file = format!("{group}.yaml");
            let docs: Vec<Case> =
                serde_saphyr::from_multiple(&read(&file)?).map_err(|e| format!("{file} : {e}"))?;
            cases.extend(docs);
        }
        let mut index = HashMap::new();
        for (i, case) in cases.iter().enumerate() {
            index.entry(case.id.clone()).or_insert(i);
        }
        Ok(Suite {
            fixtures,
            cases,
            index,
        })
    }

    pub fn get(&self, id: &str) -> Option<&Case> {
        self.index.get(id).map(|&i| &self.cases[i])
    }

    /// Octets envoyés sur stdin pour une valeur `stdin:` (fixture, cas ou littéral).
    pub fn resolve_stdin(&self, stdin: &str) -> Result<Vec<u8>, String> {
        self.resolve_stdin_depth(stdin, 0)
    }

    fn resolve_stdin_depth(&self, stdin: &str, depth: u32) -> Result<Vec<u8>, String> {
        if depth > 8 {
            return Err(format!("références stdin trop profondes ({stdin})"));
        }
        if let Some(text) = self.fixtures.stdin.get(stdin) {
            return Ok(text.clone().into_bytes());
        }
        if let Some(case) = self.get(stdin) {
            return self.case_stdin_depth(case, depth + 1);
        }
        Ok(stdin.as_bytes().to_vec())
    }

    /// Octets envoyés sur stdin pour un cas.
    pub fn case_stdin(&self, case: &Case) -> Result<Vec<u8>, String> {
        self.case_stdin_depth(case, 0)
    }

    fn case_stdin_depth(&self, case: &Case, depth: u32) -> Result<Vec<u8>, String> {
        match (&case.stdin, &case.stdin_cmd) {
            (Some(s), None) => self.resolve_stdin_depth(s, depth),
            (None, Some(cmd)) => {
                generators::generate(cmd).ok_or_else(|| format!("générateur inconnu : {cmd}"))
            }
            _ => Err(format!(
                "{} : il faut exactement un de stdin ou stdinCmd",
                case.id
            )),
        }
    }

    /// Suit les `sameAs` d'un fichier jusqu'à un contenu littéral ou un rapport.
    pub fn resolve_file(&self, name: &str, spec: &FileSpec) -> Result<ResolvedFile, String> {
        let mut spec = spec;
        for _ in 0..8 {
            match spec {
                FileSpec::Text(t) => return Ok(ResolvedFile::Text(t.clone())),
                FileSpec::Report { report } => {
                    return match self.fixtures.reports.get(report) {
                        Some(r) => Ok(ResolvedFile::Report(report.clone(), r.clone())),
                        None => Err(format!("files.{name} : rapport inconnu {report}")),
                    };
                }
                FileSpec::SameAs { same_as } => {
                    let other = self
                        .get(same_as)
                        .ok_or_else(|| format!("files.{name} : cas inconnu {same_as}"))?;
                    spec = other
                        .files
                        .get(name)
                        .ok_or_else(|| format!("files.{name} : absent de {same_as}"))?;
                }
            }
        }
        Err(format!("files.{name} : références trop profondes"))
    }

    /// Vérifie la cohérence des cas : identifiants, références, générateurs, cycles.
    pub fn validate(&self) -> Vec<String> {
        let mut errors = Vec::new();
        let mut seen = HashSet::new();
        for case in &self.cases {
            let id = &case.id;
            let mut err = |msg: String| errors.push(format!("{id} : {msg}"));
            if !seen.insert(id.clone()) {
                err("identifiant en double".into());
            }
            let well_formed = id.len() == 4
                && GROUPS.contains(&case.group())
                && id.as_bytes()[1] == b'-'
                && id[2..].bytes().all(|b| b.is_ascii_digit());
            if !well_formed {
                err("identifiant mal formé (attendu G-NN)".into());
            }
            if case.runs == 0 {
                err("runs doit valoir au moins 1".into());
            }
            match (&case.stdin, &case.stdin_cmd) {
                (Some(s), None) => {
                    if looks_like_case_id(s)
                        && self.get(s).is_none()
                        && !self.fixtures.stdin.contains_key(s)
                    {
                        err(format!("stdin cite un cas inconnu : {s}"));
                    }
                }
                (None, Some(cmd)) => {
                    if !self.fixtures.generators.contains_key(cmd)
                        || generators::generate(cmd).is_none()
                    {
                        err(format!("générateur inconnu ou non implémenté : {cmd}"));
                    }
                }
                _ => err("il faut exactement un de stdin ou stdinCmd".into()),
            }
            if shlex::split(&case.params).is_none() {
                err(format!("params illisibles : {}", case.params));
            }
            for (name, spec) in &case.files {
                if let Err(e) = self.resolve_file(name, spec) {
                    err(e);
                }
            }
            let outputs = std::iter::once(("stdout".to_owned(), &case.stdout)).chain(
                case.output_files
                    .iter()
                    .map(|(name, v)| (format!("outputFiles.{name}"), v)),
            );
            for (what, value) in outputs {
                match Expected::parse(value) {
                    Ok(Expected::SameAs(s)) if self.get(&s.id).is_none() => {
                        err(format!("{what} : sameAs cite un cas inconnu {}", s.id));
                    }
                    Ok(_) => {}
                    Err(e) => err(format!("{what} : {e}")),
                }
            }
        }
        for (name, report) in &self.fixtures.reports {
            match report {
                ReportSpec::StdoutOf { stdout_of } if self.get(stdout_of).is_none() => {
                    errors.push(format!("fixtures.reports.{name} : cas inconnu {stdout_of}"));
                }
                ReportSpec::Run { stdin, params } => {
                    if let Err(e) = self.resolve_stdin(stdin) {
                        errors.push(format!("fixtures.reports.{name} : {e}"));
                    }
                    if shlex::split(params).is_none() {
                        errors.push(format!("fixtures.reports.{name} : params illisibles"));
                    }
                }
                ReportSpec::StdoutOf { .. } => {}
            }
        }
        if let Some(cycle) = self.find_cycle() {
            errors.push(format!(
                "dépendance circulaire entre cas : {}",
                cycle.join(" → ")
            ));
        }
        errors
    }

    /// Cas dont l'exécution est nécessaire pour vérifier `case`.
    pub fn dependencies(&self, case: &Case) -> Vec<String> {
        let mut deps = Vec::new();
        for value in std::iter::once(&case.stdout).chain(case.output_files.values()) {
            if let Ok(Expected::SameAs(s)) = Expected::parse(value) {
                deps.push(s.id);
            }
        }
        for (name, spec) in &case.files {
            if let Ok(ResolvedFile::Report(_, ReportSpec::StdoutOf { stdout_of })) =
                self.resolve_file(name, spec)
            {
                deps.push(stdout_of);
            }
        }
        deps
    }

    fn find_cycle(&self) -> Option<Vec<String>> {
        #[derive(Clone, Copy, PartialEq)]
        enum Mark {
            Open,
            Done,
        }
        fn visit(
            suite: &Suite,
            id: &str,
            marks: &mut HashMap<String, Mark>,
            stack: &mut Vec<String>,
        ) -> Option<Vec<String>> {
            match marks.get(id) {
                Some(Mark::Done) => return None,
                Some(Mark::Open) => {
                    let start = stack.iter().position(|s| s == id).unwrap_or(0);
                    let mut cycle = stack[start..].to_vec();
                    cycle.push(id.to_owned());
                    return Some(cycle);
                }
                None => {}
            }
            let case = suite.get(id)?;
            marks.insert(id.to_owned(), Mark::Open);
            stack.push(id.to_owned());
            for dep in suite.dependencies(case) {
                if let Some(cycle) = visit(suite, &dep, marks, stack) {
                    return Some(cycle);
                }
            }
            stack.pop();
            marks.insert(id.to_owned(), Mark::Done);
            None
        }
        let mut marks = HashMap::new();
        for case in &self.cases {
            if let Some(cycle) = visit(self, &case.id, &mut marks, &mut Vec::new()) {
                return Some(cycle);
            }
        }
        None
    }
}

fn looks_like_case_id(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 4
        && b[0].is_ascii_uppercase()
        && b[1] == b'-'
        && b[2..].iter().all(u8::is_ascii_digit)
}
