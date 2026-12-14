# Performance du filtre Rust contre le filtre C (T10)

Ce document dit la vitesse et la mémoire du filtre `rastertom12w` livré en Rust, mesurées contre le filtre C qu'il remplace. Il ne revendique que ce que
l'outil `cargo xtask perf` a mesuré, et l'outil se rejoue : la table plus bas est la sortie brute de `make perf`, collée telle quelle.

## Comment la refaire

```
make perf
```

Cette cible construit le C (`build/rastertom12w`), `genras`, le Rust en profil release (D25 : `overflow-checks = true`, `panic = "unwind"`), puis lance
`cargo xtask perf` SOUS la garde mémoire de D26 (`GARDE_MO_PERF` = 3 072 Mo, `GARDE_S_PERF` = 5 400 s). La table est écrite dans
`build/perf-T10.md`, le rapport de la garde dans `build/perf.garde.json` (pic de mémoire, durée). Pour ne refaire que certains cas, directement :

```
cd rust && cargo xtask perf --seulement bruit-dense --seulement photo-tramee --rapport ../build/perf-T10.md
```

Options : `--repetitions N` (lancements chauds par cas et par binaire, 30 par défaut), `--froid N` (5), `--memoire N` (lancements sous `/usr/bin/time -l`, 5),
`--ballast-mo N` (fichier lu avant chaque lancement froid, 2 048 Mio), `--travail DOSSIER` (où les entrées fabriquées sont écrites, `build/perf` par défaut : le recto-verso de cinquante pages pèse ~1,6 Go,
plus le ballast de 2 048 Mio, effacés ensuite), `--c`, `--rust`, `--genras` (chemins des binaires). `reproduced on main` : cette table a été prise sur la branche
`chantier/rust-core` ; elle se refait sur `main` après la fusion avec la même commande, et la ligne « arbre » de la table dit le commit mesuré.

**Il faut de la place pour les entrées.** Le recto-verso de cinquante pages et le ballast demandent ~3,7 Go d'écriture. Sur un volume presque plein, `genras` échoue
(code 2) au cas `recto-verso-50` : c'est ce qui est arrivé à une passe du 11/11/2026 (0,9 Go libres sur le volume interne). `--travail` envoie les entrées ailleurs ; la
passe de la table ci-dessous les a écrites sur un volume externe (`--travail`).

La mesure est un banc du Mac : elle lit `/usr/bin/time -l` (BSD). Sous Linux, `cargo xtask perf` ne s'exécute pas (voir « Ce que ce document ne dit pas »).

## Ce que la mesure fait (D28)

- Le C et le Rust sont lancés ENTRELACÉS (C, Rust, C, Rust…), le C est remesuré à chaque tour : une dérive de la machine pèse pareil sur les deux.
- Une durée est lue sur l'horloge monotone du banc, du `spawn` à la fin du processus, l'entrée étant alimentée par un tube comme `cupsd` le fait. Elle
  comprend le `/bin/sh` qui installe le descripteur 3 : le « plancher du banc » (le même chemin lançant `/usr/bin/true`) est publié et compris dans
  toutes les durées.
- La mémoire se lit sur `/usr/bin/time -l` (`maximum resident set size`, `peak memory footprint`) dans des lancements À PART, le plus grand pic de cinq.
- Le « froid » est le PREMIER lancement d'un exécutable NEUF (copié sous un autre nom, jamais lancé) après que le banc a lu un fichier de 2 048 Mio.
  **Ce n'est pas un froid garanti** : `purge` demande root et est interdit ici, le cache disque n'est donc pas purgé. La colonne dit ce qu'elle est :
  « premier lancement, cache non purgé ».
- Les deux filtres doivent rendre les MÊMES octets (nombre et empreinte FNV-1a) sur chaque cas ; sinon la mesure s'arrête.
- Un seuil dépassé est un RÉSULTAT, pas un échec. La charge de la machine (`sysctl -n vm.loadavg`, une minute) est lue au début et à la fin de chaque cas :
  la table ne se dit « machine calme » que si elle reste sous la moitié des coeurs.

## La table brute (sortie de `make perf`, collée telle quelle, ses titres abaissés d'un niveau)

Prise le 2026-11-11 (02:28 UTC) sur un EXPORT FIGÉ du commit `a6f8aa2` (un `git archive` : il n'a pas de `.git`, d'où la ligne « arbre : inconnu (NON propre) » de la
table, qui ne dit rien de la propreté réelle du code mesuré), Apple M4, 10 coeurs, 24 Go, macOS 27.2. C'est la SIXIÈME passe (voir « Historique »), celle dont
la charge est restée sous 5 pendant cinq des six cas. Le Mac est PARTAGÉ avec d'autres sessions de travail : la machine n'était pas vide, elle était moins chargée
que lors des passes précédentes (4,2 à 4,9 contre 5,4 à 17,7). Les entrées fabriquées ont été écrites sur un volume externe (`--travail`).

