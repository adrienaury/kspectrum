# ADR 0001 — Spectre exact des cardinalités de classes K en streaming

29/11/2026 · Adrien Aury

> **Ce fichier fait foi depuis le 29/11/2026.** Il reprend l'ADR rédigé dans
> l'artefact de conception du projet, avec ses trois amendements et le
> protocole de mesure ; l'artefact n'est plus mis à jour. Toute évolution passe
> par une PR, sous forme d'amendement daté. Les cas de non-régression qui en
> découlent sont dans [`tests/cases/`](../../tests/cases/).

## Statut et contexte

**Statut : acté.** On calcule le spectre exact des cardinalités de classes K sur des extractions finies lues en streaming, avec une mémoire bornée et un déversement sur disque par hash quand elle sature.

- **Besoin** : mesurer le risque de réidentification. Pour chaque k < T, il faut f_k, le nombre absolu de classes (combinaisons de quasi-identifiants) de taille exactement k, plus un seau f_{≥T}.
- **Contexte d'usage** : compatibilité avec les outils existants, qui travaillent en streaming mais toujours sur des stocks finis (extractions). La source peut donc être bornée, mais pas forcément relue.
- **Exigence dominante** : être exact sur les petites cardinalités. C'est là que se situe le risque, et c'est là qu'une approximation est la moins fiable.

## Décision

Un seul mode, exact. Quand la mémoire sature, on déverse sur disque, on n'échantillonne jamais.

**En mémoire**

- Une table hash 64 bits de la clé → compteur bloqué à T, qui tient sur ⌈log₂(T+1)⌉ bits.
- Un histogramme `spec[1..T]` mis à jour en O(1). Quand un compteur passe de c à c+1 : `spec[c]--`, puis `spec[c+1]++`. `spec[T]` est le seau « ≥ T ».

**Saturation (table > budget M) : déversement par hash (*hybrid hash*)**

1. On découpe l'espace des hash en P tranches (par défaut P = 16). On garde la tranche 0 en mémoire.
2. Les entrées des tranches 1 à P−1 sont écrites dans leur fichier temporaire sous forme de couples (hash, compteur), puis retirées de `spec`.
3. Pour la suite du flux, un hash de la tranche 0 est traité en mémoire. Les autres sont ajoutés à leur fichier sous forme de (hash, 1), soit 8 à 9 octets par événement, jamais l'enregistrement.
4. En fin de flux, on traite chaque fichier : on additionne les compteurs par hash (en bloquant à T) et on ajoute le résultat à `spec`. Les spectres de tranches disjointes s'additionnent exactement.
5. Si une tranche sature encore, on la redécoupe récursivement.

**Sortie** : f₁ … f_{T−1} et f_{≥T}, toutes exactes. Le nombre de lignes exposées s'en déduit : Σ_{k<T} k·f_k.

## Amendement : k compté en personnes distinctes

**Acté le 29/11/2026.** La taille d'une classe est le nombre de personnes distinctes qu'elle contient, pas son nombre de lignes. Compter les lignes ferait compter plusieurs fois la même personne, et minorerait donc le risque. Cette définition est celle de la *(X,Y)-anonymat* (Wang et Fung, 2006).

**Identifiant de personne**

- C'est un paramètre générique : n'importe quel identifiant direct (NIR, pseudonyme stable, identifiant client…).
- Il peut combiner plusieurs attributs. La valeur hachée est leur concaténation avec préfixe de longueur, pour que (« ab », « c ») ne se confonde pas avec (« a », « bc »).
- Il est haché en BLAKE3 en mode clé (64 ou 128 bits), avec une clé éphémère générée à chaque exécution (amendement 3). Il n'apparaît jamais en clair, ni en mémoire durable ni dans les fichiers temporaires.
- S'il n'est pas fourni, on revient au comptage par lignes, et la sortie l'indique : k est alors un majorant et le risque est possiblement sous-estimé.

