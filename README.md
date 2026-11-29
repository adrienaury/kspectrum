# kspectrum

[![ci](https://github.com/adrienaury/kspectrum/actions/workflows/ci.yml/badge.svg)](https://github.com/adrienaury/kspectrum/actions/workflows/ci.yml)

`kspectrum` calcule le **spectre exact des cardinalités de classes k** d'une
extraction lue en streaming, pour mesurer le risque de réidentification.

Pour chaque k < T, il donne f_k, le nombre de classes qui regroupent exactement
k personnes, plus un seau f_{≥T}. Une classe regroupe les personnes qui
partagent la même signature de quasi-identifiants. Le calcul reste exact en
une seule lecture, avec une mémoire bornée : quand elle sature, l'outil
déverse sur disque et n'échantillonne jamais.

> **État : en développement (avant la v0.1.0).** Le rapport est calculé en
> mémoire ; le budget mémoire avec déversement sur disque et la sous-commande
> `compare` restent à venir. L'usage ci-dessous décrit la cible de la v1.

## Usage visé

```sh
cat extraction.jsonl | kspectrum -q age -q adresse.cp -q sexe -i nir -t 10 > rapport.json
```

- `-q, --quasi-identifier` : chemin pointé d'un quasi-identifiant, répétable.
- `-i, --identifier` : identifiant direct qui relie les lignes d'une même personne.
- `-t, --threshold` : seuil T au-delà duquel les classes sont regroupées.

Le rapport est un objet JSON sur une ligne (`jq .` pour le lire), entièrement
déterministe :

```json
{"spectrum":[{"k":1,"classes":1},{"k":2,"classes":1},{"kMin":3,"classes":1}],"records":6,"persons":6,"classes":3,"personsAtRisk":3,"alerts":[],"meta":{"fingerprint":"…","spilled":false,"params":{…}}}
```

La sous-commande
`kspectrum compare avant.json après.json` mesure la réduction de risque entre
deux passages : les données réelles, puis les données pseudonymisées.

## Installation

Les binaires statiques (Linux x86_64 et aarch64 en musl, Windows x86_64) seront
publiés avec chaque [release](https://github.com/adrienaury/kspectrum/releases),
accompagnés de `SHA256SUMS` et d'une attestation de provenance. Pour vérifier
une archive :

```sh
gh attestation verify kspectrum-vX.Y.Z-x86_64-unknown-linux-musl.tar.gz --repo adrienaury/kspectrum
```

Depuis les sources (Rust 1.89 ou plus récent) :

```sh
cargo install --locked --git https://github.com/adrienaury/kspectrum
```

## Contribuer

Voir [CONTRIBUTING.md](CONTRIBUTING.md) : conventions de commit, workflow de PR
et processus de release.

## Licence

Ce projet est distribué sous l'une ou l'autre de ces licences, au choix :

- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE) ou
  <https://www.apache.org/licenses/LICENSE-2.0>)
- licence MIT ([LICENSE-MIT](LICENSE-MIT) ou <https://opensource.org/licenses/MIT>)

Sauf mention contraire explicite, toute contribution soumise pour inclusion
dans ce projet, au sens de la licence Apache-2.0, est distribuée sous cette
double licence, sans condition supplémentaire.
