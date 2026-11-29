<!--
Le titre de la PR devient le message du commit (fusion en squash).
Il suit les Conventional Commits : `type(portée): sujet en minuscule`.
Exemple : `feat(engine): compter les signatures en mémoire`.
-->

## Objet

<!-- Ce que change la PR, et pourquoi. Lien vers l'ADR ou l'issue si utile. -->

## Cas de test

<!-- Cas de non-régression passés de `pending` à actifs (ex. N-01 à N-06), ou tests ajoutés. -->

## Vérifications

- [ ] Le titre respecte les Conventional Commits (types et portées de CONTRIBUTING.md).
- [ ] Un changement visible du comportement ou de l'API publique est signalé (`feat`, `fix`, `!` en cas de rupture).
- [ ] `cargo fmt`, `cargo clippy --all-targets -- -D warnings` et `cargo test` passent en local.
