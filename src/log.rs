//! Logs au format logfmt sur stderr : une ligne par événement,
//! `level=<niveau> code=<CODE> clé=valeur…`.
//!
//! Une valeur est entre guillemets dès qu'elle est vide ou contient un espace,
//! un guillemet, un `=` ou un caractère de contrôle ; `\`, `"` et les retours
//! à la ligne y sont échappés, si bien qu'un événement tient toujours sur une
//! seule ligne.

use std::borrow::Cow;
use std::io::Write;

use clap::ValueEnum;
use serde::Deserialize;

/// Niveau de log, du plus bavard au plus discret.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default, ValueEnum, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LogLevel {
    /// Détails internes.
    Trace,
    /// Diagnostic.
    Debug,
    /// Déroulement : budget mémoire retenu, bilan d'exécution.
    Info,
    /// Alertes du rapport (niveau par défaut).
    #[default]
    Warn,
    /// Erreurs.
    Error,
}

impl LogLevel {
    /// Nom du niveau tel qu'il apparaît dans les logs.
    pub fn as_str(self) -> &'static str {
        match self {
            LogLevel::Trace => "trace",
            LogLevel::Debug => "debug",
            LogLevel::Info => "info",
            LogLevel::Warn => "warn",
            LogLevel::Error => "error",
        }
    }
}

/// Écrit les événements dont le niveau atteint le seuil configuré.
pub struct Logger<W: Write> {
    level: LogLevel,
    out: W,
}

impl<W: Write> Logger<W> {
    /// Crée un logger qui écrit dans `out` les événements de niveau ≥ `level`.
    pub fn new(level: LogLevel, out: W) -> Self {
        Logger { level, out }
    }

    /// Indique si un événement de ce niveau serait écrit.
    pub fn enabled(&self, level: LogLevel) -> bool {
        level >= self.level
    }

    /// Écrit un événement. Une erreur d'écriture sur stderr est ignorée :
    /// il n'existe pas d'autre canal pour la signaler.
    pub fn log(&mut self, level: LogLevel, code: &str, fields: &[(&str, &str)]) {
        if self.enabled(level) {
            let _ = writeln!(self.out, "{}", format_event(level, code, fields));
        }
    }
}

/// Met en forme un événement sur une ligne, sans retour à la ligne final.
pub fn format_event(level: LogLevel, code: &str, fields: &[(&str, &str)]) -> String {
    let mut line = format!("level={} code={}", level.as_str(), quote(code));
    for (key, value) in fields {
        line.push(' ');
        line.push_str(key);
        line.push('=');
        line.push_str(&quote(value));
    }
    line
}

fn quote(value: &str) -> Cow<'_, str> {
    let needs_quotes = value.is_empty()
        || value
            .chars()
            .any(|c| c.is_whitespace() || c == '"' || c == '=' || c.is_control());
    if !needs_quotes {
        return Cow::Borrowed(value);
    }
    let mut quoted = String::with_capacity(value.len() + 2);
    quoted.push('"');
    for c in value.chars() {
        match c {
            '\\' => quoted.push_str("\\\\"),
            '"' => quoted.push_str("\\\""),
            '\n' => quoted.push_str("\\n"),
            '\r' => quoted.push_str("\\r"),
            '\t' => quoted.push_str("\\t"),
            c if c.is_control() => quoted.push_str(&format!("\\u{{{:x}}}", c as u32)),
            c => quoted.push(c),
        }
    }
    quoted.push('"');
    Cow::Owned(quoted)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_values_are_not_quoted() {
        assert_eq!(
            format_event(
                LogLevel::Warn,
                "MISSING_IDENTIFIER",
                &[("records", "2"), ("rate", "0.5")]
            ),
            "level=warn code=MISSING_IDENTIFIER records=2 rate=0.5"
        );
        assert_eq!(
            format_event(LogLevel::Error, "SPILL_IO_ERROR", &[("path", "not-a-dir")]),
            "level=error code=SPILL_IO_ERROR path=not-a-dir"
        );
    }

    #[test]
    fn values_with_spaces_or_specials_are_quoted_and_escaped() {
        assert_eq!(
            format_event(
                LogLevel::Error,
                "USAGE",
                &[("message", "unknown flag --foo")]
            ),
            r#"level=error code=USAGE message="unknown flag --foo""#
        );
        assert_eq!(quote(""), r#""""#);
        assert_eq!(quote("a=b"), r#""a=b""#);
        assert_eq!(quote(r#"say "hi""#), r#""say \"hi\"""#);
        assert_eq!(quote("C:\\x y"), r#""C:\\x y""#);
    }

    #[test]
    fn an_event_never_spans_several_lines() {
        let line = format_event(
            LogLevel::Error,
            "USAGE",
            &[("message", "line 1\nline 2\r\n")],
        );
        assert!(!line.contains('\n') && !line.contains('\r'), "{line}");
        assert!(line.ends_with(r#"message="line 1\nline 2\r\n""#), "{line}");
    }

    #[test]
    fn level_filter() {
        let mut out = Vec::new();
        let mut log = Logger::new(LogLevel::Warn, &mut out);
        log.log(LogLevel::Info, "DONE", &[]);
        log.log(LogLevel::Warn, "EMPTY_INPUT", &[]);
        log.log(LogLevel::Error, "USAGE", &[("message", "x")]);
        assert_eq!(
            String::from_utf8(out).unwrap(),
            "level=warn code=EMPTY_INPUT\nlevel=error code=USAGE message=x\n"
        );
        assert!(LogLevel::Trace < LogLevel::Error);
    }
}
