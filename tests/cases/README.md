# Cas de non-régression

Ces fichiers spécifient le comportement observable de `kspectrum` v1, décidé
dans l'ADR et ses amendements. Ils font foi : toute évolution du comportement
attendu passe par une modification ici, revue dans une PR.

Chaque cas s'écrit `{stdin, params} ⇒ {exit, stdout, stderr}`. Le harnais
(`tests/spec/`) exécute le vrai binaire pour chacun :

```sh
cargo test --test spec                          # cas actifs
cargo test --test spec -- N-01                  # un cas (ou un préfixe : N-)
cargo test --test spec -- --include-ignored     # y compris les cas pending
KSPECTRUM_BIN=chemin/vers/kspectrum cargo test --test spec   # un autre binaire
```

## Fichiers

| Fichier         | Contenu                                                    |
| --------------- | ---------------------------------------------------------- |
| `fixtures.yaml` | Entrées partagées (S1, S3, SX), générateurs (G1, G2), rapports (R1, R2, R3, RX) |
| `N.yaml` … `X.yaml` | Un groupe de cas par fichier, documents séparés par `---` |

Groupes : N (nominaux), P (modèle par personne), I (identifiant), Q (valeurs
des quasi-identifiants), E (entrées invalides), C (paramètres et codes de
sortie), L (logs), M (mémoire et déversement), X (`compare`).

## Format d'un cas

```yaml
id: N-01                 # identifiant stable, G-NN
but: ce que le test prouve
status: pending          # facultatif : cas ignoré tant que le comportement n'existe pas
stdin: S1                # fixture, id d'un cas (même entrée) ou texte littéral (|)
# stdinCmd: G1           # ou un générateur, à la place de stdin
files: {}                # fichiers créés avant l'exécution, dans le répertoire courant
params: -q age -i id -t 3
runs: 1                  # facultatif : 2 exige deux stdout identiques octet pour octet
exit: 0
stdoutMode: subset       # facultatif : subset (défaut) ou exact
stdout: {}               # attendu (voir règles) ; "" = sortie vide
outputFiles: {}          # facultatif : fichiers produits, comparés comme stdout
stderrMode: exact        # facultatif : exact (défaut) ou contains
stderr: []               # lignes attendues
```

Un fichier de `files` vaut :

- un texte littéral : `conf.yaml: "quasiIdentifiers: [age"` ;
- le même fichier qu'un autre cas : `conf.yaml: {sameAs: C-05}` ;
- un rapport de `fixtures.yaml` : `a.json: {report: R1}`.

Un rapport vaut le stdout d'un cas (`{stdoutOf: N-01}`) ou celui d'une exécution
dédiée (`{stdin: SX, params: …}`).

## Règles de comparaison

- **exit** : égalité stricte.
- **stdout** : parsé en JSON. Par défaut, l'attendu est un sous-ensemble :
  chaque clé donnée doit être égale, récursivement, et les autres sont libres.
  - Les tableaux se comparent entiers, dans l'ordre ; leurs éléments n'ont ni
    clé en plus ni clé en moins.
  - Les nombres se comparent numériquement ; les types ne sont jamais convertis.
  - `stdoutMode: exact` : aucune clé en plus ni en moins, à tous les niveaux.
  - `<hex16>` : 16 caractères hexadécimaux minuscules.
  - `{sameAs: <id>}` : sortie identique octet pour octet au stdout du cas cité.
    Avec `except`, identique (en JSON, mode exact) sauf pour les clés listées.
    Le stdout cité ne doit pas être vide.
- **stderr** : par défaut, exactement ces lignes. `stderrMode: contains` : ces
  lignes, dans cet ordre, d'autres pouvant s'intercaler. `*` remplace
  n'importe quelle suite de caractères.
- **Codes 1 et 2** : stdout est vide.
- **Fichiers temporaires** : chaque exécution reçoit `TMPDIR`, `TMP` et `TEMP`
  vers un répertoire dédié, qui doit être vide à la fin. Un fichier de
  déversement laissé sur le disque fait échouer le cas.

Le délai maximal d'une exécution est de 60 s.

**Format des logs** : une ligne logfmt par événement,
`level=<niveau> code=<CODE> clé=valeur…`. Les clés suivent l'ordre de l'objet
d'alerte ; une valeur qui contient un espace est entre guillemets. Chaque
alerte du rapport est loguée en `warn`, dans le même ordre ; seule
`MIN_K_VIOLATED` est loguée en `error`.

**Hors tests automatisés** : les collisions de hash (non reproductibles) et la
valeur résolue de `--max-memory auto` (dépend de la machine).

## Générateurs

G1 et G2 sont produits par `tests/spec/generators.rs`, sans dépendre de `jq`.
Les commandes `jq` de `fixtures.yaml` restent la définition de référence : la
sortie Rust leur est identique octet pour octet.