### Table T10 : performance du filtre C contre le filtre Rust

- processeur : Apple M4
- coeurs : 10
- mémoire (octets) : 25769803776
- macOS : 27.2
- noyau : Darwin arm64
- date (UTC) : 2026-11-11T02:28Z
- arbre : inconnu (NON propre)
- binaire C : 127312 octets ; binaire Rust (release, D25) : 580704 octets
- plancher du banc (lancer `/usr/bin/true` par le même chemin, médiane / p95) : 3.6 / 4.2 ms, compris dans toutes les durées ci-dessous
- 30 lancements chauds entrelacés par cas et par binaire (médiane / p95), 5 lancements froids (premier lancement d'un exécutable neuf, cache non purgé, 2048 Mio lus avant chacun), 5 lancements sous `/usr/bin/time -l`

| cas | pages | C chaud ms | Rust chaud ms | Rust / C | C froid ms | Rust froid ms | C pic Mo | Rust pic Mo | Rust / C | Rust ms par page | flux (octets) |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| page-blanche | 1 | 18.0 / 27.4 | 16.1 / 59.1 | 0.89 | 71.8 / 181.9 | 73.5 / 96.2 | 13.6 | 9.9 | 0.73 | 16 | 630 |
| texte | 1 | 39.2 / 40.6 | 35.0 / 37.3 | 0.89 | 93.9 / 102.3 | 94.2 / 96.9 | 13.7 | 10.0 | 0.73 | 35 | 20674 |
| bruit-dense | 1 | 550.5 / 622.4 | 543.8 / 578.2 | 0.99 | 654.3 / 701.1 | 595.3 / 750.6 | 29.8 | 26.2 | 0.88 | 544 | 5779374 |
| photo-tramee | 1 | 380.9 / 408.0 | 363.5 / 434.3 | 0.95 | 435.8 / 540.9 | 446.4 / 533.8 | 24.8 | 21.0 | 0.85 | 363 | 3144762 |
| travail-3-pages | 3 | 633.5 / 781.7 | 579.6 / 676.3 | 0.91 | 702.9 / 827.6 | 652.8 / 665.2 | 18.7 | 14.5 | 0.77 | 193 | 3068506 |
| recto-verso-50 | 50 | 11563.1 / 12780.4 | 11119.3 / 11673.7 | 0.96 | 11770.5 / 12001.9 | 11350.2 / 11532.4 | 86.6 | 91.8 | 1.06 | 222 | 66315830 |

Empreinte mémoire (`peak memory footprint`, Mo) : page-blanche C 9.8 / Rust 9.1 ; texte C 9.8 / Rust 9.2 ; bruit-dense C 26.0 / Rust 25.4 ; photo-tramee C 21.0 / Rust 20.2 ; travail-3-pages C 14.9 / Rust 13.7 ; recto-verso-50 C 82.7 / Rust 91.0

Charge de la machine (load average sur 1 minute, début -> fin de chaque cas) : page-blanche 4.2 -> 4.3 ; texte 4.3 -> 4.5 ; bruit-dense 4.5 -> 4.9 ; photo-tramee 4.9 -> 4.6 ; travail-3-pages 4.6 -> 4.9 ; recto-verso-50 4.6 -> 6.4

MACHINE NON CALME (ou charge inconnue) : la charge a atteint 5 (la moitié des 10 coeurs) ou plus pendant au moins un cas, d'autres processus se disputaient le processeur : les durées, surtout le p95 et le froid, se lisent avec prudence et le verdict d'un seuil de durée ne vaut qu'après une seconde mesure sur machine calme.

#### Seuils du plan

Rust <= 1.2 x le C en durée, <= 1.5 x en mémoire, <= 2000 ms par page A4, spool de 50 pages <= 256 Mo.

- page-blanche : tenus
- texte : tenus
- bruit-dense : tenus
- photo-tramee : tenus
- travail-3-pages : tenus
- recto-verso-50 : tenus

**Le bandeau « MACHINE NON CALME » reste, et il a raison.** Cinq cas sur six sont restés sous 5 ; le dernier (`recto-verso-50`) est parti de 4,6 et a fini à 6,4 : la
charge a franchi la moitié des coeurs pendant ce cas seulement. La table ne peut donc pas se dire calme sans réserve, et je ne la présente pas comme telle.

## Lecture

- **Durée.** Les six cas sont à 0,89 – 0,99 fois le C : le Rust n'est pas plus lent que le C sur ce que `cupsd` envoie réellement (page blanche, texte, dégradé,
  bruit, trois pages, recto-verso de cinquante pages). La marge sur le seuil de 1,2 est d'au moins 0,21.