**Algorithme**

- Chaque classe non saturée garde les hash des identifiants déjà vus, au plus T−1. Le compteur n'avance que pour un identifiant nouveau dans la classe.
- Quand la classe atteint T, son ensemble d'identifiants est libéré.
- Pour le déversement, on écrit des couples (h_QI, h_ID) partitionnés par h_QI. Chaque tranche compte les h_ID distincts par h_QI, en bloquant à T.
- Une collision sur h_ID fait sous-compter k, donc surestimer le risque : c'est le bon sens d'erreur, et c'est négligeable avec au plus T identifiants par classe.

**Identifiant absent**

- Un identifiant composé est considéré comme absent dès qu'un de ses attributs l'est.
- Par défaut, mode prudent : une ligne sans identifiant ne fait pas augmenter k, sauf si sa classe est vide, auquel cas elle compte pour 1.
- En option, mode distinct : chaque ligne sans identifiant compte comme une personne nouvelle.

**Hors périmètre : normalisation et validation de la qualité des données.** Elles relèvent d'un outil dédié placé en amont. L'outil se contente de lever des alertes :

- le nombre et le taux de lignes sans identifiant, avec le mode appliqué ;
- le ratio lignes/personnes sur les classes non saturées, exact et sans coût supplémentaire, puisque c'est là que les doublons faussent le risque ;
- le ratio lignes/personnes global, estimé par HyperLogLog (~12 Ko, ±1 %) et présenté comme approximatif. Un calcul exact obligerait à garder tous les identifiants, ce qui casse la borne mémoire ;
- `IDENTIFIER_IN_MULTIPLE_CLASSES` : le nombre d'identifiants présents dans au moins 2 classes k < T. Une détection globale demanderait une mémoire O(personnes) et est écartée.

**Incohérences : même identifiant, quasi-identifiants différents**

- Une personne compte une fois dans chaque classe où elle apparaît. C'est correct pour des données longitudinales légitimes, à condition que les lignes publiées ne soient pas reliables entre elles.
- Une erreur de saisie crée une fausse classe de taille 1, et un identifiant partagé à tort sous-compte k. Dans les deux cas le risque est surestimé, ce qui est le bon sens d'erreur.
- `personsAtRisk` compte des personnes distinctes : c'est l'union des identifiants des classes k < T, faite en mémoire si elle tient, sinon par tri et dédoublonnage sur disque.
- **Limite du modèle** : si l'extraction garde un pseudonyme qui relie les lignes, la signature d'une personne devient l'ensemble de ses valeurs, et le k par ligne surestime l'anonymat. C'est le cas retenu : voir l'amendement 2.

## Amendement 2 : risque mesuré par personne (signature complète)

**Acté le 29/11/2026.** L'extraction garde un pseudonyme qui relie les lignes d'une même personne, et c'est ce risque qu'on mesure. L'unité de risque est donc la personne, pas la ligne. Cet amendement remplace le comptage par classe de quasi-identifiants de l'amendement 1.

**Modèle d'attaquant (v1)** : l'attaquant connaît toutes les valeurs de quasi-identifiants de la personne. La classe d'une personne regroupe les personnes qui ont la même signature, c'est-à-dire le multiensemble de leurs n-uplets de quasi-identifiants. Ce modèle est prudent : sur des données longitudinales riches, beaucoup de personnes ressortiront avec k = 1.

**Algorithme en deux phases**

