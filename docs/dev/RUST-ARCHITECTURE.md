# Architecture du filtre Rust (PR-B) : cadre, différentiel, ratifications

Ce document est le texte de référence de la branche Rust (`rust/`). Il dit trois choses : **comment le Rust est comparé au
filtre C** (le différentiel, dont le format d'enregistrement est normatif et ouvre le document), **ce qui a été décidé et
pourquoi** (les ratifications D5 à D21, chacune avec l'alternative écartée et le critère qui a tranché), et **ce qui n'est
volontairement pas identique** (les différences voulues). Il se termine par la table de correspondance des tests C (R16) et
par ce qui reste à porter.

Le filtre C de `src/` reste l'oracle jusqu'à la bascule : rien dans `src/`, `third_party/`, `tests/unit/`, `tests/e2e/` ni
`tests/golden/` n'a été modifié pour construire ce cadre. `tests/fuzz/` n'a changé qu'une fois, par l'exception de la
ratification D15 (le générateur de tirage de `fuzz_raster.c` déplacé dans `fuzz.h`, à comportement identique prouvé). Les
mesures de départ (nombre de crates tierces, Rosetta, plancher par défaut de `rustc`) sont dans `docs/dev/PREVOL-RUST.md`.

## 1. Format d'un enregistrement (normatif)

Tout ce qui circule entre une aide C (`tests/diff/diff_<module>`) et `cargo xtask differentiel` est une suite
d'**enregistrements**. Le même format sert pour l'entrée et pour la sortie ; `tests/diff/diff.h` (côté C) et
`rust/xtask/src/differentiel/enreg.rs` (côté Rust) l'implémentent chacun une fois, et un test de chaque côté le relit.

```text
enregistrement = longueur (u32 petit-boutiste, N)  charge utile (N octets)
entier         = u32 petit-boutiste, 4 octets
champ          = longueur (u32 petit-boutiste, L)  L octets
```

- Aucun séparateur : des octets quelconques, NUL compris, passent sans ambiguïté (c'est tout l'intérêt : un message de
  journal, une ligne de PPD ou une chaîne d'options peuvent porter n'importe quoi).
- Un flux qui finit au milieu d'un enregistrement est une **faute du flux**, jamais un cas : les deux côtés s'arrêtent
  (C : `diff_die`, code 2 ; Rust : erreur d'outil, code 1).
- Une charge utile de plus de 64 Mio est une faute (longueur corrompue), pas un cas.
- Le contenu de la charge utile est propre à chaque module (voir les en-têtes de `tests/diff/diff_<module>.c` et de
  `rust/xtask/src/differentiel/<module>.rs`, qui se lisent face à face). Exemple, `options` : un champ (la chaîne d'options),
  puis un entier (nombre de noms consultés), puis ces noms, un champ chacun.

Trois modes pour chaque aide (`argv[1]`) :

| Mode | Rôle |
|---|---|
| `protocole` | imprime `m12w-diff 1 <module>` ; xtask refuse une aide qui répond autre chose (mauvais binaire, protocole changé) |
| `serie` | lit des enregistrements d'entrée sur stdin, écrit un enregistrement de sortie pour chacun (corpus réel) |
| `paires <cas> <graine> <premier>` | pour chaque cas, écrit l'enregistrement d'entrée PUIS la sortie du C : un seul flux, le Rust n'a qu'à rejouer chaque entrée |

POURQUOI un seul processus par module et pas un processus par cas : 200 000 cas par module coûteraient des heures en
`fork`/`exec`. L'aide C joue des centaines de milliers de cas en quelques secondes, et le Rust les rejoue en direct, dans le
processus de `cargo xtask`.

## 2. Façade

Trois crates, aucune dépendance tierce (ratification D5) :

| Crate | Rôle | `unsafe` |
|---|---|---|
| `m12w-core` | le cœur du filtre en bibliothèque : `erreurs`, `journal`, `options`, `ppd` (P3.1), `page`, `raster` (P3.2), `tampon`, `tramage` (+ `tuiles`, généré), `bitmap`, `jbig`, `zjs`, `encode` (P3.3), `pjl`, `travail`, `duplex`, `spool`, `flux`, `traitement` (P3.4) ; la phase suivante y ajoute le transport (descripteurs, `poll`, signaux) et `main` | interdit (`forbid`), et contrôlé mot à mot par `cargo xtask verifier` (D10, D14) ; il atteint JBIG-KIT par une API SÛRE de `m12w-sys` (D12) |
| `m12w-sys` | la frontière avec le système et avec le C : les trois structures de la libc et leur preuve de disposition (P3.0) ; JBIG-KIT, compilé par `build.rs` et appelé par UN fichier de liaison (P3.3, D12 à D14) ; plus tard `read`, `write`, `poll`, `fcntl`, `sigaction`, `clock_gettime` (P3.5) | **le SEUL crate qui contienne `unsafe`**, dans les fichiers de liaison listés par `verifier` (aujourd'hui un : `src/liaison_jbig.rs`), `// SAFETY:` par bloc ; `deny` partout ailleurs (D14) |
| `xtask` | l'outillage : PPD, tuiles de tramage, vérification, différentiel contre le C, différentiel triple du jeu d'or, plancher de déploiement | interdit, et contrôlé comme `m12w-core` (D10) |

Sens des dépendances : `xtask` dépend de `m12w-core` (pour rejouer les cas) ; `m12w-core` ne dépend que de `m12w-sys` (le codeur
JBIG, derrière `m12w_core::jbig`) ; `m12w-sys` ne dépend de rien. Aucune crate tierce nulle part (D5). Un module de `m12w-core`
ne fait aucune entrée-sortie sauf `ppd::charger` (lecture d'un fichier) et `journal::ecrire_ligne` (écriture d'une ligne dans le flux
qu'on lui donne) : le reste est pur, donc se compare à l'octet près. `raster` lit, mais seulement ce que la source qu'on lui donne
lui livre (D8) : il n'ouvre rien lui-même. `jbig` appelle du C, mais ne fait ni lecture, ni écriture, ni appel système : un
bitmap entre, un flux sort. `flux` et `traitement` (P3.4) écrivent, mais sur la `Sortie` qu'on leur donne, et ne demandent au monde
extérieur que par les `Crochets` de l'appelant : ni descripteur, ni horloge, ni signal (D16).

La barre commune (`rust/Cargo.toml`, `[workspace.lints]`) refuse `unsafe`, `unwrap`, `expect`, l'indexation `[]`,
l'arithmétique non vérifiée et les conversions `as`, **dans les tests aussi** (un test peut renvoyer un `Result`). Chaque
panique possible est donc une décision écrite (`checked_*`, `try_from`, `get`), pas un oubli. `m12w-sys` a sa propre table de
lints, celle de l'espace de travail avec deux différences exactes (D14), que `verifier` recoupe.

Surface publique de la tranche P3.1 :

- `erreurs` : `Erreur` (les 10 codes de `src/errors.h`, mêmes valeurs), `TOUTES`, `MESSAGE_OK`, `MESSAGE_INCONNU`,
  `message_du_code(u32)` ;
- `journal` : `Niveau`, `assainir`, `ligne`, `ligne_info_vide`, `ligne_page`, `raison_valide`, `ligne_etat_pose`,
  `ligne_etat_retire`, `ecrire_ligne`, `MESSAGE_MAX` (1023), `RAISON_MAX` (47) ;
- `options` : `Options::analyser`, `Options::entrees`, `Options::valeur` (les trois seuls gestes du filtre avec libcups) ;
- `ppd` : `analyser`, `charger`, `Ppd`, `OptionPjl::trouver_choix`, les plafonds (`OCTETS_MAX`, `LIGNE_MAX`, `PJL_MAX`,
  `CHOIX_MAX`, `NOM_MAX`, `GABARIT_MAX`) et `octet_de_nom` (la règle de jeton, écrite UNE fois et réutilisée par `xtask`).

Aucune horloge dans les tranches P3.1 à P3.4 : aucun module n'y lit une durée (les attentes de `main.c` passent par les `Crochets`, vides
par défaut, D16), donc le trait d'horloge injectée n'y a pas sa place. Elle entre avec `printer` (P3.5a, D19 : un trait `Horloge` que l'imprimante POSSÈDE) ; la vraie horloge, celle de `m12w_now_ms`, attend
le transport (P3.5b).

### P3.2 : `page`, la géométrie d'une page et la traduction de son en-tête

Miroir de `src/page.c` (`m12w_geom_make`, `m12w_dmpaper`, `m12w_page_from_hdr`). La seule place où `VIDEO_X/Y`, `RASTER_X/Y` et
`XD/YD` se calculent.

| C (`src/page.h`) | Rust (`m12w_core::page`) | Note |
|---|---|---|
| `m12w_geom`, `m12w_geom_make(w, h, &g)` | `Geometrie`, `Geometrie::calculer(largeur, hauteur) -> Result<Geometrie, Erreur>` | `bitmap_bytes` (`size_t`) devient `octets_bitmap: usize` ; le C ne promet rien d'une structure refusée, le Rust n'en rend pas |
| `M12W_MIN_WIDTH` 13, `M12W_MAX_WIDTH` 20000, `M12W_MAX_HEIGHT` 30000, `M12W_MAX_BITMAP` 256 Mio, `M12W_JBIG_BAND` 128, `M12W_PAD_Y` 12 | `LARGEUR_MIN`, `LARGEUR_MAX`, `HAUTEUR_MAX`, `BITMAP_MAX`, `BANDE_JBIG`, `PAD_Y` | relues dans `src/page.h` par `cargo xtask verifier` (R7) |
| `PAPERS[]` (table DMPAPER de `src/page.c`), `m12w_dmpaper(w, h)` | `PAPIERS: [(u32, u32, u32); 23]`, `dmpaper(page_l, page_h) -> u32` | la table du C est relue ligne à ligne par `verifier` ; l'égalité exacte à la table, 0 sinon, comme le C |
| `m12w_page`, `m12w_page_from_hdr(&h, &p, &why)` | `Page`, `Page::depuis_en_tete(&EnTete) -> Result<Page, Refus>` | `Refus { erreur, pourquoi: &'static str }` : la raison du refus est une chaîne statique, aucune allocation |
| `p->tuile` (pointeur vers la table de tramage du mode) | `Page::mode: ModeTramage` (`Mode401`, `Mode1`), `ModeTramage::id()` | ratification D9 |

Ordre des refus, celui du C et pas un autre : espace et profondeur (gris 8 bits chunky) → `cupsBytesPerLine == cupsWidth` →
mode 401 ou 1 → dimensions. C'est l'ordre qui fait que `cupsBytesPerLine` 0x7FFFFFFF avec une largeur de 4758 est un
`INPUT` (la comparaison passe avant la géométrie) et que la paire largeur = ligne = 0x7FFFFFFF est un `RANGE`. Aucun produit
n'est calculé avant les plafonds : `Geometrie::calculer` teste largeur et hauteur d'abord, puis n'emploie que `checked_*`, et le
produit du bitmap est comparé à 256 Mio (garde inatteignable avec les plafonds actuels, au pire 5 008 × 30 000 octets, gardée pour
le jour où un plafond monte).

**Ce que le différentiel `page` compare** (entrée : un `u32` d'opération, puis les paramètres ; sortie : le code, et selon
l'opération la géométrie, le code DMPAPER, ou la raison présente + son texte + tous les champs d'une page acceptée) :

- `GEOM` : la grille des plafonds de part et d'autre de chacun (12/13, 20000/20001, 30000/30001, les multiples de 12 et de 128),
  « hauteur 2^32 - 1 », largeur 0x7FFFFFFF, puis le tirage ;
- `DMPAPER` : l'égalité exacte sur chacune des 23 entrées de la table, tournée ou non, plus ou moins un point, `0×0`,
  `0xFFFFFFFF×0xFFFFFFFF`, puis le tirage ;
- `HDR` : un en-tête par motif de refus de `test_page.c`, l'ordre des refus, « `cupsBytesPerLine` 0x7FFFFFFF » (avec la largeur
  égale et avec la largeur 4758), « hauteur 2^32 - 1 », le jeu des modes 401 / 1 / autres, les extrêmes de `NumCopies`,
  `MediaPosition`, `cupsMediaType`, `Collate`, des résolutions, puis le tirage. La raison est comparée au caractère près ;
- **le corpus réel** : les 213 en-têtes de page DISTINCTS des 317 flux du jeu d'or (`tests/golden/entrees/**/*.ras.gz`), tels que
  le filtre les lirait. On ne lit que la TÊTE de chaque flux (`gzip -dc`, les 1 800 premiers octets, puis on arrête CE `gzip`) :
  les flux font 3,4 Go décompressés.

### P3.2 : `raster`, la frontière hostile

Miroir de `src/raster_in.c`, joué sur un FLUX d'octets quelconque : ce que cupsd, un fichier de test ou un fuzzeur envoie.

| C (`src/raster_in.h`) | Rust (`m12w_core::raster`) | Note |
|---|---|---|
| `m12w_hdr` | `EnTete` (16 champs `u32`, mêmes champs, mêmes noms en français) | |
| `m12w_raster_open_mem`, `_open_mem_chunked` | `Raster::ouvrir(SourceMemoire::new(octets))`, `Raster::ouvrir(SourceMemoire::par_morceaux(octets, n))` | un seul type pour les deux, comme dans le C (l'un est l'autre avec `chunk = 0`) |
| `m12w_raster_open_fd(fd, stop, …)` | **P3.5** : une enveloppe de `Source` dans `m12w-sys` (D8) | le comportement testé en C (arrêt, erreur de lecture) est joué par `SourceEnPanne` (voir plus bas) |
| `m12w_raster_next(r, &h, &have)` | `Raster::suivante() -> Result<Option<EnTete>, Erreur>` | `have` + `h` deviennent un `Option` : pas de page = `Ok(None)` |
| `m12w_raster_row(r, row, len)` | `Raster::ligne(&mut [u8]) -> Result<(), Erreur>` | `len` est la longueur de la tranche ; `len != cupsBytesPerLine` = `Arg`, qui ne condamne pas le flux |
| `M12W_RASTER_LINE_MAX` | `raster::LIGNE_MAX` (1 048 576) | relu dans `src/raster_in.h` par `verifier` (R7) |
| `stop` / `read` du fd | `trait Source { fn remplir(&mut self, dest: &mut [u8]) -> Result<usize, ErreurSource> }`, `ErreurSource::{Stop, Es}` | ratification D8 |
| (aucun) | `SourceEnPanne::new(octets, Panne::{Aucune, StopAuRemplissage(n), Es})`, `appels()` | source de TEST : un fichier lu par blocs de 64 Kio avec une panne au choix ; `appels()` est le nombre de `stop` que le C aurait comptés |

Contrat repris du C : signatures `RaS3`, `RaSt` (v1, en-tête de 420 octets), `RaS2` (RLE) dans les deux boutismes ; le raster Apple
(`UNIR`) et tout autre flux sont un `INPUT` ; `cupsBytesPerLine` > 1 Mio est un `INPUT`, avant la vérification `== 0 ||
hauteur == 0` (qui est un `TRUNC`) ; toute erreur de flux est définitive ; une page ouverte et jamais lue est SAUTÉE à la
demande de la page suivante (par pas de 1 Mio, avec des produits `u64`) ; le tampon fait 64 Kio ; la fonction d'arrêt est
appelée UNE fois par remplissage. Aucun tableau n'est dimensionné par le flux : la hauteur d'une page n'est qu'un compteur
`u64`, et la seule allocation qui dépende du flux, la ligne décodée du RLE, passe par `raster::reserver` (`try_reserve_exact`,
`NoMem` au lieu d'un abandon), une fois par page, et ne grandit que si la nouvelle page est plus large.

**Ce que le différentiel `raster` compare** (entrée : un flux, une source, un SCRIPT d'appels `NEXT` / `ROW(longueur)` ; sortie :
le code de l'ouverture, puis par appel le code, `have` et les 16 champs, ou la ligne lue, et enfin le nombre d'appels de `stop`) :

- les bases écrites à la main, chacune jouée sous huit façons de recevoir les octets (d'un bloc, un par un, par 3, par 7, par 395,
  par descripteur sans arrêt, avec arrêt au 1er et au 2e remplissage) : les flux de `rasgen.h` en brut, en RLE et en PWG, les
  décalages de chaque champ, les deux boutismes, la v1, les signatures étrangères, les en-têtes absurdes (`cupsBytesPerLine`
  0x7FFFFFFF, 0xFFFFFFFF, 1 Mio + 1, hauteur 2^32 - 1 en brut et en RLE avec zéro octet de données, bits par pixel qui débordent), le
  RLE malformé, les ordres de pixels illisibles, les erreurs d'appel et leur ordre ;
- les balayages de coupure à CHAQUE octet d'un petit flux valide (brut et RLE) ;
- le tirage à graine fixe : les graines de `rasgen.h` comme `fuzz_raster.c`, mutées par le `fz_mutate` de `fuzz.h` (aucune seconde
  chaîne de fuzz) ;
- **le corpus réel** : la tête (96 Kio) des 317 flux du jeu d'or, lue de deux façons (un bloc mémoire, puis un descripteur de
  fichier, donc par blocs de 64 Kio, fin de flux comprise), soit 634 cas. Le script : la page, seize lignes, la page suivante (le
  saut jusqu'au bout de la tête rend le « flux tronqué » attendu), une ligne trop longue d'un octet, la page suivante.

Le nombre de `stop` est une sortie comparée : il prouve que le Rust fait exactement les mêmes remplissages que le C (et pas
seulement les mêmes octets).

**Taille demandée par le flux et allocation.** Toute taille qui vient d'un en-tête ou du flux est comparée à un plafond AVANT de
décider d'une allocation (`LIGNE_MAX`, `LARGEUR_MAX`, `HAUTEUR_MAX`, `BITMAP_MAX`), puis passe par `try_reserve` et rend `NoMem`.
Les deux entrées hostiles demandées par la mission sont des tests dédiés dans le Rust (`cups_bytes_per_line_0x7fffffff_est_refuse_sans_rien_allouer`,
`hauteur_2_puissance_32_moins_1`, et leurs équivalents `page`) ET des cas du corpus à la main du différentiel, donc joués dans le
vrai C : le C rend `INPUT` pour la ligne et sait lire ou sauter une page de 2^32 - 1 lignes sans allouer. `try_reserve` n'est
appelé qu'une fois par page : la mesure en est grossière (le nombre d'octets demandés, pas la pression mémoire réelle) ; la
mesure réelle de la consommation du filtre est celle de T10, qui attend le binaire Rust.

### Surface publique de la tranche P3.2

- `page` : `Geometrie`, `Geometrie::calculer`, `Page`, `Page::depuis_en_tete`, `Refus`, `ModeTramage` (`id`, `depuis_id`),
  `dmpaper`, `PAPIERS`, `LARGEUR_MIN`, `LARGEUR_MAX`, `HAUTEUR_MAX`, `BITMAP_MAX`, `BANDE_JBIG`, `PAD_Y` ;
- `raster` : `Raster` (`ouvrir`, `suivante`, `ligne`, `source`), `EnTete`, `Source`, `ErreurSource`, `SourceMemoire` (`new`,
  `par_morceaux`), `SourceEnPanne` (`new`, `appels`), `Panne`, `reserver`, `LIGNE_MAX`.

### P3.3 : de la ligne de gris aux chunks de la page

Miroir de `src/buf.c`, `halftone.c`, `halftone_tables.c`, `encode.c`, `jbigw.c` (avec le JBIG-KIT de `third_party/jbig`) et `zjs.c`.
Une page entre par un `Raster` (P3.2) et sort comme la suite d'octets que HP produit : `START_PAGE, BIH, BID+, END_JBIG, END_PAGE`.

```text
Raster --ligne--> tramage::ligne --> bitmap 1 bit --> jbig::encoder --> BIH + BID --> zjs --> Tampon
 (P3.2)           (tuiles, D11)      (jusqu'à 256 Mio)  (m12w-sys, D12)                      encode::page_depuis_raster
```

Rien n'est écrit sur une sortie : la page est construite ENTIÈRE dans un `Tampon`, et `flux` (P3.4) la livre (émission
page-atomique). Sur une erreur, `page_depuis_raster` ne rend rien.

**`tampon`** (`src/buf.{c,h}`)

| C | Rust (`m12w_core::tampon`) | Note |
|---|---|---|
| `m12w_buf`, `m12w_buf_init(&b, max)` | `Tampon::new(max)` | `const fn`, aucune allocation avant le premier ajout non vide ; `max` ne change plus |
| `m12w_buf_append(b, p, n)` | `Tampon::ajouter(&[u8]) -> Result<(), Erreur>` | un ajout qui dépasserait `max` est refusé EN ENTIER (`NoMem`), rien n'est écrit ; un ajout vide réussit toujours ; capacité 4 096 puis doublements, arrêtés pile au besoin quand doubler dépasserait le plafond (jamais la croissance d'un `Vec`, qui irait à 2 x le plafond) ; `try_reserve_exact`, donc `NoMem` et non abandon (R13) |
| `m12w_buf_put_u16be`, `_u32be` | `ecrire_u16be`, `ecrire_u32be` | octet par octet, gros-boutiste ; jamais une structure recopiée |
| `m12w_buf_free`, `b.data`, `b.len`, `b.max` | `Drop`, `octets()`, `len()`, `max()`, `into_octets()` | |

**`tramage`** et **`tuiles`** (`src/halftone.{c,h}`, `src/halftone_tables.{c,h}`)

| C | Rust (`m12w_core::tramage`) | Note |
|---|---|---|
| `m12w_seuils`, `M12W_TUILE` (12) | `Tuile = [[[u8; 3]; 12]; 12]`, `TUILE` | `seuils[y][x][k]` |
| `m12w_seuils_cc401`, `m12w_seuils_cc1` | `tuiles::{CC401, CC1}` | **fichier GÉNÉRÉ** par `cargo xtask tuiles` depuis `src/halftone_tables.c` (D11) |
| `m12w_halftone_table(cups_compression)` | `table(ModeTramage)`, `table_du_mode(u32) -> Option<&Tuile>` | le `NULL` du C devient `None` ; D9 : la `Page` ne porte que l'identifiant, c'est ici qu'il devient une table |
| `m12w_halftone_row(t, y, gray, width, out, out_bytes)` | `ligne(&Tuile, y, &[u8], &mut [u8]) -> Result<(), Erreur>` | la largeur est la longueur de la tranche de gris ; `Range` si la sortie est plus courte que `ceil(largeur / 4)`, sortie alors INTACTE ; sinon mise à 0 sur toute sa longueur d'abord |

Le saut de bloc du C (64 pixels dont le minimum atteint le plus grand seuil de la rangée : tout à 0, on saute) est repris, avec sa
phase `x mod 12` qui traverse les blocs sautés ; il est exact par construction, et le différentiel le sonde à chaque position
utile autour des frontières de bloc.

**`bitmap`** (`m12w_encode_bitmap_from_raster`, `src/encode.c`)

| C | Rust (`m12w_core::bitmap`) | Note |
|---|---|---|
| (le `malloc` de `job.c`) | `reserver_bitmap(&Page) -> Result<Vec<u8>, Erreur>` | jusqu'à 256 Mio par `try_reserve_exact`, mis à 0 ; `NoMem` si l'allocateur refuse |
| `m12w_encode_bitmap_from_raster(r, p, bitmap)` | `remplir_depuis_raster(&mut Raster<S>, &Page, &mut [u8])` | jumelle exacte, ordre du C : bitmap à 0, tampon d'une ligne réservé, puis chaque ligne lue et tramée à son rang ; une erreur à la ligne `y` laisse les lignes `0..y` tramées et le reste à 0 |
| (les deux ensemble) | `depuis_raster(&mut Raster<S>, &Page) -> Result<Vec<u8>, Erreur>` | un bitmap partiel est jeté : une page n'est livrée qu'entière |

**`jbig`** (`src/jbigw.{c,h}`, `third_party/jbig`) : deux étages, chacun avec sa responsabilité.

| C | Rust | Note |
|---|---|---|
| `m12w_jbig_encode(bitmap, xd, yd, &out)` ; `m12w_jbig_out { bih[20], bid, bid_len }` | `m12w_sys::jbig::encoder(&[u8], xd, yd) -> Result<FluxJbig, ErreurJbig>` ; `FluxJbig::{bih() -> [u8; 20], bid() -> &[u8]}` | API SÛRE (D12) : un bitmap, deux dimensions, un flux ; le BID est une tranche du flux, sans recopie |
| `HP_JBIG_ORDER` 0x03, `HP_JBIG_OPTIONS` 0x5c, bandes `M12W_JBIG_BAND` 128, mx = my = 0 | `ORDRE_HP`, `OPTIONS_HP`, `BANDE` | réglages mesurés sur HP ; leurs valeurs sont des tests (`== 0x03`, `== 0x5c`) |
| plafond « bitmap + 1 Mio » | `SURPLUS_PLAFOND` | un bloc qui dépasserait est refusé en entier ; le refus est retenu et JBIG-KIT finit à vide |
| `M12W_E_ARG` / `M12W_E_JBIG` | `ErreurJbig::{Arg, Plafond, SansEnTete, Memoire, BlocInvalide}` puis `m12w_core::jbig::erreur_du_codeur` -> `Erreur::{Arg, Jbig}` | chaque variante est nommée (pas de `_`) : en ajouter une oblige à décider de son code ; le C ne distingue pas non plus les causes d'un `E_JBIG` |

**`zjs`** (`src/zjs.{c,h}`)

| C | Rust (`m12w_core::zjs`) | Note |
|---|---|---|
| `zjs_put_signature` | `ecrire_signature` | « JZJZ » |
| `zjs_put_chunk(b, type, items, n)`, `zjs_item` | `ecrire_chunk(b, genre, &[Item])`, `Item { genre: u16, valeur: u32 }` | en-tête de 16 octets (`total`, `genre`, `nitems`, octets d'items sur 16 bits, « ZZ »), items de 12 octets au drapeau `0x0100` ; `ITEMS_MAX` 64 sinon `Range`, rien d'écrit |
| `zjs_put_payload_chunk` | `ecrire_chunk_charge(b, genre, &[u8])` | `Arg` si la charge n'est pas un multiple de 4 ou dépasse `BID_MAX`, rien d'écrit |
| `zjs_put_bid`, `ZJS_BID_MAX` 65 536 | `ecrire_bid`, `BID_MAX` | découpe à 65 536 octets, SEUL le dernier chunk est complété de zéros à un multiple de 4 ; un BID vide n'écrit rien |
| constantes `ZJS_*` de types de chunk et d'item | `zjs::chunk::*`, `zjs::item::*` | |

**`encode`** (`m12w_encode_page_chunks`)

| C | Rust (`m12w_core::encode`) | Note |
|---|---|---|
| `m12w_encode_page_chunks(p, econo, bitmap, out)` | `chunks_de_page(&Page, bool, &[u8], &mut Tampon)` | JBIG d'abord (un échec du codeur n'écrit AUCUN octet), puis `START_PAGE` (13 items, `ECONOMODE` en dernier), BIH en chunk à charge, BID, `END_JBIG`, `END_PAGE` ; le premier refus du tampon arrête la suite et ce qui a été écrit reste |
| `M12W_PAGE_BUF_MAX` | `PAGE_TAMPON_MAX` = `BITMAP_MAX` + 1 Mio | JBIG ne grossit pas au-delà : ce plafond ne refuse jamais une page valide |
| (la façade que `job.c` écrit à la main) | `page_depuis_raster(&mut Raster<S>, &Page, econo) -> Result<Tampon, Erreur>` | LA fonction que `traitement` appelle (P3.4) : raster, page, `econo` -> les octets de la page |

**Ce que le différentiel compare**, module par module (les en-têtes de `tests/diff/diff_<module>.c` le décrivent face à
`rust/xtask/src/differentiel/<module>.rs`). Tous : octet pour octet, plan écrit à la main, tirage à graine fixe, corpus réel,
contrôle positif.

- `tramage` : la table de chaque mode (432 octets), puis des lignes de gris. Plan : `y` de 0 à 23 et des `y` énormes (2^32 - 1, 2^31),
  toutes les largeurs de 0 à 130 puis les frontières 4k ± 1 et celles des blocs de 64, 4 758 (A4 à 600 dpi) et 20 000, les gris 0, 1,
  127, 128, 254, 255 et, pour CHAQUE case de CHAQUE rangée de CHAQUE tuile, chacun des trois seuils moins un, égal, plus un (le plus
  petit écart qui change un niveau), le saut de bloc (une ligne à `limite`, puis un seul pixel à `limite - 1` à chaque position utile),
  `out_bytes` à `ceil(largeur / 4)` moins un, exact, plus un, plus sept, et 0 (le refus laisse la sortie préremplie de `0xA5` intacte).
  Corpus réel : 841 lignes de gris DÉCODÉES du jeu d'or, avec le mode et le `y` de leur page.
- `zjs` : la sérialisation ET le tampon sous un plafond posé sur CHAQUE octet des premiers chunks et de part et d'autre de chaque
  frontière (un `reserve` unique en tête de chunk échouerait ailleurs) : signature, chunk de 0 à 14 items et au-delà (jusqu'au refus
  de 65), charge brute (multiples de 4 ou non), BID de 0, 1, 3, 4, 65 535, 65 536, 65 537, 131 072 et 131 073 octets, le tampon seul
  (ajouts, `u16`, `u32`). La sortie compare le code, le RANG de l'opération qui échoue et les octets écrits avant l'échec. Corpus réel :
  1 575 cas tirés des chunks des captures de HP (`captures/hp-*/*.zjs`) : chaque chunk réel est rejoué sans plafond, au plafond exact
  et à un octet de moins.
- `jbig` : les refus (`xd` nul, `yd` nul, `xd` non multiple de 128), la grille `xd` (128, 256, 384, 4 864, 9 600, 40 064) x `yd`
  (1, 2, 11, 12, 13, 127 à 130, 255 à 257) x les motifs (blanc, noir, damier, bandes, bruit clairsemé et dense, « texte », un pixel,
  « demi-ton » à deux bits), des flux de plus de 65 536 octets (3 et 4 BID) et le plafond « bitmap + 1 Mio » touché. Il prouve la LIAISON
  (réglages, rappel, assemblage BIH + BID, plafond, refus), pas JBIG1 lui-même : le Rust et le C appellent le MÊME JBIG-KIT. Corpus
  réel : 309 bitmaps tramés de vraies pages du jeu d'or.
- `encode` : la page entière, au niveau d'agrégation `m12w_encode_bitmap_from_raster` puis `m12w_encode_page_chunks` (jamais `job.c`).
  Un SCRIPT d'appels sur un flux raster (`NEXT`, `BITMAP`, `CHUNKS` avec `econo` 0 ou 1 et un plafond de sortie relatif à la taille
  que le C écrit sans plafond : N - 1, N, N + 1, N / 2, N - 16, N - 20, N - 36, ou un octet absolu), lu d'un bloc ou par morceaux
  de `param` octets : les pages des tests C, toutes les largeurs de 13 à 40 puis les frontières, toutes les hauteurs autour de 12 et de 128,
  les flux COUPÉS à l'octet près (le bitmap partiel est comparé), le RLE, deux et trois pages, du bruit qui donne deux et trois BID,
  puis le tirage de `rasgen.h` muté par le `fz_mutate` de `fuzz.h` (D15). Les bitmaps et les chunks sont comparés par longueur,
  haché FNV-1a 64 bits et, jusqu'à 12 Mio, octets. Corpus réel : 213 flux du jeu d'or.
- **le triple différentiel** (`cargo xtask jeu-d-or`, dans `make portes-rust`) : voir plus bas.

**Le triple différentiel du jeu d'or.** Pour chacun des 309 cas acceptés de `tests/golden/entrees/` (317 fichiers `.cmd`, moins les 8
refus voulus de `refus.txt`), la page ENTIÈRE du raster gelé est encodée deux fois, puis comparée à une troisième source :

```text
Rust (m12w_core::encode::page_depuis_raster)  ==  C (diff_encode flux, m12w_encode_page_chunks)  ==  HP (captures/hp-<famille>/<fichier>.zjs)
```

`econo` est celui que `job.c` lit (l'option `EconoMode` présente et différente de `false`, sans égard à la casse). Les octets de HP
sont les pages de la capture : de `START_PAGE` à `END_PAGE` inclus, à l'intérieur du flux `JZJZ` (le prologue PJL et `START_DOC`/`END_DOC`
sont de P3.4). Mesuré : 309 cas, 377 pages, C = Rust sur 377 et Rust = HP sur 377, dont 319 dans l'ordre et 58 pages (18 cas
recto-verso) dans un autre ordre mais avec le même ensemble : l'ORDRE des pages d'un recto-verso est une décision du travail
(`duplex`, P3.4), pas du codage d'une page ; ces 18 cas sont nommés dans la sortie, jamais comptés en silence. Le contrôle positif
(`--controle`) altère un octet de la sortie Rust du premier cas : la comparaison au C ET la comparaison à HP le voient, et le second
cas reste vert.

**Mutants sémantiques de P3.3**, joués une fois chacun à la main (un remplacement dans le Rust commité, les quatre différentiels à 2 000 cas,
graine 1, puis `jeu-d-or`, puis le fichier restauré) : un mutant doit rougir au moins le module qu'il touche, et les autres doivent
rester à zéro quand il ne les concerne pas.