- **Mémoire.** Le Rust pèse moins que le C sur les cinq premiers cas (0,73 à 0,88 du pic résident) et un peu plus sur le recto-verso (91,8 Mo contre 86,6, soit 1,06 ; en
  empreinte, 91,0 contre 82,7, soit 1,10), loin du seuil de 1,5. Le spool de cinquante pages tient en 92 Mo de pic, contre un seuil de 256 Mo (qui est aussi le plafond
  `M12W_SPOOL_BYTES_MAX` du spool) : le recto-verso manuel garde tout le travail avant d'émettre la première page, mais les pages sont gardées DÉJÀ ENCODÉES
  (`src/spool.h`), 66 Mo de flux ici, pas brutes (32 Mio chacune).
- **Par page.** La page la plus lourde (bruit à 600 dpi) coûte 544 ms au Rust, contre un seuil de 2 000 ms par page A4. Le recto-verso de cinquante pages en coûte
  222 ms par page (ses pages cyclent entre les motifs éparse, blocs, dégradé et damier).
- **Froid.** « Froid » veut dire « premier lancement d'un exécutable neuf après 2 048 Mio de lecture », pas « cache vidé » : `purge` demande root et la mission l'interdit.
  Les colonnes froides montrent le coût du premier chargement de l'exécutable (page blanche : ~72 ms contre ~17 ms à chaud) et ne départagent pas le C du Rust (le
  rapport froid Rust / C va de 0,91 à 1,02 d'un cas à l'autre, dans les deux sens, avec cinq lancements par cas).
- **Plancher du banc.** Chaque durée comprend le `/bin/sh` qui ouvre le descripteur 3 et le `spawn` : 3,6 ms en médiane sur cette passe (11,8 ms sur la passe 3, p95 de
  57,8 contre 4,2 : le même lancement de `/usr/bin/true`, vu à deux charges différentes). Une page blanche de 16 ms est donc ~12 ms de filtre.

## Les seuils du plan, et le dépassement qui ne s'est pas reproduit

| Seuil | Résultat | Verdict |
|---|---|---|
| Rust <= 1,2 x le C en durée | de 0,89 à 0,99 sur six cas ; recto-verso-50 à 0,96 | tenu |
| Rust <= 1,5 x le C en mémoire | de 0,73 à 1,06 en pic résident ; 1,10 au plus en empreinte | tenu |
| <= 2 000 ms par page A4 | 544 ms au plus (bruit) | tenu |
| spool de 50 pages <= 256 Mo | 91,8 Mo de pic (Rust) | tenu |

Une passe antérieure (la 3, charge de 5,4 à 17,7, commit `2e14633`) avait donné **1,21** sur `recto-verso-50`, au-dessus du seuil de 1,2. Ce que les mesures disent, sans
en tirer plus :

1. Trois mesures du même cas, trois rapports : 1,00 (passe 1, charge 25 à 90 relevée à la main), 1,21 (passe 3, charge 6,0 -> 17,7 pendant ce cas), **0,96** (passe 6,
   charge 4,6 -> 6,4). Le dépassement ne s'est pas reproduit quand la machine est moins chargée.
2. La dispersion a changé d'ordre de grandeur : en passe 3, p95 de 60,4 s (C) et 65,2 s (Rust) pour des médianes de 17,4 s et 21,0 s ; en passe 6, p95 de 12,8 s et
   11,7 s pour des médianes de 11,6 s et 11,1 s. Le C et le Rust sont touchés pareil par la charge, ce qui est ce que l'entrelacement vise.
3. Cela rend l'explication « la charge de la machine » plausible ; cela ne la PROUVE pas (aucun profil n'a été fait, et la charge a encore atteint 6,4 pendant ce cas). Le
   dépassement n'a pas été expliqué, il n'a pas été revu.

Un seuil de durée reste un RÉSULTAT, jamais un échec de la porte (D28). Si le 1,21 revenait sur une machine calme, l'optimisation serait un commit à part, avec
`make differentiel` rejoué en entier.

**Ce que cette passe ne couvre pas.** Elle a été jouée sur l'export de `a6f8aa2`. Le commit suivant du code, `6665b68` (D29, Linux), ne change pas le comportement sous macOS
(`ECRITURE_MAX` y valait déjà `PIPE_BUF`, soit 512), mais je n'ai pas remesuré ce commit : si la ligne « arbre » doit dire un sha, c'est celui d'un `make perf` rejoué
sur `main` après la fusion.

