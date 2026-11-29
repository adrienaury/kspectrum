# kspectrum

[![ci](https://github.com/adrienaury/kspectrum/actions/workflows/ci.yml/badge.svg)](https://github.com/adrienaury/kspectrum/actions/workflows/ci.yml)

`kspectrum` calcule le **spectre exact des cardinalités de classes k** d'une
extraction lue en streaming, pour mesurer le risque de réidentification.

Pour chaque k < T, il donne f_k, le nombre de classes qui regroupent exactement
k personnes, plus un seau f_{≥T}. Une classe regroupe les personnes qui
partagent la même signature de quasi-identifiants. Le calcul reste exact en une
seule lecture, avec une mémoire bornée : quand elle sature, l'outil déverse sur
disque et n'échantillonne jamais.

Les décisions de conception sont dans [l'ADR 0001](docs/adr/0001-spectre-exact.md).

## Installation

Chaque [release](https://github.com/adrienaury/kspectrum/releases) fournit des
binaires statiques, sans dépendance système :

| Système | Archive |
| --- | --- |
| Linux x86_64 | `kspectrum-vX.Y.Z-x86_64-unknown-linux-musl.tar.gz` |
| Linux aarch64 | `kspectrum-vX.Y.Z-aarch64-unknown-linux-musl.tar.gz` |
| Windows x86_64 | `kspectrum-vX.Y.Z-x86_64-pc-windows-msvc.zip` |

Pour vérifier une archive téléchargée :

```sh
sha256sum --check --ignore-missing SHA256SUMS
gh attestation verify kspectrum-vX.Y.Z-x86_64-unknown-linux-musl.tar.gz --repo adrienaury/kspectrum
```

Depuis les sources (Rust 1.89 ou plus récent) :

```sh
cargo install --locked --git https://github.com/adrienaury/kspectrum
```

## Usage

`kspectrum` lit du JSON Lines sur stdin, une ligne par enregistrement, écrit le
rapport JSON sur stdout et les logs sur stderr.

```sh
cat extraction.jsonl | kspectrum -q age -q adresse.cp -q sexe -i nir -t 10 > rapport.json
```

- `-q` désigne un quasi-identifiant par son chemin pointé (`adresse.cp`). Il est répétable.
- `-i` désigne l'identifiant direct qui relie les lignes d'une même personne
  (NIR, pseudonyme, identifiant client). Il est répétable pour un identifiant composé.
- `-t` fixe le seuil T : les classes de T personnes ou plus sont regroupées dans `kMin`.

### Paramètres

Les paramètres se donnent par flags ou dans un fichier YAML (`-c`). Un flag
l'emporte sur le YAML, qui l'emporte sur la valeur par défaut. Une liste donnée
en flag remplace celle du YAML.

| Flag | YAML | Défaut | Rôle |
| --- | --- | --- | --- |
| `-c, --config` | — | — | Fichier YAML (clés inconnues refusées) |
| `-q, --quasi-identifier` | `quasiIdentifiers` | requis | Chemin pointé, répétable |
| `-i, --identifier` | `identifier` | aucun | Chemin pointé, répétable (identifiant composé) |
| `-t, --threshold` | `threshold` | 10 | Seuil T, de 2 à 10 000 |
| `--signature` | `signature` | `multiset` | `multiset` ou `set` (voir plus bas) |
| `-m, --max-memory` | `maxMemory` | `auto` | Budget mémoire : `auto`, `unlimited` ou une taille (B, KiB, MiB, GiB ; au moins 1 KiB) |
| `-p, --partitions` | `partitions` | 16 | Nombre de tranches de déversement, au moins 2 |
| `--spill-dir` | `spillDir` | répertoire temporaire | Répertoire des fichiers de déversement |
| `--missing-identifier` | `missingIdentifier` | `isolate` | Ligne sans identifiant : `isolate` (unité à elle seule) ou `fail` |
| `--hash-bits` | `hashBits` | 64 | Taille du hash de l'identifiant : 64 ou 128 |
| `--min-k` | `minK` | — | K ≤ T : code de sortie 3 si une classe a k < K |
| `--skip-invalid` | `skipInvalid` | non | Ignore les lignes invalides ou non objets, avec alerte |
| `-o, --output` | `output` | `-` (stdout) | Destination du rapport |
| `-l, --log-level` | `logLevel` | `warn` | `trace`, `debug`, `info`, `warn` ou `error` |

Exemple de fichier de configuration :

```yaml
quasiIdentifiers: [age, adresse.cp, sexe]
identifier: [nir]
threshold: 10
maxMemory: 2GiB
```

### Le rapport

Le rapport est un objet JSON sur une ligne (`jq .` pour le lire). Il est
entièrement déterministe et ne contient ni horodatage ni durée.

```json
{"spectrum":[{"k":1,"classes":1},{"k":2,"classes":1},{"kMin":3,"classes":1}],"records":6,"persons":6,"classes":3,"personsAtRisk":3,"alerts":[],"meta":{"fingerprint":"1335c9168ad50a66","spilled":false,"params":{"quasiIdentifiers":["age","cp"],"identifier":["id"],"threshold":3,"signature":"multiset","missingIdentifier":"isolate","hashBits":64}}}
```

| Champ | Contenu |
| --- | --- |
| `spectrum` | f_k pour k de 1 à T−1, zéros compris, puis le seau `kMin` = T |
| `records` | Lignes valides traitées (sans les lignes vides ni les lignes ignorées) |
| `persons` | Unités : personnes distinctes, plus les lignes isolées faute d'identifiant |
| `classes` | Nombre de signatures distinctes |
| `personsAtRisk` | Unités dans une classe de taille k < T : Σ k·f_k |
| `alerts` | Alertes, triées par code (aussi loguées sur stderr) |
| `meta.fingerprint` | Empreinte des paramètres de mesure (T, signature, mode « identifiant absent », taille du hash) |
| `meta.spilled` | Le calcul a-t-il déversé sur disque ? |
| `meta.params` | Paramètres de mesure |

### Les alertes

| Code | Signification |
| --- | --- |
| `EMPTY_INPUT` | Aucune ligne valide |
| `INVALID_LINE_SKIPPED` | Lignes invalides ignorées (`--skip-invalid`) |
| `MIN_K_VIOLATED` | Des classes ont k < K (`--min-k`) ; loguée en `error`, code de sortie 3 |
| `MISSING_IDENTIFIER` | Lignes sans identifiant, isolées (nombre et taux) |
| `NO_IDENTIFIER` | Aucun identifiant fourni : chaque ligne est une unité, le risque est possiblement sous-estimé |
| `NULL_QUASI_IDENTIFIER` | Quasi-identifiant absent ou `null`, conservé comme une valeur |

## Le modèle de risque

L'unité de risque est la **personne**, pas la ligne. Les lignes qui portent le
même identifiant sont reliées, et la **signature** d'une personne est le
multiensemble de ses n-uplets de quasi-identifiants. Deux personnes sont dans
la même classe si elles ont la même signature. C'est le modèle d'un attaquant
qui connaît toutes les valeurs de quasi-identifiants de la personne, un modèle
prudent : sur des données longitudinales riches, beaucoup de personnes ont k = 1.

- `--signature set` ignore les répétitions : {x, x} et {x} se confondent. Par
  défaut, `multiset` les distingue, puisque le nombre de lignes par personne
  est visible dans l'extraction.
- Une ligne sans identifiant ne peut être reliée à rien : elle forme une unité
  à elle seule (`isolate`), ou fait échouer l'exécution (`fail`).
- Aucune normalisation : `75`, `"75"` et `75.0` sont trois valeurs distinctes.
  Normaliser et valider la qualité des données relèvent d'un outil placé en amont.

## Mesurer une réduction de risque : le protocole en deux passages

1. **Passage 1** : le jeu réel, sans transformation, relié par l'identifiant direct.

   ```sh
   kspectrum -q age -q cp -q sexe -i nir -t 10 < reel.jsonl > passage1.json
   ```

2. **Passage 2** : le jeu pseudonymisé, relié par le pseudonyme. On retire les
   quasi-identifiants **randomisés** (remplacés par une valeur aléatoire
   indépendante). On garde les autres, y compris ceux qui sont généralisés :
   leurs collisions agrandissent les classes, et c'est l'effet mesuré.

   ```sh
   kspectrum -q age -q sexe -i pseudo -t 10 < pseudonymise.jsonl > passage2.json
   ```

3. **Comparaison** :

   ```sh
   kspectrum compare passage1.json passage2.json
   ```

   ```json
   {"spectrum":[{"k":1,"before":1,"after":0,"delta":-1},{"k":2,"before":1,"after":0,"delta":-1},{"kMin":3,"before":1,"after":2,"delta":1}],"personsAtRisk":{"before":3,"after":0,"delta":-3,"reduction":1.0},"persons":{"before":6,"after":6},"alerts":[],"meta":{"fingerprint":"1335c9168ad50a66"}}
   ```

   `reduction` vaut 1 − after/before, ou `null` si before = 0.

Les deux passages doivent être calculés avec les mêmes paramètres de mesure :
`compare` refuse deux rapports dont l'empreinte diffère (`FINGERPRINT_MISMATCH`,
code 2). Les quasi-identifiants et l'identifiant peuvent changer.

**Conditions de validité**, à garantir en amont :

- un attribut retiré au passage 2 est randomisé sur **toutes** ses valeurs, et
  le tirage ne dépend ni de la vraie valeur ni des autres attributs de la
  personne ; sinon, il reste au passage 2 ;
- la correspondance identifiant direct → pseudonyme est bijective. Sinon,
  `compare` lève l'alerte `PERSONS_MISMATCH` quand les nombres de personnes diffèrent.

## Mémoire et déversement

Le budget `auto` vaut 50 % de la mémoire disponible au démarrage : le minimum
entre la limite du cgroup et `MemAvailable` sous Linux, la mémoire physique
libre sous Windows. La valeur retenue est loguée en `info` (`MEMORY_BUDGET`).

Au-delà du budget, les tables sont déversées sur disque par tranches de hash,
puis relues en fin de flux. Le résultat est identique au calcul en mémoire ;
seul `meta.spilled` change. Les fichiers de déversement sont anonymes : en
0600 sous Unix, supprimés par le système à leur fermeture, même en cas d'arrêt
brutal. Ils ne contiennent que des hash calculés avec une clé tirée au hasard
à chaque exécution, jamais d'identifiant ni de valeur en clair.

## Logs et codes de sortie

Les logs sont au format logfmt sur stderr, une ligne par événement :
`level=<niveau> code=<CODE> clé=valeur…`.

| Code de sortie | Signification |
| --- | --- |
| 0 | Succès |
| 1 | Erreur d'exécution : entrée invalide (`INVALID_JSON`, `NOT_AN_OBJECT`, `NON_SCALAR_VALUE`), identifiant absent en mode `fail`, entrée-sortie (`IO_ERROR`, `SPILL_IO_ERROR`, `OUTPUT_IO_ERROR`), rapport illisible pour `compare` (`INVALID_REPORT`) |
| 2 | Erreur d'usage ou de configuration (`USAGE`), empreintes différentes pour `compare` (`FINGERPRINT_MISMATCH`) |
| 3 | `--min-k` franchi ; le rapport est écrit quand même |

En cas d'erreur (codes 1 et 2), stdout reste vide.

## Limites

- **Collisions de hash.** Une collision de signature (128 bits) minorerait le
  risque, mais sa probabilité est négligeable. Une collision d'identifiant
  (64 bits par défaut, ~3·10⁻⁴ pour 10⁸ personnes) ne peut que majorer le
  risque ; `--hash-bits 128` l'écarte.
- **Reproductibilité.** Deux exécutions donnent le même rapport, sauf collision de hash.
- **Chemins pointés.** Une clé qui contient un point ne peut pas être désignée.
- **Seuil.** T est plafonné à 10 000.

## Contribuer

Voir [CONTRIBUTING.md](CONTRIBUTING.md) : conventions de commit, workflow de PR,
tests de non-régression et processus de release.

## Licence

Ce projet est distribué sous l'une ou l'autre de ces licences, au choix :

- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE) ou
  <https://www.apache.org/licenses/LICENSE-2.0>)
- licence MIT ([LICENSE-MIT](LICENSE-MIT) ou <https://opensource.org/licenses/MIT>)

Sauf mention contraire explicite, toute contribution soumise pour inclusion
dans ce projet, au sens de la licence Apache-2.0, est distribuée sous cette
double licence, sans condition supplémentaire.