| Mutant | `tramage` | `zjs` | `jbig` | `encode` | `jeu-d-or` (cas rouges sur 309) |
|---|---|---|---|---|---|
| seuil de tuile décalé d'une unité (`g < s0` devient `g <= s0`) | **570** | 0 | 0 | 882 | 83 |
| 3 niveaux au lieu de 2 (le seuil `s2` ignoré) | **2 762** | 0 | 0 | 2 107 | 290 |
| `BID_MAX` à 65 535 | 0 | **264** | 0 | 14 | 24 |
| bourrage à 4 octets oublié | 0 | **359** | 0 | 1 068 | 131 |
| ordre des bits inversé dans l'octet (`[0, 2, 4, 6]`) | **2 733** | 0 | 0 | 1 517 | 287 |
| `econo` ignoré | 0 | 0 | 0 | **1 282** | 26 |
| ordre BIH / BID permuté | 0 | 0 | 0 | **1 419** | 309 |
| option JBIG `0x5c` changée (sans `DPON`) | 0 | 0 | **2 253** | 1 291 | 309 |

En gras, le module qui touche le mutant ; chacun est vu par lui, par `encode` (qui rejoue la chaîne) et par le triple. Les zéros
sont ceux attendus : `jbig` ne voit pas un seuil de tuile (il reçoit un bitmap fait), `tramage` ne voit pas un bourrage.

**Combien de fois le flux est-il recopié ?** Mesure grossière (la mesure de référence est T10), sur une page A4 à 600 dpi dense
(4 758 x 6 828 pixels, `xd` 9 600, bitmap de 8 193 600 octets) tramée de trois façons, flux BID obtenu : bruit 5,8 Mo (le pire cas),
dégradé 2,2 Mo, gris uni 1,0 Mo ; codage 0,56 s, 0,34 s et 0,19 s. Le bitmap (8,2 Mo) passe la frontière FFI comme un POINTEUR : il
n'est jamais recopié. Le flux, lui, l'est deux fois, exactement comme dans le C : (1) le rappel `jbg_enc_out` copie chaque bloc dans
le flux du contexte (JBIG-KIT reprend son bloc dès que le rappel rend la main) ; (2) `zjs::ecrire_bid` copie chaque tranche de 64 Kio dans
le `Tampon` de la page. Le BIH/BID n'est PAS séparé par une copie (`bid()` est une tranche), seuls les 20 octets du BIH le sont. S'y
ajoutent les doublements de capacité des deux vecteurs (au plus une recopie chacun, et aucune quand l'allocateur agrandit sur place).
Au pire quatre recopies de 5,8 Mo : 1,3 ms mesurées, soit 0,2 % du temps du codage. La passe des tranches à la frontière est donc
tenue, et il n'y a rien à gagner à la contourner.

### La liste complète de l'`unsafe` (D14)

Tout est dans UN fichier, `rust/m12w-sys/src/liaison_jbig.rs` (`#![allow(unsafe_code)]` de tête, le seul du dépôt). `m12w-core` n'y
touche que par `m12w_sys::jbig::encoder`, une fonction sûre. Six blocs `unsafe` de production, plus les déclarations :

| # | Où | Rôle | Ce que le `SAFETY:` établit |
|---|---|---|---|
| 1 | `unsafe extern "C" { … }` | déclare `jbg_enc_init`, `jbg_enc_options`, `jbg_enc_out`, `jbg_enc_free` : les QUATRE seules fonctions de JBIG-KIT que le filtre emploie (`src/jbigw.c`) | les types : `unsigned long` = `c_ulong`, `size_t` = `usize`, `unsigned char **` = `*mut *mut u8` ; la disposition de `struct jbg_enc_state` (192 octets, alignement 8) est recoupée par la sonde C (`probe_sys`) |
| 2 | `unsafe extern "C" fn recueillir` | le rappel `data_out` que JBIG-KIT appelle pour chaque bloc de flux | contrat `# Safety` : `contexte` est nul ou pointe vers le `Contexte` vivant de `coder`, que rien d'autre n'emploie ; `debut` est nul ou pointe vers `longueur` octets lisibles |
| 3 | dans `recueillir` : `contexte.cast::<Contexte>().as_mut()` | du pointeur opaque au contexte | nul : `as_mut` rend `None` et on sort ; sinon, d'après le contrat, vivant et exclusif |
| 4 | dans `recueillir` : `std::slice::from_raw_parts(debut, longueur)` | le bloc en tranche | `debut` non nul et `longueur <= isize::MAX` sont vérifiés juste avant ; la tranche ne survit pas à l'appel (`accepter` la copie) |
| 5 | dans `coder` : `jbg_enc_init(…)` | initialise l'état du codeur | l'état (`MaybeUninit::zeroed`) est vivant, aligné, de la taille attendue ; `plans` pointe vers `bitmap`, de `yd * xd / 8` octets EXACTEMENT (vérifiés avant) ; `contexte` vit jusqu'après `jbg_enc_free` ; `xd` et `yd` non nuls (l'`assert` de `jbg_enc_init`) |
| 6 | dans `coder` : `jbg_enc_options(…)` | règle ordre 0x03, options 0x5c, bandes de 128 | `e` est initialisé par le bloc 5 ; `bande` non nul (vérifié) ; mx = my = 0 comme dans le C |
| 7 | dans `coder` : `jbg_enc_out(e)` | code, et rappelle `recueillir` | l'entrée est lisible en entier et n'est pas écrite (`xd % 8 == 0` est EXIGÉ : JBIG-KIT n'écrit dans son entrée qu'à `jbig.c:1827`, `if (s->xd & 7)`) ; le contexte du rappel est vivant et exclusif |
| 8 | dans `coder` : `jbg_enc_free(e)` | libère les blocs internes de JBIG-KIT | `e` est initialisé et pas encore libéré ; `jbg_enc_free` ne rappelle pas `data_out` |

(Les lignes 3 et 4 sont les deux blocs de `recueillir`, 5 à 8 les quatre de `coder` : six blocs `unsafe { … }` de production ; les lignes 1 et 2
sont une déclaration et une fonction `unsafe extern "C"`.) Cinq blocs `unsafe` de plus sont dans les tests du même fichier (l'assistant `appeler`,
et quatre appels directs de `recueillir` dans trois tests : un pointeur nul pour une longueur non nulle après un échec, une longueur nulle avec
un pointeur nul, un contexte nul, une longueur supérieure à `isize::MAX`) : ils ont chacun leur `SAFETY:`.

