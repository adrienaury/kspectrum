# Contribuer à kspectrum

## Environnement

La toolchain est épinglée dans `rust-toolchain.toml` : `rustup` l'installe
automatiquement au premier appel de `cargo`. La version minimale prise en
charge (MSRV) est la `rust-version` de `Cargo.toml`, vérifiée par la CI.

Avant d'ouvrir une PR :

```sh
cargo fmt --all
cargo clippy --all-targets --locked -- -D warnings
cargo test --locked
cargo deny --all-features check   # si cargo-deny est installé
```

## Décisions de conception

Les décisions sont consignées dans [`docs/adr/`](docs/adr/), qui fait foi. Une
évolution de conception passe par une PR qui ajoute un amendement daté à l'ADR
concerné (ou un nouvel ADR), avec les cas de `tests/cases/` qu'elle modifie.

## Tests de non-régression

Le comportement attendu est spécifié par les cas de `tests/cases/`, exécutés
par le harnais `tests/spec/` (format décrit dans `tests/cases/README.md`).
Un cas `status: pending` décrit un comportement pas encore implémenté : il est
ignoré, et la CI affiche le nombre de cas restants.

```sh
cargo test --test spec -- N-01                  # un cas
cargo test --test spec -- --include-ignored     # tous, y compris pending
```

Les tests de propriétés (`tests/properties.rs`, proptest) vérifient sur des
entrées aléatoires que le déversement et l'ordre des lignes ne changent jamais
le résultat.

## Workflow de PR

- `main` est protégée : on y arrive uniquement par PR, avec la CI verte.
- La fusion se fait **en squash**, et le **titre de la PR** devient le message
  du commit. C'est donc le titre qui doit respecter les conventions ci-dessous ;
  le workflow `pr-title` le vérifie.
- Une PR fonctionnelle passe ses cas de non-régression de `pending` à actifs.

## Conventional Commits 1.0.0

Format du titre : `type(portée): sujet`, sujet en minuscule, sans point final.
Seules les PR de Dependabot (`build(deps): Bump …`, `ci(deps): Bump …`) sont
dispensées de la minuscule ; leur type et leur portée restent vérifiés.
Les types sont ceux de la convention usuelle (`@commitlint/config-conventional`),
sans exception propre au projet.

| Type       | Usage                                       | Section du changelog |
| ---------- | ------------------------------------------- | -------------------- |
| `feat`     | nouvelle fonctionnalité                     | Added                |
| `fix`      | correction de bug                           | Fixed                |
| `perf`     | performance                                 | Changed              |
| `refactor` | restructuration (retirée du changelog si invisible) | Changed |
| `test`     | tests seuls                                 | non publié           |
| `docs`     | documentation seule                         | non publié           |
| `build`    | build, dépendances                          | non publié           |
| `ci`       | intégration continue                        | non publié           |
| `chore`    | maintenance                                 | non publié           |
| `style`    | mise en forme, sans changement de sens      | non publié           |
| `revert`   | annulation d'un commit précédent            | non publié           |

Portées : `cli`, `config`, `input`, `engine`, `spill`, `report`, `compare`,
`harness`, ainsi que `security` et `deps`. La portée est facultative.

Cas particuliers :

- **Sécurité** : `fix(security): …` va dans la section Security.
- **Rupture de compatibilité** : `!` après le type (`feat(cli)!: …`), avec un
  pied de page `BREAKING CHANGE: <description>`.
- **Annulation** : `revert: <titre du commit annulé>`. Si le commit annulé
  figurait au changelog, on retire son entrée à la main dans la PR de release.
- **Suppression** : rupture dont le pied de page commence par
  `BREAKING CHANGE: suppression …` (ou `removed …`) ; elle va dans Removed.

Le changelog est généré à partir des commits, puis **relu et retouché à la
main** dans la PR de release : il s'écrit pour des humains.

## Versions (SemVer 2.0.0)

L'API publique comprend les flags et les clés YAML, le schéma JSON du rapport
et celui de `compare`, les codes de sortie, les codes de log et d'alerte.
**Un changement de résultat de mesure, à entrée égale, est une rupture.**

En 0.x, une rupture fait monter la mineure. La première version publiée sera
la 0.1.0, à la fin du jalon 7 du plan d'implémentation.

## Release

Aucune version n'est saisie à la main.

1. À chaque push sur `main`, release-plz ouvre ou met à jour la PR
   `chore: release vX.Y.Z` (version dans `Cargo.toml`, `CHANGELOG.md`).
2. On relit et retouche le changelog dans cette PR, puis on la fusionne.
   Tant que la v0.1.0 n'est pas prête, cette PR reste ouverte sans être fusionnée.
3. release-plz crée le tag `vX.Y.Z`, qui déclenche `release.yml` : vérification
   de la version et du changelog, compilation des cibles, suite de tests rejouée
   sur chaque binaire, archives, `SHA256SUMS`, attestation de provenance et
   release GitHub.

## Réglages du dépôt (administrateurs)

Ces réglages se font dans l'interface GitHub ; ils ne sont pas versionnés.

**GitHub App de release.** Un tag ou une PR créés avec `GITHUB_TOKEN` ne
déclenchent aucun workflow, d'où une App dédiée :

1. Créer une GitHub App (webhook désactivé), installable uniquement sur ce
   compte, avec les permissions de dépôt *Contents* et *Pull requests* en
   lecture-écriture.
2. Générer une clé privée et installer l'App sur ce dépôt.
3. Ajouter les secrets d'Actions `RELEASE_APP_CLIENT_ID` (Client ID de l'App)
   et `RELEASE_APP_PRIVATE_KEY` (contenu de la clé privée).

**Règles de branche (ruleset sur `main`)** : PR obligatoire, checks requis
`ci` et `pr-title`, historique linéaire, pas de push direct ni de
force-push.

**Fusion** (Settings → General → Pull Requests) : squash uniquement, avec
« Default commit message » réglé sur *Pull request title*.

**Tags (ruleset sur `v*`)** : création, mise à jour et suppression restreintes,
avec en liste de contournement l'App de release et le rôle administrateur.

**Actions** (Settings → Actions → General) : *Workflow permissions* en lecture
seule par défaut ; chaque workflow déclare les permissions dont il a besoin.

**Sécurité** (Settings → Code security) : Dependabot alerts, secret scanning,
push protection et *Private vulnerability reporting* activés.
