//! Budget mémoire : résolution de `auto` et comptabilité partagée.
//!
//! Le budget est tenu par une comptabilité des entrées des tables (estimation
//! de leur taille allouée), pas en lisant la mémoire du processus.
//!
//! `auto` vaut 50 % du minimum entre la limite du cgroup (v2 `memory.max`,
//! v1 `memory.limit_in_bytes`) et `MemAvailable` au démarrage sous Linux, et
//! 50 % de la mémoire physique disponible sous Windows. La marge couvre le
//! doublement d'une table qui s'agrandit et la mémoire hors comptabilité.

use std::cell::Cell;

use crate::config::{MIN_MEMORY_BYTES, MemoryBudget};

/// Budget retenu pour une exécution.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Resolved {
    /// Octets disponibles, `None` si illimité.
    pub bytes: Option<u64>,
    /// Origine : `flag`, `unlimited`, `cgroup-v2`, `cgroup-v1`, `meminfo`,
    /// `windows` ou `default`.
    pub source: &'static str,
}

/// Budget par défaut quand la mémoire disponible ne peut pas être lue.
pub const DEFAULT_AUTO_BYTES: u64 = 512 << 20;

/// Résout le budget demandé.
pub fn resolve(budget: MemoryBudget) -> Resolved {
    match budget {
        MemoryBudget::Bytes(bytes) => Resolved {
            bytes: Some(bytes),
            source: "flag",
        },
        MemoryBudget::Unlimited => Resolved {
            bytes: None,
            source: "unlimited",
        },
        MemoryBudget::Auto => {
            let (available, source) =
                available_memory().unwrap_or((DEFAULT_AUTO_BYTES * 2, "default"));
            Resolved {
                bytes: Some((available / 2).max(MIN_MEMORY_BYTES)),
                source,
            }
        }
    }
}

#[cfg(target_os = "linux")]
fn available_memory() -> Option<(u64, &'static str)> {
    let cgroup = linux::cgroup_limit();
    let meminfo = linux::mem_available().map(|bytes| (bytes, "meminfo"));
    match (cgroup, meminfo) {
        (Some(c), Some(m)) => Some(if c.0 <= m.0 { c } else { m }),
        (c, m) => c.or(m),
    }
}

#[cfg(windows)]
fn available_memory() -> Option<(u64, &'static str)> {
    windows::avail_phys().map(|bytes| (bytes, "windows"))
}

#[cfg(not(any(target_os = "linux", windows)))]
fn available_memory() -> Option<(u64, &'static str)> {
    None
}

#[cfg(target_os = "linux")]
mod linux {
    use std::fs;

    /// Limite du cgroup du processus, v2 puis v1. « max » ou une valeur
    /// démesurée (pas de limite en v1) ne comptent pas.
    pub fn cgroup_limit() -> Option<(u64, &'static str)> {
        let membership = fs::read_to_string("/proc/self/cgroup").unwrap_or_default();
        let mut v2_path = None;
        let mut v1_path = None;
        for line in membership.lines() {
            let mut parts = line.splitn(3, ':');
            let (_, controllers, path) = (parts.next(), parts.next(), parts.next());
            match (controllers, path) {
                (Some(""), Some(path)) => v2_path = Some(path.to_owned()),
                (Some(c), Some(path)) if c.split(',').any(|c| c == "memory") => {
                    v1_path = Some(path.to_owned());
                }
                _ => {}
            }
        }
        let read = |candidates: &[String]| {
            candidates
                .iter()
                .find_map(|file| fs::read_to_string(file).ok())
                .and_then(|text| text.trim().parse::<u64>().ok())
                .filter(|&bytes| bytes > 0 && bytes < (1 << 60))
        };
        if let Some(path) = v2_path {
            let candidates = [
                format!("/sys/fs/cgroup{path}/memory.max"),
                "/sys/fs/cgroup/memory.max".to_owned(),
            ];
            if let Some(bytes) = read(&candidates) {
                return Some((bytes, "cgroup-v2"));
            }
        }
        if let Some(path) = v1_path {
            let candidates = [
                format!("/sys/fs/cgroup/memory{path}/memory.limit_in_bytes"),
                "/sys/fs/cgroup/memory/memory.limit_in_bytes".to_owned(),
            ];
            if let Some(bytes) = read(&candidates) {
                return Some((bytes, "cgroup-v1"));
            }
        }
        None
    }