1. **Regroupement par personne.** Pour chaque h_ID, on tient un accumulateur de signature de taille fixe : la somme modulo 2¹²⁸ des hash des n-uplets (hash d'ensemble additif). Il ne dépend pas de l'ordre des lignes, mais il est sensible aux répétitions. Cela fait environ 32 octets par personne, sans stocker aucune valeur, et le déversement se fait par h_ID.
2. **Comptage des signatures.** C'est l'algorithme de la décision, avec la signature comme clé et le même mécanisme de déversement. Cette phase démarre à la fin du flux.

**Conséquences**

- **Signature de 128 bits obligatoire.** Une collision fusionne deux personnes, ce qui augmente k et minore le risque.
- **Multiensemble par défaut**, puisque le nombre de lignes par personne est visible. La signature en ensemble pur est une option.
- Chaque personne est dans une seule classe, donc `personsAtRisk` = Σ_{k<T} k·f_k exactement. L'union des identifiants et l'alerte `IDENTIFIER_IN_MULTIPLE_CLASSES` disparaissent.
- Une ligne sans identifiant ne peut être reliée à rien : elle forme une unité à elle seule, et l'alerte `MISSING_IDENTIFIER` est levée.
- **Évolution prévue (v2)** : k^m-anonymat (Terrovitis et al., 2008), pour un attaquant qui connaît au plus m valeurs, avec un futur flag `--max-knowledge m`. m = 1 correspond au modèle de l'amendement 1, et m = ∞ à la signature complète. Il faut trois phases, avec un disque proportionnel à Σ C(nᵢ, m).
- Les alertes de ratio de l'amendement 1 sont remplacées par les champs `records` et `persons` du rapport, qui sont exacts, puisque la phase 1 compte les personnes. HyperLogLog n'est plus nécessaire.
- Les modes « identifiant absent » deviennent `isolate` (par défaut) et `fail`.

## Protocole de mesure de la réduction de risque

**Acté le 29/11/2026.** On mesure la réduction de risque en comparant deux passages de l'outil, avec les mêmes paramètres de mesure.

1. **Passage 1** : le jeu de données réel, sans transformation, relié par l'identifiant direct (par exemple le NIR).
2. **Passage 2** : le jeu pseudonymisé, relié par le pseudonyme. On retire les quasi-identifiants **randomisés**, c'est-à-dire remplacés par une valeur aléatoire indépendante. On garde tous les autres quasi-identifiants, y compris ceux qui sont transformés sans être purement aléatoires (une généralisation, par exemple). Leurs collisions agrandissent les classes, et c'est l'effet qu'on veut mesurer.

La réduction de risque se lit par différence entre les deux spectres : f_k, `personsAtRisk`.

**Conditions de validité**, à garantir en amont :

- Un attribut retiré au passage 2 est randomisé sur **toutes** ses valeurs, et le tirage ne dépend ni de la vraie valeur ni des autres vrais attributs de la personne. Sinon, il reste au passage 2.
- La correspondance identifiant direct → pseudonyme est bijective, pour que les deux passages portent sur les mêmes personnes.

**Côté outil**

- Le rapport porte dans `meta` une empreinte des paramètres de mesure : T, modèle de signature, mode « identifiant absent », taille du hash.
- Une sous-commande `kspectrum compare 1.json 2.json` produit le différentiel. Elle refuse de comparer deux rapports dont l'empreinte diffère.

## Amendement 3 : hachage BLAKE3 à clé éphémère

**Acté le 29/11/2026.** Tous les hash sont des BLAKE3 en mode clé, avec une clé tirée au hasard à chaque exécution et gardée en mémoire seulement. Cet amendement remplace le HMAC de l'amendement 1 et la graine fixe de la décision initiale.

- **Fonction** : BLAKE3 en mode clé est une vraie fonction à clé (PRF/MAC). Il apporte la même garantie que HMAC-SHA256, en plus rapide, et sa sortie extensible donne directement 64 ou 128 bits. Deux sous-clés dérivées séparent les n-uplets et les identifiants.
- **Clé éphémère partout** : avec une clé fixe, les fichiers de déversement de la phase 1, c'est-à-dire les couples (h_ID, H(n-uplet)), redonneraient le jeu pseudonymisé. L'espace âge × code postal × sexe s'énumère très vite, d'où une attaque par dictionnaire.
- **Largeurs** : le hash d'un n-uplet fait toujours 128 bits, puisqu'il alimente la signature additive mod 2¹²⁸. Un hash de 64 bits ramènerait l'espace de collision des signatures à 64 bits. h_ID fait 64 bits par défaut, ou 128 avec `--hash-bits 128`.
- **Sens d'erreur** : une collision de signature fusionne deux classes et minore le risque, ce qui est le mauvais sens ; d'où les 128 bits. Une collision de h_ID (~3·10⁻⁴ pour 10⁸ personnes en 64 bits) fusionne deux personnes en une unité presque sûrement unique, qui quitte ses classes : le risque mesuré ne peut qu'augmenter.
- **Fichiers de déversement** : créés en 0600 et supprimés en fin d'exécution. Comme la clé ne vit qu'en mémoire, ils sont illisibles une fois le processus terminé.
- **Reproductibilité** : deux exécutions sur la même extraction donnent le même rapport, sauf collision de hash. Le cas N-06 (`runs: 2`) le vérifie.

## Conception de l'outil

C'est un binaire natif en Rust (cible `musl`, statique, sans dépendance système). Il lit du JSON Lines sur stdin, une ligne par enregistrement, écrit le rapport sur stdout et les logs sur stderr. Le nom `kspectrum` est acté (29/11/2026).

**Pourquoi Rust** : sans ramasse-miettes, la mémoire comptée est la mémoire réellement utilisée, et le budget mémoire est le cœur de la décision. Go reste acceptable (`CGO_ENABLED=0`, `GOMEMLIMIT`), mais sa borne mémoire est moins sûre.

```sh
cat extraction.jsonl | kspectrum -q age -q adresse.cp -q sexe -i nir -t 10 > rapport.json
```

**Paramètres** — par flags (`--long` ou `-c` en version courte) ou par fichier YAML. La priorité va flags > YAML > défauts.

| Flag | YAML | Défaut | Rôle |
| --- | --- | --- | --- |
| `-c, --config` | — | — | Fichier YAML (clés inconnues refusées) |
| `-q, --quasi-identifier` | `quasiIdentifiers` | requis | Chemin pointé, répétable |
| `-i, --identifier` | `identifier` | aucun | Chemin pointé, répétable (identifiant composé) |
| `-t, --threshold` | `threshold` | 10 | 2 ≤ T ≤ 10 000, seuil de troncature |
| `--signature` | `signature` | `multiset` | `multiset` ou `set` |
| `-m, --max-memory` | `maxMemory` | `auto` | Budget M (B, KiB, MiB, GiB ; minimum 1 KiB), `auto` ou `unlimited` |
| `-p, --partitions` | `partitions` | 16 | P, nombre de tranches de déversement |
| `--spill-dir` | `spillDir` | `$TMPDIR` | Répertoire des fichiers temporaires |
| `--missing-identifier` | `missingIdentifier` | `isolate` | `isolate` (la ligne forme une unité à elle seule) ou `fail` |
| `--hash-bits` | `hashBits` | 64 | 64 ou 128 (la signature est toujours sur 128 bits) |
| `--min-k` | `minK` | — | K ≤ T ; code de sortie 3 si une classe a k < K |
| `--skip-invalid` | `skipInvalid` | non | Ignore les lignes invalides ou non objets, avec alerte |
| `-o, --output` | `output` | `-` (stdout) | Destination du rapport |
| `-l, --log-level` | `logLevel` | `warn` | `trace`, `debug`, `info`, `warn` ou `error` |

**Mémoire `auto`** : 50 % du minimum entre la limite du cgroup (v2 `memory.max`, v1 `limit_in_bytes`) et `MemAvailable` au démarrage. La valeur retenue est loguée en `info`. On écarte « no limit », qui mène à un arrêt par manque de mémoire sans rapport, et « tout le disponible », qui ignore les cgroups et le doublement de la table quand elle s'agrandit. Le budget est tenu par une comptabilité des entrées, pas en lisant la mémoire du processus.

**Cas aux limites**

- Un quasi-identifiant absent ou `null` est une valeur à part entière, et il lève une alerte. L'ignorer fusionnerait des classes, ce qui minore le risque. Un cas concret est couvert dans les tests de non-régression.
- Une ligne JSON invalide fait échouer l'exécution, sauf avec `--skip-invalid`, qui compte les lignes ignorées et lève une alerte.

**Rapport (JSON)**

Le schéma canonique du rapport, le format des logs et le comportement de chaque cas sont spécifiés par les cas de non-régression de [`tests/cases/`](../../tests/cases/), y compris la sous-commande `kspectrum compare`. Le rapport est entièrement déterministe et ne contient aucun horodatage.

Le rapport est écrit en JSON compact sur une ligne, terminé par un retour à la ligne, avec les clés dans l'ordre du schéma ; `jq .` le met en forme, d'où l'absence d'option `--pretty`. T est plafonné à 10 000 : le rapport reste autour de 250 Ko, et les compteurs du moteur tiennent sur 16 bits (cas C-15).

**Logs et codes de sortie** : les alertes figurent dans le rapport et sont aussi loguées en `warn`, donc visibles par défaut. Codes de sortie : 0 succès, 1 erreur d'exécution, 2 erreur d'usage ou de configuration, 3 seuil `--min-k` franchi.

## Garanties et risque résiduel

Le résultat est exact en une seule lecture de la source. La mémoire reste bornée à M, et le disque utilisé est proportionnel au flux déversé.

- **Seul risque résiduel : les collisions de hash.** Deux signatures qui partagent un hash fusionnent deux classes, par exemple deux uniques comptés comme une classe de taille 2. Le risque est alors sous-estimé, ce qui est le mauvais sens d'erreur : c'est pourquoi la signature fait toujours 128 bits. Une collision sur h_ID fusionne au contraire deux personnes en une unité presque sûrement unique, ce qui ne peut qu'augmenter le risque mesuré.
- **Ordre de grandeur** : environ D²/2¹²⁹ pour les signatures, ce qui est négligeable. Pour h_ID en 64 bits, environ D²/2⁶⁵, soit ~3·10⁻⁴ pour D = 10⁸ personnes, dans le bon sens d'erreur.
- **Parade pour certifier** : h_ID sur 128 bits (`--hash-bits 128`), qui coûte 8 octets de plus par personne.
- **Reproductibilité** : la clé de hachage est tirée au hasard à chaque exécution (amendement 3). Deux exécutions sur la même extraction donnent le même résultat, sauf collision de hash.

## Alternatives écartées

| Alternative | Raison du rejet |
| --- | --- |
| Échantillonnage de clés (*distinct sampling*) | Erreur relative ≈ √((1−p)/(p·f_k)), donc maximale sur les petites cardinalités. Un f̂_k = 0 ne prouve pas l'absence de classes. |
| Bascule exact → approché à saturation | Même défaut une fois basculé. Le déversement reste exact pour un coût disque modeste. |
| HyperLogLog | Insensible à la multiplicité : il donne D, mais jamais f_k. |
| Ratios et fréquences normalisées (cᵢ/N) | Ne mesurent pas le risque, qui dépend de tailles absolues, et sont dominés par le bruit sur les petits comptes. |
| Décroissance exponentielle et fenêtres glissantes | Sans objet : les sources sont des stocks finis. |
| Bloom filter pour les clés saturées | Ses faux positifs sous-estiment les petits k, donc le risque. |

## Suites

- [x] Implémenter les tests de non-régression (59 cas, `tests/cases/`).
- [ ] Écrire des exemples d'utilisation intégrés aux outils existants qui traitent des extractions.
- [ ] Spécifier k^m-anonymat (v2, `--max-knowledge m`).