## Où va le temps

Je ne l'ai pas mesuré avec un profileur : cette section ne contient que ce que la table dit.

- La bibliothèque JBIG-KIT est la même, en C, dans les deux binaires (`m12w-sys` compile `third_party/jbig` pour le Rust). Que le rapport reste près de 1 sur les
  pages denses est cohérent avec un temps porté par ce code commun ; je ne l'ai pas démontré, et la réécriture de l'encodeur en Rust (P3b, `reste à porter`) est le
  jour où la comparaison changera de sens.
- La page blanche et le texte (16 et 35 ms, plancher du banc de 3,6 ms compris) laissent ~12 et ~31 ms au filtre lui-même : le démarrage du processus et la lecture du
  PPD en font partie, je n'ai pas séparé les deux.
- Le recto-verso de cinquante pages coûte 222 ms par page, entre le dégradé (363 ms) et la page blanche : rien dans la table n'indique un surcoût propre au Rust autour du
  spool (le Rust y pèse 6 à 10 % de mémoire de plus que le C, sans effet sur la durée). Si un écart de durée réapparaissait, la copie des octets entre le tube d'entrée et le
  spool, la lecture de 1,6 Go par le tube et l'écriture du flux de 66 Mo seraient les premiers endroits à regarder : une hypothèse, non vérifiée.

## Historique des passes (10 et 11/11/2026, même machine)

| Passe | Commit | Cas | Charge (`uptime` / `vm.loadavg`) | Durée | Pic de la garde | Résultat |
|---|---|---|---|---|---|---|
| 1 | `9c2c0ba` | 6 | 25 à 90, relevée à la main (la table ne la disait pas encore) | 3 096 s | 1 464 Mo | travail-3-pages à 1,27 (p95 5,3 s pour une médiane de 1,2 s) ; recto-verso-50 à 1,00 |
| 2 | `9c2c0ba` | 5 (sans le recto-verso) | 8 à 20, relevée à la main | 424 s | 44 Mo | aucun dépassement (0,87 à 0,97 ; travail-3-pages à 0,87) |
| 3 | `2e14633` | 6 | 5,4 à 17,7, écrite dans la table | 2 175 s | 1 561 Mo | recto-verso-50 à 1,21 |
| 4 | `2e14633` | 1 (recto-verso) | 82 à 94 | arrêtée à 368 s | 656 Mo | sans objet, mesure abandonnée |
| 5 | `a6f8aa2` (export figé) | 6 prévus | non retenue | échec | non retenu | `genras` n'a plus pu écrire au cas recto-verso-50 (exit 2) : le volume interne n'avait plus que 0,9 Go libres. Aucune valeur retenue |
| 6 | `a6f8aa2` (export figé) | 6 | 4,2 à 6,4, écrite dans la table | 1 218 s | 1 557 Mo | aucun dépassement (0,89 à 0,99) ; bandeau « MACHINE NON CALME » (6,4 en fin de dernier cas) |

La passe 4 a été ARRÊTÉE par moi : la charge de la machine avait atteint 82 – 94 sur 10 coeurs avec le swap à 14,9 sur 16 Go ; ses mesures n'auraient rien dit et la relancer
aggravait la pression sur les autres sessions. Aucune de ses valeurs n'est retenue.

Le pic de 1 557 Mo de la passe 6 (1 457 Mo en résident seul) n'est pas celui des filtres (~90 Mo) : c'est `genras` qui fabrique l'entrée de cinquante pages (1,6 Go d'empreinte
mesurés seul, sous garde, avec `xtask`). Le plafond de 3 072 Mo en fait 1,97 fois ; il ne se relève pas (D26).

## Ce que ce document ne dit pas

- Aucune durée sur la tranche x86_64 : elle ne se joue que sous Rosetta, qui traduit le code et change les durées (R14). T10 mesure la tranche native.
- Aucune mesure Linux : le banc de performance lit `/usr/bin/time -l` (BSD) et ne s'exécute que sous macOS. Le filtre Rust compile et passe ses tests de crates sous
  Linux x86_64 glibc (D29 de `dev/RUST-ARCHITECTURE.md`), mais sa vitesse n'y est pas mesurée ; l'écriture du transport y vaut 512 octets (8 fois plus d'appels `write` par page
  que le C, qui suit `PIPE_BUF`) sans que j'aie chiffré ce que cela coûte.
- Aucune mesure sur `main` : cette table est celle de la branche `chantier/rust-core` (export de `a6f8aa2`). Elle se refait sur `main` après la fusion, avec `make perf` ; la
  ligne « arbre » de la table dit le commit mesuré.