    /// `MemAvailable` de `/proc/meminfo`, en octets.
    pub fn mem_available() -> Option<u64> {
        let meminfo = fs::read_to_string("/proc/meminfo").ok()?;
        let line = meminfo.lines().find(|l| l.starts_with("MemAvailable:"))?;
        let kib: u64 = line.split_whitespace().nth(1)?.parse().ok()?;
        kib.checked_mul(1024)
    }
}

#[cfg(windows)]
mod windows {
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};

    /// Mémoire physique disponible (`GlobalMemoryStatusEx`).
    #[allow(unsafe_code)]
    pub fn avail_phys() -> Option<u64> {
        // SAFETY : la structure est initialisée à zéro avec sa taille, comme
        // l'exige l'API, et ne vit que le temps de l'appel.
        unsafe {
            let mut status: MEMORYSTATUSEX = std::mem::zeroed();
            status.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
            (GlobalMemoryStatusEx(&mut status) != 0).then_some(status.ullAvailPhys)
        }
    }
}

/// Compteur de mémoire partagé par les tables d'une exécution.
#[derive(Debug)]
pub struct Meter {
    budget: Option<u64>,
    used: Cell<u64>,
}

impl Meter {
    /// Compteur pour ce budget (`None` : illimité).
    pub fn new(budget: Option<u64>) -> Meter {
        Meter {
            budget,
            used: Cell::new(0),
        }
    }

    /// Octets comptés.
    pub fn used(&self) -> u64 {
        self.used.get()
    }

    /// `extra` octets de plus tiennent-ils dans le budget ?
    pub fn fits(&self, extra: u64) -> bool {
        self.budget
            .is_none_or(|b| self.used().saturating_add(extra) <= b)
    }

    /// Le budget est-il dépassé ?
    pub fn over(&self) -> bool {
        !self.fits(0)
    }

    /// Une table passe de `before` à `after` octets.
    pub fn update(&self, before: u64, after: u64) {
        self.used.set(self.used() - before + after);
    }
}

/// Octets alloués par une table de hachage (hashbrown) de cette capacité, pour
/// des entrées de `slot` octets : un octet de contrôle par case, plus un groupe.
pub fn table_bytes(capacity: usize, slot: usize) -> u64 {
    let buckets = buckets_for_capacity(capacity);
    if buckets == 0 {
        0
    } else {
        (buckets * (slot + 1) + 16) as u64
    }
}

/// Octets d'une table de cette capacité une fois agrandie pour une entrée de plus.
pub fn grown_table_bytes(capacity: usize, slot: usize) -> u64 {
    let buckets = buckets_for_capacity(capacity + 1).max(buckets_for_capacity(capacity) * 2);
    (buckets.max(4) * (slot + 1) + 16) as u64
}

/// Nombre de cases d'une table hashbrown capable de `capacity` entrées.
fn buckets_for_capacity(capacity: usize) -> usize {
    match capacity {
        0 => 0,
        1..=3 => 4,
        4..=7 => 8,
        _ => (capacity.saturating_mul(8) / 7).next_power_of_two(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explicit_and_unlimited_budgets() {
        assert_eq!(
            resolve(MemoryBudget::Bytes(4096)),
            Resolved {
                bytes: Some(4096),
                source: "flag"
            }
        );
        assert_eq!(resolve(MemoryBudget::Unlimited).bytes, None);
    }

    #[test]
    fn auto_budget_is_half_of_something_positive() {
        let r = resolve(MemoryBudget::Auto);
        assert!(r.bytes.unwrap() >= MIN_MEMORY_BYTES);
        assert!(["cgroup-v2", "cgroup-v1", "meminfo", "windows", "default"].contains(&r.source));
    }

    #[test]
    fn meter_accounting() {
        let m = Meter::new(Some(1000));
        assert!(m.fits(1000) && !m.fits(1001));
        m.update(0, 600);
        assert!(m.fits(400) && !m.fits(401));
        m.update(600, 1200);
        assert!(m.over());
        m.update(1200, 0);
        assert_eq!(m.used(), 0);
        assert!(Meter::new(None).fits(u64::MAX));
    }

    #[test]
    fn table_size_estimates() {
        assert_eq!(table_bytes(0, 32), 0);
        assert_eq!(table_bytes(3, 32), 4 * 33 + 16);
        assert_eq!(table_bytes(14, 32), 16 * 33 + 16);
        assert!(grown_table_bytes(14, 32) >= table_bytes(28, 32));
        assert!(grown_table_bytes(0, 32) > 0);
    }
}
