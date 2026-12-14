# Changelog

Toutes les évolutions notables de ce projet sont consignées dans ce fichier.

Le format suit [Keep a Changelog 1.1.0](https://keepachangelog.com/fr/1.1.0/)
et le projet respecte le [Semantic Versioning 2.0.0](https://semver.org/lang/fr/spec/v2.0.0.html).

## [Unreleased]


## [0.1.1](https://github.com/adrienaury/kspectrum/compare/v0.1.0...v0.1.1) - 2026-12-12

### Security

- *(security)* Mettre à jour serde_json et serde ([#13](https://github.com/adrienaury/kspectrum/pull/13))

## [0.1.0](https://github.com/adrienaury/kspectrum/releases/tag/v0.1.0) - 2026-11-29

### Added

- *(cli)* Paramètres, configuration YAML, logs et codes de sortie ([#3](https://github.com/adrienaury/kspectrum/pull/3))
- *(input)* Lecture du flux JSON Lines ([#5](https://github.com/adrienaury/kspectrum/pull/5))
- *(engine)* Calcul du spectre par personne et rapport JSON ([#6](https://github.com/adrienaury/kspectrum/pull/6))
- *(spill)* Budget mémoire et déversement sur disque par tranches de hash ([#7](https://github.com/adrienaury/kspectrum/pull/7))
- *(compare)* Différentiel de risque entre deux rapports ([#8](https://github.com/adrienaury/kspectrum/pull/8))