**Le rappel ne panique JAMAIS.** `recueillir` est appelé du milieu d'une fonction C ; remonter une panique à travers du C est un
comportement non défini (et, depuis l'édition 2024, une panique y arrête le processus). Donc, dans `recueillir` et `Contexte::accepter` :
aucun `unwrap`, `expect` ni indexation (les lints du crate les interdisent, tests compris) ; aucune arithmétique qui déborde
(`checked_add`, `saturating_sub`) ; aucune allocation qui abandonne (la mémoire est RÉSERVÉE par `try_reserve_exact`, puis
`extend_from_slice` n'alloue plus) ; un échec est NOTÉ dans `Contexte::echec` et le rappel suivant rend la main aussitôt. Le dernier
filet est l'ordre des opérations : tout ce qui peut échouer est vérifié AVANT de fabriquer la tranche. Les tests du fichier le prouvent
par l'appel direct du rappel avec des entrées hostiles (pointeur nul, longueur démesurée, contexte nul, bloc au-delà du plafond,
rappel après un échec, plafond atteint pile).

### Le pré-vol de P3.3, en six lignes

Ce qui a été relevé AVANT d'écrire, et qui a décidé des ratifications : (1) la commande de compilation de JBIG-KIT par tranche, et les
variables que `build.rs` lit (`TARGET`, `OUT_DIR`, `CARGO_MANIFEST_DIR`, `CC`, `AR`, `MACOSX_DEPLOYMENT_TARGET`), sont en D13 ; (2) le
filtre n'emploie que QUATRE fonctions de JBIG-KIT (`jbg_enc_init`, `jbg_enc_options`, `jbg_enc_out`, `jbg_enc_free`), d'où six blocs
`unsafe` de production et pas plus (liste ci-dessus) ; (3) le rappel `data_out` reçoit un contexte opaque que `coder` possède et
que rien d'autre n'emploie, et le tampon de sortie appartient à ce contexte (Rust), jamais à JBIG-KIT, donc aucune libération
croisée entre les deux allocateurs ; (4) le niveau d'agrégation du différentiel est `m12w_encode_bitmap_from_raster` puis
`m12w_encode_page_chunks`, jamais `job.c` (qui prend des décisions de travail, P3.4) ; (5) les tuiles de tramage viennent de
`src/halftone_tables.c` par `cargo xtask tuiles` (D11) ; (6) ce pré-vol a été RÉDIGÉ après les premiers commits de la tranche : les
relevés avaient été faits, leur trace écrite est venue après, ce qui est un défaut de méthode relevé ici et non corrigé après coup.

### Une seule source pour chaque liste (R7)

Une liste écrite deux fois (le C et le Rust) finit par diverger sans bruit. `cargo xtask verifier` (qui fait partie de
`make portes`) lit donc `src/errors.h`, `src/ppdmin.h`, `src/log.h` et `src/log.c` **comme du texte** et exige que `m12w-core`
dise la même chose : noms, ordre et valeurs de `m12w_err`, texte de chaque `case` de `m12w_strerror` et texte rendu pour une
valeur hors table, six plafonds du lecteur PPD, `M12W_REASON_MAX`, taille du tampon `msg[1024]` du journal ; et, depuis P3.2,
`src/page.h` et `src/raster_in.h` : `M12W_MIN_WIDTH`, `M12W_MAX_WIDTH`, `M12W_MAX_HEIGHT`, `M12W_MAX_BITMAP` (écrit
`((size_t)256u << 20)`, que `c_source.rs` sait lire), `M12W_JBIG_BAND`, `M12W_PAD_Y`, `M12W_RASTER_LINE_MAX`, et chaque ligne de
la table DMPAPER de `src/page.c` (23 triplets largeur, hauteur, code) contre `PAPIERS`. La règle de jeton
des noms d'option (`[A-Za-z0-9_.+-]`) vit dans `m12w_core::ppd::octet_de_nom` et `xtask` l'importe au lieu de la recopier. Chaque
garde a son mutant (un test qui change un texte du C et exige le rouge).

### P3.4 : le travail, le flux et la boucle de pages

Six modules entrent dans `m12w-core` : `pjl`, `travail`, `duplex`, `spool`, `flux` et `traitement`. Aucun n'ouvre un descripteur, ne lit une
horloge ni ne touche un signal : tout ce que `main.c` demande à ce monde-là passe par deux traits (D16), et la boucle de pages se joue
donc sur un `Vec<u8>` comme sur un fichier. Aucun `unsafe`, aucune entrée dans `m12w-sys`.

Carte des dépendances (sens unique, aucun cycle) : `pjl` -> `tampon` ; `travail` -> `pjl`, `ppd`, `options`, `journal`, `tampon` ;
`duplex` -> rien ; `spool` -> `tampon` ; `flux` -> `pjl`, `zjs`, `travail`, `tampon` ; `traitement` -> `flux`, `spool`, `duplex`,
`travail`, `encode`, `bitmap`, `raster`, `page`, `journal`, `tampon`.

| Fichier C | Fonction C | Équivalent Rust | Écart de type |
|---|---|---|---|
| `src/pjl.c` | `m12w_pjl_sanitize_title(const char *, char out[256])` | `pjl::assainir_titre(&[u8]) -> Vec<u8>` | une chaîne C (un NUL la coupe) devient une tranche d'octets lue de même |
| | `m12w_pjl_expand(tmpl, choice, buf)` | `pjl::developper(&[u8], &[u8], &mut Tampon)` | idem ; `buf` est un `Tampon` plafonné |
| | `m12w_pjl_check_settings(s, n)` | `pjl::verifier_reglages(&[u8])` | la longueur fait foi (un NUL au milieu ne cache rien) ; `NULL, 3` (`ARG`) n'existe plus |
| | `m12w_pjl_preamble(buf, title, settings, n)`, `m12w_pjl_epilogue(buf)` | `pjl::preambule`, `pjl::epilogue` | le début du préambule et l'épilogue sont chacun UNE pièce, comme le `put_str` du C (D16) |
| `src/job.c` | `m12w_job_make(title, opts, ppd, &job)` | `travail::creer(titre, options, &Ppd, &mut impl FnMut(&[u8])) -> Result<Travail, Erreur>` | les lignes `WARNING:` et `ERROR:` sont RENDUES à l'appelant (une par appel de la fermeture) au lieu d'être écrites sur stderr ; pas de `m12w_job_free` |
| `src/duplex.c` | `m12w_duplex_plan_len`, `m12w_duplex_plan` | `duplex::longueur_du_plan(usize) -> usize`, `duplex::plan(usize, usize) -> Result<Vec<Etape>, Erreur>` | `Etape::{Page(usize), Pause}` remplace le `size_t` sentinelle `M12W_DUPLEX_PAUSE` |
| `src/spool.c` | `m12w_spool_init/add/get/free` | `spool::Spool::{new, production, ajouter, admettre, page, nombre, octets}` | D17 : `ajouter(Tampon)` prend la page, `add(data, len)` la copiait ; `free` est le `Drop` |
| `src/emit.c` (composition) | `m12w_emit_begin/page/pause/finish`, `m12w_emit_write` | `flux::Flux<S: Sortie>::{debuter, page, pause, terminer, ecrire}` | D16 : le descripteur devient le trait `Sortie` ; `started` et `torn` sont `commence()` et `coupe()` |
| `src/main.c` | `run()`, `despool_duplex()` | `traitement::traiter(source, &Travail, sortie, &mut Crochets) -> Bilan` | D16 : le monde extérieur passe par `Crochets` (sept méthodes vides par défaut) |

Surface publique de la tranche P3.4 :

- `pjl` : `assainir_titre`, `developper`, `verifier_reglages`, `preambule`, `epilogue`, `TITRE_MAX` (255) ; le début du préambule et l'épilogue
  sont deux constantes PRIVÉES d'une seule pièce (`PREAMBULE_TETE`, `EPILOGUE`) ;
- `travail` : `Travail { titre, reglages_pjl, econo, duplex_manuel }`, `creer`, `REGLAGES_PJL_MAX` (4 096) ;
- `duplex` : `Etape`, `longueur_du_plan`, `plan` ;
- `spool` : `Spool` (`new`, `production`, `ajouter`, `admettre`, `page`, `nombre`, `octets`, `est_vide`), `PAGES_MAX` (10 000), `OCTETS_MAX` (256 Mio) ;
- `flux` : `Sortie`, `SortieBornee`, `Flux` (`new`, `commence`, `coupe`, `ecrire`, `debuter`, `page`, `pause`, `terminer`, `abandonner`,
  `sortie`, `into_sortie`), `coupe_du_preambule`, `PREAMBULE_MAX` (16 384) ;
- `traitement` : `Crochets` (sept méthodes, vides par défaut), `Bilan { pages, reussi }`, `traiter`, `traiter_avec`.

Le tableau des crochets, avec pour chacun la ligne de `main.c` qu'il remplace, est dans l'en-tête de `traitement.rs` : arrêt demandé
(`main.c` l.247 et l.332), frontière entre deux pages (l.253 et l.389, définie l.138), ligne de journal (tous les `m12w_log_*`),
écriture déjà expliquée (l.54 à 75 et l.127 à 132), imprimante bloquée (l.49 et l.175), épilogue écrit (l.185), attente de la fin du
travail (l.415 et 416, définie l.195). C'est la liste exacte de ce que P3.5 branche.

**Ce que chaque différentiel compare** (un module = une aide C `build/diff_<module>` qui joue le VRAI C de `src/`, sauf `travail`).

- `pjl` : `TITLE` (titre assaini), `EXPAND` (gabarit et choix, sous un plafond de tampon : le code ET le contenu du tampon APRÈS un
  refus), `CHECK` (réglages), `PREAMBLE` et `EPILOGUE` (sous plafond aussi). Corpus réel : les titres des 309 cas du jeu d'or ; chaque
  gabarit `*cupsPJL` des PPD (du dépôt et de la file HP), avec chacun de ses choix, développé, contrôlé, mis dans un préambule. Le
  contenu du tampon après un refus est dans la sortie : c'est ce qui a vu la pièce scindée (voir D16).
- `job` : le PPD est un paramètre du cas (texte entier) ; la sortie porte le code du lecteur de PPD, le code du travail, le journal
  exact (les lignes `WARNING:` et `ERROR:`), le titre assaini, les réglages PJL, `econo` et le recto-verso manuel. Corpus réel : chaque
  cas du jeu d'or (son titre, ses options) contre chaque PPD du dépôt et celui de la file HP.
- `duplex` : la longueur du plan, puis le plan sous cinq plafonds (juste assez, un de moins, nul, une valeur, plan + 3) avec les
  pointeurs nuls JOUÉS côté C (`ARG` avant tout autre refus). Corpus réel : le nombre de pages de chaque capture gelée de HP, lu dans
  la capture (`START_PAGE` à `END_PAGE`), sans décompresser les 317 rasters.
- `spool` : un SCRIPT d'appels (`ADD`, `GET`) sur des plafonds variés ; après chaque appel le code, la longueur et un hachage de la
  page rendue, `count` et `bytes` ; à la fin tout ce qui est stocké. Le mode « pointeur interdit avec une longueur supérieure au
  plafond » joue l'ordre des refus du C sans fabriquer la page. Corpus réel : les longueurs des pages encodées de HP ajoutées à un
  spool de production.
- `flux` : un SCRIPT de `BEGIN`, `PAGE`, `PAUSE`, `FINISH` joué sur un FICHIER dont la taille est bornée par `RLIMIT_FSIZE` (la façon
  exacte et reproductible de couper une écriture au milieu d'un élément) ; après chaque appel le code, `started`, `torn` et la taille ;
  à la fin tous les octets. Le modèle de fichier borné de `SortieBornee` est celui que ce différentiel prouve. Corpus réel : titre et
  réglages de chaque cas du jeu d'or tels que `travail::creer` les rend sur chaque PPD réel, avec les longueurs de pages de HP, sans
  limite puis avec une limite un octet avant la fin.
- `travail` (D18) : voir §3.

**Mesuré** (tirage complet, graine 1, `cargo xtask differentiel <module> --cas 200000`, profil `dev` avec `opt-level`) :

| Module | Cas du tirage | Corpus réel | Écarts | Durée |
|---|---|---|---|---|
| `pjl` | 200 000 | 661 | 0 | 0,3 s |
| `job` | 200 000 | 951 | 0 | 0,9 s |
| `duplex` | 200 000 | 20 | 0 | 0,6 s |
| `spool` | 200 000 | 634 | 0 | 2,6 s |
| `flux` | 200 000 | 1 854 | 0 | 7,9 s |

Les dix autres modules, au même tirage, sont à 0 écart (`tous`, quinze modules, 132 s au total, code de sortie 0).

**Ce que le différentiel ne voit pas, et qui est gardé autrement.** Sur un fichier plein, le C échoue de lui-même quand on l'appelle
après la coupure : « ne pas rappeler la sortie d'un flux coupé » n'a donc aucun effet sur les octets du modèle `RLIMIT_FSIZE`. Le
mutant qui retire les deux gardes de `Flux` (`ecrire` et `terminer`) laisse le différentiel à zéro écart ; il est vu par un test
d'unité, `flux::tests::un_flux_coupe_ne_rappelle_jamais_la_sortie`, dont la sortie accepte tout après la coupure. De même, un travail
sans page est gardé deux fois (`Flux::terminer` et `traitement::fermer`) : le mutant qui n'en retire qu'une est vu par le différentiel
`flux` (691 écarts) mais pas par `travail`, qui ne voit le défaut que si les deux gardes tombent (voir §3).

**Différences voulues de la tranche** (le détail est dans §5) : écrire dans un flux coupé est refusé sans appeler la sortie ; une page
vide réussit même sur un flux coupé ; `Ok(0)` d'une sortie est une panne (`Io`) ; `Flux::debuter` prend `assemblage: u32` et non la
première `Page` ; les pointeurs nuls n'existent pas ; le plafond du spool compte des longueurs, pas de la mémoire.

### P3.5a : `ustatus`, `states`, `durees` et `printer`, la conversation avec l'imprimante sans descripteur

P3.5 est découpée en deux. Cette moitié (P3.5a) porte ce qui ne touche **aucun descripteur, aucun signal et aucune horloge réelle** : quatre
modules dans `m12w-core`, aucun `unsafe`, rien dans `m12w-sys`. Le transport d'`emit.c`, la partie système de `m12w-sys`, `main`, le binaire
et les 143 tests de bout en bout sont P3.5b (§7).

Les mentions de « P3.5 » dans les sections précédentes (transport, `main`, `m12w-sys`, enveloppe fd du lecteur) désignent désormais P3.5b.

Carte des dépendances (sens unique, aucun cycle) : `ustatus` -> rien ; `states` -> `ustatus` (`EnLigne`) ; `durees` -> rien ; `printer` ->
`ustatus`, `states`, `durees`, `journal`.

| C (`src/`) | Rust (`m12w-core`) | Ce que le type dit en plus |
|---|---|---|
| `m12w_ustatus_parser`, `_event`, `_counters` | `ustatus::{Analyseur, Evenement, Compteurs}` | les évènements sortent par une fermeture donnée à `nourrir` : l'appelant garde ses autres champs, aucun rappel stocké |
| `m12w_state_class`, `m12w_lang`, `m12w_state_for` | `states::{Classe, Langue, consulter}` | `choisir_langue` prend des `Option<&[u8]>` (trois variables d'environnement) et coupe au premier NUL |
| `m12w_durations`, `m12w_duration_id`, `T_TABLE` | `durees::{Duree, Delai, DELAIS, Durees}` | l'unité est dans le type (D21) ; la lecture de l'environnement est PURE |
| `m12w_printer` | `printer::Imprimante<H: Horloge, J: Journal>` | aucun `Rc`, `RefCell` ni `Cell` (D19) |
| `m12w_clock_fn`, `stderr`, `m12w_stop_fn`, `m12w_pump_fn` | traits `Horloge`, `Journal`, `Arret`, `Pompe` ; `Tour::{Octets, Rien, Ferme}` | la pompe REND les octets (D19) |
| `M12W_PROBE_BY_ECHO` | `Preuve::{Echo, Trame}`, `Imprimante::avec_preuve`, `PREUVE_PAR_DEFAUT` | un paramètre, pas une compilation conditionnelle (D20) |
| entiers rendus par `probe`, `wait_*`, `pose`, `pump` | `Sonde`, `Attente`, `FinDeTravail`, `Pose`, `Pompage` | chacun a un `numero()` (ou `code()`) égal à l'entier du C, pour le différentiel seulement |
| `m12w_printer_view`, `_stats`, champs de `m12w_printer` | `Vue`, `Stats`, `Observation` (`Imprimante::observer`) | tout l'état observable d'un coup, aucun champ périmé |

**Ce qui est comparé au C, à l'octet.** Quatre modules à aide C (`tests/diff/diff_ustatus.c`, `diff_states.c`, `diff_printer.c`), dont
`printer` en deux variantes :

- `ustatus` : un flux d'octets déjà DÉCOUPÉ en morceaux (le découpage est dans l'entrée) ; pour chaque morceau, les évènements émis PENDANT ce
  morceau (genre, code, ligne, phase, résultat, pages, jeton) puis les trois compteurs.
- `states` : un code d'état et un `ONLINE`, la langue ; la raison, la classe, le texte, le texte « d'attente » (`known`). Plus `choisir_langue`
  sur trois valeurs d'environnement.
- `printer` : un SCRIPT d'appels (alimenter, tick, canal fermé, poser, retirer, terminer, jeton, sonder, attendre une intervention, attendre
  une frontière, écrire l'épilogue, attendre la fin du travail, dire une panne, dire une écriture expirée) joué dans un **monde simulé** :
  l'horloge n'avance que par la pompe ou par un appel `ADV`, la pompe rejoue un calendrier d'arrivées (rangées APRÈS celles de même date) puis
  une fermeture éventuelle, et laisse passer le temps quand rien ne vient (une liste d'écarts cyclique : exact, plus tôt, plus tard, exact),
  l'arrêt est demandé à une date ou après un nombre d'appels. Après CHAQUE appel : le code rendu, les octets écrits sur `stderr` pendant
  l'appel, et l'ÉTAT observable en entier (heure, tours de pompe, appels d'arrêt, raisons posées, vue affichée, vue différée, plafonds,
  compteurs, jeton, preuves vues, classe et texte d'attente, marque de l'épilogue, verdict, compteurs de l'analyseur, accesseurs). Le monde du
  côté Rust est un `Rc<RefCell<..>>` DANS xtask (un banc) : c'est la pompe qui fait avancer l'heure que l'imprimante lit, donc les trois se
  partagent un état, ce que D19 évite dans le code livré.
- `printer_trame` : le MÊME script et le même `diff_printer.c`, construit une seconde fois avec `-DM12W_PROBE_BY_ECHO=0` (un `printer.o`
  compilé autrement, `printer_trame.o`, qui remplace `printer.o` à l'édition de liens) sous un autre nom de protocole. Le Rust joue `Preuve::Trame`.
  `localiser_aide` refuse une aide qui répond sous un autre nom que celui demandé : une variante ne passe jamais pour l'autre.

Un rapport d'écart de `printer` nomme **l'appel et le champ** qui diffèrent (sortie réelle du mutant « échéance dure de la sonde `>` », cas 3 : « l'appel 1 (PROBE mode 0) diffère : horloge C=45000 Rust=45001 ; tours_de_pompe
C=225 Rust=226 ; appels_d_arret C=226 Rust=227 ; dernier_delai C=200 Rust=1 »), parce que le décalage du premier octet ne dit rien sur une suite d'états.

**Corpus réel** (`rust/xtask/src/differentiel/retour_reel.rs`, partagé par les trois modules : une primitive pour trois lecteurs, pas trois
copies) : les captures de `tests/unit/retour-reel/` (neuf `*.bin`, trois `*-chronologie.jsonl` avec les heures réelles, converties en
millisecondes sans passer par un flottant). `ustatus` : chaque capture d'un bloc, octet par octet, par trois octets, coupée à CHAQUE position,
et chaque chronologie avec son découpage réel (une arrivée = un morceau). `printer` : chaque capture d'un bloc dans le puits, octet par octet
avec du temps qui passe, et dans quatre vies complètes d'un travail (durées du C ou durées courtes, avec ou sans frontière) ; chaque
chronologie à ses HEURES RÉELLES. Un dossier vide ou une ligne `back` sans `hex` ou sans `t` est une faute, jamais un corpus qui se tait.

**Mesuré** (tirage complet, graine 1, `cargo xtask differentiel <module> --cas 200000`, profil `dev` avec `opt-level`) :

| Module | Cas du tirage | Corpus réel | Écarts | Durée |
|---|---|---|---|---|
| `ustatus` | 200 000 | 1 165 | 0 | 1,7 s |
| `states` | 200 000 | 1 356 | 0 | 0,3 s |
| `printer` (écho) | 200 000 | 51 | 0 | 41,4 s |
| `printer_trame` (trame) | 200 000 | 51 | 0 | 121,3 s (machine chargée : load average de plusieurs centaines pendant la mesure) |

La sortie de l'aide `printer` pèse environ 9 Ko par cas (un état complet après chaque appel) : 200 000 cas font 1,8 Go de flux par variante,
raison pour laquelle xtask les lit au fil de l'eau et ne les garde pas.

**Contrôle positif et mutants.** `--controle` rougit sur les quatre modules (4 altérations injectées, 4 écarts vus, chacun au bon cas, au bon
décalage, avec le bon message), et `--reproductibilite --controle` aussi. Onze mutants joués à la main dans `m12w-core` (20 000 cas, graine 1),
tous vus :

| Mutant | Écarts (`ustatus` / `states` / `printer` / `printer_trame`) |
|---|---|
| plafond de lignes `<` au lieu de `<=` (`printer`) | 0 / 0 / 463 / 141 |
| raisons posées `>` au lieu de `>=` | 0 / 0 / 10 / 10 |
| rebond `>` au lieu de `>=` | 0 / 0 / 703 / 691 |
| échéance dure de la sonde `>` au lieu de `>=` | 0 / 0 / 4 118 / 2 483 |
| le dernier verdict gagne au lieu du premier | 0 / 0 / 119 / 86 |
| les échos d'un autre jeton ne sont plus comptés | 0 / 0 / 2 982 / 2 856 |
| fin de travail, limite `>` au lieu de `>=` | 0 / 0 / 4 218 / 4 231 |
| seuil de la seconde de `duree_lisible` à 1001 ms au lieu de 1000 | 0 / 0 / 3 / 4 |
| lignes par trame `>` au lieu de `>=` (`ustatus`) | 32 / 0 / 0 / 0 |
| jeton de 39 octets au lieu de 40 (`ustatus`) | 97 / 0 / 878 / 878 |
| table des codes `<` au lieu de `<=` (`states`) | 0 / 2 840 / 9 316 / 9 097 |

**Ce que le travail de P3.5a a trouvé et qui ne tient pas dans une ligne de tableau.**

- **`rustc` 1.99.1 (la chaîne épinglée par `rust-toolchain.toml`) compile MAL la fonction `pas()` de `printer.rs` dès `opt-level >= 1`.**
  La forme lisible `if reste > PAS_MS { PAS_MS } else { u32::try_from(reste.max(1)).unwrap_or(PAS_MS) }` rendait `reste` au lieu de `PAS_MS` :
  la pompe recevait 5 000 ms au lieu de 200, donc l'arrêt demandé n'était plus vu qu'à 5 s près (treize tests de `printer` rougissaient, dans le
  profil `dev` où `m12w-core` est à `opt-level = 3`). Le même défaut se reproduit hors du dépôt, dans un programme de neuf lignes :

  ```rust
  pub const PAS_MS: u32 = 200;
  #[inline(never)]
  fn pas(reste: u64) -> u32 {
      if reste > u64::from(PAS_MS) { PAS_MS } else { u32::try_from(reste.max(1)).unwrap_or(PAS_MS) }
  }
  fn main() { println!("{}", pas(std::env::args().count() as u64 * 5000)); }
  ```

  `rustc --edition 2024 -C opt-level=0` écrit 200 ; `-C opt-level=1` et `-C opt-level=3` écrivent 5000. Remplacée par
  `u32::try_from(reste.clamp(1, u64::from(PAS_MS))).unwrap_or(PAS_MS)` ; le test permanent `un_tour_d_attente_est_borne` (`pas(0)` = 1 ...
  `pas(u64::MAX)` = 200, valeurs passées par `black_box`) rougit si la forme revient ou si une autre version de la chaîne refait la faute.
  **À auditer par qui reprend** : le différentiel ne couvre que les chemins qu'il joue, et un schéma pareil ailleurs, dans un autre crate, ne
  se verrait qu'en construction optimisée.
- Le modèle de pompe du fuzz C (`fuzz_printer.c`) ne fait passer le temps qu'à `timeout > 0`, alors que l'aide du différentiel et le vrai
  `m12w_emit_pump` font passer un tick à CHAQUE retour oisif. Le monde du différentiel suit la pompe réelle, pas celle du fuzz.
- `Tour` ne peut pas dire « des octets ET le canal est fermé » en un seul appel. Le C non plus dans ses pompes simulées (un appel rend 1, 0 ou
  -1), mais le vrai `m12w_emit_pump` peut lire puis voir la fin : la pompe réelle (P3.5b) devra garder la fermeture pour son appel suivant.
- Il y a neuf `*.bin` et trois chronologies dans `tests/unit/retour-reel/`, pas douze fichiers bruts.

## 3. Méthode du différentiel

`cargo xtask differentiel <erreurs|journal|options|ppd|page|raster|tramage|zjs|jbig|encode|pjl|job|duplex|spool|flux|ustatus|states|printer|printer_trame|tous> [--cas N]
[--graine S] [--controle] [--reproductibilite]`, `cargo xtask differentiel travail [--travaux N] [--duree-max S] [--graine S] [--controle]`
(hors de `tous`, voir plus bas), et
`cargo xtask jeu-d-or [--pas N] [--controle]` pour le différentiel TRIPLE (voir §2, P3.3).

Pour chaque module, trois familles de cas, jouées dans cet ordre :

1. **Le corpus écrit à la main**, dans l'aide C (les `NHAND` premiers cas du tirage) : les cas des tests C (`tests/unit/`), les
   frontières (4094 à 4097 octets de ligne, 47/48 octets de jeton, 255/256 de gabarit, 8/9 options, 16/17 choix, 1 Mio et
   1 Mio + 1), les NUL, les fins de ligne CR/CRLF/LF, les chemins de chargement (absent, dossier, `/dev/null`, `/dev/zero`).
2. **Le tirage à graine fixe**, dans le cadre de `tests/fuzz/fuzz.h` (même `fz_seed_case` : la graine du cas `k` ne dépend que de
   `k` et de la graine ; mêmes mutations `fz_mutate` ; mêmes dictionnaires d'idées) : AUCUNE seconde chaîne de fuzz. Rejouer un
   cas seul : `build/diff_<module> paires 1 <graine> <cas>`, la commande est imprimée dans chaque rapport d'écart.
3. **Le corpus réel**, joué en mode `serie` : les chaînes d'options des 317 fichiers `.cmd` de `tests/golden/` (champ 2 de la
   ligne tabulée), les appels de journal littéraux de `src/*.c` (extraits comme texte par `c_litteraux.rs`), le PPD commité et
   le PPD système de la file HP s'il existe sur la machine (octet par octet en préfixes, puis aux frontières de ligne ; son
   absence est annoncée sur stderr, jamais sautée en silence) ; pour `page` et `raster`, la tête des 317 flux `.ras.gz` du jeu d'or
   (voir §2, P3.2) ; pour `tramage`, `jbig` et `encode`, les lignes, les bitmaps et les pages qu'on en tire, et pour `zjs` les chunks
   des captures de HP (voir §2, P3.3) ; pour `pjl`, `job`, `duplex`, `spool` et `flux`, les titres, les options, les PPD, les nombres de pages et les
longueurs de pages du jeu d'or et des captures de HP (voir §2, P3.4) ; pour `ustatus`, `states` et `printer`, les captures du canal retour de `tests/unit/retour-reel/` et leurs chronologies
(voir §2, P3.5a). Un jeu d'or ou un dossier de captures introuvable est une faute, jamais un saut.

Un écart est décrit (jusqu'à 5 par module) : le cas, la commande pour le rejouer, l'entrée décodée et en hexadécimal, la sortie
du C et celle du Rust décodées, la longueur de chacune et **le décalage du premier octet différent**. Pour `printer` et `printer_trame`, une ligne
`QUOI` dit en plus CE qui diffère (l'appel et le champ), parce que le décalage du premier octet ne dit rien sur une suite d'états (voir §2, P3.5a).

**Aide périmée = échec** (R8). Avant de jouer, xtask compare la date de l'aide C à celle de `src/*.c|h`, `tests/diff/diff.h`,
`tests/diff/diff_<module>.c` (pour `printer_trame` : `diff_printer.c`), `tests/fuzz/fuzz.h`, `tests/unit/hp_ppd.h` et `tests/unit/rasgen.h` : plus ancienne, c'est un échec qui dit de lancer
`make diff-aides`. Un test qui compare au C sans le C n'est jamais un saut silencieux.

### Le contrôle positif (obligatoire)

Un banc qui ne rougit jamais ne prouve rien. `--controle` rejoue chaque module en **altérant exprès la sortie du Rust** : un
octet retourné (au milieu), un octet retiré (le dernier), un octet ajouté (`0x5A`), aux cas `cas/4`, `cas/2` et `3·cas/4` du
tirage, plus une altération sur le corpus réel quand il n'est pas vide. Il exige que le différentiel voie **exactement** ces
écarts : le bon nombre, aux bons cas, au bon décalage (calculé à part par `decalage_attendu`), avec le bon texte de rapport.
Le contrôle est lui-même testé par des mutants (un banc qui ignore la longueur, ou le décalage, est refusé).

À côté du contrôle automatique, des **mutants sémantiques** du Rust ont été joués contre le différentiel réel (voir le rapport
de livraison) : un contrôle 0x1F qui passe, un plafond de message à 1024, un `+` retiré du jeu des noms, l'ordre des options
en `char` non signé, un texte d'erreur modifié. Tous rouges.

Pour `page` et `raster` (P3.2), cinq mutants joués contre le différentiel borné (20 000 cas, graine 1, corpus réel compris) :

| Mutant | Module | Écarts vus |
|---|---|---|
| `LARGEUR_MAX` à 20 001 | `page` | 59 (et `xtask verifier` rouge : le plafond du C ne concorde plus) |
| refus « ligne ≠ largeur » et refus « mode » permutés | `page` | 468 |
| groupe RLE qui déborde la ligne écrêté au lieu d'être refusé | `raster` | 466 |
| boutisme de la signature inversé | `raster` | 14 122 (et `page` : le corpus réel ne se construit plus, la faute est bruyante) |
| saut de page : une ligne de plus (`lignes_restantes + 1`) | `raster` | 2 372 |

Chacun est vu par le module qu'il touche ; l'autre module reste à zéro écart quand le mutant ne le concerne pas. Le
boutisme inversé casse aussi `page`, bruyamment : son corpus réel lit les en-têtes du jeu d'or avec le lecteur Rust, et
l'outil s'arrête à la construction du corpus au lieu de rendre un nombre d'écarts.

### `travail` : le travail entier, contre le vrai binaire C (D18)

`cargo xtask differentiel travail [--travaux N] [--duree-max S] [--graine S] [--controle]`. `travail` n'est PAS dans `tous` : il n'a
pas d'aide C `build/diff_travail`, son oracle est le filtre C lui-même, `build/rastertom12w` (`make diff-aides` le construit), lancé comme
`tests/golden/run-golden.sh` le lance (mêmes arguments, mêmes variables d'environnement, `3</dev/null`, un délai par cas, le processus
tué ET attendu au délai : jamais d'orphelin). Un cas = un travail entier joué par le C et par `travail::creer` + `traitement::traiter`
sur un `Vec<u8>`. Sont comparés : les octets du flux, le succès ou l'échec, et « aucun octet écrit » pour un refus. Le texte exact de
stderr et le code de sortie exact sont P3.5 (`main`).

Quatre familles, dans cet ordre :

1. **Le jeu d'or** (`tests/golden/entrees/`) : les 317 fichiers `.cmd`, soit 309 travaux qui aboutissent (Rust = binaire C = capture de
   HP, octet pour octet, sur le flux COMPLET) et 8 refus voulus (`refus.txt` : code non nul et aucun octet des deux côtés).
2. **Le banc aléatoire** (`tests/diff/banc-travaux.py`, qui réutilise le tirage de `tools/banc-differentiel.py`) : `--travaux N` travaux
   (500 dans la porte). Rust = binaire C ; HP n'est pas sur toutes les machines. Chaque travail est fabriqué à la demande (~1,6 Mo) et
   effacé aussitôt. Avec `--duree-max S`, le nombre de travaux est borné par le TEMPS et le nombre réellement joué est annoncé dans la
   ligne de résultat (`make differentiel`). Un cas se rejoue seul : `tests/diff/banc-travaux.py --graine G --premier I --n 1`, la commande
   est imprimée dans chaque rapport d'écart.
3. **Les recto-verso à nombre IMPAIR de pages** (40) : HP plante sur un nombre impair de pages (`docs/FORMAT-ZJS-M12W.md` §6), donc ce flux
   n'est pas gelé et ne se compare qu'au C. C'est le seul témoin de la page blanche émise en tête.
4. **Les travaux SANS PAGE** (3 : flux vide, signature seule dans les deux boutismes) : le C refuse (« le flux raster ne contient aucune
   page ») et n'écrit aucun octet ; ni le jeu d'or ni le banc n'en contiennent. C'est le seul témoin de bout en bout de « un travail sans
   page n'écrit pas un octet ». Cette famille a été ajoutée pour que le mutant correspondant soit vu (voir plus bas).

`--controle` altère exprès cinq sorties du Rust (jeu d'or, refus compris, et banc) et exige que chacune soit vue au bon cas, au bon décalage,
avec le bon texte. `--reproductibilite` est refusé pour `travail` (un processus par cas, pas d'aide à rejouer) : la reproductibilité vient de
la graine, qui fixe le banc.

### Les mutants sémantiques de P3.4

Onze mutants du Rust (`m12w-core`), numérotés 01 à 11, plus trois variantes (02a et 02b, 10b, 11b) : quatorze passages, chacun joué UNE fois contre le différentiel borné (20 000 cas par module, graine 1, corpus réel
compris ; `travail` : jeu d'or, 60 travaux du banc, 40 impairs ; la quatrième famille seulement pour 10b, 11 et 11b, qui ont été joués
après son ajout), le fichier remis par `git checkout` après chaque passage. Écarts vus :

| Mutant | Fichier | `pjl` | `job` | `duplex` | `spool` | `flux` | `travail` (or / banc / impairs / sans page) |
|---|---|---|---|---|---|---|---|
| 01 chunk `PAUSE` oublié | `flux.rs` | 0 | 0 | 0 | 0 | 5 901 | 19 / 17 / 40 |
| 02a page blanche numérotée N au lieu de N+1 | `duplex.rs` | 0 | 0 | 4 166 | 0 | 0 | 0 / 0 / 40 |
| 02b page blanche émise en dernier | `duplex.rs` | 0 | 0 | 4 166 | 0 | 0 | 0 / 0 / 40 |
| 03 paires dans l'ordre croissant | `duplex.rs` | 0 | 0 | 7 934 | 0 | 0 | 8 / 7 / 32 |
| 04 titre coupé au milieu d'un caractère UTF-8 | `pjl.rs` | 54 | 0 | 0 | 0 | 0 | 0 / 0 / 0 |
| 05 `%?` sensible à la casse | `pjl.rs` | 71 | 0 | 0 | 0 | 0 | 0 / 0 / 0 |
| 06 `verifier_reglages` accepte `@PJL EOJ` | `pjl.rs` | 3 | 0 | 0 | 0 | 0 | 0 / 0 / 0 |
| 07 plafond du spool décalé d'une unité | `spool.rs` | 0 | 0 | 0 | 3 637 | 0 | 0 / 0 / 0 |
| 08 `RANGE` rendu après le stockage | `spool.rs` | 0 | 0 | 0 | 14 515 | 0 | 0 / 0 / 0 |
| 09 `started` non levé sur une écriture partielle | `flux.rs` | 0 | 0 | 0 | 0 | 3 412 | 0 / 0 / 0 |
| 10 épilogue écrit sur un flux coupé (garde de `terminer` seule) | `flux.rs` | 0 | 0 | 0 | 0 | 0 | 0 / 0 / 0 |
| 10b les DEUX gardes du flux coupé retirées (`ecrire` et `terminer`) | `flux.rs` | 0 | 0 | 0 | 0 | 0 | 0 / 0 / 0 / 0 |
| 11 travail sans page qui écrit un octet (`Flux::terminer` seul) | `flux.rs` | 0 | 0 | 0 | 0 | 691 | 0 / 0 / 0 / 0 |
| 11b les DEUX gardes du travail sans page retirées (`Flux::terminer` et `traitement::fermer`) | `flux.rs`, `traitement.rs` | 0 | 0 | 0 | 0 | 691 | 8 / 0 / 0 / 3 |

Trois lignes demandent une lecture. **10 et 10b survivent au différentiel, et c'est attendu** : dans le modèle d'un fichier plein, une
écriture après la coupure échoue d'elle-même, il n'y a donc pas d'octet de plus à voir (une garde redondante, une seule retirée = un
mutant équivalent ; les deux retirées = un défaut invisible par les octets). Le test d'unité `flux::tests::un_flux_coupe_ne_rappelle_jamais_la_sortie`
(une sortie qui accepte tout après la coupure) rougit pour 10b, et lui seul. **11 n'est pas vu par `travail`** : `traitement::fermer` a sa
propre garde (« rien n'est parti, rien à clore »), comme `main.c`, donc `Flux::terminer` n'est jamais appelé sur un flux non commencé ; le
mutant 11b retire les deux, et là les trois travaux sans page rougissent (3 sur 3) avec les 8 refus du jeu d'or. Six tests d'unité
rougissent pour 11b, un pour 11.

### Dans la porte, et hors de la porte

- `make portes` (branche Rust) joue le différentiel **borné** des DIX-NEUF modules à aide C (`jbig` compris, `travail` à part) : `DIFF_BORNE_N` = 20 000 cas par module, graine 1,
  plus le contrôle positif, plus le différentiel TRIPLE du jeu d'or (`xtask jeu-d-or`, 309 cas, et son contrôle positif), plus
  `xtask plancher` (D7, objets C compris, D13), plus `xtask verifier` (R7, D10, D11, D14). Les aides C sont construites avant
  (`make diff-aides`, prérequis).
- La porte joue aussi `--reproductibilite` sur `DIFF_REPRO_PORTE`, dix-huit modules (quatorze avant P3.5a) : `erreurs journal options ppd page raster tramage zjs
  encode pjl job duplex spool flux ustatus states printer printer_trame` (20 000 cas), puis `--reproductibilite --controle` sur les mêmes (1 000 cas : un octet de l'entrée de
  la seconde passe retourné, le contrôle doit rougir). `jbig` n'y est pas : son corpus à la main seul coûte ~15 s, joué deux fois ; il ne le
  subit que dans `make differentiel`.
- La porte joue `travail` : `--travaux $(DIFF_TRAVAUX)` (500) puis `travail --controle`.
- `make differentiel` joue le tirage **complet** : `DIFF_N` = 200 000 cas par module (au moins), graine 1, puis le triple. Hors de
  la porte pour la durée ; à rejouer avant toute livraison qui touche un des dix-neuf modules (et `travail`, borné par le TEMPS : voir plus bas). Pour `jbig` et `encode` le temps domine
  (un codage JBIG1 par cas) mais le tirage COMPLET est joué : 200 000 cas du tirage + le corpus réel, mesuré en profil `dev` avec
  `opt-level` (voir plus bas) : `tramage` (+ 841) 1,3 s, `zjs` (+ 1 575) 1,2 s, `encode` (+ 213) 48,9 s, `jbig` (+ 309) 101,7 s, tous
  à 0 écart. Puis la reproductibilité sur les dix-huit modules de `DIFF_REPRO_PORTE` (`jbig` n'y est pas), et `travail` borné par le TEMPS (`--travaux 1000000 --duree-max
  $(DIFF_TRAVAIL_DUREE)`, 1 800 s par défaut) : le nombre de travaux réellement joués est annoncé dans la ligne de résultat, pas supposé.
  Mesuré pour P3.4 : `--duree-max 900` (le Makefile en met 1 800 ; 900 pour cette mesure) : 16 932 travaux du banc joués sur les 1 000 000 demandés (indices 0 à 16 931, 1 176 Mo de flux, dont 2 445 en recto-verso manuel), 0 écart, arrêt à la limite à 900,0 s ; le jeu d'or (317 travaux, 10,6 s), les 40 recto-verso impairs (8,9 s) et les 3 travaux sans page (0,0 s) s'y ajoutent, 920 s au total. Aucun processus orphelin après la passe.

- **Durée de `make portes-rust`.** À la fin de P3.2 : 14 à 27 s (mesures de la mission précédente). Avec P3.3 : 126,1 s et 131,8 s (deux
  passes de suite, vertes, compilation des nouveaux crates comprise). Ce que les nouveaux pas pèsent, mesuré dans la seconde passe :
  tirage borné de 20 000 cas, `jbig` 24,1 s, `encode` 11,0 s, `tramage` 1,6 s, `zjs` 0,5 s ; contrôles positifs, `jbig` 26,7 s,
  `encode` 14,7 s, `tramage` 3,3 s, `zjs` 0,3 s ; triple du jeu d'or 11,8 s et son contrôle 0,1 s ; soit 94 s. `jbig` domine parce qu'il
  code une page JBIG1 par cas, et son contrôle positif dure autant que son tirage borné. Réduire `DIFF_BORNE_N` pour ces deux modules
  seulement raccourcirait la porte ; ce n'est pas fait, parce qu'un tirage plus court voit moins de motifs, et ce choix revient à qui
  juge la durée trop longue.

- **Durée de `make portes-rust`, P3.4.** Deux passes de suite, vertes : 574 s et 783 s (`nice -n 10`, sur une machine chargée : load average de 50 à 64 pendant les mesures, d'où des pas hérités de P3.3 qui coûtent 2,6 à 8 fois leur temps d'alors : `jbig`, tirage borné, 63,9 s puis 197,4 s contre 24,1 s). Le coût PROPRE de P3.4, mesuré dans chaque passe : les modules à aide C (tirage borné, contrôle positif, reproductibilité et son contrôle) `pjl` 0,3 et 0,5 s, `job` 1,3 et 3,5 s, `duplex` 1,0 et 1,7 s, `spool` 26,5 et 28,6 s, `flux` 8,9 et 10,8 s, soit 38,0 et 45,1 s ; `travail` (jeu d'or 25,2 et 39,2 s, 500 travaux du banc 81,9 et 70,4 s, 40 impairs 35,7 et 14,5 s, 3 sans page 0,1 s, contrôle 2,3 et 2,0 s) 145,2 et 126,2 s ; soit 183 s et 171 s. `travail` domine parce qu'il lance un vrai processus par travail (un travail pèse ~1,6 Mo à décompresser, jouer et comparer) ; `DIFF_TRAVAUX` (500) est le bouton pour le raccourcir. Ce n'est pas fait : un banc plus court voit moins de motifs, et ce choix revient à qui juge la durée trop longue.

- **Durée de `make portes-rust`, P3.5a.** Deux passes de suite, vertes : 615,5 s (machine chargée, comme pour P3.4) et 370,2 s. Le coût PROPRE de
  P3.5a est faible, parce que le Rust des quatre modules est rapide et que `printer` ne lance aucun processus : tirage borné de 20 000 cas,
  contrôle positif, reproductibilité et son contrôle, mesurés dans chaque passe (première passe, puis seconde) : `ustatus` 0,1 + 0,1 + 0,4 + 0,0 s
  et 0,1 + 0,1 + 0,1 + 0,0 s ; `states` 0,1 + 0,1 + 0,1 + 0,0 s dans les deux ; `printer` 0,9 + 2,3 + 2,6 + 0,0 s et 1,4 + 0,4 + 0,5 + 0,0 s ;
  `printer_trame` 0,9 + 0,7 + 2,0 + 0,0 s et 1,0 + 0,7 + 0,3 + 0,0 s ; soit **10,3 s et 4,9 s** (de 1 à 3 % de la porte). Les 80 tests de
  `m12w-core` et les 32 de `xtask` ajoutés (196 -> 276 et 184 -> 216) pèsent moins de 0,1 s et 1,1 s. La construction des trois aides C
  (`diff_ustatus`, `diff_states`, `diff_printer`, ce dernier compilé deux fois) se fait dans `make diff-aides`, avant la porte. Le gros de la
  porte reste `jbig` (96,5 s dans la seconde passe) et `travail` (40 s).
- **Durée de `make differentiel`, P3.5a.** Le tirage complet des quatre modules, graine 1 : `ustatus` 200 000 cas 1,7 s, `states` 0,3 s,
  `printer` 41,4 s, `printer_trame` 121,3 s (machine chargée), tous à 0 écart. Le flux de l'aide `printer` pèse ~9 Ko par cas (un état
  complet après chaque appel), soit 1,8 Go par variante : c'est ce qui coûte, pas le Rust ; xtask le lit au fil de l'eau (tampon de 1 Mio) et ne
  le garde pas.

Mesure à connaître : en profil `dev`, le Rust du différentiel est 12 fois plus lent qu'optimisé (113 s contre moins de 10 s pour
20 000 cas de PPD). `rust/Cargo.toml` fixe donc `opt-level` pour `m12w-core` et `xtask` en `dev` ; le reste du dépôt garde le profil
ordinaire.

### P3.6 : la preuve à grande échelle (500 000 cas par famille, travaux hostiles, triple, tranche x86_64, performance)

P3.6 ne change AUCUN octet de production : il mesure le Rust livré avec les outils de P3.2 à P3.5 (le même `fuzz.h`, les mêmes aides C) et ajoute ce qui
manquait pour que « le Rust est équivalent au C » soit un chiffre et non une intention. Tout se joue sous la garde de D26 ; les chiffres ci-dessous sont
ceux des rapports de `build/campagne/` (D27), pris sur le commit `e2e5d95` pour les sources du banc (les commits suivants ne touchent que le `Makefile`,
les tests de l'outillage, `xtask perf` et un test d'intégration de `m12w-sys`), sur un Apple M4 de 10 coeurs et 24 Go sous macOS 27.2.

**INVENTAIRE B : ce qui existait à `71b0bec`, ce que P3.6 ajoute, ce qui a été comparé.**

À `71b0bec`, `make differentiel` jouait déjà `tous --cas 200000` (les dix-neuf modules à aide C) et `tous --reproductibilite`, puis `travail`, mais ne
disait pas combien de cas avaient été CONFRONTÉS (une boucle qui rend plus tôt passait pour verte), ne jouait aucun travail ENTIER hostile sur les deux
binaires, ne reprenait pas après une coupure et n'était pas sous garde. Chaque ligne ci-dessous ajoute la même chose (500 000 cas, compte D27, rapport
reprenable, garde) ; la colonne « ajouté » ne répète que ce qui est propre à la famille.

| Famille | Existant à `71b0bec` | Ajouté | Comparés : tirage / reproductibilité | Durée s : tirage / repro. | Pic Mo (plafond 3 072) |
|---|---|---|---|---|---|
| `erreurs` | tirage 200 000 + repro. | le compte, 500 000 | 500 000 / 500 000 | 0,2 / 0,1 | 0 |
| `journal` | idem | idem | 500 039 / 500 000 | 0,9 / 0,8 | 14 |
| `options` | idem | idem | 500 122 / 500 000 | 2,3 / 2,4 | 17 |
| `ppd` | idem | idem | 519 029 / 500 000 | 2,1 / 1,4 | 396 |
| `page` | idem | idem | 500 213 / 500 000 | 0,8 / 0,1 | 3 |
| `raster` | idem | idem | 500 634 / 500 000 | 12,7 / 14,7 | 107 |
| `tramage` | idem | idem | 500 841 / 500 000 | 2,2 / 1,0 | 465 |
| `encode` | idem | idem | 500 213 / 500 000 | 91,1 / 82,4 | 385 |
| `jbig` | tirage 200 000 ; la repro. n'était pas dans la porte | le compte, 500 000, et la reproductibilité | 500 309 / 500 000 | 120,0 / 100,4 | 807 |
| `zjs` | tirage 200 000 + repro. | le compte, 500 000 | 501 575 / 500 000 | 2,6 / 2,7 | 43 |
| `pjl` | idem | idem | 500 661 / 500 000 | 0,7 / 0,6 | 20 |
| `job` | idem | idem | 500 951 / 500 000 | 2,1 / 2,0 | 41 |
| `duplex` | idem | idem | 500 020 / 500 000 | 1,4 / 1,5 | 23 |
| `spool` | idem | idem | 500 634 / 500 000 | 3,5 / 2,3 | **1 428** |
| `flux` | idem | idem | 501 854 / 500 000 | 19,1 / 23,6 | 18 |
| `ustatus` | idem | idem | 501 165 / 500 000 | 1,2 / 1,0 | 16 |
| `states` | idem | idem | 501 356 / 500 000 | 0,3 / 0,1 | 10 |
| `printer` | idem | idem | 500 051 / 500 000 | 6,2 / 6,1 | 16 |
| `printer_trame` | idem | idem | 500 051 / 500 000 | 5,2 / 5,0 | 16 |
| `hostiles` (NOUVEAU) | rien | des TRAVAUX ENTIERS hostiles sur le C ET le Rust livré (voir plus bas) | 500 000 / 2 000 (cadre `REPRO_MAX`) | 3 325,5 / 51,0 | 67 (plafond 1 024) |
| `travail`, jeu d'or | 317 travaux, `xtask differentiel travail` | le garde et le compte | 317 (309 gelés contre HP, 8 refus voulus, dont 19 recto-verso manuel) | 24,9 | (dans le pic du banc) |
| `jeu-d-or` (triple C = Rust = HP) | 309 cas, 377 pages | le garde | 309 sur 309 (+ 8 refus voulus sautés) | 16,0 | 1 678 |
| `travail`, banc | borné par le temps (1 800 s) | le compte | 29 508 travaux sur 1 000 000 demandés (1 992 Mo de flux, 4 202 en recto-verso manuel) | 1 800,4 (arrêt à la limite) | 1 573 |
| `travail`, impairs / sans page | 40 / 3 | le garde | 40 / 3 | 11,8 / 0,1 | (dans le pic du banc) |

Total : **10 029 718** cas comparés au tirage et **9 502 000** à la reproductibilité, **zéro** écart, **zéro** panique du Rust, **zéro** incident, **zéro**
orphelin tué. Aucune famille n'a moins de 500 000 cas comparés (`xtask campagne bilan --minimum 500000` : verdict conforme). Deux limites à lire telles
quelles : la reproductibilité des travaux ENTIERS hostiles porte sur 2 000 travaux (`REPRO_MAX` : chacun coûte deux lancements de deux binaires, deux passes ;
`DIFF_HOSTILES_REPRO_N` doit lui être égal, un test le vérifie), pas sur 500 000 ; et le banc de `travail` est borné par le temps, pas par le nombre : le
nombre de travaux réellement joués (29 508) est celui du rapport, jamais celui qu'on aurait voulu.

**Les travaux hostiles.** `cargo xtask differentiel hostiles` fabrique le travail `k` à partir des enregistrements `k` des aides `diff_raster paires` (le flux :
bases brutes, RLE, PWG, balayages de coupures, tirage muté) et `diff_job paires` (titre et options), avec le vrai PPD de la file HP ; il le rejoue seul avec
la commande que le rapport imprime. Il lance le filtre C et le filtre Rust comme `cupsd` le fait (mêmes arguments, flux sur stdin, `3</dev/null`) et
confronte trois canaux : les octets de stdout, les LIGNES de stderr dans l'ordre et le code de sortie. Un travail que les deux binaires refusent est
COMPARÉ (son stderr et son code se confrontent) : sur les 500 000, 360 557 ont été refusés par les deux et 139 443 acceptés par les deux (28 %, 153 Mo de flux
du C). Le message du commit `e2e5d95` dit « 3 % acceptés » : c'était la mesure d'un échantillon de 5 000 travaux ; la bonne valeur est celle-ci. Le contrôle
positif altère trois fois le Rust (un octet sur stdout, un sur stderr, le code) et le banc doit rougir exactement trois fois en nommant le bon canal. Le
banc de ce côté est borné par le matériel : ~150 travaux par seconde à deux ouvriers.

**La garde, mesurée.** Plafonds et pic réel de chaque famille de lancements (le pic est celui que le garde a relevé : somme des mémoires RÉSIDENTES de l'arbre, la seule lecture
qu'il avait quand ces lancements ont eu lieu ; la lecture d'empreinte est venue après, voir D26) :

| Lancement | Plafond Mo | Délai s | Pic réel Mo | Rapport |
|---|---|---|---|---|
| un module du tirage (19) : le plus lourd, `spool` | 3 072 | 3 600 | 1 428 | 2,15 |
| jeu d'or (`xtask jeu-d-or`, le triple, 17,2 s) | 3 072 | 14 400 | 1 678 | 1,83 |
| `travail` (jeu d'or, banc borné par le temps, impairs, sans page : 1 837,8 s) | 3 072 | 14 400 | 1 573 | 1,95 |
| travaux hostiles | 1 024 | 14 400 | 67 | 15 |
| tests de l'outillage Python (`tests/diff`, 41 tests depuis le correctif de D26, 36 avant) | 1 024 | 900 | 135 | 7,6 |
| triple HP = C = Rust, passe C / passe Rust | 1 024 | 3 600 | 390 / 365 | 2,6 / 2,8 |
| témoin du triple (un octet retourné) | 1 024 | 3 600 | 123 | 8,3 |
| tranche x86_64 : `cargo test --target`, build | 2 048 | 1 800 | 198, 214 | 10, 9,6 |
| jeu d'or par tranche sous Rosetta (arm64 / x86_64) | 2 048 | 1 800 | 14 / 16 | 146 / 128 |
| `make portes-rust` entière (e2e5d95, RSS) | 3 072 | 3 600 | 1 442 | 2,1 |
| `make portes-rust` entière, deux passes vertes de suite (2df60c0, avec l'empreinte : 700 tests en dev ET en release, 41 tests Python) | 3 072 | 3 600 | 1 695 et 1 702 (dont résident 1 437 et 1 489) ; 224,0 s et 346,7 s | 1,81 et 1,80 |
| mesure de performance (`make perf`, 2 174,6 s) | 3 072 | 5 400 | 1 561 (c'est `genras` qui fabrique l'entrée de 50 pages, 1,6 Go d'empreinte mesurés seul ; les filtres pèsent 90 Mo) | 1,97 |

Aucune garde n'a tué quoi que ce soit pendant la mission. Le voisin survit : `tests/diff/test_garde_memoire.py` fait grossir un faux processus (qui porte
son propre plafond dur) dans un groupe, un voisin hors du groupe et un voisin du même parent, et exige que le gourmand soit tué avant deux fois son plafond
pendant que les deux voisins finissent ; `make garde-temoin` rejoue la même chose sous le garde exact des cibles lourdes (code 97 attendu et obtenu).

**Le triple HP = C = Rust.** `make triple` joue `tools/banc-differentiel.py`, SANS le modifier, deux fois sur la MÊME graine : une fois avec le C
(`M12W_BUILD=build`) et une fois avec le Rust (`M12W_BUILD=build/rust`) ; le banc fait tourner le VRAI filtre x86_64 de HP sous Rosetta et confronte ses
octets à ceux du filtre natif. `tests/diff/triple_bilan.py` exige que les deux rapports portent la même graine et les mêmes cas, aucun écart des deux
côtés, au moins 600 cas. Résultat : **600 cas, graine 1, 0 écart des deux côtés**, 46,6 Mo de flux comparés dont 60 cas de plus de 64 Kio (plusieurs blocs
JBIG). `make triple-temoin` (le contrôle positif, `tests/diff/octet-retourne.sh` : un octet du Rust retourné, 40 cas) : **40 sur 40 vus comme ECART**, au
premier octet différent 120 (celui qu'on a retourné). Ce que la transitivité prouve : sur ces 600 cas Rust = HP à l'octet près, donc Rust = C.

**La tranche x86_64 et le binaire universel.** `make build-rust-x86` construit `rastertom12w` pour `x86_64-apple-darwin` (cible déjà installée ; aucun
`rustup target add`), `make test-rust-x86` rejoue le `cargo test` du workspace sous Rosetta (698 tests verts) et `make universel` assemble par `lipo` un
binaire à deux tranches, signé AD HOC (`codesign -s -`, aucune identité), vérifié par `tests/diff/verifier_universel.py`. Mesuré :

- `lipo -info` : `x86_64 arm64` (tranches de 572 416 et 577 472 octets) ;
- `otool -arch T -L` : `/usr/lib/libSystem.B.dylib` SEULE, aux deux tranches ;
- `LC_BUILD_VERSION` : macOS (plateforme 1), `minos 27.0`, `sdk 27.2`, aux deux tranches (le plancher de D7) ;
- `codesign --verify --strict` : code 0, `Signature=adhoc`, aucune autorité ni équipe ;
- le jeu d'or `tests/golden/run-golden.sh` sur chaque tranche (installées comme `rastertom12w-arm64` et `rastertom12w-x86_64`, qui appellent le binaire
  universel sous `arch -arm64` / `arch -x86_64`) : **309 identiques et 8 refus voulus, 0 écart, sur CHAQUE tranche** (69,3 s et 81,8 s).

Ce que cela prouve : le code x86_64 donne les mêmes octets que le code arm64 et que les captures de HP sur les 317 cas, et il se lie à `libSystem` seulement.
Ce que cela NE prouve PAS : un Intel réel (la tranche est jouée sous Rosetta 2, qui traduit : « testé sous Rosetta, pas sur Intel réel », R14), la signature
Developer ID ni la notarisation (PR-C, étape du mainteneur), ni des durées (la traduction les change : T10 se mesure sur la tranche native).

**Les 143 tests de bout en bout, sur le C puis sur le Rust livré.** `make e2e` (le C, `M12W_BUILD=build`) puis `make e2e-rust` (le Rust release,
`M12W_BUILD=build/rust`), chacun sous la garde `GARDE_MO_E2E` (2 048 Mo) : **143 tests, 0 échec, 0 saut** des deux côtés, et les comptes par fichier sont ceux
de l'énoncé : `test_main` 22, `test_states` 27, `test_wait` 58, `test_robust` 17, `test_duplex` 19. Le C : 207,1 s, pic 112 Mo ; le Rust : 201,7 s, pic 114 Mo.
Aucun test de `tests/e2e/` n'a été modifié, aucun n'a eu besoin de l'être pour passer sur le Rust.

Le test chronométré `test_wait.Epilogue.test_a_reading_backend_lets_the_epilogue_through` (il attend 0,25 s puis libère le backend, avant l'échéance de 0,6 s de
l'épilogue) a été rejoué seul, sous garde. Le premier lot, lancé dans la minute qui suivait la fin de `make e2e-rust`, a ÉCHOUÉ 7 fois sur 10 (les 5 rejeux du
C, 2 des 5 du Rust) ; je n'ai pas gardé le message d'échec (ma commande ne retenait que la ligne `FAIL`), et je n'ai pas pu le reproduire : les 48 rejeux
suivants ont tous passé (31 sur le C, 17 sur le Rust), dont le lot de 5 + 5 demandé, 4 rejeux sous une charge artificielle de 14 boucles et 24 rejeux de
plus avec la sortie gardée. Cause NON établie. L'hypothèse la plus simple (non prouvée) est une fenêtre de temps dépassée par une machine saturée (la charge a
atteint 36 ce jour-là, sur 10 coeurs, par d'autres sessions) ; ce qui est sûr, c'est que l'échec est apparu sur le C, qui n'a pas changé, autant que sur le
Rust : ce n'est pas un défaut du portage. À rejouer sur une machine calme avant de s'y fier.

**T10 : la performance, mesurée contre le C (D28).** `make perf` (garde 3 072 Mo, 5 400 s) joue six cas fabriqués ou gelés sur les deux binaires release entrelacés ;
la table brute, la méthode, la charge de la machine à chaque cas et l'historique des six passes sont dans `docs/PERFORMANCE.md`. **Sur la dernière passe (11/11/2026,
export figé de `a6f8aa2`, Apple M4, macOS 27.2, charge de 4,2 à 6,4), tous les seuils sont tenus** : le rapport Rust / C en durée chaude va de 0,89 à 0,99 sur les six cas
(une page blanche 16 ms, du texte 35 ms, une page de bruit 544 ms, un dégradé 363 ms, un travail de trois pages 580 ms, un recto-verso de cinquante pages 11,1 s contre
11,6 s pour le C, soit 0,96) et la mémoire en pic résident va de 0,73 à 1,06 du C (92 Mo de pic pour le spool de cinquante pages, seuil 256 Mo). **Réserves, dites telles
quelles** : la table garde son bandeau « MACHINE NON CALME » (la charge est passée de 4,6 à 6,4 pendant le dernier cas, seuil 5), et la mesure porte sur `a6f8aa2`, pas sur le
dernier commit. Le dépassement de la passe précédente (`2e14633`, charge de 5,4 à 17,7) sur ce même cas, 1,21 x le C (21,0 s contre 17,4 s), **ne s'est pas reproduit** ; la
queue de la distribution était alors cinq fois plus longue (p95 du Rust de 65 s contre 12 s). Cela rend le bruit de la machine plausible, cela ne le prouve pas, et le 1,21 n'a pas été expliqué :
aucun profil n'a été pris (la bibliothèque JBIG-KIT est la même, en C, dans les deux binaires ; où serait l'écart, s'il revenait, je ne l'ai pas mesuré).

## 4. Ratifications

### D5 : la surface système, déclarée à la main, sans crate

**Relevé de la surface réelle.** `nm -u build/rastertom12w` rend 46 symboles non définis. Triés par ce que le Rust en fait (19 + 12 + 6 + 3 + 6 = 46) :

| Famille | Symboles | Dans le Rust |
|---|---|---|
| libc de base (mémoire, chaînes) : 19 | `malloc calloc realloc free memcpy memmove memcmp memchr bzero strlen strnlen strcmp strncmp strcasecmp strncasecmp strchr strrchr snprintf vsnprintf` | la bibliothèque standard (`Vec`, tranches, `format!`) |
| fichiers, environnement, `errno` : 12 | `fopen fread fwrite fclose ferror fprintf getenv getpid open close __error __stderrp` | `std::fs`, `std::io`, `std::env`, `std::process::id`, `io::Error::last_os_error` |
| artefacts du compilateur : 6 | `__assert_rtn __chkstk_darwin __memcpy_chk __stack_chk_fail __stack_chk_guard abort` | disparaissent (pas de C) ou sont ceux du runtime Rust |
| libcups : 3 | `cupsParseOptions cupsGetOption cupsFreeOptions` | réécrits en Rust (D6) |
| **appels système sans équivalent sûr dans `std`** : 6 | `read write poll fcntl sigaction clock_gettime` | **déclarés à la main dans `m12w-sys`** |
| JBIG-KIT (hors des 46 : lié statiquement dans le binaire C) | `jbg_enc_init`, `jbg_enc_options`, `jbg_enc_out`, `jbg_enc_free` | **déclarés à la main dans `m12w-sys`** (P3.3, D12 à D14) ; le C de JBIG-KIT est compilé par `build.rs` (D13) |

Raisons pour lesquelles ces six appels restent : `poll` (attendre le canal retour ET l'écriture avec une échéance) et `fcntl`
(`F_GETFL` / `F_GETFD` sur les descripteurs 3 et de sortie) n'ont aucun équivalent dans `std` ; `sigaction` pose `SIGPIPE` à
ignoré et un gestionnaire `SIGTERM` **sans `SA_RESTART`** (c'est ce qui fait rendre la main à `poll` et `write`) ; `read` et
`write` portent sur des numéros de descripteur hérités de cupsd (0, 1, 3) ; `clock_gettime(CLOCK_MONOTONIC)` est l'horloge que le
C emploie, et `Instant` n'est pas garanti l'être.

**Décision : liste C.** Six fonctions (au plus 20) et exactement trois structures (`pollfd`, `sigaction`, `timespec`) : zéro
crate. `Cargo.lock` ne contient que nos trois paquets (`cargo tree` : aucune ligne tierce). P3.3 y ajoute QUATRE fonctions de JBIG-KIT
(plus le stockage d'une structure dont le Rust ne connaît pas un champ) sans changer la décision : elles se déclarent de la même façon,
et leur disposition se mesure de la même façon.

**Disposition des structures, mesurée et non supposée.** `tests/diff/probe_sys.c` imprime `sizeof`, `alignof` et `offsetof` des
trois structures, la taille et l'alignement de `struct jbg_enc_state` (JBIG-KIT, 192 octets, alignement 8 : le Rust n'en déclare aucun
champ, seulement un stockage de cette taille, D12) et la valeur des 22 constantes que `src/` et le codeur emploient (16 de la libc et 6
drapeaux de `jbig.h`), compilé pour chaque tranche (`-arch arm64`, `-arch x86_64`) ;
`rust/m12w-sys/tests/disposition.rs` les compare à `size_of`, `align_of` et `offset_of!` de nos déclarations et échoue au moindre
écart. Résultat identique sur les deux tranches : `pollfd` 8 octets (align 4 ; `fd` 0, `events` 4, `revents` 6), `timespec` 16
(align 8 ; 0 et 8), `sigaction` 16 (align 8 ; `sa_handler` 0, `sa_mask` 8, `sa_flags` 12). Le test a son mutant (un écart simulé
est vu).

**Alternative écartée : liste B (la crate `libc`).** Elle déclarerait tout, sans rien à mesurer. **Critère** : la surface
réelle tient en six fonctions et trois structures, et `docs/dev/PREVOL-RUST.md` a mesuré le coût de `libc` : 133 106 lignes à
auditer pour en employer une poignée, et un `libiconv` de plus dans `otool -L` (le critère « libSystem seule » de R14 tombe
dès qu'on lie `libc`). Le dépôt est destiné à être publié et audité ; six fonctions, trois structures et seize constantes relues une fois valent mieux que 133 000
lignes que personne ne relira. Écartée aussi : la liste A (`libc` + `cc` + autres), plus lourde encore et sans objet ici.

**JBIG et `build.rs`.** Aucun `build.rs` n'était nécessaire jusqu'à P3.2 : du Rust pur, aucun objet C lié à un binaire Rust. Le
`build.rs` écrit à la main, sans `cc` (35 lignes mesurées dans `docs/dev/PREVOL-RUST.md`), est entré avec P3.3, quand l'appel à JBIG-KIT
est devenu nécessaire : voir D13.

### D6 : `cupsParseOptions` réécrit en Rust, la vraie libcups comme oracle

**Décision.** `cupsParseOptions`, `cupsGetOption` et `cupsFreeOptions` sont réécrits (`m12w_core::options`) ; libcups sort du
filtre Rust (le binaire C en liait 3 fonctions). L'oracle est la **vraie libcups du système**, jouée par
`tests/diff/diff_options.c` et **jamais liée au filtre Rust** : le différentiel compare, octet pour octet, la liste ordonnée
`(nom, valeur)` rendue par `cupsParseOptions` et la valeur de chaque option consultée par `cupsGetOption`.

**Ce que le différentiel a tranché** (et que le code reproduit à l'octet) :

- la grammaire : `{…}` autour de toute la chaîne retiré, nom arrêté par blanc/`=`, nom vide = fin de l'analyse, `no<nom>` =
  `<nom>=false`, trois formes de segment de valeur (`,`, texte cité, collection `{…}`), `\` retiré devant l'octet suivant ;
- le tableau est trié sans égard à la casse **avec des `char` SIGNÉS** (l'ABI Apple) : les octets 0x80 et plus rangent AVANT
  les ASCII. Le mutant « non signé » donne 2 423 écarts sur 20 000 cas : l'ordre est bien mesuré, pas supposé ;
- une option répétée garde son premier nom et prend la dernière valeur ; `cupsPrintQuality` et `print-quality` s'excluent ;
- une chaîne C s'arrête au NUL.

**Alternative écartée : lier libcups dans le binaire Rust (FFI vers `cupsParseOptions`).** Critère : c'est la dernière
dépendance dynamique non système du filtre, elle impose `unsafe` pour trois appels de chaînes, et son comportement (l'ordre
signé, les collections) change avec la version de CUPS du Mac : un oracle qu'on rejoue vaut mieux qu'une dépendance qu'on subit.
Écartée aussi : une réécriture « raisonnable » validée par quelques tests à la main — la grammaire a trop de bizarreries
(le `=` entouré d'espaces, les accolades à profondeur) pour qu'un corpus écrit à la main en voie la moitié.

**Pas reproduit, car le filtre ne l'exerce jamais** : `cupsAddOption` avec un tableau déjà rempli par l'appelant,
`cupsRemoveOption` hors alias, `cupsGetIntegerOption`, les collections analysées une seconde fois.

### D7 : plancher de déploiement macOS 27.0, UNE valeur, deux tranches

**Mesure de départ** (`docs/dev/PREVOL-RUST.md` §2.6, reconfirmée ici) : sans consigne, `rustc` fabrique du Mach-O avec un `minos`
de **11.0** (arm64) et **10.12** (x86_64) : un binaire qui prétend tourner sur des macOS que personne n'a jamais essayés.

**Décision.** Le plancher est **macOS 27.0**, écrit **une fois**, dans `rust/.cargo/config.toml` :

```toml
[env]
MACOSX_DEPLOYMENT_TARGET = { value = "27.0", force = true }
```

`force = true` : une variable déjà posée dans l'environnement de l'appelant ne la remplace pas en douce. La valeur n'est pas crue
sur parole : `cargo xtask plancher` (dans `make portes`) construit, **pour chaque tranche** (`aarch64-apple-darwin`,
`x86_64-apple-darwin`), les exécutables de test de `m12w-core` et de `m12w-sys`, lit leur `LC_BUILD_VERSION` (`otool -l`) et
**échoue si `minos` n'est pas 27.0**. Il rejoue ensuite, tranche par tranche, le test de disposition mémoire. Sans réseau.

**Piège mesuré, et ce qu'on en a fait.** `cargo` ne reconstruit PAS un crate quand on ne change que `[env]` : `rustc` lit la
variable sans que cargo la compte dans l'empreinte de fraîcheur. Dans le `target/` ordinaire, un `config.toml` cassé (ou
réparé) relirait des exécutables fabriqués avec l'ANCIENNE valeur : le contrôle mentirait dans les deux sens (constaté : avec
l'entrée retirée et un cache tiède, `xtask plancher` rendait 0 et « 27.0 »). `xtask plancher` construit donc dans un dossier
à part, `rust/target/plancher-<empreinte de .cargo/config.toml et de rust-toolchain.toml>`, et supprime les dossiers des
configurations précédentes : toute modification de la configuration reconstruit pour de bon, sans modification le cache sert.
Preuve : entrée retirée → `minos 11.0` (arm64) et `10.12` (x86_64), code de sortie 1 ; entrée remise → 27.0 des deux côtés.

**Objets C.** Depuis P3.3, `m12w-sys/build.rs` compile JBIG-KIT avec `-mmacosx-version-min=27.0` (la même valeur, LUE dans le
`config.toml`, D13) et `xtask plancher` lit aussi le `minos` des deux objets de chaque tranche : mesuré 27.0 sur `jbig.o` et
`jbig_ar.o`, en arm64 comme en x86_64. `docs/dev/PREVOL-RUST.md` mesurait `27.2` (le plancher de la machine qui compile, pas une
décision) ; ce n'est plus vrai pour les objets du `build.rs`.

**Rosetta.** La tranche `x86_64` se joue sous Rosetta : « testée sous Rosetta, pas sur un Intel réel ». La disposition
mémoire et les différentiels sont indépendants de l'architecture ; seul un comportement de l'exécutable lui-même (instructions
absentes de Rosetta) pourrait différer.

**Alternative écartée : `-C link-arg=-mmacosx-version-min=27.0` dans `rustflags`.** Plus visible, et cargo en tient compte dans
l'empreinte (donc pas de cache menteur). **Critère** : la ratification demande la variable d'environnement, que `rustc` ET les
futurs `build.rs` (l'objet C) lisent d'une seule source ; une option de lien ne dit rien au compilateur C. La parade du dossier de
construction à part rend la variable aussi sûre que l'option, sans doubler la valeur.

### D8 : le lecteur raster sur un trait de source étroit, aucun `poll` dans la tranche

**Décision.** `m12w_core::raster` ne sait pas d'où viennent les octets. Il lit sur un trait d'une méthode :

```rust
pub trait Source {
    fn remplir(&mut self, dest: &mut [u8]) -> Result<usize, ErreurSource>; // Ok(0) = fin, définitive
}
pub enum ErreurSource { Stop, Es }                                           // M12W_E_STOP, M12W_E_IO
```

Le tampon de 64 Kio appartient au lecteur (`Flux`) ; la source n'écrit que dans la tranche qu'on lui prête et ne dit rien du
CONTENU du flux, seulement qu'elle ne peut plus en livrer. Une source qui annonce plus d'octets que la tranche n'en contient est
traitée en `Io` : le lecteur ne lui fait pas confiance. Le lecteur appelle `remplir` une fois par remplissage, comme le C appelle
sa fonction d'arrêt une fois par `read`. Trois sources en bibliothèque :

| Source | Rôle | Équivalent C |
|---|---|---|
| `SourceMemoire::new(octets)` | un tampon mémoire d'un seul bloc | `m12w_raster_open_mem` |
| `SourceMemoire::par_morceaux(octets, n)` | le même, au plus `n` octets par remplissage (un tube qui livre par petits bouts) | `m12w_raster_open_mem_chunked` |
| `SourceEnPanne::new(octets, Panne)` | source de TEST : un fichier régulier lu par blocs de 64 Kio, avec `Panne::Aucune`, `StopAuRemplissage(n)` (le n-ième remplissage et les suivants rendent `Stop`) ou `Es` (un descripteur de dossier) ; `appels()` compte les remplissages | `m12w_raster_open_fd` avec une fonction `stop` |

`SourceMemoire` est UN type à deux constructeurs, comme le C (l'un est l'autre avec `chunk = 0`). `&mut S` est aussi une source :
l'appelant garde la sienne et relit `appels()` même quand l'ouverture a échoué. Le différentiel compare ce compteur au nombre
d'appels de `stop` du C : il prouve que le Rust fait les MÊMES remplissages, pas seulement les mêmes octets.

`m12w_raster_open_fd` (le `poll` d'une seconde qui laisse passer `SIGTERM`, la fonction d'arrêt) arrive avec `m12w-sys`,
`sigaction` et `main` en P3.5 : ce sera une enveloppe qui implémente `Source` sur un descripteur, PAS une seconde logique de
lecture. D'ici là, `stop_while_blocked` et `slow_writer` (`test_raster_ref.c`), qui ont besoin d'un vrai descripteur, restent des
tests C.

**Alternative écartée : écrire tout de suite `m12w-sys` et le lecteur sur descripteur (premier `unsafe`).** Elle aurait porté
`m12w_raster_open_fd` d'un seul tenant. **Critère** : P3.2 doit rester sans `unsafe` (D10 le contrôle mot à mot), et ce qu'on
compare au C est la logique du lecteur (signatures, boutismes, RLE, troncatures, plafonds, nombre de remplissages), pas l'appel
système, qui n'a de sens que mesuré sur un vrai descripteur avec un vrai signal. **Écartée aussi : `std::io::Read`.** Critère :
l'arrêt demandé par cupsd n'est pas une erreur d'entrée-sortie, c'est une issue à part que le lecteur doit distinguer de `Io` ;
avec `Read` il faudrait la glisser dans un `io::Error` et la retrouver par `kind()` ou par conversion, là où un enum fermé de deux
variantes est vérifié exhaustivement par le compilateur.

### D9 : `tuile` de `m12w_page`, le Rust porte l'identifiant du mode

**Décision.** Le C garde dans `m12w_page` un pointeur `tuile` vers la table de tramage du mode (`m12w_halftone_table(cupsCompression)`).
`m12w_core::page::Page` porte à la place `mode: ModeTramage` (`Mode401` ou `Mode1`, `id()` rend 401 ou 1) ; c'est `tramage` (P3.3),
qui possède les tables, qui résout l'id en table (`tramage::table`). `ModeTramage::depuis_id` rend `None` pour toute autre valeur, comme
`m12w_halftone_table` rend `NULL` : c'est ce `None` qui produit le refus « cupsCompression hors de {401, 1} ». Une `Page` est donc
`Copy`, sans durée de vie ni pointeur.

**Ce que le différentiel compare.** `diff_page.c` ramène l'IDENTITÉ du pointeur C à un mode (`t == m12w_halftone_table(401)` → 401,
`== …(1)` → 1) et compare cet entier à `ModeTramage::id()`. Il ne compare PAS d'octets de table : elles appartenaient à P3.3, dont le différentiel
`tramage` les compare là où elles vivent (`TABLE`, 432 octets par mode).

**Alternative écartée : porter les tables de tramage dans `page`.** La page Rust aurait contenu (ou référencé) la table, et le
différentiel aurait comparé ses octets. **Critère : une seule source par table (R7), jamais deux copies de données.** Les deux
tables (432 octets chacune, 12 × 12 × 3) sont GÉNÉRÉES depuis `data/seuils-fastres*.json` par `tools/gen-tables.py`
(`make check-generated`). Une copie dans `page.rs` aurait été une troisième représentation de la même donnée, à tenir égale à la
main pendant toute une phase, et la décision de qui possède les tables (le générateur sortira-t-il du Rust ?) aurait été prise par
accident dans une tranche qui ne parle pas de tramage (elle a été prise ensuite, avec ses raisons : D11). Aussi écartée : porter « la sélection sans les données » sous une autre
forme qu'un identifiant — c'est exactement ce qu'est `ModeTramage`.

### D10 : « pas de `unsafe` » devient un contrôle mécanique de `cargo xtask verifier`

**Décision.** `cargo xtask verifier` (dans `make portes-rust`) lit les sources `.rs` de `rust/m12w-core/**` et `rust/xtask/**` (où le mot-clé est
interdit partout) et de `rust/m12w-sys/**` (où il n'est permis que dans les fichiers de liaison listés, depuis D14) et échoue, avec le fichier et la ligne, au
premier mot-clé `unsafe` qui n'est ni dans un commentaire (`//`, `///`, `//!`, `/* */` imbriqués), ni dans une chaîne (`"…"` avec
échappements, `r#"…"#`, `b"…"`, `c"…"`), ni dans un littéral de caractère. `unsafe_code`, `unsafe_op_in_unsafe_fn` et `unsafely` sont
d'autres identifiants : seul le mot entier compte. Les dossiers `target` sont ignorés ; un crate sans aucun `.rs` est signalé. Le
module est `rust/xtask/src/unsafe_interdit.rs`, avec 18 tests dont le contrôle rouge sur des arbres fautifs (un `unsafe` dans le
cœur, dans `xtask`, dans `m12w-sys` surveillé) et vert sur le dépôt tel quel.

**Pourquoi maintenant.** L'ancienne vérification, `grep -r unsafe rust/` ne trouve rien, ne tient plus : les commentaires qui
expliquent l'interdit contiennent le mot, et `unsafe_code = "forbid"` aussi. Le lint reste la défense principale (le compilateur
refuse) ; le contrôle empêche qu'on la retire en silence.

**Alternative écartée : s'en remettre au lint `forbid(unsafe_code)` seul, ou à un `grep -w unsafe`.** **Critère** : un lint vit dans
la configuration et s'enlève avec elle (une ligne de `Cargo.toml`, un `#![allow]` dans un module) ; on ne le verrait qu'en
relisant. Un `grep` voit les commentaires et crie à tort, donc on finit par l'ignorer ou par le filtrer à la main, ce qui est pire.
Un contrôle qui lit les SOURCES et comprend assez de Rust pour séparer le code du reste n'a aucun faux positif sur le dépôt actuel
et ne dépend d'aucun réglage. Écarté aussi : un outil tiers (`cargo geiger`) — une dépendance de plus et du réseau, contre D5.

**Limite assumée.** L'identifiant brut `r#unsafe` est lu comme le mot-clé (un faux positif, jamais un faux négatif).
Prévu ici que `m12w-sys` sortirait du périmètre en retirant son `forbid` ; D14 a fait mieux : il y reste, en `deny`, avec UN fichier
autorisé, parce qu'un crate qui a de l'`unsafe` est justement celui qu'on ne veut pas laisser sans contrôle.

### D11 : les tuiles de tramage, une seule source, GÉNÉRÉE

**Décision.** Les deux tuiles (12 x 12 x 3 octets chacune, 432 octets) entrent dans `m12w-core` comme un fichier Rust GÉNÉRÉ,
`rust/m12w-core/src/tuiles.rs`, écrit par `cargo xtask tuiles` à partir de `src/halftone_tables.c` lu COMME DU TEXTE (`c_source.rs`).
`cargo xtask verifier` exige que le fichier commité soit octet pour octet sa régénération (même schéma que le PPD) : une retouche à
la main, un fichier tronqué, une tuile modifiée côté C sans régénération rougissent la porte, avec le fichier et la case. La chaîne
entière est `data/seuils-fastres*.json` -> `tools/gen-tables.py` -> `src/halftone_tables.c` -> `tuiles.rs`, chaque maillon gardé
(`make check-generated`, puis `verifier`). Le fichier généré porte `#[rustfmt::skip]` : `cargo fmt --check` ne peut pas le réécrire
autrement que le générateur ne l'écrit, sinon la porte rougirait en boucle.

**Alternatives écartées.** Un second tableau tapé à la main dans `tramage.rs` ; un `include_bytes!` d'un fichier binaire. **Critère :
jamais deux copies d'une donnée qui puissent diverger sans qu'une porte rougisse (R7).** Un tableau à la main est une troisième
représentation à tenir égale à deux autres pendant toute la vie du projet ; un binaire sans trace ne dit pas d'où viennent ses octets, ne
se relit pas en revue et ne se compare à rien. Écartée aussi : faire sortir le générateur du dépôt vers le Rust (réécrire
`gen-tables.py`) : la source est déjà gardée côté C, et le Rust n'a pas à posséder la décision.

**Ce que ça coûte.** Un fichier de 40 lignes de plus dans le dépôt, jamais modifié à la main ; le différentiel `tramage` compare la
table de chaque mode au C (`TABLE`) ET le niveau de chaque seuil de chaque case (moins un, égal, plus un), donc une erreur du
générateur serait vue deux fois.

### D12 : `m12w-sys` naît avec JBIG en P3.3, `m12w-core` reste sans `unsafe`

**Décision.** Le premier `unsafe` du dépôt entre ICI, en P3.3, avec le codeur JBIG1, et non en P3.5 avec `poll` et les signaux.
`m12w-sys` expose une API SÛRE, `m12w_sys::jbig::encoder(bitmap: &[u8], xd: u32, yd: u32) -> Result<FluxJbig, ErreurJbig>` : un
bitmap en tranche, deux dimensions, un flux de 20 octets de BIH puis le BID, des erreurs typées, une sortie bornée à « bitmap + 1 Mio ».
`m12w-core` (donc `m12w_core::jbig` et `encode`) l'appelle et garde `#![forbid(unsafe_code)]`, contrôlé mot à mot par `verifier` (D10).
Le reste de `m12w-sys` (`poll`, `fcntl`, `sigaction`, `read`, `write`, `clock_gettime`) reste en P3.5, chacun dans son fichier de liaison.

**Ce que ça tranche.** La tranche précédente (et les commentaires de `m12w-sys`) situait les fonctions système avec l'émission, en
P3.4 ; D8 situait le premier `unsafe` en P3.5. Les deux étaient incohérents, parce que le premier appel de C réel est JBIG-KIT, en
P3.3. Désormais : P3.3 = JBIG (`m12w-sys` naît), P3.4 = ni `unsafe` ni `m12w-sys` (`emit` s'écrit sur un trait de destination), P3.5 =
les fonctions système et l'enveloppe fd du lecteur raster (D8).

**Alternative écartée : un trait « codeur JBIG » injecté dans `m12w-core`**, que `m12w-sys` implémenterait. **Critère :** le seul codeur
est JBIG-KIT ; le trait ne servirait qu'à y glisser un simulacre, donc à tester le simulacre. Les erreurs du codeur sont atteintes
par de vraies entrées (un plafond de tampon, un bitmap de mauvaise taille), et le trait ajouterait une indirection et une raison de
dériver sans rien protéger. Écartée aussi : mettre `unsafe` dans `m12w-core` « juste pour JBIG » : c'est le périmètre que D10 défend.

### D13 : `build.rs` à la main, sans la crate `cc`

**Décision.** `rust/m12w-sys/build.rs` (153 lignes, bibliothèque standard seulement, aucune `[build-dependencies]`) compile
`third_party/jbig/jbig.c` et `jbig_ar.c` avec le compilateur C de la machine, UNE fois par tranche, puis les range dans `libjbig.a`.
La commande effective, pour chaque fichier :

```text
cc -std=c11 -O2 -w -c -I third_party/jbig -arch <arm64 | x86_64> -mmacosx-version-min=27.0 -o $OUT_DIR/<fichier>.o third_party/jbig/<fichier>.c
    avec MACOSX_DEPLOYMENT_TARGET=27.0 dans l'environnement de cette commande
ar crs $OUT_DIR/libjbig.a $OUT_DIR/jbig.o $OUT_DIR/jbig_ar.o            (ZERO_AR_DATE=1 : mêmes entrées, mêmes octets)
```

- La tranche vient du triplet `TARGET` de cargo (`aarch64-apple-darwin` -> `arm64`, `x86_64-apple-darwin` -> `x86_64`) ; tout autre
  triplet Apple est une ERREUR, pas un repli silencieux. Hors Apple, le compilateur fait ce qu'il fait.
- Le plancher (27.0) est LU dans l'environnement que cargo reçoit de `rust/.cargo/config.toml` (D7) : il n'est écrit nulle part
  ailleurs. Il est donné DEUX fois au compilateur C (l'option ET la variable) pour qu'aucune ne retombe sur le défaut du SDK.
  Une variable absente est une erreur, jamais un objet fabriqué en douce au plancher du SDK.
- Réglages du `Makefile` pour le code tiers (`-std=c11 -O2 -w`, sans `-DNDEBUG` : les `assert` de JBIG-KIT restent actifs, comme dans le
  filtre C qui sert d'oracle). `third_party/` n'est que LU (`make check-vendor` reste sa garde). Rien n'est écrit hors de `OUT_DIR`,
  rien n'est téléchargé. `rerun-if-changed` porte sur `build.rs`, les deux sources et les deux en-têtes ; `rerun-if-env-changed` sur
  `MACOSX_DEPLOYMENT_TARGET`, `CC` et `AR`.
- `xtask plancher` lit le `LC_BUILD_VERSION` des DEUX objets de chaque tranche (cargo annonce le dossier de sortie du script dans son
  message JSON `build-script-executed`) et refuse tout `minos` autre que 27.0. Mesuré : `jbig.o` et `jbig_ar.o`, 27.0 en arm64 ET en
  x86_64 ; `otool -L` d'un exécutable de test ne liste que `libSystem` sur les deux tranches. `docs/dev/PREVOL-RUST.md` mesurait 27.2 (le
  plancher par défaut de la machine) : c'est la valeur que D7 annonçait comme « pas une décision », et maintenant elle en est une.
- `cargo tree` ne liste que nos trois paquets ; `Cargo.lock` n'a gagné que l'arête `m12w-core` -> `m12w-sys`.

**Alternative écartée : la crate `cc`.** **Critère :** D5 (aucune dépendance tierce, porte sans réseau, dépôt destiné à être audité). `cc`
ferait trois choses que ce script fait lui-même (choisir le compilateur, passer `-arch`, lancer `ar`), au prix d'un autre auteur à
relire et de ses propres dépendances. `docs/dev/PREVOL-RUST.md` avait mesuré le coût : 35 lignes à écrire contre une crate à auditer ;
avec ses gardes (tranche exigée, plancher exigé, messages d'erreur qui disent quoi faire), le script en fait 153.

### D14 : `unsafe` autorisé dans UN fichier, tout le reste refusé, et chaque bloc se justifie

**Décision.**

- `m12w-sys` a `unsafe_code = "deny"` (table `[lints]` de son `Cargo.toml`, doublée en `#![deny(unsafe_code)]` dans `lib.rs`), pas
  `forbid` : `forbid` ne se lève nulle part, pas même dans un module. Le SEUL `#![allow(unsafe_code)]` est en tête de
  `src/liaison_jbig.rs`. Les autres fichiers du crate (`lib.rs`, `jbig.rs`, `build.rs`, `tests/`) restent sous `deny`.
- `clippy::undocumented_unsafe_blocks = "deny"` : chaque bloc `unsafe` porte un `// SAFETY:` qui dit pourquoi il est sain. Les préconditions
  sont vérifiées dans `coder`, à vingt lignes des blocs, et non supposées de l'appelant.
- Le rappel `jbg_enc_out` ne panique JAMAIS (voir la liste de l'`unsafe`, plus haut).
- `cargo xtask verifier` : le mot-clé `unsafe` est INTERDIT dans le code de `m12w-core` et de `xtask` (D10, inchangé), et PERMIS
  dans `m12w-sys/src/` seulement dans les fichiers de `unsafe_interdit::LIAISONS` (aujourd'hui un seul). Il est refusé dans le reste
  de `m12w-sys`, `build.rs` et `tests/` compris. Aucun attribut ne peut baisser le lint (`allow`, `warn`, `expect`, même dans un
  `cfg_attr`) ailleurs que par l'unique `allow` de tête d'un fichier de liaison, et un deuxième `allow` dans ce fichier est refusé ;
  `lib.rs` doit garder `deny(unsafe_code)` dans le code. Ajouter une liaison (`poll`, `sigaction`… en P3.5) = l'ajouter à `LIAISONS`
  dans un commit qui le dit.
- La table de lints de `m12w-sys` est celle de l'espace de travail avec DEUX différences exactes (`unsafe_code` à `deny` ; en plus,
  `undocumented_unsafe_blocks`) ; `verifier` (module `lints`) recoupe chaque lint de `[workspace.lints.clippy]` au même niveau et refuse
  toute autre différence. Cargo ne sait pas combiner `workspace = true` avec un niveau changé : la table est donc copiée, et la copie est
  gardée contre la dérive.
- Le contrôle ROUGE est prouvé : un `unsafe` injecté dans `m12w-core` ou `xtask` fait échouer la porte (le compilateur d'abord, par
  `forbid` ; le scan de sources ensuite, que seuls les tests de `unsafe_interdit.rs` exercent sans passer par le compilateur : 18 tests
  dont des arbres fautifs dans le cœur, dans `xtask`, dans `m12w-sys` hors liaison, `build.rs` et `tests/` compris).

**Alternative écartée : `forbid(unsafe_code)` partout et un second crate `-unsafe` sans lint.** **Critère :** un crate de plus pour
porter UN fichier, avec son propre `Cargo.toml` et sa propre dérive de lints, sans gain : le contrôle mécanique de `verifier` donne la même
garantie (un seul fichier nommé, un seul `allow`) à moindre coût, et `m12w-sys` existe déjà pour dire « ici, le système ». Écartée aussi :
`#[allow]` posé fonction par fonction : il disperserait l'exception, et on ne la relirait plus d'un seul regard.

**Limite assumée.** L'identifiant brut `r#unsafe` est lu comme le mot-clé (un faux positif, jamais un faux négatif). Le contrôle voit
le mot-clé, pas la justesse d'un `SAFETY:` : celle-là reste une revue humaine, d'où une liste courte et lue en entier (plus haut).

### D15 : le générateur de tirage du fuzz raster, UNE copie

**Décision.** `tweak_field`, `reshape_pages`, les coupures et `CHUNKS`, `static` dans `tests/fuzz/fuzz_raster.c` et recopiés dans
`tests/diff/diff_raster.c` (mission précédente : « deux copies », voir §5), sont déplacés dans `tests/fuzz/fuzz.h`, derrière
`FZ_RASTER_GEN`. `fuzz_raster.c` et `diff_raster.c` l'incluent ; `diff_encode.c` aussi (il tire des pages avec `rasgen.h` et les
mute avec ce même générateur). Exception d'ownership accordée pour `tests/fuzz/fuzz_raster.c` et `tests/fuzz/fuzz.h` SEULEMENT.

**Preuve de comportement identique** (fichiers de preuve dans le dossier de session) : le flux d'octets que `fuzz_raster` tire pour
ses N premiers cas (même graine) a le même sha256 avant et après le déplacement ; `make fuzz-smoke` donne la même sortie ; le
différentiel `raster` ne bouge pas (mêmes nombres de cas, 0 écart). Une chose ne se comparait PAS bit à bit et n'était pas due au
changement : 9 cas du tirage de `diff_raster` (4602 à 4607 et 4611 à 4613) avaient une ENTRÉE qui changeait d'un lancement à l'autre du
MÊME binaire (mesuré sur le binaire d'avant comme sur celui d'après D15). La mission P3.3 l'a laissée « non élucidée » ; **P3.4 l'a
élucidée et corrigée**, voir juste en dessous.

**Cause (P3.4) : un défaut du GÉNÉRATEUR de `diff_raster.c`, ni du filtre ni de libcups.** Dans la famille « coupures autour des
frontières de deux pages », `st.len = (size_t)((long)m + d)` posait la longueur du flux d'entrée sans la comparer à ce que l'écrivain
avait produit. Le flux de deux pages brutes (`two_pages_raw`) fait 3 856 octets : page 1 de 40 x 5 = 4 + 1 796 + 200 = 2 000 octets,
page 2 de 20 x 3 = 1 796 + 60. La marque `marks[2]` valait `first + HDR_V2 + 40u * 3u` = 3 916, un littéral qui avait la largeur de la
page 1 et la hauteur de la page 2 : 60 octets AU-DELÀ de la fin. Les cas 4602 à 4607 (décalages -3, -2, -1, +1, +2, +3 ; 0 exclu)
emportaient donc 57 à 63 octets de tas jamais écrits (enregistrements d'entrée de 4 041, 4 042, 4 043, 4 045, 4 046 et 4 047 octets), et
`marks[3] = st.len` avec un décalage positif (4611 à 4613, de 3 857 à 3 859 octets de flux) en lisait 1 à 3. Seule l'ENTRÉE changeait,
jamais la sortie du C (mesuré : sur les neuf cas, le sha256 de l'entrée diffère d'un lancement à l'autre, celui de la sortie jamais) :
ces octets tombent dans un en-tête de page tronqué que le lecteur refuse quels qu'ils soient. C'est le pire genre de défaut de banc :
il ne produit aucun écart, il fait seulement jouer des cas différents à chaque fois, sans le dire.

**Correctif (premier commit de P3.4).**
- `coupe(dbuf *, n)` : TOUTE troncature d'un flux d'entrée passe par elle, et elle MEURT (`diff_die`) si `n` dépasse ce que l'écrivain
  a produit. Les trois endroits qui posaient `st.len = …` (balayage brut, balayage RLE, coupures de frontière) l'emploient. Un `grep`
  des motifs `->len =`, `.len =`, `len +=` dans tous les `tests/diff/*.c` ne trouve rien d'autre, relu à la main : `diff.h` (`b->len = n` après un
  `fread` de `n` octets contrôlé), `diff_options.c` et `diff_ppd.c` (`a_put` borne `n` à la capacité restante avant de recopier, puis
  avance de `n`), `diff_raster.c:cas()` et `diff_encode.c` (les mutations de `fuzz.h` travaillent dans le tampon qu'elles ont rempli).
- Les marques viennent de la FORME des pages (`TWO_W1`, `TWO_H1`, `TWO_W2`, `TWO_H2`, aussi employées par `rasgen_two`), plus de
  littéral : `marks[2]` est la fin de la 1re LIGNE de la page 2 (`first + HDR_V2 + TWO_W2`), `marks[3]` la taille réelle du flux, et
  un contrôle de taille arrête le générateur si la forme change.
- `marks[3]` avec un décalage positif n'est plus une « coupe » : ce sont 1 à 3 octets EN TROP après la fin, de valeur fixe (`0xA5`,
  `rallonge()`), c'est-à-dire un en-tête de 3e page tronqué. Même longueur finale qu'avant (`len + d`), contenu désormais déterministe.
- Le nombre de cas (`N_BOUNDARY` = 24) et la numérotation de tous les autres ne bougent pas.

**Ce que chaque cas teste maintenant** (décalages -3 à +3, 0 exclu). Marque 0, fin de la page 1 : -d écourte la dernière ligne de la
page 1, +d laisse 1 à 3 octets d'un en-tête de page 2. Marque 1, fin de l'en-tête de la page 2 : -d tronque cet en-tête, +d laisse 1 à
3 octets de la 1re ligne. Marque 2, fin de la 1re ligne de la page 2 : -d écourte cette ligne, +d laisse 1 à 3 octets de la 2e. Marque 3,
fin du flux : -d écourte la dernière ligne de la page 2, +d ajoute 1 à 3 octets de `0xA5` après les deux pages.

**Preuve que rien d'autre n'a bougé.** `build/diff_raster paires 20000 1 0`, haché cas par cas (sha256 de l'enregistrement d'entrée et
de celui de sortie, 16 hexadécimaux chacun), avant et après le correctif : sur les 19 991 cas hors des neuf, la liste `numéro hachés`
donne le MÊME sha256 des deux côtés (`de6e3a62795ce237af83bba43f83106c705a02a05303d5f12c197ba20134faec`). Des neuf, les cas 4611 à 4613
changent d'entrée seulement (le contenu des octets en trop est fixé), les cas 4602 à 4607 changent d'entrée ET de sortie (ce sont
désormais de vraies coupures au milieu de la page 2, plus des fins de flux suivies de tas). Après le correctif, deux lancements
rendent des listes identiques.

**Le contrôle qui l'aurait vu : `cargo xtask differentiel <module|tous> --reproductibilite`.** L'aide C est jouée DEUX fois sur le même
tirage, les enregistrements sont comparés un à un (entrée comme sortie) ; la seconde passe tourne avec
`MallocPreScribble=1 MallocScribble=1` (la mémoire neuve vaut 0xAA), parce que deux passes nues ne voient pas toujours le défaut :
trois lancements de l'aide d'AVANT le correctif ont donné des listes tantôt différentes (1 contre 2), tantôt identiques (1 contre 3),
alors que la passe « grattée » le révèle à chaque fois. Mesuré : contre l'aide d'avant le correctif (reconstruite à part,
`M12W_BUILD=<dossier>`), le contrôle est ROUGE sur les neuf cas exactement (« INSTABLE raster : cas 4602 … la partie « entrée » diffère
… décalage 3860 (longueurs 4041 et 4041) ») ; contre l'aide corrigée, 0 cas instable. Sur les DIX modules, à 200 000 cas chacun : 0 cas
instable. Avec P3.4 (`pjl`, `job`, `duplex`, `spool` et `flux` ont chacun leur aide C) : QUINZE modules à 200 000 cas, 0 cas instable (171 s) ; la porte en joue treize à 20 000 cas. `--reproductibilite --controle` éprouve le contrôle lui-même (un octet de l'entrée de la seconde passe retourné à un cas
connu : il doit rougir à ce cas, sur l'entrée, au bon décalage). Limite : une lecture hors tampon sur la pile ou en mémoire statique
n'est pas dans le champ de ce contrôle (`make sanitize` s'en charge).

**Alternative écartée : laisser les deux copies et ajouter un test qui les compare.** **Critère :** une seule chaîne de fuzz (c'était la
consigne de la mission 7) ; un test qui compare deux copies est une garde de plus pour une duplication qu'on peut supprimer.

### D16 : `emit` en deux couches, la composition du flux en P3.4, le transport en P3.5

**Décision.** `src/emit.c` mélange deux choses : COMPOSER le flux (le préambule PJL, la signature, `START_DOC`, les pages, la `PAUSE`,
`END_DOC`, l'épilogue ; ce qui reste d'un flux dont une écriture a été coupée) et le TRANSPORTER (descripteur non bloquant, `poll`,
bornes d'écriture et échéances, canal retour, porte entre les deux écritures du préambule, signaux, horloge). P3.4 porte la première
moitié : `flux::Flux<S: Sortie>` compose, `Sortie` est « écris ce que tu peux de cette tranche, rends combien ou une erreur » (une
écriture partielle est NORMALE : c'est elle qui coupe un flux), et la boucle de pages `traitement::traiter` (le `run()` et le
`despool_duplex()` de `main.c`) tourne sur n'importe quelle `Sortie`. Tout ce que `main.c` demande au monde extérieur passe par
`Crochets`, dont chaque méthode est VIDE par défaut ; chacune porte dans l'en-tête de `traitement.rs` la ligne de `main.c` qu'elle
remplace (arrêt demandé l.247 et l.332, frontière l.253 et l.389, ligne de journal, écriture déjà expliquée l.54 à 75 et l.127 à 132,
imprimante bloquée l.49 et l.175, épilogue écrit l.185, attente de la fin l.415 et 416). P3.5 ne réécrit donc rien : il branche des
crochets et une `Sortie` sur un descripteur. Le point où la porte coupe le préambule en deux est une fonction PURE de `m12w-core`
(`flux::coupe_du_preambule` : juste après `@PJL INFO STATUS\r\n`) ; en P3.4 le préambule part en UNE écriture, P3.5 en fera deux.

**Alternative écartée : porter `emit.c` d'un bloc en P3.5.** **Critère :** ce qui se compare à l'octet n'a pas besoin de fonction
système. Le jeu d'or exerce le flux COMPLET avec `3</dev/null` sur une sortie qui avale tout ; la composition (ordre, atomicité d'une
page, état d'un flux coupé, travail sans page) est comparable au C dès P3.4, avec un différentiel qui joue `m12w_emit_*` sur un fichier
borné par `RLIMIT_FSIZE`. Porter le tout en P3.5 aurait repoussé d'une phase la preuve de la partie la plus subtile (un flux coupé
au milieu d'un chunk ne reçoit ni `END_DOC` ni épilogue) et mélangé, dans un même diff, la composition et le premier `unsafe` de
transport.

**Ce que le différentiel a trouvé.** Les ajouts du préambule et de l'épilogue ne sont pas libres : le C ajoute le début du préambule
(UEL, trois USTATUS, `INFO STATUS`, `JOB NAME=`) et l'épilogue (UEL, `EOJ`, UEL) en UNE pièce chacun, et un plafond de tampon refuse une
pièce ENTIÈRE. Le Rust les ajoutait en plusieurs morceaux : les octets du flux final étaient les mêmes, le contenu du tampon APRÈS un
refus ne l'était pas. Trouvé par le différentiel `pjl` (159 écarts sur 20 000 cas, le premier au cas 5149), corrigé (`PREAMBULE_TETE` et
`EPILOGUE` dans `pjl.rs`), puis 0 écart sur le même tirage.

### D17 : le spool prend possession des pages encodées

**Décision.** `Spool::ajouter(Tampon)` reçoit le tampon de la page encodée et le GARDE (déplacé, pas copié), là où `m12w_spool_add(data,
len)` le copie. Mêmes plafonds de production (10 000 pages, 256 Mio : `spool::PAGES_MAX`, `spool::OCTETS_MAX`), même ordre de refus
(`ARG` pour une page vide, `RANGE` pour le plafond de pages puis pour le plafond d'octets, sans débordement de la somme, `NOMEM` si la
table ne grandit pas), mêmes `bytes` (la somme des LONGUEURS), même croissance de la table (16 puis doublements, arrêtée au plafond).
Un refus ne stocke rien et libère la page avec l'erreur. `Spool::admettre` est les deux premiers refus d'`ajouter`, séparés pour que
le différentiel joue le cas « pointeur interdit avec une longueur supérieure au plafond » du C sans fabriquer une page de 256 Mio.

**Alternative écartée : copier comme le C (`ajouter(&[u8])`).** **Critère :** l'appelant n'a plus aucun usage de la page encodée
une fois mise de côté ; la copier, c'est jusqu'à 256 Mio recopiés pour rien et deux exemplaires en mémoire un instant. La sémantique
observable (plafonds, ordre des refus, `count`, `bytes`, contenu) est identique et le différentiel `spool` le prouve. Réserve à
connaître : la capacité d'un `Tampon` peut atteindre le DOUBLE de sa longueur (doublements) ; le plafond compte des octets de
longueur, comme le C, pas de la mémoire, donc la mémoire réelle d'un spool plein peut approcher le double. T10 la mesure.

### D18 : l'oracle de bout en bout est le vrai binaire C

**Décision.** `cargo xtask differentiel travail` lance `build/rastertom12w` (le filtre C réel) avec les arguments et l'environnement
de `tests/golden/run-golden.sh` (`1 utilisateur titre copies options`, `PPD`, `CUPS_SERVERROOT`, `CUPS_DATADIR`, `DEVICE_URI`,
`PRINTER`, `3</dev/null`, le raster sur stdin décompressé comme `gzip -dc`), avec un délai par cas (120 s pour le jeu d'or, 60 s pour
le banc ; passé ce délai, le processus est tué ET attendu : jamais d'orphelin), et joue le même travail dans le Rust
(`travail::creer` puis `traitement::traiter` sur un `Vec<u8>`). Il compare les OCTETS du flux, le succès ou l'échec, et « aucun octet
écrit » pour un refus ; le texte exact de stderr et le code de sortie exact sont P3.5 (`main`). Quatre familles : le jeu d'or entier
(TRIPLE : Rust = binaire C = `captures/hp-*/*.zjs`, `refus.txt` compris), un banc aléatoire (`tests/diff/banc-travaux.py`, qui réutilise
le tirage de `tools/banc-differentiel.py` : Rust = binaire C, HP n'est pas sur toutes les machines), des recto-verso à nombre IMPAIR
de pages, que HP plante (`docs/FORMAT-ZJS-M12W.md` §6) : leur flux n'est pas gelé, ils ne se comparent qu'au C et sont le seul témoin de
la page blanche émise en tête, et trois travaux SANS PAGE (flux vide, signature seule dans les deux boutismes) : le C refuse et n'écrit
aucun octet, et aucune autre famille n'en contient.

**Alternative écartée : une aide C `diff_travail` qui rejoue `run()` en le liant comme les autres aides.** **Critère :** `run()` est dans
`main.c`, que les aides ne lient pas (le binaire a son `main`) ; et ce qu'on veut comparer, c'est justement la composition de `main.c`
(ordre des pages, crochets, codes de sortie) telle que le client l'exécute. Le prix : un processus par cas, donc des centaines de
travaux et non 200 000. C'est pourquoi les cinq modules à aide C portent le tirage de masse, et `travail` est borné par le NOMBRE de
travaux dans la porte et par le TEMPS dans `make differentiel`.

### D19 : `printer` sur quatre traits étroits, la pompe REND les octets

**Décision.** Le C passe une horloge, une pompe et un test d'arrêt par pointeurs de fonction et `void *ctx`, et sa pompe rappelle le puits
(`m12w_printer_feed`) PENDANT qu'une attente tient la structure. Le Rust inverse le sens. `Imprimante<H: Horloge, J: Journal>` POSSÈDE son horloge
et son journal ; la pompe (`Pompe::tour(délai_ms) -> Tour`) et l'arrêt (`Arret::demande`) lui sont donnés à chaque attente ; la pompe REND les
octets qu'elle a lus (`Tour::Octets(&[u8])`, ou `Rien`, ou `Ferme`) et c'est l'imprimante qui les donne à son propre analyseur. Personne ne
rappelle personne : aucun `Rc`, `RefCell` ni `Cell` dans le code livré de `m12w-core`. (Le monde simulé de ses tests et celui du différentiel en ont besoin, parce que la
pompe y fait avancer l'heure que l'imprimante lit : c'est un banc, il le dit.) `SansPompe` et `SansArret` sont les `NULL` du C.

**Alternative écartée : garder la forme du C** (une pompe qui rappelle le puits, l'imprimante dans un `Rc<RefCell<..>>` ou une fermeture qui
l'emprunte). **Critère :** la boucle d'écriture bornée d'`emit` (P3.5b) doit, entre deux `write`, tirer la pompe PUIS demander `fatale()` à la
MÊME imprimante, avec une seule `&mut Imprimante` à la fois. Avec le rappel, la pompe détiendrait un emprunt mutable de l'imprimante pendant que
l'imprimante détient la pompe : il faudrait un état partagé, et la première ré-entrance serait une panique à l'exécution.

**Que ça se compose est un test, pas un argument.** `printer::tests::une_boucle_d_ecriture_borne_se_compose_avec_la_pompe_et_l_imprimante`
écrit un VRAI préambule avec le `Flux` de P3.4 sur une `Sortie` qui tient `&mut Imprimante` et `&mut` pompe, tire la pompe avant chaque
tranche, interroge `fatale()`, et laisse une panne fatale tomber au milieu du préambule ; le flux est coupé (`Err(Io)`), et la `&mut
Imprimante` est rendue au test, qui relit l'état et les lignes écrites :

```rust
impl Sortie for EcritureBornee<'_, '_> {
    fn ecrire(&mut self, octets: &[u8]) -> Result<usize, Erreur> {
        let pompage = self.imprimante.pomper(self.pompe, 0);   // la pompe REND les octets, l'imprimante les consomme
        self.pompages.push(pompage);
        if self.imprimante.fatale() { self.imprimante.dire_fatal(); return Err(Erreur::Io); }
        /* ... écrit au plus 7 octets, l'horloge avance de 10 ms ... */
    }
}
```

La consigne de la mission était de s'arrêter et de le dire si cela ne se composait pas : cela se compose.

**Prix.** `Tour` ne dit pas « des octets ET le canal est fermé » en un appel : la pompe réelle de P3.5b devra garder la fermeture pour son appel
suivant (voir §2, P3.5a). C'est le seul cas où le contrat du C (une pompe qui remet des octets au puits ET rend -1) n'a pas de traduction directe,
et il n'est pas tiré par le différentiel : l'aide C ne le fait pas non plus.

### D20 : la preuve de vie est un paramètre (`Echo` ou `Trame`), les deux branches sont prouvées

**Décision.** Le C décide si « l'imprimante répond MAINTENANT » à la compilation (`M12W_PROBE_BY_ECHO`, 1 par défaut) : la réponse à NOTRE
`@PJL ECHO <jeton>` au jeton exact (`Echo`), ou n'importe quelle trame d'état valide (`Trame`). Le Rust en fait un paramètre du constructeur
(`Imprimante::avec_preuve`), de défaut `PREUVE_PAR_DEFAUT` (`Echo`), UNE constante, UN endroit à changer. `xtask verifier` lit le `#define` du C
comme du texte et refuse que les deux défauts divergent. Le différentiel joue les DEUX branches : `diff_printer` et `diff_printer_trame` sont le même
source C compilé deux fois, le même script Rust est joué avec `Preuve::Echo` puis `Preuve::Trame`, et chacun est comparé à l'aide de son nom.

**Alternative écartée : une `cfg`/une feature Cargo comme le `#if` du C.** **Critère :** une branche qui n'est pas compilée n'est pas prouvée.
Avec une feature, le binaire qu'on teste est celui d'une seule des deux preuves, et l'autre n'est jamais jouée par la porte ; passer la
constante de 1 à 0 (la décision que `printer.h` promet « en un commit » si la mesure P5 condamne l'écho) deviendrait un changement non testé.
Avec un paramètre, les deux branches sont dans le même binaire et dans la même porte, et basculer le produit est une ligne.

### D21 : les durées sont un tableau nommé, l'unité est dans le type

**Décision.** Les sept durées de la conversation avec l'imprimante sont `durees::Duree` (des MILLISECONDES, champ privé, `depuis_ms`/`depuis_s`/`ms`),
indexées par `Delai` dans l'ordre exact de `m12w_duration_id`, et rassemblées dans `Durees` ; le processus ne porte aucun nombre de durée nu, il
demande à `Durees::get(Delai)`. La lecture est PURE : `durees::lire(texte, défaut)` accepte des chiffres décimaux précédés d'un `-` éventuel, RIEN
d'autre (tout le reste est illisible et rend le défaut), borne une valeur lisible à [plancher, plafond] (0 et les négatives donnent le plancher, un
débordement donne le plafond), et `Durees::charger(env)` reçoit la FONCTION qui répond à « quelle est la valeur de `M12W_T_X` ? » (le processus lui
donnera `std::env::var` en P3.5b, un banc une table). Les sept noms d'environnement, les sept défauts, le plancher et le plafond sont relus comme du
texte du C par `xtask verifier`.

| Variable | Défaut | Rôle |
|---|---:|---|
| `M12W_T_PROBE_SOFT_MS` | 5 s (5 000 ms) | sonde sans réponse : INFO « l'imprimante ne répond pas encore » |
| `M12W_T_PROBE_MS` | 45 s (45 000 ms) | sonde sans réponse : échec, aucun octet de travail parti |
| `M12W_T_ATTENTION_PRE_MS` | 600 s (600 000 ms) | intervention demandée AVANT le premier octet (papier, porte, bourrage) |
| `M12W_T_ATTENTION_MID_MS` | 600 s (600 000 ms) | intervention à une frontière ; aucun octet accepté pendant un tampon ; plafond du JOB END |
| `M12W_T_CLOSE_MS` | 5 s (5 000 ms) | écriture de `END_DOC` + épilogue |
| `M12W_T_JOBEND_MS` | 60 s (60 000 ms) | attente du JOB END après l'épilogue, sans état récupérable actif |
| `M12W_T_DEBOUNCE_MS` | 0,5 s (500 ms) | un changement d'état n'est pas écrit plus d'une fois dans ce délai |

Plancher 50 ms (`M12W_T_FLOOR_MS`), plafond 3 600 000 ms (`M12W_T_CEIL_MS`). Un test (`durees::tests::la_table_de_la_documentation_est_celle_du_tableau`)
relit la table de l'en-tête de `durees.rs` et la compare au tableau : un défaut qui change d'un côté seul rougit.

**Alternative écartée : sept constantes `u32` nues** (`PROBE_SOFT_MS: u32 = 5_000`...), comme les macros du C. **Critère :** une durée qui se
passe d'une fonction à l'autre sans unité est le bug qu'on retrouve en production (des secondes là où on attendait des millisecondes) ; le C
l'évite par la convention du suffixe `_MS`, le Rust l'évite par le type, que le compilateur vérifie. Un tableau indexé par un `enum` rend aussi
impossible d'oublier une durée dans le chargement, et le différentiel envoie les sept entiers dans l'ordre de l'`enum` : un décalage serait
silencieux, `verifier` le refuse.

**Différence voulue.** Une durée du Rust n'est jamais négative (`Duree` est non signée) : le « 0 ms » que le C écrit pour un `int` négatif passé à
`m12w_printer_say_write_timeout` n'a pas d'objet, la configuration ne les produit jamais (plancher à 50 ms) et le différentiel traduit la limite
négative de l'aide C en 0 avant d'appeler le Rust.

### D22 à D25 : cités par le code, leur texte n'est pas encore ici

Le code de P3.5b renvoie à D22 (le trait `Systeme` et le transport), D23 (le banc de bout en bout, `make e2e` contre le Rust), D24 (la garde contre
les paniques de `rastertom12w`) et D25 (le profil release : `overflow-checks = true`, `panic = "unwind"`), mais ces quatre ratifications n'ont pas été
rédigées ici avec ce commit (P3.5b : `a92fbc7`, `71b0bec`). Elles sont dans « reste à porter » (§7) ; D26 à D28 ne les reprennent pas, elles s'y
appuient (D28 mesure le profil release de D25).

### D26 : la garde mémoire est dans le `Makefile`, pas dans `cargo`

**Décision.** Tout lancement lourd du périmètre (`make portes-rust`, `make differentiel`, le tirage de travaux, les bancs de HP, la tranche x86_64, les
tests de bout en bout, la mesure de performance) passe par `tools/garde-memoire.py LIMITE_MO DELAI_S -- commande`, avec des plafonds NOMMÉS dans le
`Makefile` (`GARDE_MO_*`, `GARDE_S_*`). Le garde lance la commande dans sa propre session, somme toutes les 0,25 s la mémoire de l'ARBRE (le
groupe ET les descendants par `ppid`, parce qu'un garde peut en contenir un autre), et tue le groupe au-delà du plafond ou du délai. Pour chaque
processus il lit DEUX mémoires et garde la plus grande : la résidente (RSS, `ps`) et l'EMPREINTE physique (`phys_footprint`, `proc_pid_rusage` de libproc),
qui compte aussi les pages que macOS a comprimées ou envoyées au swap. Codes de sortie :
97 mémoire, 98 délai, 99 le garde lui-même ; une commande qui sortirait elle-même avec l'un d'eux est rendue en 96. `--rapport` écrit un JSON
(pic comparé au plafond, pic résident seul, durée, raison d'arrêt, orphelins tués) que `make differentiel` garde à côté du rapport de chaque famille. `tests/diff/test_garde_memoire.py`
prouve : un gourmand est tué avant deux fois son plafond ; un dormeur est tué au délai ; un voisin hors du groupe et un voisin du même parent
SURVIVENT ; le garde extérieur voit le groupe du garde intérieur ; un signal reçu par le garde tue l'arbre ; et il lit `make -n` de chaque cible
lourde (`CIBLES_LOURDES`) pour exiger le garde sur chaque ligne `cargo`, `xtask`, `unittest` ou `banc-differentiel.py`. La cible `garde-temoin` est
le contrôle positif : un faux processus grossit sous le garde exact des cibles lourdes et DOIT être tué (code 97).

**Pourquoi.** Un test de chantier sans plafond mémoire a fait paniquer le Mac deux fois le 10/11/2026 (51 Go résidents à 00:02, 84 Go à 13:13). Un
plafond « posé quand on y pense » finit oublié ; dans le `Makefile`, la porte ne peut pas l'oublier. Les plafonds de départ (2 048 Mo par binaire de
test, 6 144 Mo pour une porte entière, 4 096 Mo pour une campagne) sont resserrés sur la MESURE (§P3.6 : pic réel de chaque famille de lancements, à côté
de son plafond) : toutes les familles du tirage tiennent à plus de deux fois leur pic (la plus lourde, `spool`, à 2,15 fois), deux lancements non (le jeu d'or à 1,83 fois
et le banc de travaux à 1,95 fois, sous le même plafond de 3 072 Mo) ; ce n'est pas caché. On ne relève jamais un plafond pour faire passer une porte : un garde qui tue est un résultat à lire, pas un réglage.

**Le RSS seul ne suffit pas (trouvé en fin de P3.6, corrigé dans un commit à part).** La première version du garde ne lisait que le RSS. En rejouant
`make portes-rust` pour la seconde fois de suite, la ligne `tests/diff` a rougi : le faux gourmand de `garde-temoin` (plafond du garde 64 Mo, plafond dur
du faux 256 Mo) a fini seul sur son plafond dur (code 3), sans que le garde l'arrête, et le garde n'avait jamais relevé plus de 39 Mo de RSS en 10 s. Le Mac
était alors sous forte pression de mémoire (swap à 17 Go sur 18, pages libres sous 100 Mo, charge de 22, d'autres sessions de travail dessus) : macOS
comprime et swape les pages d'un processus qui grossit, et un RSS sondé toutes les 0,25 s ne les voit plus. Mesuré ensuite sur le même faux, sous la même
pression : RSS jusqu'à 143 Mo selon `ps`, **empreinte physique 260 Mo**. C'est exactement la situation où un gourmand fait le plus de mal, et un garde
aveugle à ce moment-là « tient » son plafond sur le papier seulement. Le garde lit donc l'empreinte en plus, par processus, et retombe sur le RSS d'un
processus dont libproc est illisible (`tests/diff/test_garde_memoire.py`, `LectureDeLaMemoire` : cinq tests qui ne dépendent pas de la pression ; le témoin
du Makefile rejoue la règle en vrai). Conséquence sur les chiffres : les pics et les ratios de §P3.6 pris avant ce correctif sont des RSS (le rapport JSON
les garde sous `pic_rss_mo`) ; les lancements joués après portent aussi le pic d'empreinte (`pic_mo`), noté dans §P3.6. Rien n'a été relevé : tous les
plafonds sont inchangés. Avec l'empreinte la porte entière sort à 1 695 et 1 702 Mo là où le RSS n'en voyait que 1 437 et 1 489 : de 14 à 18 % de plus, sur
le même travail, et un lancement isolé a atteint 1 707 Mo d'empreinte pour 1 111 Mo résidents (+ 54 %).

**Alternative écartée : un `runner` cargo** (`target.<triple>.runner` dans `.cargo/config.toml`) qui envelopperait chaque binaire de test.
**Critère :** la porte ne doit pas pouvoir oublier la garde, et `cargo` doit rester `cargo`. Un `runner` ne couvre que les binaires que cargo lance
(ni cargo lui-même, ni `xtask`, ni les bancs Python), change ce que `cargo test`, `cargo run` et `cargo xtask` font pour tout le monde (le tirage
complet de `xtask` n'a pas le même plafond qu'un test), et se contourne en appelant le binaire à la main.

### D27 : un cas « comparé » est un cas compté des DEUX côtés

**Décision.** Chaque famille d'une campagne écrit un rapport (`build/campagne/<module>.json`, plus `.repro.json` pour la reproductibilité) qui dit
`demandés = comparés + refus voulus`, avec les écarts, les paniques du Rust et les incidents (un incident = le C mort sur un signal, un délai dépassé, le Rust
mort hors de ses garde-fous). La conformité est exigée par `cargo xtask campagne bilan` : un écart entre `demandés` et `comparés + refus voulus` est un
ÉCHEC, et les écarts, les paniques et les incidents valent ZÉRO. Le Rust est joué sous `catch_unwind` : une panique est comptée, jamais avalée ni
confondue avec un écart d'octets (la ligne `erreur interne du filtre` de la garde D24 est reconnue dans les travaux entiers hostiles). Un rapport ne
dispense de rejouer une famille (`cargo xtask campagne deja`) que s'il porte le MÊME commit, un arbre propre, les mêmes paramètres et un verdict
conforme : un arrêt (garde, redémarrage) coûte la famille en cours, pas les précédentes.

**Pourquoi.** « 500 000 cas » doit être une propriété mesurée, pas une intention : un banc qui saute des cas en silence passe pour vert.

**Alternative écartée : se fier au code de sortie de `xtask differentiel`.** **Critère :** un code 0 ne dit pas combien de cas ont été joués ; il
suffit d'une boucle qui rend plus tôt que prévu (ou d'un tirage qui produit moins de cas) pour qu'il reste 0.

### D28 : la performance se mesure en entrelacé, sur le binaire LIVRÉ, sans `sudo`

**Décision.** `cargo xtask perf` (`differentiel/perf.rs`, `make perf`) mesure six cas (page blanche, texte, bruit dense dont le flux JBIG dépasse
65 536 octets, photo tramée, travail de trois pages, recto-verso manuel de cinquante pages) sur le profil release de D25 :
le C et le Rust sont ENTRELACÉS (A, B, A, B…) et le C est REMESURÉ à chaque exécution ; au moins 30 lancements chauds par cas et par binaire,
médiane ET p95, durée par l'horloge monotone du banc (du `spawn` à la terminaison du processus, entrée alimentée par un tube comme cupsd le fait) ;
pic de mémoire (`maximum resident set size` et `peak memory footprint`) par `/usr/bin/time -l` dans des lancements à part ; « froid » = le PREMIER
lancement d'un exécutable NEUF (copié sous un autre nom, jamais lancé) après que le banc a lu un fichier plus gros que le cache raisonnable ; le
plancher du banc (lancer `/usr/bin/true` par le même chemin) est mesuré et publié ; la CHARGE de la machine (`sysctl -n vm.loadavg`, moyenne sur une minute) est lue au début et à la fin de
chaque cas et publiée à côté, et la table ne se dit « machine calme » que si elle reste sous la moitié des coeurs, sinon elle l'écrit en toutes lettres.
Le banc exige que le C et le Rust rendent les mêmes octets sur
chaque cas, sinon la mesure est sans objet. Les seuils du plan (Rust ≤ 1,2 x le C en durée, ≤ 1,5 x en mémoire, ≤ 2 s par page A4, spool de
cinquante pages ≤ 256 Mo) sont RAPPORTÉS avec leurs ratios, jamais fatals.

**Pourquoi.** Un chiffre à chaud ne dit rien du premier travail de la journée, un chiffre d'un seul côté ne dit rien du rapport, et un chiffre mesuré
sur une version de développement ne dit rien du binaire livré. `purge` demande root et est INTERDIT dans cette mission : si le premier lancement n'est pas
vraiment froid, `docs/PERFORMANCE.md` le dit (« premier lancement, cache non purgé »). Une machine partagée fausse les durées (la première mesure complète
a été prise avec une charge de 25 à 90 sur 10 coeurs) : la charge est donc un résultat de la mesure, au même titre que la médiane, et un seuil de durée
dépassé sur une machine qui n'est pas calme se rejoue avant d'être déclaré. Aucun chiffre n'est revendiqué avant d'être mesuré.

**Alternative écartée : étendre `tools/banc-differentiel.py --chrono`.** **Critère :** ce banc compare HP au C et ne connaît pas le Rust, il alimente le
filtre par un fichier plutôt que par un tube, il ne mesure pas la mémoire, et un outil de mesure doit tourner sous le même garde que le reste
(`make perf`) sans dépendre de Python pour la statistique.

### D29 : Linux x86_64 glibc est une cible éprouvée ; l'écriture du transport fait 512 octets partout

**Décision (11/11/2026).** `m12w-sys` compile sur macOS (arm64 et x86_64) ET sur Linux x86_64 glibc ; tout autre système (Linux arm64, musl, BSD)
reste un `compile_error!`, parce qu'on ne peut pas l'éprouver ici et qu'une disposition de structure devinée écrit à côté. Les valeurs propres à Linux
(`nfds_t` 64 bits, `sigset_t` de 128 octets, `struct sigaction` avec `sa_restorer`, `CLOCK_MONOTONIC` 1, `EAGAIN` 11, `SA_RESTART` 0x1000_0000,
`PIPE_BUF` 4096) ne sont pas lues dans des en-têtes de mémoire : la sonde C (`tests/diff/probe_sys.c`) les mesure avec `gcc` + glibc et
`tests/disposition.rs` les recoupe, comme pour macOS. `tools/build-linux.sh --cibles "test-rust e2e-rust golden-rust"` rejoue le tout dans un conteneur jetable
borné d'un hôte Docker distant (image `rust:1.99.1-slim-bookworm`, chaîne exacte de `rust-toolchain.toml` exigée, garde mémoire de D26 par `ps`/`procps`).

**La seule différence de comportement : `ECRITURE_MAX` vaut 512 partout.** Le C écrit par `PIPE_BUF` du système (512 sous macOS, 4096 sous Linux) ; sous
Linux le Rust écrit par 512. Une écriture de 512 octets après un `poll` d'écriture qui réussit ne bloque sur aucun système POSIX (512 est le `PIPE_BUF` minimal
garanti) ; le flux d'octets est le même ; la différence est de 8 fois plus d'appels `write` par page sous Linux, sans effet devant l'imprimante. En échange, les
tests du transport (un faux tuyau « prêt dès qu'il reste `ECRITURE_MAX` octets », des bornes de 700 ms, une grâce d'arrêt de 2 000 ms) disent la même chose sur les
deux systèmes : mesuré le 11/11, neuf d'entre eux échouaient sous Linux tant que la taille suivait le système. Sous macOS, aucune différence.

**Alternative écartée : suivre `PIPE_BUF` du système, comme le C, et paramétrer les neuf tests.** **Critère :** le C n'a qu'une seule preuve de ce comportement
(macOS) ; suivre le système demandait deux jeux d'attentes pour la même logique, sans gain d'octets ni de sûreté.

**Ce que Linux a prouvé le 11/11, et ce qu'il n'a pas encore prouvé.**

| Cible Linux (Debian 12, gcc 12.2, rustc 1.99.1) | Résultat |
|---|---|
| `test-rust` (tests des crates, debug puis release) | vert |
| `e2e-rust` (143 tests de bout en bout contre le filtre Rust) | **143 tests, OK, 4 sautés** : les 4 sont la classe réservée à macOS (`skipUnless(sys.platform == "darwin")` : le modèle de tuyau où `poll()` n'annonce `POLLOUT` qu'à `PIPE_BUF` octets libres), donc 139 tests joués |
| `golden-rust` (jeu d'or contre les sorties de HP) | **309 identiques, 8 refus voulus, 0 écart** |

Les deux dernières lignes viennent d'un rejeu sur un hôte calme (charge 1 min de 22 à 28 sur 20 coeurs, au lieu de 100 à 170 aux essais précédents). Ce rejeu a suivi trois
essais qui n'avaient pas abouti : deux coupés par la sonde Gitea de l'hôte saturé avant d'avoir joué `golden-rust` (c'est son rôle), et un `e2e-rust` à 142 verts sur 143,
dont l'échec, `test_every_accepted_byte_restarts_the_bound` (le filtre sorti avant 0,9 s alors que la borne est de 1,5 s), **ne s'est pas reproduit**. Je ne l'ai pas
expliqué par une mesure : la lecture la plus simple est qu'un test qui dort 0,9 s a dormi bien plus sur un hôte à charge 100, mais le message d'échec instrumenté
(sommeil réel, stderr du filtre) n'a pas eu à servir. S'il échoue de nouveau, ce message dira si c'est le test ou le filtre.

Les 4 tests sautés (classe `Epilogue` de `tests/e2e/test_wait.py`) couvrent la clôture de l'épilogue par `poll()` dans un tuyau qui n'annonce l'écriture qu'à `PIPE_BUF`
octets libres : leur objet n'est donc prouvé de bout en bout que sous macOS. Pas d'imprimante : le chemin USB réel reste celui du Mac. Le banc de performance
(`make perf`, `/usr/bin/time -l`) est un banc du Mac et deux de ses tests, qui jouent `mesurer_cas` en entier, sont réservés à macOS. `aarch64` Linux n'est pas éprouvé.

### D30 : deux défauts HÉRITÉS du filtre C, trouvés à la revue terminale (11/11/2026) et corrigés dans les DEUX filtres

La revue terminale (une relecture externe unique sur le diff cumulé, relue et rejouée par le mainteneur) a trouvé deux défauts qui existaient déjà dans le C et que le Rust
reproduisait à l'octet, parce que le différentiel compare le Rust au C : un défaut commun passe. Les deux sont corrigés dans le C ET dans le Rust, donc
**ce n'est pas une différence voulue** (§5) : les deux filtres restent identiques entre eux, et différents du C d'avant.

**1. Le canal retour était testé APRÈS l'ouverture du fichier raster.** Le filtre se lance de deux façons : par cupsd (`argv[6]` absent, entrée sur le
descripteur 0, canal retour sur le descripteur 3) ou à la main, ou par `cupsfilter`, avec un fichier en `argv[6]`. Quand le descripteur 3 est fermé (le cas de la
ligne de commande), `open(argv[6])` rend le plus petit numéro libre, c'est-à-dire 3. Le test « le descripteur 3 est-il ouvert ? » (`back_channel()` en C,
`drapeaux_descripteur(RETOUR)` en Rust) passait ensuite, et le fichier raster devenait le « canal retour » : le transport le sondait et en LISAIT des octets (le
décalage de lecture est partagé avec l'entrée) comme des réponses de l'imprimante. Mesuré sur un fichier de trois pages : `ERROR: page 2 : flux raster tronqué`, code 1,
14 674 octets sortis au lieu de 15 350 (sur stdin ou avec le descripteur 3 ouvert : 15 350, code 0) ; quand la coupure tombait entre deux pages, une page manquait SANS
erreur. Correctif : le canal retour se décide AVANT d'ouvrir le fichier (`main.c` `main()`, `hote::principal`). Épreuve : `test_main.py`
`test_file_argument_with_closed_fd3_equals_stdin`, qui a échoué sur l'ancien C et sur l'ancien Rust avant le correctif, joue la même entrée sur stdin, par `argv[6]` avec
le descripteur 3 fermé et par `argv[6]` avec le descripteur 3 sur `/dev/null` (le contrôle positif : le chemin qui marchait déjà). Pourquoi rien ne l'avait vu : les bancs
de `make golden` et de performance posent le descripteur 3 (`3</dev/null`), et le seul test de fichier en `argv[6]` ne portait qu'une page de 120 x 60. Portée : sous cupsd
le descripteur 3 est ouvert quand le backend a un canal retour (mesuré le 27/10, `docs/INSTALL.md`), donc le défaut touchait le lancement à la main et `cupsfilter`, pas
le chemin d'une impression par cupsd que nous avons observé ; je n'ai pas prouvé qu'aucune configuration de cupsd ne ferme le descripteur 3 en passant un fichier en `argv[6]`.

**2. SIGTERM restait ignoré tant que l'imprimante parlait.** Dans la boucle d'écriture (`write_all` en C, `Transport::boucle` en Rust), le drapeau d'arrêt n'était relu
qu'à trois endroits : en tête de tour quand une partie du tampon est déjà partie (la grâce de 2 s), après un `poll` interrompu (EINTR) et après un `poll` à zéro
descripteur prêt. Un SIGTERM arrivé ENTRE deux `poll`, avec la sortie bouchée et un backend qui écrit sans cesse sur le canal retour, ne passait par aucun des trois :
chaque `poll` rendait « prêt » grâce au canal, jamais zéro ni EINTR. Correctif : la branche « sortie non écrivable » relit le drapeau quand rien du tampon n'est parti
(`n == total`), même règle qu'aux deux autres sorties ; quand une partie est partie, la grâce de 2 s en tête de tour s'applique déjà. Épreuve : `transport::tests::
un_canal_retour_bavard_ne_cache_pas_sigterm_quand_rien_n_est_parti` (1 500 ms avant le correctif, 10 ms après) et `test_emit.c`
`scenario_stop_while_the_back_channel_keeps_talking` (5 550 ms avant, sous 300 ms après). Gravité réelle : limitée (il faut une imprimante qui bavarde sans avaler, pendant que
cupsd annule) mais pas nulle : l'annulation attendait alors la borne d'attention, 600 s par défaut (`durees.rs`), ou sans fin si la borne est désactivée ; corrigé parce que le coût est de six lignes par filtre.

**Ce que cela dit de la méthode.** Le différentiel prouve « le Rust fait comme le C », pas « le C a raison » : un défaut du C survit au différentiel. La revue
terminale avec un second modèle est ce qui l'a sorti, et le test de bout en bout qui lance le binaire comme un humain le lance (sans descripteur 3) manquait.

## 5. Différences voulues

Ce que le Rust ne reproduit PAS, ou reproduit autrement, et pourquoi. Le différentiel ne tire jamais de cas dans ces zones, ou
les écarte explicitement ; aucune n'est un écart silencieux.

| Zone | C | Rust | Pourquoi |
|---|---|---|---|
| NUL dans un message ou une raison de journal | la chaîne s'arrête au NUL (un message C n'en porte pas) | le NUL est un contrôle, rendu `?` | le domaine du C n'a pas de cas équivalent ; le générateur ne tire jamais de NUL, xtask refuse une entrée qui en porte (`refuser_nul`) ; `jusqu_au_nul` donne la coupe du C à qui la voudrait |
| Plafond du nombre d'options | aucun (le C alloue) | aucun, mais toute allocation passe par `try_reserve` : `NoMem` propre au lieu d'un abort | R13 ; `argv` est déjà borné par `ARG_MAX` côté système |
| UTF-8 | non validé (octets) | non validé (octets) | identique ; dit ici pour qu'on ne « corrige » pas |
| Contenu du refus de PPD | le C n'écrit aucun message dans `ppdmin.c` : `main.c` écrit « PPD « chemin » : <texte du code> » | le « message » du module est le code et son texte | la structure partielle remplie avant un refus n'est pas lue par le filtre |
| Appels avec pointeur nul (`E_ARG`) | possibles | impossibles : une référence n'est pas nulle | le type fait le travail ; `Erreur::Arg` ne subsiste que parce que la table C l'a |
| Tranche `x86_64` | machines Intel réelles | sous Rosetta seulement | pas d'Intel à disposition |
| Taille d'une écriture du transport (`WRITE_CHUNK`, `ECRITURE_MAX`) | `PIPE_BUF` du système : 512 sous macOS, 4096 sous Linux | 512 sur tous les systèmes | D29 : le flux d'octets est identique ; 512 est le minimum que POSIX garantit atomique, donc jamais bloquant après un `poll` d'écriture, et le comportement du transport (bornes, grâce d'arrêt, tuyau « plein » du faux système) se prouve une fois pour toutes. Sous macOS, aucune différence |
| Appels de `page` et de `raster` avec pointeur nul (`E_ARG` pour `h`, `p`, `g`, `r`, `row`, `have`, `out` nuls) | possibles | impossibles | une référence n'est pas nulle ; seul `Arg` pour une ligne de longueur ≠ `cupsBytesPerLine` subsiste |
| `have` + `h` de `m12w_raster_next` | deux sorties, `h` non lue si `have` = 0 | `Result<Option<EnTete>, Erreur>` | le type dit « pas de page » ; le différentiel écrit `have` = 0 pour une erreur, comme le C |
| `*why` de `m12w_page_from_hdr` | pointeur vers une chaîne statique, facultatif (`NULL` accepté) | `Refus::pourquoi: &'static str`, toujours présent | une raison sans allocation ; le « facultatif » n'a plus d'objet. Le texte est comparé au caractère près |
| Structure partielle d'un refus (`m12w_geom`, `m12w_page`) | remplie à moitié, jamais lue | pas rendue | le différentiel ne la décrit pas : le C ne promet rien de son contenu |
| `tuile` (pointeur de table) | `m12w_seuils` | `ModeTramage` (401 ou 1) | D9 : le C compare l'identité du pointeur, réduite au mode ; les octets des tables sont dans `tuiles` (P3.3, D11), la `Page` ne porte toujours que le mode |
| `m12w_raster_open_mem` / `_chunked` / `_fd` | trois fonctions | `SourceMemoire::{new, par_morceaux}`, `SourceEnPanne`, et l'enveloppe fd en P3.5 | D8 |
| Flux du jeu d'or | 317 flux entiers (3,4 Go) rejoués par `make golden` | seulement la TÊTE de chacun (1 800 octets pour `page`, 96 Kio pour `raster`) ; les 317 flux ENTIERS sont rejoués par `travail` (P3.4, D18) contre le vrai binaire C, et les 309 qui aboutissent contre HP | volume ; le binaire Rust (P3.5) rejouera `make golden` lui-même |
| Générateur de tirage de `diff_raster.c` et de `diff_encode.c` | `tweak_field`, `reshape_pages`, coupures et `CHUNKS` étaient `static` dans `fuzz_raster.c` | UNE copie, dans `tests/fuzz/fuzz.h` (derrière `FZ_RASTER_GEN`), employée par `fuzz_raster.c`, `diff_raster.c` et `diff_encode.c` | D15 : les deux copies de P3.2 ont disparu ; le comportement du fuzz est prouvé identique (sha256 du flux tiré, `make fuzz-smoke`) |
| Appels avec pointeur nul de `buf`, `halftone`, `jbigw`, `zjs` et `encode` (`E_ARG` pour `b`, `gray`, `out`, `bitmap`, `items`, `payload`, `p`) | possibles | impossibles : références et tranches | le type fait le travail. `Arg` ne subsiste que pour ce que le type ne dit pas : `xd` nul ou non multiple de 128, `yd` nul, charge qui n'est pas un multiple de 4 |
| Longueur du bitmap passé à `m12w_encode_page_chunks` | un pointeur ; le C suppose `bitmap_bytes` octets lisibles, sans pouvoir le vérifier | une tranche, qui DOIT faire exactement `xd / 8 x yd` octets : sinon `Arg`, rien d'écrit (`un_bitmap_de_la_mauvaise_taille_n_ecrit_rien`) | une tranche porte sa longueur, le Rust la contrôle avant de franchir la frontière FFI ; le différentiel ne tire pas ce cas côté C (comportement non défini là-bas) |
| `econo` | `int`, vrai si non nul | `bool` | `job.c` ne le calcule que de l'option `EconoMode` ; le triple différentiel reprend sa règle (présente et différente de `false`, sans égard à la casse) |
| Causes d'un `M12W_E_JBIG` | indistinctes | `ErreurJbig::{Arg, Plafond, SansEnTete, Memoire, BlocInvalide}` ; `erreur_du_codeur` rend `Erreur::Arg` pour `Arg` et `Erreur::Jbig` pour les quatre autres | le code d'erreur rendu est celui du C ; la cause fine ne sert qu'au diagnostic et aux tests de `m12w-sys` |
| `unsafe` dans `m12w-sys` | (sans objet) | `unsafe_code = "deny"` au niveau du crate, UN `#![allow(unsafe_code)]` dans `liaison_jbig.rs` ; `forbid` reste sur `m12w-core` | D14 : `forbid` ne se lève pas fichier par fichier, `deny` oui ; la liste des fichiers autorisés est relue par `xtask verifier` |
| JBIG-KIT | `third_party/jbig` compilé par le `Makefile` (`build/jbig.o`, `build/jbig_ar.o`) | le MÊME source, compilé par `m12w-sys/build.rs` (D13) en `libjbig.a` par tranche | le différentiel `jbig` prouve la LIAISON (réglages, rappel, plafond, assemblage), pas JBIG1 lui-même : les deux côtés appellent le même code |
| Ordre des pages d'un recto-verso | décidé par `job.c` | décidé par `duplex` (P3.4, fait) | le triple différentiel de P3.3 compare ces 18 cas comme le même ENSEMBLE de pages et les liste par nom (58 pages) ; le codage d'une page, lui, est comparé à l'octet ; l'ORDRE est comparé par `duplex` et par `travail` (flux entier, contre HP pour les nombres pairs) |
| Écrire dans un flux coupé (`torn`) | `m12w_emit_write` rappelle `write` ; `torn` n'est lu que par `finish` | `Flux::ecrire` refuse (`Io`) SANS appeler la sortie ; `page`, `pause` et `terminer` aussi | une écriture de plus dans un chunk à moitié écrit recollerait un `END_DOC` ou un épilogue à des données de page. Sur un fichier plein (le modèle du différentiel) le C échoue de lui-même : les octets sont les mêmes, le différentiel ne le voit pas ; le test d'unité `un_flux_coupe_ne_rappelle_jamais_la_sortie` est son seul témoin (mutant 10b) |
| Page vide sur un flux coupé | `emit_write` avec `n` = 0 réussit | réussit aussi (`ecrire(b"")`, `page(b"")`) | identique ; dit ici parce que la garde du flux coupé vient APRÈS le test de longueur nulle |
| `write` rend 0 | la boucle `poll`/`write` continue, la borne d'immobilité tranche | `Ok(0)` d'une `Sortie` = `Io` | sans horloge dans la tranche, une sortie qui n'avance pas ne peut pas être attendue ; P3.5 garde les bornes dans le transport et ne rend jamais `Ok(0)` |
| Appels avec pointeur nul de `pjl`, `job`, `duplex`, `spool` et `emit` (`ARG` pour `buf`, `out`, `title`, `ppd`, `job`, `order`, `count`, `data`, `e`, `p` nuls, `check_settings(NULL, 3)`) | possibles | impossibles : références et tranches | le type fait le travail. Le différentiel `duplex` JOUE les pointeurs nuls côté C (il écrit `ARG` sans appeler le Rust et vérifie que le C est du même avis) ; `spool` joue le mode « pointeur interdit avec une longueur supérieure au plafond » pour garder l'ORDRE des refus sans fabriquer une page de 256 Mio |
| Diagnostics de `m12w_job_make` | lignes `WARNING:` et `ERROR:` écrites sur stderr | rendues à l'appelant par une fermeture (une ligne par appel) | pas de stderr dans le cœur ; le différentiel `job` compare le journal exact ; `traitement` les transmet aux `Crochets` |
| Première page de `m12w_emit_begin` | `begin(e, job, first_page)` lit `DMCOLLATE` dans la page | `Flux::debuter(&Travail, assemblage: u32)` | seule la collation de la première page entre dans le préambule ; ne pas passer toute la `Page` garde le flux indépendant de `page` |
| Copie ou prise du spool | `m12w_spool_add(data, len)` COPIE | `Spool::ajouter(Tampon)` PREND la page (D17) | mêmes plafonds, même ordre de refus, mêmes `bytes` (somme des LONGUEURS). Réserve : la capacité d'un `Tampon` peut atteindre le double de sa longueur, donc la mémoire réelle d'un spool plein peut approcher le double du plafond d'octets. MESURÉ en P3.5a (50 pages A4 600 dpi, recto-verso manuel) : somme des capacités / octets copiés par le C = 1,275 sur un travail varié, 1,334 à parts égales, 1,732 en texte seul, 1,954 pour la pire page (en-tête de `spool.rs`) ; le critère de 1,5 sur un travail varié est tenu, la page n'est donc pas ajustée à l'admission ; T10 mesure la mémoire réelle du processus |
| Préambule en deux écritures (la porte) | `emit` coupe le préambule en deux quand une porte est posée | UNE écriture ; `flux::coupe_du_preambule` rend le point de coupe | la porte (`ECHO`, jeton, canal retour) est du transport : P3.5 fera les deux écritures avec ce point de coupe, déjà comparé au C (PURE) |
| Raison ou jeton de `printer` portant un NUL | `m12w_printer_pose`, `m12w_printer_set_token` lisent une CHAÎNE : elle s'arrête au NUL | une suite d'octets : un NUL est hors de `[a-z-]` (raison) ou de `[0-9A-Za-z_-]` (jeton), donc refusé | le domaine du C n'a pas de cas équivalent ; le générateur ne tire jamais de NUL. L'analyseur des trames, lui, reçoit des octets dont des NUL et est comparé au C là-dessus (`ustatus::tests::les_octets_binaires`, le tirage) |
| Durée négative (`m12w_printer_say_write_timeout` avec une limite `< 0`) | un `int` signé : le C écrit « 0 ms » | `Duree` est non signée : la valeur n'existe pas | la configuration ne produit jamais de durée négative (plancher à 50 ms, D21) ; le différentiel traduit la limite négative de l'aide C en 0 avant d'appeler le Rust |
| Pompe ou arrêt `NULL` | un pointeur de fonction nul : pas de canal retour (fermé d'emblée) ou jamais d'arrêt | `SansPompe` et `SansArret`, deux types sans état | le type dit « pas de pompe » ; le différentiel JOUE les deux (un bit du mode de chaque appel passe `NULL` côté C) |
| Pompe qui REND les octets (D19) | `pump(ctx, delay_ms)` rappelle `m12w_printer_feed` PENDANT l'attente et rend 1, 0 ou -1 | `Pompe::tour(delai_ms)` rend `Tour::{Octets(&[u8]), Rien, Ferme}` ; l'imprimante donne elle-même les octets à son analyseur | personne ne rappelle personne, donc aucun état partagé. **Le cas « des octets ET la fermeture dans un même appel » n'a pas de traduction** : voir D19, Prix |
| Preuve de vie (D20) | `#if M12W_PROBE_BY_ECHO` : une branche compilée | `Preuve::{Echo, Trame}`, paramètre de `Imprimante::avec_preuve` | les deux branches sont jouées par la porte (`printer` et `printer_trame`) ; `xtask verifier` recoupe le défaut avec le `#define` |
| `m12w_printer_init` (lecture du vrai environnement, horloge `m12w_now_ms`, `stderr`) | une fonction qui lit l'environnement du processus et prend l'horloge réelle | `Imprimante::nouvelle(durees, langue, horloge, journal)` reçoit tout ; `Durees::charger(env)` reçoit la FONCTION d'environnement | pas de descripteur, pas d'horloge réelle ni d'environnement dans le cœur ; P3.5b lui donnera `std::env::var`, `clock_gettime` et `stderr`. `armer` (le jeton d'exécution) est PUR : le pid, l'heure et le compteur lui sont donnés |
| Tableau de huit raisons posées | un tableau fixe, sans allocation | un `Vec` plafonné à huit (`RAISONS_MAX`) : la neuvième est refusée comme en C | la borne est la même et le différentiel la joue (mutant « `>` au lieu de `>=` » vu, 10 écarts) ; le Rust n'a pas besoin de se priver d'allocation pour la tenir |
| Modèle de pompe du fuzz C | `fuzz_printer.c` ne fait passer le temps qu'à `timeout > 0` | l'aide du différentiel (comme le vrai `m12w_emit_pump`) laisse passer un tick à CHAQUE retour oisif | le monde du différentiel suit la pompe RÉELLE ; le fuzz C reste en place avec son modèle |

## 6. Table de correspondance des tests C (R16)

Chaque test C d'`erreurs`, `journal`, `options`, `ppd`, `page`, `raster`, `halftone`, `buf`, `zjs`, `jbigw`, `encode`, `pjl`, `job`, `duplex`, `spool`, `ustatus`, `states`, `printer` et du banc `golden_jbig` (et de `fuzz_raster.c` et `fuzz_printer.c`), plus la partie COMPOSITION de `test_emit.c`, a ici une ligne : son équivalent Rust, la donnée qu'il porte, ou la
raison pour laquelle il est abandonné. **Aucun test C n'est supprimé** (`tests/unit/` et `tests/fuzz/` ne changent pas) : ils
restent l'oracle tant que le C vit.

| Test C | Équivalent Rust | Donnée portée / raison |
|---|---|---|
| `test_ppdmin.c` `hp_cases` | `ppd::tests::le_sous_ensemble_hp_se_lit` | le texte `HP` de `tests/unit/hp_ppd.h` recopié ; les deux options, défauts, choix, gabarits, `trouver_choix("true")` = `True`. `find_choice(NULL, …)` et `find_choice(&p, NULL)` abandonnés : pas de pointeur nul en Rust, le choix vide est `trouver_choix(b"")` |
| `test_ppdmin.c` `real_ppd_if_present` | différentiel `ppd`, corpus réel + cas à la main `LOAD` | le PPD système de la file HP, joué en préfixes et aux frontières de ligne ; le C sortait en silence si le fichier manquait, le Rust annonce son absence sur stderr |
| `test_ppdmin.c` `format_cases` | `ppd::tests::{les_fins_de_ligne_crlf_et_cr_seul, sans_gabarit_pjl_le_ppd_est_valide_et_vide, l_ordre_du_fichier_ne_change_pas_le_resultat, un_nom_plus_long_qui_commence_pareil_n_est_pas_confondu, une_ligne_demesuree_est_ignoree_sans_deborder}` | les mêmes textes (HP transformé en CRLF puis en CR seul, la ligne de 99 999 octets) ; les cas à la main 4094 à 4097 octets de `diff_ppd.c` en plus |
| `test_ppdmin.c` `refusal_cases` | `ppd::tests::{les_refus_ont_le_code_du_c, les_plafonds_donnent_range, un_fichier_absent_donne_io_un_dossier_aussi, un_fichier_trop_gros_donne_range}` | les huit refus `E_PPD`, gabarit trop long / 9 options / 17 choix / fichier > 1 Mio = `E_RANGE`, fichier absent = `E_IO`. `E_ARG` pour `parse(…, NULL)` et `load(NULL, …)` abandonnés : pas de pointeur nul |
| `test_job.c` `defaults`, `pjl_options`, `econo`, `sides`, `title` | **portés en P3.4 : voir les lignes `test_job.c` en fin de table** ; côté options, la lecture des chaînes : `options::tests::{un_booleen_se_lit_true_et_son_contraire_no_false, la_consultation_ignore_la_casse, les_guillemets_et_les_echappements}` | ces tests exercent `m12w_job_make`. Les CHAÎNES D'OPTIONS qu'ils emploient (`pjlDensity=5`, `nopjlJamRecovery`, `pjlDensity='4' foo='a b c'`, l'injection `3\ \@PJL\ JOB\ NAME=pirate`, les variantes d'`EconoMode`) sont dans le corpus à la main `HAND[]` de `diff_options.c` : leur lecture par la vraie libcups est comparée à l'octet |
| `test_job.c` `refused_non_setting_template`, `refused_template` | **portés en P3.4 : voir la ligne `refused_*` en fin de table** ; côté PPD : le différentiel `ppd` (gabarits `TEMPLATES[]`) | ces tests n'emploient `m12w_ppd_parse` que comme mise en place (`CHECK_EQ(parse(...), M12W_OK)`) : le lecteur garde le gabarit en octets opaques, le refus du gabarit est celui de `job`, porté par `travail` (P3.4) |
| `test_states.c` `errors_enum` | `erreurs::tests::{les_codes_sont_ceux_du_c_dans_l_ordre, aucun_texte_ni_nom_en_double, le_code_zero_et_les_inconnus_ont_leur_texte}` + différentiel `erreurs` + `xtask verifier` | la dernière valeur (`TIMEOUT`), aucun texte en double, « erreur inconnue » pour la suivante ; le différentiel rejoue chaque code et 20 000 valeurs au hasard contre `m12w_strerror` ; `verifier` relit `src/errors.h` |
| `test_printer.c` `log_lines` | `journal::tests::{les_quatre_niveaux_ont_leur_prefixe, les_controles_deviennent_des_points_d_interrogation, info_vide_n_a_pas_d_espace, une_raison_ne_ressemble_qu_a_media_needed, les_lignes_d_etat_posent_ou_retirent}` + différentiel `journal` | les lignes `STATE: +media-needed-error`, `INFO:`, `DEBUG:`, la neutralisation de `\n`, `\r`, ESC, la borne de raison 47/48, les raisons refusées (corpus à la main d'`op` 6, 7, 8). La capture de stderr (`cap_begin`/`cap_end`) est abandonnée : le module rend les octets, `ecrire_ligne` les écrit dans le flux qu'on lui donne |
| `test_ustatus.c` `real_frames`, `real_frames_p5` | `ustatus::tests::{les_trames_reelles, les_trames_reelles_du_27_10, les_captures_reelles_du_dossier_retour_reel}` + différentiel `ustatus` (corpus réel) | les trames mesurées du 26 et du 27/10, puis TOUTES les captures de `tests/unit/retour-reel/` lues du dossier (d'un bloc, octet par octet) ; le différentiel les coupe à chaque position |
| `test_ustatus.c` `chunk_independent`, `chunking` | `ustatus::tests::le_decoupage_ne_change_rien` + différentiel `ustatus` | le résultat ne dépend pas du découpage ; l'entrée du différentiel EST le découpage, tiré par le générateur (10 plans de découpe pour les trames à la main) |
| `test_ustatus.c` `two_frames_in_one_read` | `ustatus::tests::deux_trames_dans_une_lecture` | deux trames dans un même morceau : deux évènements, dans l'ordre |
| `test_ustatus.c` `a_rejected_frame_leaves_nothing_behind` | `ustatus::tests::une_trame_rejetee_ne_laisse_rien_derriere_elle` | une trame refusée ne déteint ni sur la suivante ni sur le jeton |
| `test_ustatus.c` `ff_closes_the_frame` | `ustatus::tests::le_ff_clot_la_trame` | le saut de page ferme la trame, un nouvel en-tête avant lui l'abandonne (une trame mal formée de plus) |
| `test_ustatus.c` `garbage_outside_frames` | `ustatus::tests::le_bruit_hors_des_trames` | les octets hors trame sont ignorés, comptés en lignes jetées |
| `test_ustatus.c` `code_values` (`code_case`) | `ustatus::tests::les_valeurs_de_code` | chaque valeur de `CODE=` du C avec son verdict (valide, illisible, ambigu, absent) |
| `test_ustatus.c` `online_values` | `ustatus::tests::les_valeurs_de_online` | `ONLINE=` vrai, faux, inconnu, répété |
| `test_ustatus.c` `hostile_titles` | `ustatus::tests::les_titres_hostiles` | `NAME=` et `DISPLAY=` ne sont ni lus ni copiés : un titre qui contient un en-tête, un `CODE=` ou un NUL n'agit pas |
| `test_ustatus.c` `binary_bytes` | `ustatus::tests::les_octets_binaires` | tous les octets de 0 à 255, dans et hors des trames : aucun effet de bord |
| `test_ustatus.c` `line_cap`, `lines_cap`, `lines_cap_with_long_lines` | `ustatus::tests::{le_plafond_de_ligne, le_plafond_de_lignes, les_lignes_jetees_comptent_dans_le_plafond}` + mutant « lignes par trame `>` » vu (32 écarts) | 128 octets par ligne, 32 lignes par trame, les lignes trop longues comptées dans le plafond |
| `test_ustatus.c` `job_frames` | `ustatus::tests::les_trames_de_travail` | `START`, `END`, `CANCELED`, `RESULT=`, `PAGES=` |
| `test_ustatus.c` `echo_token_valid`, `echo_frames` | `ustatus::tests::{la_definition_unique_du_jeton, les_trames_d_echo}` + mutant « jeton de 39 octets » vu (97 écarts) | `[0-9A-Za-z_-]`, 1 à 40 octets, une seule définition du jeton valide ; les trames d'écho |
| `test_ustatus.c` `sink_and_counters`, `noise` | `ustatus::tests::{la_fermeture_et_les_compteurs, du_bruit_a_graine_fixe}` + différentiel `ustatus` (tirage) | les compteurs saturent ; le bruit à graine fixe est remplacé, en plus, par 200 000 cas tirés comparés au C |
| `test_states.c` `table_facts`, `range_bounds`, `fallback` | `states::tests::{les_faits_de_la_table, les_bornes_des_plages, le_fourre_tout}` | les entrées de la table, les bornes de chaque plage, le « fourre-tout » des codes non listés |
| `test_states.c` `oracle`, `sweep` | `states::tests::{oracle, le_balayage_de_tous_les_codes}` + différentiel `states` (100 000 codes x 3 `ONLINE` x 2 langues, voisins des bornes, extrêmes) | l'oracle du test C recopié, tous les codes de 0 à 99 999 ; mutant « `<` au lieu de `<=` dans la recherche » vu (2 840 écarts) |
| `test_states.c` `table_invariants` (`text_clean`, `valid_utf8`, `mentions_a_button`, `reason_charset_ok`) | `states::tests::{texte_propre, mentionne_un_bouton, raison_bien_formee, les_invariants_de_la_table}` | pas de contrôle dans un texte, UTF-8 valide (un `&str`), aucun texte qui nomme un bouton, jeu de caractères des raisons |
| `test_states.c` `texts_follow_the_language`, `language_matrix` | `states::tests::{les_textes_suivent_la_langue, la_matrice_de_langue, le_nul_coupe_la_valeur_comme_en_c}` + différentiel `states` (13 valeurs de langue sur `LC_ALL`, `LC_MESSAGES`, `LANG` : 2 197 cas) | « fr », « `fr_FR.UTF-8` », « `fr_CA` », « fr@euro » -> français, le reste -> anglais ; la valeur est coupée au NUL comme une chaîne C |
| `test_printer.c` `durations`, `environment` | `durees::tests::{les_noms_et_les_defauts, la_table_de_la_documentation_est_celle_du_tableau, lire_borne_ou_rend_le_defaut, charger_ne_demande_que_les_sept_variables, avec_ne_borne_pas}` + `xtask verifier` + différentiel `printer` (sept durées par cas) | les sept noms, défauts, plancher, plafond ; `lire` pure (chiffres seuls, `-` éventuel, bornée) ; `charger` reçoit la FONCTION d'environnement. **`m12w_printer_init` lit le vrai environnement : hors du banc par construction** (P3.5b lui donnera `std::env::var`) ; une durée négative du banc C n'existe pas en Rust |
| `test_printer.c` `real_capture_job`, `real_capture_others`, `real_capture_p5` | `printer::tests::{la_capture_reelle_d_un_travail_manuel, les_autres_captures_reelles}`, `printer::tests::fin::la_capture_reelle_p5` + différentiel `printer` (corpus réel : chaque capture, quatre vies complètes, chaque chronologie à ses heures réelles) | les captures de `tests/unit/retour-reel/` jouées telles quelles, avec les lignes écrites attendues |
| `test_printer.c` `change_only_and_replace`, `unknown_codes`, `unknown_code_repeated_after_a_known_state`, `jobs_and_pages_say_nothing` | `printer::tests::{on_n_ecrit_qu_au_changement, les_codes_inconnus, un_code_inconnu_repete_apres_un_etat_connu, les_jobs_et_les_pages_ne_disent_rien}` | on n'écrit qu'un changement, un code inconnu est dit une fois, un JOB ou une PAGE ne produit aucune ligne |
| `test_printer.c` `debounce` | `printer::tests::l_anti_rebond` + `printer::tests::etat::les_bords_de_l_horloge_et_du_differe` + mutant « rebond `>` au lieu de `>=` » vu (703 écarts) | le différé, son remplacement, son échéance exacte |
| `test_printer.c` `line_cap`, `table_full_through_events` | `printer::tests::{le_plafond_de_lignes, le_tableau_des_raisons_posees}`, `printer::tests::etat::le_tableau_des_raisons_plein_vu_par_les_evenements` + mutants « plafond de lignes `<` » (463 écarts) et « raisons `>` » (10 écarts) vus | 200 lignes, la ligne `DEBUG:` qui l'annonce ne compte pas, le retrait final passe outre ; huit raisons posées, la neuvième refusée |
| `test_printer.c` `channel_closed`, `closed_through_every_wait` | `printer::tests::le_canal_ferme_ecrit_le_dernier_etat`, `printer::tests::fin::la_fermeture_est_dite_par_chaque_attente` | un canal fermé écrit l'état différé ; chaque attente le dit à sa façon |
| `test_printer.c` `reasons_table` | `printer::tests::chaque_raison_de_la_table_avec_son_texte_en_anglais_et_en_francais` | chaque raison de la table, ses deux langues |
| `test_printer.c` `hostile_input` | `printer::tests::rien_de_ce_que_dit_l_imprimante_n_atteint_le_journal` | un titre piégé, un `DISPLAY` qui cherche à fabriquer une ligne `STATE:` : rien n'atteint le journal |
| `test_printer.c` `noise`, `clock_and_pending_edges` | `printer::tests::etat::{le_bruit_ne_casse_rien, les_bords_de_l_horloge_et_du_differe}` + différentiel `printer` (soupe d'appels tirée) | le bruit à graine fixe est remplacé, en plus, par 200 000 scripts tirés comparés au C |
| `test_printer.c` `tokens`, `echo_real_capture` | `printer::tests::sonde::{les_jetons, la_capture_reelle_de_l_echo}`, `printer::tests::etat::le_jeton_d_execution_est_toujours_valide` | le jeton imposé, armé, refusé s'il est mal formé ; `armer` est PUR (pid, heure, compteur donnés) |
| `test_printer.c` `probe_answers`, `probe_by_frame_fallback` | `printer::tests::sonde::{la_sonde_repond, la_sonde_par_trame}` + différentiel `printer` ET `printer_trame` | la sonde répond à l'écho au bon jeton (`Echo`) ; toute trame d'état valide suffit (`Trame`, D20) |
| `test_printer.c` `probe_mute`, `probe_deadline_edges` | `printer::tests::sonde::{la_sonde_muette_dit_son_message_doux_puis_son_erreur, la_sonde_muette_et_ses_durees, les_bords_de_l_echeance_dure}` + mutant « échéance dure `>` » vu (4 118 écarts) | le message doux à 5 s, l'erreur à 45 s, avec d'autres durées, aux bords |
| `test_printer.c` `probe_soft_info_replaced_by_state`, `probe_soft_message_kept_by_the_cap_stays_ours`, `retract_clears_the_info_of_the_shown_reason` | `printer::tests::sonde::{le_message_doux_remplace_par_un_etat, le_message_doux_retenu_par_le_plafond_reste_a_nous, le_retrait_efface_le_texte_de_la_raison_affichee}` | le message doux est remplacé par un état, reste le nôtre s'il est retenu par le plafond, le retrait efface le texte de la raison affichée |
| `test_printer.c` `probe_chatty_and_stale`, `probe_closed_and_stopped` | `printer::tests::sonde::{un_canal_bavard_et_des_reponses_perimees, la_sonde_fermee_ou_arretee}` + mutant « échos d'un autre jeton non comptés » vu (2 982 écarts) | des réponses périmées (jeton d'une session précédente) comptées et écartées ; la sonde fermée ou arrêtée |
| `test_printer.c` `attention_go`, `attention_waits_then_resolves`, `attention_times_out`, `attention_fatal`, `attention_closed_and_stopped`, `probe_then_attention` | `printer::tests::sonde::{l_attente_va_quand_rien_n_empeche, l_attente_se_resout_quand_l_intervention_est_faite, l_attente_a_une_echeance, l_attente_devant_une_panne_fatale, l_attente_fermee_ou_arretee, la_sonde_puis_l_attente}` | l'attente d'une intervention dans ses six issues |
| `test_printer.c` `log_lines` | `journal::tests::{...}` + différentiel `journal` (voir la ligne plus haut) | inchangé : déjà porté en P3.1 |
| `test_printer.c` `jobend_verdicts`, `jobend_before_the_epilogue`, `jobend_regime_b`, `jobend_regime_a`, `jobend_channel` | `printer::tests::fin::{les_verdicts_du_job_end, rien_lu_avant_la_marque_ne_libere, le_regime_b_sans_intervention, le_regime_a_avec_une_intervention_en_cours, le_canal_se_ferme_pendant_l_attente_de_fin}` + mutants « le dernier verdict gagne » (119 écarts) et « fin de travail `>` » (4 218 écarts) vus | le premier verdict reste ; rien de lu avant la marque de l'épilogue ne libère ; les deux régimes de la fenêtre ; la fermeture pendant l'attente |
| `test_printer.c` `frontier`, `write_timeouts_and_accessors` | `printer::tests::fin::{la_frontiere, les_ecritures_expirees_et_les_accesseurs}` + mutant « seuil de la seconde à 1001 ms » vu (3 écarts) | l'attente à une frontière ; les messages d'écriture expirée aux frontières de formatage de la durée |
| `test_printer.c` (aucun test C ne le porte : D19) | `printer::tests::une_boucle_d_ecriture_borne_se_compose_avec_la_pompe_et_l_imprimante`, `printer::tests::etat::{les_classes_qui_pilotent_les_attentes, le_texte_d_attente_tient_toujours_sous_la_borne, un_tour_d_attente_est_borne}` | la composition de D19 ; la garde de `pas()` contre la mauvaise compilation de `rustc` 1.99.1 (§2, P3.5a) |
| `fuzz_printer.c` (tout le fichier : modèle d'attente, règles de journal, durées) | différentiel `printer` et `printer_trame` (200 000 cas chacun, générateur de l'aide C, mêmes profils : cycle de vie, soupe d'appels, bavardage au plafond de lignes, raisons, canal fermé, JOB END sous signes de vie, appels directs) | le fuzz C juge des PROPRIÉTÉS du journal contre un modèle ; le Rust est jugé par ce que le C écrit, qui les contient toutes. **Le modèle de pompe du fuzz C ne fait passer le temps qu'à `timeout > 0`, celui de l'aide du différentiel (comme le vrai `m12w_emit_pump`) à chaque retour oisif.** Le fuzz C reste en place, ASan et UBSan restent sur le C (`make sanitize`) |
| `fuzz_ppd.c` | différentiel `ppd`, tirage à graine fixe (même `fuzz.h`, mêmes graines de cas) | codes rendus, plafonds, jeu de caractères des noms et choix, défaut parmi les choix, `load` identique à `parse` : tout cela est dans la sortie comparée à l'octet. ASan/UBSan abandonnés pour ce module : `forbid(unsafe_code)`, pas de faute mémoire possible ; une panique ferait échouer `xtask`. La propriété « le gabarit développé ne contient aucun contrôle » appartient à `pjl.c` : portée en P3.4, elle est dans la sortie que le différentiel `pjl` (`EXPAND`) compare à l'octet, sur les gabarits réels et tirés |
| `fuzz_options.c` | différentiel `options`, tirage à graine fixe ; **le reste reste en C** | la partie « options lues par `cupsParseOptions` » est comparée à l'octet ; titre assaini, préambule PJL et réglages (`job.c`, `pjl.c`) sont comparés à l'octet par les différentiels `pjl` et `job` (P3.4) ; les propriétés que le fuzz C juge (aucun contrôle dans le titre, un seul UEL) sont celles que le C produit, donc contenues dans l'égalité à l'octet. Le fuzz C reste en place |
| `tests/golden/*.cmd` (317 fichiers) | corpus réel du différentiel `options` | leurs chaînes d'options (champ 2) sont rejouées dans la vraie libcups ET dans le Rust, avec les noms que le filtre consulte |
| `test_page.c` `dmpaper_cases` | `page::tests::{la_table_dmpaper_est_a_egalite_exacte, la_table_n_a_ni_taille_ni_code_en_double}` + différentiel `page` (`DMPAPER`) + `xtask verifier` | les 23 formats mesurés, la tolérance NULLE (un point de plus ou de moins donne 0), les formats tournés sans code, `0×0` et `0xFFFFFFFF×0xFFFFFFFF`, aucun doublon. Le Rust POSSÈDE la table, `verifier` la relit ligne à ligne dans `src/page.c` ; le différentiel rejoue chaque entrée, tournée ou non, à ± 1 point |
| `test_page.c` `hdr_cases` | `page::tests::{un_en_tete_valide_est_traduit, la_resolution_verticale_depend_du_mode, la_source_zero_devient_sept_et_le_reste_est_recopie, chaque_refus_a_sa_raison_et_son_code, l_ordre_des_refus_est_celui_du_c, les_identifiants_de_mode_font_l_aller_retour}` + différentiel `page` (`HDR`) | l'en-tête valide (A4, gris 8 bits, 600 dpi, mode 401), `copies` de 2 à `0xFFFFFFFF`, les 20 refus avec leur code ET leur raison non vide. `page_from_hdr(NULL, …)`, `(…, NULL, …)` abandonnés (pas de pointeur nul) ; `why` facultatif (`NULL`) abandonné (la raison est un champ du refus). Le différentiel y ajoute l'ORDRE des refus (gris > ligne > mode > dimensions) et « `cupsBytesPerLine` 0x7FFFFFFF » |
| `test_page.c` `main` (géométrie) | `page::tests::{a4_a_600_dpi_tel_que_cgpdftoraster_le_rend, les_bornes_et_les_multiples, les_refus_de_geometrie_dont_hauteur_2_puissance_32_moins_1, les_invariants_sur_de_nombreuses_tailles}` + différentiel `page` (`GEOM`) | A4 mesuré sur capture (4758 × 6817), 13 px, les multiples de 12 et de 128 pile, le pire cas autorisé 20000 × 30000, les refus aux plafonds, `0xFFFFFFFF × 0xFFFFFFFF`, l'invariant sur la grille des largeurs 13 à 1500 (pas de 7) × hauteurs 1 à 200 (pas de 5). `geom_make(…, NULL)` abandonné. Les deux preuves de la mission (hauteur 2^32 − 1, largeur 0x7FFFFFFF) sont des assertions dédiées du Rust ET des cas du corpus du différentiel, donc rejouées dans le vrai C |
| `test_raster_in.c` `roundtrip` | `raster::tests::roundtrip_brut_deux_pages` + différentiel `raster` (flux écrits par libcups via `rasgen.h`, brut et RLE, sous huit façons de recevoir les octets) | deux pages (40×5 puis 20×3), tous les champs de l'en-tête, les lignes à l'octet |
| `test_raster_in.c` `empty_and_garbage` | `raster::tests::un_flux_vide_et_le_texte_etranger` | flux vide et signature seule = fin propre sans page ; signature coupée (3 octets) = `Trunc` ; texte = `Input` ; une ligne demandée sur un flux vide = `Trunc`. Le différentiel y ajoute le raster Apple (`UNIR`, deux boutismes) |
| `test_raster_in.c` `truncations` | `raster::tests::les_coupures_donnent_trunc_et_restent_definitives` + balayages du différentiel (CHAQUE octet d'un petit flux, brut et RLE) | en-tête coupé, ligne coupée : `Trunc`, définitif |
| `test_raster_in.c` `args` | `raster::tests::les_erreurs_d_appel_ne_condamnent_pas_le_flux` | `row` de longueur ≠ `cupsBytesPerLine` ou de longueur 0 = `Arg` sans condamner le flux ; pas de page ouverte / toutes les lignes lues = `Trunc` sans condamner (et `Trunc` passe avant `Arg`). Les `NULL` et `open_fd(-1)` abandonnés (le descripteur : P3.5) |
| `test_raster_in.c` `from_fd` | différentiel `raster` (sources par morceaux de 1, 3, 7, 395 octets : les lectures partielles d'un tube) + `raster::tests::{la_source_qui_s_arrete_ou_qui_echoue, une_source_qui_ment_sur_ce_qu_elle_a_ecrit_est_une_erreur_d_es}` | le tube réel, `fork` et `waitpid` : **P3.5** (enveloppe fd sur `m12w-sys`) ; le test C reste l'oracle d'ici là. Un fichier régulier, un arrêt au N-ième remplissage et un descripteur de dossier (`EISDIR` = `Io`) sont joués par `SourceEnPanne` et le nombre d'appels de `stop` est comparé |
| `test_raster_in.c` `huge_bytes_per_line` | `raster::tests::cups_bytes_per_line_0x7fffffff_est_refuse_sans_rien_allouer` + bases 32 à 41 du corpus à la main de `diff_raster.c` | `cupsBytesPerLine` 0x7FFFFFFF, 0xFFFFFFFF, 1 Mio + 1 : `Input`, définitif, aucun octet alloué pour la ligne (le Rust le constate : capacité du tampon de ligne = 0) ; 1 Mio passe. 1re page et 2e page ; ordres natif et inversé ; tailles de morceau de 0 à 5000 |
| `test_raster_ref.c` `differential` | **reste en C** : libcups est l'écrivain ET l'oracle de relecture ; côté Rust, le différentiel `raster` | chaîne de confiance : libcups = lecteur C (ce test) = lecteur Rust (différentiel). Les flux fabriqués par libcups (`rasgen.h`, formes `shape` du test) font partie du corpus à la main de `diff_raster.c`, donc le Rust relit exactement ce que libcups a écrit |
| `test_raster_ref.c` `field_offsets` | `raster::tests::chaque_champ_a_sa_valeur_dans_les_trois_formats_et_les_deux_boutismes` + décalages de champs du différentiel | une valeur distincte par champ, trois signatures, deux boutismes ; la preuve contre un VRAI `cups_page_header2_t` reste en C |
| `test_raster_ref.c` `v1_against_oracle` | même test Rust + corpus à la main (la v1 de 420 octets) | la v1 `RaSt` relue comme la v3 |
| `test_raster_ref.c` `truncation_sweep(CUPS_RASTER_WRITE)`, `…(WRITE_COMPRESSED)` | `les_coupures_donnent_trunc_et_restent_definitives` + balayages du différentiel, brut et RLE | une coupure à chaque décalage rend `Trunc` ou les lignes déjà complètes, jamais un faux « fin propre » |
| `test_raster_ref.c` `rle_malformed` | `raster::tests::{le_rle_malforme_est_refuse, le_rle_se_lit_en_travers_des_groupes_et_se_saute, le_rle_a_pixels_de_trois_octets}` + cas RLE du différentiel | compte de répétition qui déborde la ligne, ligne vide, bloc d'un octet, lecture et saut d'une page RLE, pixels de 3 octets ; le mutant « débordement écrêté » est vu (466 écarts) |
| `test_raster_ref.c` `odd_headers` | `raster::tests::{un_ordre_de_pixels_illisible_est_refuse_en_lignes_et_en_saut, les_coupures_donnent_trunc_et_restent_definitives, un_flux_vide_et_le_texte_etranger, les_erreurs_d_appel_ne_condamnent_pas_le_flux}` | en-tête sans ligne = `Trunc`, plans séparés lisibles en en-tête mais pas en lignes ni en saut, signatures étrangères, erreur de flux définitive, appel de travers sans condamnation |
| `test_raster_ref.c` `huge_bpl_in_rle` | `cups_bytes_per_line_0x7fffffff_est_refuse_sans_rien_allouer`, `raster::tests::la_ligne_rle_ne_grandit_qu_avec_une_page_plus_large` + cas de la 2e page absurde du différentiel | l'en-tête de page 2 absurde dans un flux COMPRESSÉ : refusé avant toute allocation de la ligne décodée ; la ligne décodée ne grandit que pour une page plus large (`try_reserve`, une fois par page) |
| `test_raster_ref.c` `stop_while_blocked`, `slow_writer` | **pas dans cette tranche** (`poll`, `SIGALRM`, écrivain lent : P3.5) ; côté logique : `SourceEnPanne` + `Stop` au 1er et au 2e remplissage dans le différentiel | ces deux tests ont besoin d'un vrai descripteur et d'un vrai signal ; ce qui se compare sans eux (l'arrêt est définitif, rendu par le lecteur sans appel de plus, le nombre de remplissages) l'est |
| `fuzz_raster.c` `build_seeds`, `tweak_field`, `reshape_pages`, coupures, `CHUNKS` | `tests/fuzz/fuzz.h` (`FZ_RASTER_GEN`), employé par `fuzz_raster.c`, `diff_raster.c` et `diff_encode.c` | D15 : déplacé, pas recopié ; AUCUNE seconde chaîne de fuzz |
| `test_buf.c` (tout le fichier) | `tampon::tests::{un_ajout_vide_reussit_toujours, les_ecritures_gros_boutistes_sont_octet_par_octet, le_plafond_est_atteint_pile_puis_refuse_sans_rien_changer, un_ajout_qui_depasse_est_refuse_en_entier, la_croissance_par_doublement_garde_le_contenu, la_capacite_s_arrete_au_besoin_quand_doubler_depasserait_le_plafond, into_octets_rend_ce_qui_a_ete_ecrit}` + différentiel `zjs` (le tampon sous un plafond posé sur chaque octet) | les mêmes valeurs : « abc », gros-boutiste `01020304 A1B2`, plafond 100 atteint pile à 100, 100 000 `u32` sous un plafond de 16 Mio, un ajout démesuré refusé sans toucher l'existant, plafond 2 et « abc » refusé. `append(NULL, 1)` = `E_ARG` abandonné (pas de pointeur nul) ; `free` deux fois sans effet = `Drop` |
| `test_halftone.c` `main` (tables, noir, blanc, égalité à la référence, ordre des bits, périodicité, contrats) | `tramage::tests::{les_deux_modes_ont_une_table_et_les_autres_non, le_blanc_pur_ne_donne_que_des_zeros, le_noir_pur_donne_le_niveau_trois_la_ou_les_trois_seuils_sont_depasses, un_seuil_moins_un_egal_plus_un_change_le_niveau_comme_la_definition, la_boucle_rapide_egale_la_definition_sur_du_bruit_toutes_largeurs, le_saut_de_bloc_est_exact_au_pixel_pres, la_phase_de_la_tuile_traverse_les_blocs_sautes, la_sortie_trop_courte_est_refusee_et_laissee_intacte, une_sortie_plus_longue_que_la_ligne_est_mise_a_zero_en_entier, une_ligne_vide_met_la_sortie_a_zero, y_se_replie_modulo_douze_meme_pour_les_tres_grandes_valeurs}` + `tuiles` générées (D11) + différentiel `tramage` | table 401 et table 1 résolues, 0, 2, 400 et `0xFFFFFFFF` = rien ; les 256 gris x toutes les cases x des largeurs non multiples de 4 contre la définition ; le différentiel y ajoute CHAQUE seuil moins un, égal, plus un de CHAQUE case, le saut de bloc et les `y` énormes. `halftone_row(NULL, …)` abandonné. L'ordre des bits (pixel 0 = deux bits de poids fort, `0xC0` / `0x03`) est jugé par le différentiel : le mutant « ordre des bits inversé dans l'octet » rougit `tramage` 2 733 fois (voir plus haut) |
| `test_encode.c` `structure` | `encode::tests::{une_page_est_start_page_bih_bid_end_jbig_end_page, economode_n_ecrit_que_le_dernier_item}` + différentiel `encode` | `START_PAGE` de 172 octets, 13 items dans l'ordre mesuré, puis BIH, BID, `END_JBIG`, `END_PAGE` ; `ECONOMODE` est le seul item qui change avec `econo`. Le différentiel compare les chunks de la page entière à ceux du C et le triple à ceux de HP |
| `test_encode.c` `big_page_splits_bid` | `zjs::tests::{un_bid_se_decoupe_a_65536_et_seul_le_dernier_est_complete, le_bid_est_complete_a_un_multiple_de_quatre}` + cas « bruit à 2 et 3 BID » du différentiel `encode` | 2000 x 1500 rempli de `0x80` : aucun chunk BID au-delà de `ZJS_BID_MAX`, découpe à 65 536, seul le dernier complété |
| `test_encode.c` `bitmap_properties` | `bitmap::tests::{chaque_ligne_est_tramee_a_son_rang_et_le_bourrage_reste_a_zero, un_flux_coupe_laisse_les_lignes_lues_trameees_et_le_reste_a_zero, un_bitmap_de_la_mauvaise_taille_est_un_arg_et_rien_n_est_lu, une_page_qui_contredit_la_largeur_du_flux_est_un_arg}` + différentiel `encode` (le bitmap partiel des flux coupés est comparé) | page noire 50 x 20 : octets de bourrage à 0 ; flux coupé = `Trunc` et lignes déjà lues tramées ; arguments nuls abandonnés (pas de pointeur nul) |
| `test_zjs.c` (tout le fichier) | `zjs::tests::{la_signature_est_jzjz, un_chunk_sans_item_est_son_en_tete, un_item_fait_douze_octets_avec_le_drapeau_0100, soixante_quatre_items_passent_soixante_cinq_sont_refuses_sans_rien_ecrire, le_chunk_a_charge_porte_la_charge_apres_l_en_tete, la_charge_refuse_un_non_multiple_de_quatre_et_le_trop_long, le_bid_est_complete_a_un_multiple_de_quatre, un_bid_vide_n_ecrit_rien, un_bid_se_decoupe_a_65536_et_seul_le_dernier_est_complete, un_plafond_atteint_a_mi_en_tete_laisse_les_champs_deja_ecrits, un_plafond_atteint_au_milieu_d_un_bid_laisse_l_en_tete_et_pas_les_donnees}` + différentiel `zjs` | les longueurs 28, 16, `4 + 28 + 172`, 36, les BID de plusieurs tailles, le refus de 65 items (`E_RANGE`) et de 19 octets de charge (`E_ARG`), le plafond (`E_NOMEM`). Le C marche ses chunks avec `zjswalk.h` ; le différentiel compare les octets, donc la même découpe |
| `test_jbigw.c` (motifs blanc / bruit / rayures, trois tailles, refus) | `m12w_core::jbig::tests::{arg_reste_arg_et_tout_le_reste_est_jbig, un_bitmap_blanc_donne_l_en_tete_mesure_sur_hp, des_dimensions_hors_du_domaine_sont_un_arg}` + `m12w_sys::jbig::tests::{la_page_blanche_donne_le_bih_mesure_sur_hp, l_encodage_est_deterministe_et_ne_touche_pas_au_bitmap, les_arguments_hors_domaine_sont_arg, le_bruit_grossit_un_peu_mais_reste_sous_le_plafond, …}` + différentiel `jbig` | l'en-tête BIH (`DL=0 D=0 P=1`, `XD`, `YD`, `L0=128`, `MX=MY=0`, `0x03`, `0x5c`), les refus (`xd` nul, `yd` nul, `xd = 130` ; bitmap ou sortie nuls abandonnés, pas de pointeur nul). Le DÉCODAGE par le décodeur de JBIG-KIT (`jbg_dec_*`) et la comparaison au bitmap d'origine **restent en C** : le Rust n'emploie que l'encodeur (QUATRE fonctions, D14) et ne lie pas le décodeur |
| `test_golden_jbig.c` | `cargo xtask jeu-d-or` (triple différentiel) | la même chaîne trame, bitmap, JBIG, chunks sur les cas du jeu d'or, comparée à `captures/hp-<famille>/*.zjs` ; le banc C ne comparait que BIH + BID + `END_JBIG` des cas monopage, le triple compare la page entière (`START_PAGE` à `END_PAGE`) des 309 cas, plusieurs pages comprises, ET le C. `make golden` reste en place |
| `fuzz_raster.c` `oracle_compare` (libcups relit ce que notre lecteur accepte) | **reste en C** | le fuzz C continue de juger le lecteur C contre libcups ; le Rust est jugé contre le lecteur C |
| `fuzz_raster.c` `check_geom` | différentiel `page` (`GEOM` et `HDR`, géométrie comparée à l'octet) + `page::tests::les_invariants_sur_de_nombreuses_tailles` | multiples de 12 et de 128, plafonds, `raster_x = 2 × largeur` : tout cela est dans la sortie comparée |
| `fuzz_raster.c` `check_bitmap_border`, `check_chunks` | différentiels `tramage` et `encode` (le bitmap tramé et le flux de chunks sont comparés à l'OCTET au C, sur la page entière), `jbig`, `zjs` | le fuzz C juge ces propriétés (octets de bourrage à 0, ligne de bord, découpe des BID, structure des chunks) ; le Rust est jugé par ce que le C écrit, ce qui les contient toutes. Le fuzz C reste en place |
| `fuzz_raster.c` « aucune faute mémoire ni boucle sans fin » (ASan, UBSan) | `forbid(unsafe_code)` + le différentiel qui se termine | pas de faute mémoire possible en Rust sûr ; une panique ferait échouer `xtask`. ASan et UBSan restent sur le C (`make sanitize`) |
| (aucun test C ne le porte : la mission le demande) | `raster::tests::{hauteur_2_puissance_32_moins_1, reserver_refuse_proprement_ce_que_l_allocateur_ne_peut_pas_honorer, les_bits_par_pixel_se_calculent_en_32_bits_sans_paniquer, des_octets_en_trop_apres_la_derniere_page}` + bases 42 à 47 du corpus à la main de `diff_raster.c` | une page de 2^32 − 1 lignes (brut, RLE, 1 Mio par ligne, l'autre boutisme, 2,5 Mio de données) se lit puis se saute sans allocation et rend `Trunc` au bout du flux ; `try_reserve` refuse proprement une taille démesurée (`NoMem`, sans avorter) ; `cupsBitsPerPixel` énorme sans débordement ; octets en trop après la dernière page |
| `test_pjl.c` `title_cases` | `pjl::tests::{un_titre_ordinaire_passe_tel_quel, l_injection_par_le_titre_est_neutralisee, l_utf_8_qui_tient_reste_intact, le_titre_est_plafonne_a_255_octets, une_coupe_au_milieu_d_un_caractere_retire_le_caractere_entier, un_titre_invalide_n_est_pas_valide_par_le_module}` + différentiel `pjl` (`TITLE`) | « essai », vide, injection par `\r\n`, ESC, tabulation, DEL (chacun devient une espace), UTF-8 intact, plafond de 255 octets, la coupe au milieu d'un caractère (é à cheval, émoji coupé après 2 octets) qui retire le caractère entier, et le caractère qui commence juste après le plafond qui ne retire rien. `sanitize_title(NULL, …)` = titre vide : le Rust n'a pas de pointeur nul, une tranche vide donne la même chose. Le mutant « coupe au milieu d'un caractère » est vu (54 écarts) |
| `test_pjl.c` `expand_cases` | `pjl::tests::{les_trois_specificateurs_se_developpent, tout_le_reste_est_refuse, le_nom_d_un_conditionnel_n_est_pas_controle, le_gabarit_et_le_choix_se_lisent_comme_des_chaines_c, un_gabarit_refuse_n_est_pas_masque_par_le_plafond_et_inversement}` + différentiel `pjl` (`EXPAND`, sous plafond) | `%s`, `%n`, `%?Nom:texte;` (insensible à la casse, pas un préfixe, aucun cas = rien), le gabarit vide et sans spécificateur ; les refus `%x`, `%` final, `%%`, `%?Nom`, `%?Nom:texte`, contrôle, `%` ou saut de ligne dans un texte conditionnel = `PPD` ; le plafond de 4 octets = `NOMEM`. `expand(NULL, …)` = `ARG` abandonné (pas de pointeur nul). Le mutant « `%?` sensible à la casse » est vu (71 écarts) |
| `test_pjl.c` `settings_check` | `pjl::tests::{des_lignes_set_bien_formees_passent, tout_ce_qui_n_est_pas_une_ligne_set_est_refuse}` + différentiel `pjl` (`CHECK`) | les trois réglages valides et `""` ; les 27 refus du C (`EOJ`, `DEFAULT`, `ENTER`, `FSDELETE`, `INFO`, la casse, les espaces, le nom en minuscules ou vide, le gabarit ` = ` exact, la valeur vide ou avec espace, `CR` sans `LF`, `LF` sans `CR`, ligne tronquée, UEL) ; le NUL au milieu qui ne cache rien (la longueur fait foi). `check_settings(NULL, 3)` = `ARG` abandonné. Le mutant « accepte `@PJL EOJ` » est vu (3 écarts) |
| `test_pjl.c` `envelope_cases` | `pjl::tests::{le_preambule_a_les_octets_du_c, un_plafond_laisse_un_prefixe_de_pieces_entieres}` + différentiel `pjl` (`PREAMBLE`, `EPILOGUE`, sous plafond) | le préambule et l'épilogue au mot près, avec et sans réglage. Le Rust ajoute en plus ce que le C ne teste pas : sous un plafond serré, le tampon garde un préfixe de PIÈCES ENTIÈRES (0, 108, 109, 111 ou 127 octets), jamais un morceau de la tête : c'est le défaut que le différentiel a trouvé (D16) |
| `test_duplex.c` (vecteurs : 2, 4, 6 pages ; 1, 3, 5 pages) | `duplex::tests::{les_vecteurs_mesures_chez_hp, un_nombre_impair_ajoute_la_blanche_en_tete, la_longueur_annoncee_est_celle_du_plan}` + différentiel `duplex` | les trois plans mesurés chez HP (captures `hp-duplex`) et les trois plans à nombre impair, où la blanche porte l'indice `pages` et passe la première ; `plan_len` égal à la longueur rendue. Les mutants « paires dans l'ordre croissant » (7 934 écarts) et « blanche numérotée N » ou « émise en dernier » (4 166 écarts chacun) sont vus |
| `test_duplex.c` (propriétés de 1 à 3000 pages) | `duplex::tests::les_proprietes_de_1_a_3000_pages` | chaque page lue une fois, la blanche seulement si N est impair, une seule PAUSE, au milieu, les numéros pairs décroissants avant elle et les impairs croissants après |
| `test_duplex.c` (refus) | `duplex::tests::{les_refus_et_leur_ordre, la_frontiere_du_debordement_est_celle_du_c}` + différentiel `duplex` (cinq plafonds) | 0 page = `ARG`, plafond trop court = `RANGE`, `plan_len((size_t)-1)` et `-2` = 0 (le calcul déborderait), `plan((size_t)-1, …)` = `RANGE`. Les `NULL` (`order`, `count`) sont abandonnés côté Rust (références) et JOUÉS côté C par le différentiel : il écrit `ARG` sans appeler le Rust et vérifie que le C est du même avis |
| `test_spool.c` (contenu copié, rendu dans l'ordre, `get` hors borne) | `spool::tests::{le_contenu_est_rendu_dans_l_ordre, la_page_est_prise_sans_copie}` + différentiel `spool` | deux pages, `count` 2, `bytes` 11, `get(2)` et `get(-1)` = rien. D17 : le C COPIE (l'appelant réutilise son tampon), le Rust PREND la page : le test garde donc l'autre sens (la page rendue est celle qu'on a donnée) |
| `test_spool.c` (arguments invalides) | `spool::tests::une_page_vide_est_un_appel_invalide` | une page vide = `ARG`, `count` ne bouge pas. `add(&s, NULL, 4)` et `add(NULL, …)` abandonnés : pas de pointeur nul |
| `test_spool.c` (plafond d'octets) | `spool::tests::le_plafond_d_octets_est_exact_et_un_refus_ne_change_rien` + différentiel `spool` | 11 + 990 = 1 001 refusé sans rien changer, 11 + 989 = 1 000 passe, un octet de plus refusé, `(size_t)-1` refusé sans débordement de la somme. |
| `test_spool.c` (plafond de pages, table qui grandit par paliers) | `spool::tests::{le_plafond_de_pages_est_exact, la_table_grandit_par_paliers_sans_jamais_depasser_le_plafond}` + différentiel `spool` | 100 pages entrent, la 101e est refusée, `count` reste 100, chaque page se relit. Le mutant « plafond de pages décalé d'une unité » est vu (3 637 écarts) |
| `test_spool.c` (plafonds nuls, plafonds de production) | `spool::tests::{des_plafonds_nuls_refusent_tout, les_plafonds_de_production, l_ordre_des_refus_est_celui_du_c}` + différentiel `spool` | `(0, 100)` et `(10, 0)` refusent tout (`RANGE`) ; 10 000 pages et 256 Mio ; `ARG` avant `RANGE`, puis `RANGE` avant `NOMEM`. Le mutant « `RANGE` rendu APRÈS le stockage » est vu (14 515 écarts : `count`, `bytes` et les pages relues après le refus) |
| `test_job.c` `defaults` | `travail::tests::les_valeurs_par_defaut_du_ppd` + différentiel `job` | options absentes ou vides = défauts du PPD (`DENSITY = 3`, `JAMRECOVERY = OFF`), titre « titre », `econo` et recto-verso manuel à faux ; `title = NULL` = titre vide |
| `test_job.c` `pjl_options` | `travail::tests::{les_options_pjl_choisissent_parmi_les_choix_du_ppd, une_valeur_inconnue_du_ppd_est_un_avertissement_pas_un_echec, l_injection_par_la_valeur_n_ecrit_jamais_le_texte_recu}` + différentiel `job` | `pjlDensity=5`, `pjlJamRecovery=True`, la casse du CHOIX (pas de la clé), valeur inconnue ou vide = avertissement exact + défaut du PPD, `nopjlJamRecovery`, les citations, `3\ \@PJL\ JOB\ NAME=pirate` |
| `test_job.c` `econo`, `sides`, `title` | `travail::tests::{econo_est_present_et_different_de_false, le_recto_verso_manuel_vient_de_sides_seulement, le_titre_est_assaini}` + différentiel `job` | les neuf formes d'`EconoMode` qui allument et les cinq qui n'allument pas ; `two-sided-long-edge`, `short-edge` et la casse majuscule, `one-sided`, `Duplex=` sans effet ; le titre sans `\r` ni `\n` |
| `test_job.c` `refused_non_setting_template`, `refused_template` | `travail::tests::{un_gabarit_qui_n_ecrit_pas_un_reglage_refuse_le_travail_entier, des_reglages_trop_longs_refusent_le_travail, un_ppd_sans_gabarit_donne_des_reglages_vides, les_chaines_c_sont_coupees_au_nul}` + différentiel `job` (le PPD est un paramètre du cas) | les six gabarits qui écrivent autre chose qu'un réglage (`EOJ` et `JOB NAME`, `SET` puis `EOJ`, `DEFAULT`, `SET` sans fin de ligne, `SET` puis `%n%n`, `%n` seul) = `PPD`, avec la ligne `ERROR: a: gabarit *cupsPJL refusé` exacte et rien de rendu ; le spécificateur `%z` = `PPD` ; 127 × `%s` avec un choix de 47 caractères = `NOMEM` (et sa ligne `ERROR:`). `make(…, NULL, …)` et `make(…, &ppd, NULL)` = `ARG` abandonnés : pas de pointeur nul. Le C vérifie `j.pjl.data == NULL` après un refus ; le `Result` du Rust ne porte rien |
| `test_emit.c` `write_small` | `flux::tests::{une_sortie_qui_accepte_par_petits_morceaux_donne_le_meme_flux, une_page_vide_reussit_meme_sur_un_flux_coupe}` | 7 octets partent entiers, une tranche vide réussit sans appeler la sortie. `write(NULL, …)` et `write(&e, NULL, 3)` = `ARG` abandonnés. **Partie composition de `test_emit.c` ; le reste du fichier est P3.5 (voir la ligne « transport » plus bas)** |
| `test_emit.c` `begin_page_finish` | `flux::tests::{un_travail_normal_est_preambule_pages_pause_fin, page_et_pause_exigent_un_flux_commence, un_travail_sans_page_n_ecrit_pas_un_octet, la_collation_de_la_premiere_page_est_dans_start_doc}` + différentiel `flux` | une page avant le début = `ARG`, `finish` sans rien d'écrit = aucun octet, le flux complet (préambule, `JZJZ`, `START_DOC` avec `DMCOLLATE`, page, `END_DOC`, épilogue) au mot près, la deuxième fin sans effet, `started` qui monte puis retombe. Le mutant « travail sans page qui écrit un octet » est vu par le différentiel `flux` (691 écarts) et par le test d'unité ; par `travail` seulement quand `traitement::fermer` perd aussi sa garde (mutant 11b : 3 travaux sans page sur 3) |
| `test_emit.c` `hostile_title_stays_a_name` | `flux::tests::un_titre_hostile_reste_un_nom` + `pjl::tests::l_injection_par_le_titre_est_neutralisee` | le titre assaini n'ajoute aucune ligne (7 `\n` : 3 `USTATUS`, `INFO`, `JOB`, réglage, `ENTER`) et un seul UEL |
| `test_emit.c` `broken_pipe` (partie composition) | `flux::tests::{un_debut_coupe_laisse_quand_meme_un_flux_commence, une_ecriture_qui_n_a_rien_fait_partir_ne_coupe_pas_le_flux}` + différentiel `flux` (limite posée à 0) | un préambule dont AUCUN octet n'est parti ne laisse pas de flux à clore : `started` = 0, `torn` = 0, `finish` n'écrit rien. **`EPIPE` réel, `SIGPIPE` ignoré, descripteur 99 fermé : P3.5** |
| `test_emit.c` `cut_streams` (partie composition : `scenario_file_limit_cuts_the_preamble`, `scenario_file_limit_between_elements`, états de `scenario_stop_between_elements`, `scenario_stop_in_the_middle_of_a_page`) | `flux::tests::{une_ecriture_coupee_au_milieu_laisse_un_flux_coupe_et_sans_epilogue, un_flux_coupe_ne_rappelle_jamais_la_sortie, un_debut_coupe_laisse_quand_meme_un_flux_commence, une_ecriture_qui_n_a_rien_fait_partir_ne_coupe_pas_le_flux}` + `traitement::tests::{un_flux_coupe_n_a_pas_d_epilogue, un_arret_demande_entre_deux_pages_clot_proprement}` + différentiel `flux` (script sur fichier borné) | coupé ENTRE deux éléments = flux propre, `finish` le clôt (`END_DOC` + épilogue) ; coupé AU MILIEU d'un élément (`torn`) = `finish` refuse et n'écrit RIEN. Le différentiel joue ces mêmes états sur le vrai C avec `RLIMIT_FSIZE`. Le mutant « `started` non levé sur une écriture partielle » est vu (3 412 écarts) ; « épilogue écrit sur un flux `torn` » ne l'est PAS par les octets (un fichier plein refuse de lui-même) mais par `flux::tests::un_flux_coupe_ne_rappelle_jamais_la_sortie` (mutant 10b, voir §5). **Le drapeau d'arrêt (`SIGTERM`, grâce de 2 s) : P3.5** |
| `test_emit.c` `gate_hostile_title_does_not_move_the_split` (partie pure) | `flux::tests::{la_coupe_du_preambule_suit_info_status, la_coupe_du_preambule_ne_bouge_pas_avec_un_titre_hostile}` | la coupe de la porte tombe juste après le PREMIER `@PJL INFO STATUS\r\n`, même si le titre en contient un. **La porte elle-même (`ECHO`, jeton, écritures 1 et 2) : P3.5** |
| `test_emit.c` : `large_transfer`, `back_channel`, `now_is_monotonic`, `sink_gets_the_bytes`, `no_sink_still_drains`, `idle_while_blocked`, `back_channel_read_while_output_nearly_full`, `pump_contract`, `pump_with_chatty_channel`, `uri_guard`, `channel_alive_cases`, `closed_callback`, `scenario_pump_poll_error`, `gate_dead_channel_is_hp_stream`, `gate_live_channel_adds_exactly_the_echo`, `gate_live_channel_with_stale_bytes`, `gate_refusal_writes_nothing_more`, `gate_without_token_has_no_echo_line`, `gate_bad_token_never_reaches_the_wire`, `scenario_gate_write1_cut`, `scenario_gate_write2_nothing`, `scenario_gate_write2_cut`, `gate_cut_streams`, `write_bounds`, `stop_while_stalled` (`scenario_stall_expires`, `scenario_no_bound_waits_for_the_backend`, `scenario_accepted_bytes_reset_the_bound`, `scenario_chatty_back_channel_does_not_push_the_bound`, `scenario_epilogue_is_bounded`, `scenario_epilogue_bound_lets_a_reading_backend_through`, `scenario_every_element_is_bounded`, `scenario_setters_clamp`, `scenario_abort_*`), `scenario_stop_before_any_byte`, `scenario_stop_while_the_backend_keeps_reading`, `scenario_backend_dies_in_the_middle_of_a_page` | **P3.5 (transport)** : une `Sortie` sur un descripteur non bloquant et les `Crochets` de `main` | ils ont besoin d'un vrai tuyau, de `poll`, d'un signal, d'une horloge ou du canal retour de l'imprimante (puits, canal vivant, `URI` de garde, porte et `ECHO`, bornes d'écriture et échéances, abandon sur trame fatale). `emit.c` reste l'oracle d'ici là, et `test_emit.c` ne change pas. Ce qui s'y compare sans transport l'est déjà (lignes précédentes) |

### T9 : le transport, `main` et les tests de bout en bout (ce que la dernière ligne ci-dessus laissait pour P3.5)

La dernière ligne de la table renvoyait à « P3.5 (transport) » les tests de `test_emit.c` qui ont besoin d'un vrai tuyau, de `poll`, d'un signal, d'une
horloge ou du canal retour, ainsi que `from_fd`, `stop_while_blocked` et `slow_writer`. Les voici, rangés par famille. **Aucun test C n'est supprimé** :
`tests/unit/test_emit.c`, `tests/fuzz/` et `tests/e2e/` ne changent pas et restent l'oracle tant que le C vit. Les tests Rust du transport sont dans
`m12w-core/src/transport/tests.rs` (76, sur le faux système de `transport/faux.rs`, qui tient lieu de temps : un délai de dix minutes se vérifie à la
milliseconde), ceux de l'hôte et de `principal` dans `m12w-core/src/hote/tests.rs` (28), ceux des liaisons système dans `m12w-sys` (6 d'unité, plus 15 d'intégration qui touchent de vrais descripteurs, chacun dans son binaire : `descripteurs` 10,
`disposition` 3, `signaux` 2), ceux de la garde de paniques dans `rastertom12w/src/garde/tests.rs` (9) et les 7 de `rastertom12w/tests/processus.rs`
(le binaire livré lancé pour de vrai). Que le faux système ressemble au vrai n'est pas prouvé par eux mais par le banc de bout en bout
(D23) : les 143 tests de `tests/e2e/` rejoués sur le binaire Rust LIVRÉ (`make e2e-rust`).

| Famille de test C | Équivalent Rust | Donnée portée / raison |
|---|---|---|
| `test_emit.c` `large_transfer`, `write_small` (partie transport), `broken_pipe` (EPIPE réel), `limit_file_size`, `scenario_file_limit_cuts_the_preamble`, `scenario_file_limit_between_elements` | `transport::tests::{une_ecriture_part_par_morceaux_de_pipe_buf_et_arrive_entiere, une_tranche_vide_ne_demande_rien_au_systeme, une_sortie_en_fichier_a_la_limite_coupe_l_ecriture, une_sortie_invalide_ou_en_erreur_est_une_panne_pas_une_boucle, un_lecteur_parti_annonce_par_hup_rend_epipe_a_l_ecriture, une_limite_de_fichier_dans_le_preambule_le_coupe, une_limite_de_fichier_pile_au_preambule_laisse_la_page_en_erreur_sans_couper}` + `m12w_sys::liaison_signaux::tests::l_installation_pose_sigpipe_ignore_et_sigterm_sans_restart` | l'écriture par morceaux de `PIPE_BUF`, le fichier plein (limite de taille), l'EPIPE ; `SIGPIPE` est ignoré par la liaison, jamais par le cœur |
| `test_emit.c` `scenario_stop_before_any_byte`, `scenario_stop_between_elements`, `scenario_stop_in_the_middle_of_a_page`, `scenario_stop_while_the_backend_keeps_reading`, `scenario_stop_while_the_back_channel_keeps_talking` (D30), `scenario_backend_dies_in_the_middle_of_a_page`, `stop_while_stalled`, `cut_streams` (partie transport) | `transport::tests::{l_arret_avant_le_premier_octet_s_arrete_des_que_le_backend_n_avale_pas, un_canal_retour_bavard_ne_cache_pas_sigterm_quand_rien_n_est_parti, l_arret_entre_deux_elements_ne_coupe_pas_le_flux, l_arret_en_pleine_page_laisse_deux_secondes_puis_coupe_le_flux, l_arret_pendant_que_le_backend_lit_encore_laisse_finir_l_ecriture, sigterm_interrompt_un_poll_qui_attend_quand_rien_n_est_parti, l_arret_pendant_une_attente_sans_progres_est_borne_par_le_delai_de_grace, le_backend_qui_meurt_en_pleine_page_coupe_le_flux, un_poll_interrompu_sans_arret_est_rejoue, epingle_la_grace_de_l_arret_vaut_exactement_deux_secondes_apres_le_dernier_octet}` | `SIGTERM` : rien n'est coupé entre deux éléments, deux secondes de grâce en pleine page, un backend qui lit encore laisse finir ; la grâce est épinglée à 2 s |
| `test_emit.c` `back_channel`, `sink_gets_the_bytes`, `no_sink_still_drains`, `idle_while_blocked`, `back_channel_read_while_output_nearly_full`, `rec_sink`, `stamp_sink` | `transport::tests::{le_puits_recoit_ce_que_le_backend_envoie_par_morceaux_de_4096, un_canal_retour_se_vide_meme_quand_personne_n_en_veut_les_octets, le_temps_qui_passe_pendant_une_attente_est_dit_au_puits, une_trame_du_canal_retour_est_lue_des_son_arrivee_sortie_presque_pleine}` | le puits reçoit les octets du canal retour par morceaux de 4096, un canal sans puits se vide quand même, le temps d'une attente est dit au puits |
| `test_emit.c` `pump_contract`, `pump_signal_attempt`, `pump_with_chatty_channel`, `scenario_pump_poll_error`, `closed_callback` | `transport::tests::{la_pompe_sur_un_canal_silencieux_laisse_passer_le_delai_demande, la_pompe_rend_les_octets_par_morceaux_de_4096, la_pompe_sur_un_poll_interrompu_rend_rien, la_pompe_rend_les_octets_puis_ferme_puis_ferme_sans_attendre, la_pompe_sans_descripteur_ou_sur_un_descripteur_invalide_ferme, la_pompe_sur_un_poll_en_erreur_ferme_le_canal, la_pompe_sur_un_canal_bavard_rend_huit_tampons_pleins, la_pompe_sur_une_lecture_qui_echoue_ferme_le_canal, des_octets_et_la_fermeture_dans_le_meme_poll_sont_lus_avant_la_fermeture, la_fermeture_du_canal_sans_octets_previent_une_seule_fois, la_fermeture_arrive_apres_que_le_puits_a_recu_trois_octets}` | la pompe RENDE les octets (D19) et garde la fermeture pour son appel suivant : le cas « des octets ET la fermeture dans un même poll » reçoit ici sa traduction : la pompe réelle rend les octets d'abord et garde la fermeture pour son appel suivant (D19, Prix) |
| `test_emit.c` `channel_alive_cases` | `transport::tests::canal_vivant_{dit_vivant_pour_un_tuyau_ouvert_et_vide, lit_les_octets_perimes_et_reste_vivant, sans_canal_est_faux_sans_prevenir_personne, dit_mort_la_fin_de_fichier_sans_lacher_le_descripteur, lit_les_octets_puis_dit_mort_si_le_canal_se_ferme_avec, dit_mort_les_descripteurs_inutilisables_et_previent_une_fois, sur_un_poll_en_erreur_dit_mort, rejoue_un_poll_interrompu}` | huit cas : tuyau ouvert, octets périmés, pas de canal, fin de fichier, fermeture avec des octets, descripteurs inutilisables, `poll` en erreur, `poll` interrompu |
| `test_emit.c` `uri_guard` | `hote::tests::la_garde_d_uri_est_une_liste_fermee` + `hote::tests::{sans_uri_sondee_le_flux_est_celui_de_hp, principal_rend_le_flux_de_hp_hors_d_une_uri_sondee}` | la sonde n'est faite que pour les `URI` de la liste fermée du C ; toute autre destination rend le flux de HP |
| `test_emit.c` `gate_dead_channel_is_hp_stream`, `gate_live_channel_adds_exactly_the_echo`, `gate_live_channel_with_stale_bytes`, `gate_refusal_writes_nothing_more`, `gate_without_token_has_no_echo_line`, `gate_bad_token_never_reaches_the_wire`, `gate_hostile_title_does_not_move_the_split` (partie transport) | `transport::tests::{sans_canal_vivant_le_flux_est_celui_de_hp_a_l_octet_pres, avec_un_canal_vivant_le_flux_porte_exactement_la_ligne_d_echo_de_plus, des_octets_perimes_sur_le_canal_ne_changent_pas_le_flux, sans_jeton_la_porte_ne_change_pas_un_octet_du_flux, la_porte_refuse_le_travail_apres_le_premier_message_sans_rien_commencer, la_porte_voit_le_canal_retour_par_la_pompe_qu_on_lui_prete, un_jeton_qui_ne_passerait_pas_pour_une_ligne_de_l_imprimante_n_atteint_jamais_le_fil, un_titre_hostile_ne_deplace_pas_le_point_de_coupe}` + `hote::tests::{un_canal_mort_donne_le_flux_de_hp_et_aucune_attente, une_imprimante_qui_repond_donne_le_flux_de_hp_et_la_ligne_d_echo, une_imprimante_muette_refuse_le_travail_apres_la_sonde, sigterm_pendant_la_sonde_est_un_info_pas_une_erreur}` | un canal mort ou absent rend le flux de HP à l'OCTET près ; un canal vivant ajoute exactement la ligne d'écho ; un jeton mal formé n'atteint jamais le fil |
| `test_emit.c` `scenario_gate_write1_cut`, `scenario_gate_write2_nothing`, `scenario_gate_write2_cut`, `gate_cut_streams` | `transport::tests::{la_premiere_ecriture_coupee_au_milieu_n_ouvre_pas_la_porte, la_seconde_ecriture_qui_ne_part_pas_du_tout_ne_coupe_ni_ne_commence, la_seconde_ecriture_coupee_au_milieu_coupe_le_flux}` | les deux écritures du préambule, coupées à chaque endroit, laissent le flux dans l'état que `flux::coupe_du_preambule` prévoit |
| `test_emit.c` `write_bounds` : `scenario_stall_expires`, `scenario_no_bound_waits_for_the_backend`, `scenario_accepted_bytes_reset_the_bound`, `scenario_chatty_back_channel_does_not_push_the_bound`, `scenario_epilogue_is_bounded`, `scenario_epilogue_bound_lets_a_reading_backend_through`, `scenario_every_element_is_bounded`, `scenario_setters_clamp` | `transport::tests::{stall_borne_l_absence_de_progres_au_poll_pres, sans_borne_on_attend_le_backend_aussi_longtemps_qu_il_faut, des_octets_acceptes_remettent_la_borne_a_zero, un_canal_bavard_ne_repousse_pas_la_borne, l_epilogue_est_borne_en_tout_par_close_meme_si_stall_est_bien_plus_long, la_borne_de_l_epilogue_laisse_passer_un_backend_qui_lit, close_ne_borne_que_la_fin_pas_les_pages, chaque_element_du_flux_est_borne_et_un_debut_refuse_ne_commence_rien, epingle_delai_i32_rogne_et_ne_deborde_jamais, epingle_jusqu_a_est_toujours_entre_1_et_poll_ms, epingle_les_delais_passes_a_poll_sont_ceux_de_la_table}` + `hote::tests::une_ecriture_qui_expire_dit_pourquoi_et_n_ecrit_pas_la_fin` | l'absence de progrès au `poll` près, la remise à zéro par un octet accepté, l'épilogue borné par `close`, les délais passés à `poll` épinglés à ceux de la table. Sur le faux système, les bornes de dix minutes se vérifient sans dormir |
| `test_emit.c` `scenario_abort_is_not_asked_while_the_output_accepts`, `scenario_abort_cuts_a_blocked_write_at_once`, `scenario_abort_when_the_fatal_frame_arrives_while_blocked`, `scenario_abort_in_the_middle_marks_the_stream_torn`, `fatal_on_byte_sink`, `g_abort_*` | `transport::tests::{l_abandon_n_est_pas_demande_tant_que_la_sortie_avale, une_ecriture_bloquee_sur_panne_fatale_est_coupee_au_prochain_poll_de_100_ms, la_trame_fatale_qui_arrive_pendant_l_attente_coupe_l_ecriture_a_son_arrivee, l_abandon_au_milieu_d_une_page_coupe_le_flux, l_abandon_arme_rogne_le_poll_a_100_ms_meme_sans_aucune_borne}` + `hote::tests::une_panne_fatale_lue_pendant_une_ecriture_bloquee_l_abandonne` | une trame fatale du canal retour coupe une écriture bloquée au prochain `poll` de 100 ms ; elle ne marque le flux coupé que si elle arrive en pleine page |
| `test_emit.c` `now_is_monotonic` | `m12w_sys::liaison_horloge::tests::l_horloge_monotone_ne_recule_pas_et_a_une_fraction_valide` + `m12w_sys::systeme::tests::les_millisecondes_se_tronquent_comme_le_c` + `transport::tests::l_horloge_et_l_arret_du_systeme_sont_ceux_du_faux` | `clock_gettime(CLOCK_MONOTONIC)` ne recule pas ; la conversion en millisecondes tronque comme `m12w_now_ms` |
| `test_raster_in.c` `from_fd`, `test_raster_ref.c` `stop_while_blocked`, `slow_writer` (P3.5 de §6) | `transport::tests::{la_source_sur_descripteur_lit_attend_et_rend_la_fin, la_source_sur_descripteur_obeit_a_l_arret_et_aux_erreurs, la_source_sur_un_descripteur_qui_ne_vient_jamais_est_arretee_par_le_plafond_et_non_par_la_memoire}` | l'enveloppe fd du lecteur raster (D8) : lecture partielle, attente, arrêt par signal, erreurs ; un descripteur qui ne vient jamais est arrêté par un plafond de temps, pas par la mémoire |
| `fuzz_ustatus.c` (aucune ligne dans la table jusqu'ici) | différentiel `ustatus` et `states` (200 000 cas chacun, le même `fuzz.h`) + `ustatus::tests::{le_decoupage_ne_change_rien, les_titres_hostiles, la_definition_unique_du_jeton}`, `states::tests::les_invariants_de_la_table` | découpage indépendant, évènements cohérents, jeton de 1 à 40 octets de `[0-9A-Za-z_-]`, titre piégé inoffensif, table sans contrôle ni bouton nommé : tout cela est dans la sortie comparée au C à l'octet. ASan/UBSan : abandonnés pour ces modules (`forbid(unsafe_code)`) et gardés sur le C |
| `tests/e2e/test_main.py` (22), `test_states.py` (27), `test_wait.py` (58), `test_robust.py` (17), `test_duplex.py` (19) : 143 tests | **non portés : REJOUÉS tels quels** contre le binaire Rust (`make e2e-rust`, `M12W_BUILD=build/rust`) ; en Rust, les mêmes comportements sont dans `hote::tests::{principal_*, frontiere_*, attendre_la_fin_juge_ce_que_l_imprimante_en_dit, la_capture_reelle_*}` et dans les lignes ci-dessus | le binaire livré est la seule chose qui peut dire que le faux système ressemble au vrai (D23). Compte exact des deux côtés et rejeu de `test_wait.Epilogue.test_a_reading_backend_lets_the_epilogue_through` : §P3.6 |
| (aucun test C ne le porte) | `rastertom12w::garde::tests::{un_travail_qui_aboutit_rend_son_code_et_ne_dit_rien, un_panic_donne_une_seule_ligne_error_et_le_code_d_echec, le_code_d_echec_tient_dans_un_exit_code, un_panic_formate_dit_sa_cause, une_charge_sans_texte_est_dite_sans_message, la_cause_est_assainie_comme_toute_ligne_du_journal, une_cause_enorme_est_tronquee_a_la_limite_du_journal, un_stderr_en_panne_ne_change_pas_le_code, un_crochet_qui_panique_pendant_le_travail_est_rattrape}` + les travaux hostiles (P3.6a) | D24 : le C n'a pas de panique à rattraper ; une panique du Rust est une ligne `erreur interne du filtre` et le code 1, comptée par le banc des travaux hostiles |
| `tests/golden/run-golden.sh` (`make golden`) | le MÊME script sur le binaire Rust, tranche arm64 PUIS tranche x86_64 sous Rosetta (`make universel`) : 317 cas par tranche | octets attendus = `captures/hp-*`, la sortie du filtre d'origine de HP ; les 8 refus voulus sont dans `tests/golden/refus.txt` |
| `tools/banc-differentiel.py` (HP vivant sous Rosetta) | `make triple` : le même banc, SANS modification, joué avec le C puis avec le Rust sur la MÊME graine ; `make triple-temoin` : contrôle positif (un octet retourné) | HP = C = Rust par transitivité ; chiffres : §P3.6 |
| `make sanitize`, `make fuzz` (ASan, UBSan, 500 000 cas par fuzzer) | **restent en C** | le Rust sûr ne peut pas avoir de faute mémoire ; le C vit tant que le remplacement n'est pas fait |
| `tests/packaging/*` (installateur, PPD, diagnostic, écouteur) | **hors de cette table** | ils testent l'installation, pas le filtre ; la bascule de l'installeur vers le binaire Rust (« Remplacement ») est hors de cette mission |

## 7. Ce que cette tranche ne fait pas, et ce qui reste à porter

Cette tranche (P3.4) s'arrête à la COMPOSITION du flux : du raster au flux complet (préambule PJL, signature, `START_DOC`, pages, `PAUSE`,
`END_DOC`, épilogue), recto-verso et spool borné compris, sur n'importe quelle `Sortie`. Elle ne fait pas : le transport de `emit.c` (descripteur
non bloquant, `poll`, bornes d'écriture et échéances, canal retour, porte entre les deux écritures du préambule, signaux, horloge) ;
`main` (`ustatus`, `states` et `printer` sont entrés ensuite, avec P3.5a) ; de binaire Rust (`m12w-core` est une bibliothèque, le filtre livré reste le C) ; la mesure de
performance (T10). `unsafe` : six blocs de production, tous dans `m12w-sys/src/liaison_jbig.rs` (D12, D14), aucun dans `m12w-core` ni
dans `xtask`, et c'est contrôlé (D10). Les plafonds `M12W_PJL_SETTINGS_MAX` (`src/job.h`), `M12W_SPOOL_PAGES_MAX` et `M12W_SPOOL_BYTES_MAX`
(`src/spool.h`) sont recoupés par `xtask verifier` comme du texte du C, au même titre que ceux de la frontière hostile (R7).

| Phase | Ce qui entre | Ce que la façade gagne |
|---|---|---|
| P3.3 (faite) | `tampon`, `tramage` + `tuiles` (D11), `bitmap`, `jbig` (m12w-sys, D12 à D14), `zjs`, `encode` ; le triple différentiel du jeu d'or | `encode::page_depuis_raster` : raster, page, `econo` -> les octets de la page ; les tables du tramage sont GÉNÉRÉES (`cargo xtask tuiles`) |
| P3.4 (faite) | `pjl`, `travail`, `duplex`, `spool`, `flux`, `traitement` ; `test_pjl.c`, `test_job.c`, `test_duplex.c`, `test_spool.c`, la composition de `test_emit.c` | `Sortie` et `Crochets` (D16) ; le flux complet comparé à l'octet au vrai binaire C, 317 travaux du jeu d'or et un banc (D18) ; l'ordre des pages d'un recto-verso |
| P3.5a (faite) | `ustatus`, `states`, `durees`, `printer` ; les aides C `diff_ustatus`, `diff_states`, `diff_printer` (écho ET trame) ; `test_ustatus.c`, `test_states.c`, `test_printer.c` et `fuzz_printer.c` (voir §6) | `Imprimante<H, J>` sur quatre traits, la pompe rend les octets (D19), `Preuve` (D20), `Durees` (D21) ; la conversation avec l'imprimante comparée à l'octet au vrai C sur des captures réelles et 200 000 scripts tirés, dans deux variantes de preuve |
| P3.5b (faite) | le TRANSPORT de `emit.c` (une `Sortie` sur un descripteur non bloquant : `write`, `poll`, bornes d'écriture et échéances, canal retour, porte et `ECHO`, deux écritures du préambule au point de `coupe_du_preambule`) et les `Crochets` de `main` (les sept lignes de `traitement.rs`) ; `main` ; `m12w-sys` : `read`, `write`, `poll`, `fcntl`, `sigaction`, `clock_gettime` ; la pompe réelle (qui devra garder la fermeture pour son appel suivant, D19) ; l'enveloppe fd du lecteur raster (D8) ; `stop_while_blocked`, `slow_writer` ; le reste de `test_emit.c` (ligne « transport » de §6) ; le binaire Rust et les 143 tests de bout en bout ; `Imprimante::nouvelle` branchée sur `std::env::var` | de nouveaux fichiers de liaison dans `m12w-sys` (à ajouter à la liste de D14, chacun avec ses `// SAFETY:`) |
| P3.6 (faite) | fuzz différentiel à graine fixe (500 000 cas comparés par famille et par mode), travaux ENTIERS hostiles sur les deux binaires, triple HP = C = Rust (600 cas), tranche x86_64 sous Rosetta et binaire universel signé ad hoc, garde mémoire mécanique (D26 à D28) | rien dans `m12w-core` : la preuve (voir « P3.6 » en §3), `make triple`, `make universel`, `make perf` |
| T10 (faite, un seuil à reconfirmer) | la mesure de performance C contre Rust, dont la mémoire réelle du filtre : `cargo xtask perf` (`make perf`), table et commandes dans `docs/PERFORMANCE.md` ; le recto-verso de cinquante pages sort à 1,21 x le C (seuil 1,2) sur une machine non calme : à rejouer seul sur machine calme | remplace la mesure grossière de `try_reserve` (une réservation par page, voir §2) et celle des recopies du flux (P3.3) |

**Ce que D12 règle.** La tranche précédente (et les commentaires de `m12w-sys`) situait les fonctions système avec l'émission, en P3.4 ;
D8 situait le premier `unsafe` en P3.5. JBIG a fait entrer `m12w-sys` en P3.3 (D12) : le crate existe, avec sa liaison JBIG, son
`build.rs` et ses contrôles. P3.4 n'en a ajouté aucun (D16) et P3.5 AJOUTE les siens : ni l'une ni l'autre n'a à fonder le crate. `emit` s'écrit sur un
trait de destination, `Sortie` (D16), exactement comme D8 le prévoyait pour la lecture : l'enveloppe sur un descripteur attend P3.5.

### Reste à porter (à la fin de P3.6)

Ce que ni cette tranche ni la mission qui l'a prouvée n'ont fait, dit tel quel ; rien ci-dessous n'est un oubli silencieux.

- **Linux.** Fait pour x86_64 glibc (D29) : `m12w-sys` a sa branche Linux (dispositions mesurées par la sonde C), `tools/build-linux.sh` joue `test-rust`, `e2e-rust` et
  `golden-rust`, et les trois sont verts (e2e 143 OK dont 4 sautés réservés à macOS ; golden 309 identiques, 0 écart), sur un hôte calme. **Reste** : un échec de minutage
  d'un essai sur hôte saturé, non reproduit et non expliqué ; Linux arm64 et musl, qui restent un `compile_error!` (non éprouvables ici). Le triple, lui, a besoin de macOS
  et de Rosetta pour le filtre de HP.
- **P3b.** JBIG-KIT 2.2 et l'encodeur JBIG réécrit en Rust. Tant qu'il n'est pas fait, le Rust appelle la bibliothèque C de `third_party/jbig` (D12) : la performance de
  `docs/PERFORMANCE.md` compare donc deux appels à la MÊME bibliothèque, et se refera après P3b.
- **T12 (publication).** Faite à la création de ce dépôt public (arbre nettoyé, historique neuf). T11 (le diagnostic masqué par défaut : série, utilisateur, chemins
  personnels) est livré (`packaging/diagnostic.sh`, 48 tests dans `tests/packaging/test_diagnostic.py`).
- **La suppression du C (« Remplacement », étape C2).** L'installeur pose désormais le filtre Rust (`make livre`) ; le C reste la référence des bancs et le repli
  (`install.sh --binaire build/rastertom12w`). Le retirer ou le ranger (`src/` vers un dossier de référence, outils `xtask` à la place des scripts Python de génération)
  attend l'essai sur papier du filtre Rust.
- **PR-C et PR-D.** Le paquet signé (identité Developer ID) et notarisé, geste du mainteneur : la tranche universelle de `make universel` n'est signée qu'AD HOC. PR-D : hors de cette mission.
- **Un Intel réel.** La tranche x86_64 est jouée sous Rosetta 2 (R14), jamais sur un processeur Intel.
- **La performance sur une machine strictement calme, et sur `main`.** La passe du 11/11 tient tous les seuils (recto-verso-50 à 0,96) mais sa charge a touché 6,4 pendant
  le dernier cas et elle porte sur `a6f8aa2` ; un `make perf` rejoué sur `main` après la fusion donnera la ligne « arbre » définitive (`docs/PERFORMANCE.md`).
- **Les travaux hostiles en reproductibilité** ne portent que sur 2 000 travaux (`REPRO_MAX`), et le banc de `travail` est borné par le temps (29 508 travaux joués sur
  1 000 000 demandés) : voir P3.6.
- **D22 à D25** (le trait `Systeme`, le banc de bout en bout, la garde contre les paniques, le profil release) sont cités par le code et n'ont pas leur texte ici (voir
  leur encadré en §4).
- **Un test chronométré non reproduit.** `test_wait.Epilogue.test_a_reading_backend_lets_the_epilogue_through` a échoué 7 fois sur 10 dans un premier lot de rejeux, puis
  réussi 48 fois sur 48 dans les lots suivants : cause non établie (voir P3.6), à surveiller sur une machine calme.
