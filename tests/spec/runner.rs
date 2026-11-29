//! Exécution du binaire pour un cas, avec mise en cache des sorties.

use std::collections::{BTreeMap, HashMap};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crate::cases::{Case, ReportSpec, ResolvedFile, Suite};

/// Délai maximal d'une exécution : au-delà, le processus est tué et le cas échoue.
pub const TIMEOUT: Duration = Duration::from_secs(60);

/// Ce qu'une exécution a produit.
#[derive(Debug)]
pub struct RunOutput {
    pub code: Option<i32>,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    /// Fichiers attendus en sortie (`outputFiles`) : `None` s'ils n'existent pas.
    pub output_files: BTreeMap<String, Option<Vec<u8>>>,
    /// Entrées laissées dans le répertoire temporaire du processus.
    pub leftovers: Vec<String>,
}

type Slot = Arc<OnceLock<Result<Arc<RunOutput>, String>>>;

/// Lance le binaire et garde en cache la sortie de chaque cas et de chaque rapport.
pub struct Runner {
    pub suite: Arc<Suite>,
    bin: PathBuf,
    cases: Mutex<HashMap<String, Slot>>,
    reports: Mutex<HashMap<String, Slot>>,
}

impl Runner {
    pub fn new(suite: Arc<Suite>, bin: PathBuf) -> Runner {
        Runner {
            suite,
            bin,
            cases: Mutex::default(),
            reports: Mutex::default(),
        }
    }

    /// Sortie du cas `id`, calculée une seule fois (partagée par `sameAs` et les rapports).
    pub fn output_of(&self, id: &str) -> Result<Arc<RunOutput>, String> {
        let slot = slot(&self.cases, id);
        slot.get_or_init(|| {
            let case = self
                .suite
                .get(id)
                .ok_or_else(|| format!("cas inconnu : {id}"))?;
            self.run_case(case).map(Arc::new)
        })
        .clone()
    }

    /// Nouvelle exécution du cas, sans cache.
    pub fn run_case(&self, case: &Case) -> Result<RunOutput, String> {
        let dir = tempfile::tempdir().map_err(|e| format!("répertoire temporaire : {e}"))?;
        for (name, spec) in &case.files {
            let bytes = match self.suite.resolve_file(name, spec)? {
                ResolvedFile::Text(text) => text.into_bytes(),
                ResolvedFile::Report(report, source) => {
                    self.report(&report, &source)?.stdout.clone()
                }
            };
            std::fs::write(dir.path().join(name), bytes)
                .map_err(|e| format!("files.{name} : {e}"))?;
        }
        let stdin = self.suite.case_stdin(case)?;
        let args = shlex::split(&case.params)
            .ok_or_else(|| format!("params illisibles : {}", case.params))?;
        let outputs: Vec<&str> = case.output_files.keys().map(String::as_str).collect();
        exec(&self.bin, dir.path(), &args, stdin, &outputs)
    }

    fn report(&self, name: &str, source: &ReportSpec) -> Result<Arc<RunOutput>, String> {
        match source {
            ReportSpec::StdoutOf { stdout_of } => self.output_of(stdout_of),
            ReportSpec::Run { stdin, params } => {
                let slot = slot(&self.reports, name);
                slot.get_or_init(|| {
                    let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
                    let stdin = self.suite.resolve_stdin(stdin)?;
                    let args = shlex::split(params).ok_or("params illisibles")?;
                    exec(&self.bin, dir.path(), &args, stdin, &[]).map(Arc::new)
                })
                .clone()
                .map_err(|e| format!("rapport {name} : {e}"))
            }
        }
    }
}

fn slot(map: &Mutex<HashMap<String, Slot>>, key: &str) -> Slot {
    map.lock()
        .unwrap()
        .entry(key.to_owned())
        .or_default()
        .clone()
}

/// Lance le binaire dans `dir`, écrit `stdin`, attend la fin (au plus `TIMEOUT`).
///
/// TMPDIR, TMP et TEMP pointent vers `dir/tmp` : le répertoire de déversement par
/// défaut y tombe, ce qui permet de vérifier qu'il est vidé en fin d'exécution.
fn exec(
    bin: &Path,
    dir: &Path,
    args: &[String],
    stdin: Vec<u8>,
    outputs: &[&str],
) -> Result<RunOutput, String> {
    let tmp = dir.join("tmp");
    std::fs::create_dir(&tmp).map_err(|e| format!("{}: {e}", tmp.display()))?;
    let mut child = Command::new(bin)
        .args(args)
        .current_dir(dir)
        .env("TMPDIR", &tmp)
        .env("TMP", &tmp)
        .env("TEMP", &tmp)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("lancement de {} : {e}", bin.display()))?;

    let mut pipe_in = child.stdin.take().expect("stdin redirigé");
    // Un processus peut sortir sans tout lire (erreur d'usage) : un tube cassé n'est pas une erreur.
    let writer = thread::spawn(move || {
        let _ = pipe_in.write_all(&stdin);
    });
    let out = drain(child.stdout.take().expect("stdout redirigé"));
    let err = drain(child.stderr.take().expect("stderr redirigé"));

    let code = wait(&mut child)?;
    let _ = writer.join();
    let stdout = out.join().unwrap_or_default();
    let stderr = err.join().unwrap_or_default();

    let output_files = outputs
        .iter()
        .map(|name| ((*name).to_owned(), std::fs::read(dir.join(name)).ok()))
        .collect();
    let mut leftovers: Vec<String> = std::fs::read_dir(&tmp)
        .map(|entries| {
            entries
                .filter_map(Result::ok)
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    leftovers.sort();
    Ok(RunOutput {
        code,
        stdout,
        stderr,
        output_files,
        leftovers,
    })
}

fn drain(mut pipe: impl Read + Send + 'static) -> JoinHandle<Vec<u8>> {
    thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = pipe.read_to_end(&mut buf);
        buf
    })
}

fn wait(child: &mut Child) -> Result<Option<i32>, String> {
    let start = Instant::now();
    loop {
        if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
            return Ok(status.code());
        }
        if start.elapsed() > TIMEOUT {
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!("délai dépassé ({} s)", TIMEOUT.as_secs()));
        }
        thread::sleep(Duration::from_millis(5));
    }
}
