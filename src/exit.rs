//! Codes de sortie du binaire (partie de l'API publique, voir l'ADR).

/// Succès.
pub const SUCCESS: u8 = 0;
/// Erreur d'exécution (entrée invalide, entrée-sortie, identifiant manquant en mode `fail`…).
pub const RUNTIME_ERROR: u8 = 1;
/// Erreur d'usage ou de configuration (flags, fichier YAML, valeurs hors bornes).
pub const USAGE_ERROR: u8 = 2;
/// Seuil `--min-k` franchi : le rapport est complet, mais une classe a k < K.
pub const MIN_K_VIOLATED: u8 = 3;
