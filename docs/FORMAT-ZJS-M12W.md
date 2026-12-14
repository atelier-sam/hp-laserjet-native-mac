# Flux ZjStream de la HP LaserJet Pro M12w : règles mesurées

Ces règles décrivent ce que le filtre HP `rastertozjs` (x86_64) produit pour la M12w, déduites **par différences, en
boîte noire** : le même raster est présenté au filtre HP avec UN champ modifié à la fois, et on lit ce qui change dans
le flux (`tools/sondes-entetes.py`, `tools/matrice-hp.sh`, `tools/zjsdump.py`). Le format a été établi par cette observation, et,
pour la seule table des codes d'état de l'imprimante (`src/states.c`), par une analyse statique du binaire HP (désassemblage et
lecture de ses tables de données, sans rien exécuter), à des fins d'interopérabilité : aucun code de HP n'est repris ni copié, seuls des faits (codes, correspondances) le sont.
Le format ZjStream (Zenographics) est par ailleurs documenté dans foo2zjs (GPL).

Chaque règle a pour preuve une capture stockée dans `captures/hp-<famille>/` et, quand l'entrée a pu être gardée,
son raster d'entrée gelé dans `tests/golden/entrees/<famille>/` (voir « Jeu d'or » en bas). Ce qui n'a PAS été mesuré
est dit comme tel (« non mesuré ») : le filtre natif le **refuse** au lieu de le deviner.

## 1. Chaîne et contrat CUPS

```
PDF ─► cgpdftoraster (Apple) ─► CUPS Raster RaS3 (gris 8 bits, 600 dpi) ─► rastertom12w (nous) ─► backend usb
```

- `argv` = `job utilisateur titre copies options [fichier]` ; raster sur stdin ou `fichier` ; flux ZjStream sur stdout.
- Environnement : `PPD`, `DEVICE_URI`, `CUPS_SERVERROOT`. Descripteur 3 : canal retour du backend (états `USTATUS`).
- Messages sur stderr : `ERROR:`, `WARNING:`, `INFO:`, `DEBUG:`, `PAGE: <n> <copies>`.
- Entrée acceptée : `cupsColorSpace` gris, `cupsBitsPerColor` 8, `cupsBitsPerPixel` 8, `cupsColorOrder` chunky,
  `cupsBytesPerLine == cupsWidth`. Tout autre cas : **refus** (HP : comportement non mesuré). Un flux vide, qui n'est pas
  du raster CUPS ou qui s'arrête au milieu d'une page est un refus aussi : `ERROR:` et sortie non nulle. Le flux lui-même
  peut être brut (RaS3, RaSt) ou compressé en RLE (RaS2, dont le PWG raster est la variante gros-boutiste) : voir §11.

## 2. Enveloppe du flux

```
<ESC>%-12345X@PJL USTATUS JOB=ON\r\n
@PJL USTATUS PAGE=ON\r\n
@PJL USTATUS DEVICE=ON\r\n
@PJL INFO STATUS\r\n
@PJL JOB NAME=<titre>\r\n
<lignes *cupsPJL du PPD, dans l'ordre du PPD>        ex. @PJL SET DENSITY = 3\r\n  @PJL SET JAMRECOVERY = OFF\r\n
@PJL ENTER LANGUAGE=ZJS\r\n
"JZJZ"                                               signature (4 octets)
chunk*                                               voir §3
<ESC>%-12345X@PJL EOJ\r\n<ESC>%-12345X
```

`<ESC>` = 0x1B. Le titre est recopié tel quel par HP ; **nous l'assainissons** (voir §7).

**Une ligne de plus que HP, sur un canal retour vivant.** Le flux de HP n'a pas d'écho. Quand `DEVICE_URI` est `usb:` ou `socket:`
ET que le descripteur 3 est un canal vivant (ouvert en lecture, ni fermé ni à fin de fichier), NOTRE flux porte `@PJL ECHO <jeton>\r\n`
juste après `@PJL INFO STATUS\r\n` : l'imprimante la renvoie, et le filtre n'écrit la suite (le reste du préambule, puis le ZjStream)
qu'à cette réponse (voir `printer.h`). Le jeton est propre à chaque exécution (hexadécimal et `-`, 40 octets au plus). Les octets
du préambule sont sinon ceux de HP. C'est la seule différence d'octets avec le flux de HP pour un même travail (hors le nombre
impair de pages du recto-verso manuel, où HP plante, §6) : le jeu d'or ne la voit pas, car `make golden` lance le filtre avec le
descripteur 3 à fin de fichier (`3</dev/null`), ce qui désarme l'écho.

## 3. Chunks et items

Chunk : en-tête de 16 octets en gros-boutiste `>IIIH2s` = taille TOTALE (en-tête compris), type, nombre d'items,
nombre d'octets d'items (= 12 × nombre d'items), `"ZZ"`. Item : 12 octets `>IHHI` = taille (12), type, `0x0100`, valeur.

| Type | Nom | Taille totale | Contenu |
|---:|---|---:|---|
| 0 | START_DOC | 28 | 1 item : DMCOLLATE (valeur = `Collate` de l'en-tête de la 1re page) |
| 2 | START_PAGE | 172 | 13 items, dans cet ordre (§4) |
| 4 | JBIG_BIH | 36 | en-tête JBIG1 de 20 octets |
| 5 | JBIG_BID | 16 + données | données JBIG1 par blocs de **65 536 octets au plus** ; le dernier est complété à un multiple de 4 |
| 6 | END_JBIG | 16 | — |
| 3 | END_PAGE | 16 | — |
| 11 | PAUSE (« 2600N_PAUSE ») | 16 | recto-verso manuel seulement (§6) |
| 1 | END_DOC | 16 | — |

Un job = un seul START_DOC, puis par page `START_PAGE, BIH, BID+, END_JBIG, END_PAGE`, puis END_DOC.

## 4. START_PAGE : les 13 items

| Item (type) | Valeur |
|---|---|
| DMPAPER (3) | code de format, §5 |
| DMCOPIES (4) | `NumCopies` de l'en-tête (l'argument `copies` d'argv est **ignoré**), recopié tel quel jusqu'à 2³²−1 |
| DMDEFAULTSOURCE (5) | `MediaPosition` de l'en-tête, avec 0 → 7 |
| DMMEDIATYPE (6) | `cupsMediaType` de l'en-tête, recopié |
| NBIE (7) | 1 |
| RESOLUTION_X (8) | `HWResolution[0]` |
| RESOLUTION_Y (9) | 400 si `cupsCompression` = 401 (quelle que soit `HWResolution`) ; `HWResolution[1]` recopié tel quel si `cupsCompression` = 1 (le PPD y met 600 ; mesuré par les sondes `hwres-*`, 0 compris) |
| RASTER_X (12) | 2 × VIDEO_X |
| RASTER_Y (13) | VIDEO_Y |
| VIDEO_BPP (16) | 2 |
| VIDEO_X (17) | `cupsWidth` |
| VIDEO_Y (18) | ⌈`cupsHeight` / 12⌉ × 12 |
| ECONOMODE (23) | 1 si l'option `EconoMode` est présente et différente de « false » (insensible à la casse), sinon 0 ; indépendant du PPD |

BIH : `DL=0 D=0 P=1`, `XD` = ⌈RASTER_X / 128⌉ × 128, `YD` = VIDEO_Y, `L0=128`, `MX=0 MY=0`, ordre `0x03`, options `0x5c`.
Exemple A4, mode 600×400 (captures/hp-a4-defaut/coins-A4.zjs) : VIDEO_X 4758, RASTER_X 9516, VIDEO_Y 6828, XD 9600 →
1200 octets par ligne, bitmap 1 bit de 8 193 600 octets avant compression.

## 5. DMPAPER

Égalité EXACTE (tolérance nulle) entre le `PageSize` ENTIER de l'en-tête (points) et la table ; sinon 0. Mesures :
`tools/sondes-entetes.py` lots 2 et 3 (`captures/hp-sondes/pagesize-*`, `tourne-*`), `captures/hp-matrice/format-*`.
Les décalages d'un point (ex. 596×842, 612×935) donnent 0.

| Format | Droit (L×H pts) → code | Tourné (H×L) → code |
|---|---|---|
| Letter | 612×792 → 1 | 792×612 → 75 |
| Legal | 612×1008 → 5 | 0 |
| A4 | 595×842 → 9 | 842×595 → 77 |
| Executive | 522×756 → 7 | 0 |
| 8.5×13 | 612×936 → 41 | 0 |
| A5 | 420×595 → 11 | 595×420 → 78 |
| A6 | 297×420 → 70 | 420×297 → 83 |
| B5 (JIS) | 516×729 → 13 | 729×516 → 80 |
| Postcard | 284×419 → 43 | 419×284 → 81 |
| Postcard double | 567×420 → 69 | 420×567 → 82 |
| Enveloppe #10 | 297×684 → 20 | 0 |
| Monarch | 279×540 → 37 | 0 |
| Enveloppe B5 | 499×709 → 34 | 0 |
| Enveloppe C5 | 459×649 → 28 | 0 |
| Enveloppe DL | 312×624 → 27 | 624×312 → 113 |
| 16K (3 variantes) | 0 (aucune ne correspond en points entiers) | 0 |

Les champs `cupsPageSize` (flottants) et les dimensions en pixels n'ont aucun effet sur DMPAPER.

## 6. Options, mode, recto-verso

- **Mode de résolution** : `cupsCompression` 401 → 600×400 (RESOLUTION_Y 400), 1 → « 1200 » (RESOLUTION_Y = `HWResolution[1]`, 600 avec le PPD) ;
  deux tables de tramage (`data/seuils-fastres600.json`, `data/seuils-fastres1200.json`). Les autres valeurs ne sont pas
  offertes par le PPD : refusées chez nous (chemin 1 bit chez HP : non mesuré).
- **Densité / bourrage** : options `pjlDensity`, `pjlJamRecovery` = nom de choix du PPD (insensible à la casse) ; sinon
  défaut du PPD. Elles s'écrivent par les gabarits `*cupsPJL` du PPD (`%s`, `%?Choix:texte;`, `%n`). **Ce qu'un gabarit a le
  droit d'écrire** : uniquement des lignes `@PJL SET NOM = VALEUR` (NOM en majuscules, chiffres et `_` ; VALEUR non vide, lettres,
  chiffres et `_`). `SET` ne vaut que pour le travail en cours ; `EOJ`, `JOB`, `ENTER`, `DEFAULT`, `FSDELETE`, un UEL… sont
  refusés (le travail entier, zéro octet), même quand le gabarit n'a que des spécificateurs connus. Le PPD installé est celui de
  l'administrateur et partage la confiance de `*cupsFilter` ; le contrôle est une défense en profondeur, pas une frontière.
- Sans effet sur le flux : `Duplex`/`Tumble` (en-tête ET option PPD), `StraightPath`, `Orientation`, `MirrorPrint`,
  `NegativePrint`, `MediaWeight`, `Margins`, `ImagingBBox`, `OutputFaceUp`, `TraySwitch`.
- **Recto-verso manuel** : déclenché par `sides=two-sided-long-edge|short-edge`. Pour N pages : les pages PAIRES en ordre
  inverse, un chunk PAUSE (type 11), puis les pages IMPAIRES en ordre direct. Bord long et bord court : identiques.
  **Le filtre HP plante pour un nombre impair de pages** (`captures/hp-duplex/p3.err:116`, juste après `addBlankPage`) ;
  notre comportement : compléter par une page blanche (non vérifiable contre HP).
  HP met le travail entier en file (`despoolDuplex`) avant d'émettre quoi que ce soit : la 1re page émise est la dernière lue.
  **Notre réalisation** (`src/duplex.c`, `src/spool.c`, `despool_duplex` dans `src/main.c`) :
  - chaque page est encodée à la lecture et gardée **encodée** en mémoire (plafonds : 10 000 pages et 256 Mio de pages
    encodées ; au-delà, refus avec le message « imprimez le travail en plusieurs fois », rien n'est parti) ;
  - **rien ne part avant la fin de l'entrée** : une erreur d'ici là (flux coupé, page refusée, plafond, SIGTERM) laisse
    ZÉRO octet sur la sortie et le code 1 (jamais un recto sans verso) ; une erreur PENDANT l'impression des pages gardées
    (backend mort, arrêt de cupsd) clôt le flux commencé (END_DOC + épilogue) comme en simplex, sauf s'il est coupé au
    milieu d'un chunk (voir « Flux coupé » ci-dessous) ;
  - le plan d'émission (`m12w_duplex_plan`) est une fonction pure, testée sur N = 1 à 3 000 (permutation, parité, vecteurs
    fixes) : 2 → {2, PAUSE, 1} ; 4 → {4, 2, PAUSE, 1, 3} ; 3 → {B, 2, PAUSE, 1, 3} (B = la page blanche, numéro 4) ;
  - **page blanche** (N impair) : émise en PREMIER (elle devient le verso de la dernière feuille), bitmap entièrement à 0
    (blanc), géométrie et champs d'en-tête de la DERNIÈRE page ; elle ressort identique à un raster blanc de cette page
    passé en simplex (`tests/e2e/test_duplex.py`). **Non vérifiable contre HP** (il plante) : à valider à l'impression réelle ;
  - DMCOLLATE du START_DOC vient de la 1re page lue ; `PAGE: n 1` est écrit à l'émission de chaque page réelle (dans l'ordre
    d'émission), jamais pour la page blanche.

- **Flux coupé, arrêt de cupsd, épilogue** (revue externe, 23/10) :
  - un échec ou un SIGTERM clôt TOUT flux dont un octet est parti, même pendant la 1re page : un travail PJL ouvert ne reste
    pas ouvert dans l'imprimante ; la sortie est 1 ;
  - **sauf** si une écriture a été coupée au milieu d'un chunk (backend mort, ou backend qui n'avale plus) : chaque chunk annonce
    sa taille, END_DOC et l'épilogue seraient lus comme la suite des données de la page coupée. Le flux est alors `torn`, rien
    n'y est ajouté (`m12w_emit_finish` refuse), la sortie est 1 et un `WARNING:` le dit ;
  - SIGTERM pendant l'envoi d'un chunk : tant que le backend avale, le chunk en cours est fini (puis le flux se clôt) ; le filtre
    ne renonce qu'après 2 s sans un octet de progrès. Cupsd tue le backend en même temps, donc une page de plusieurs centaines de
    Kio vers un backend vivant mais lent ne reste pas coupée par principe ;
  - **l'épilogue fait partie du travail** : s'il ne peut pas partir (EPIPE, disque plein…), la sortie est 1. La sortie 0 promet
    que tout a été transmis, et cupsd en conclut « travail terminé » sans reprise ;
  - l'épilogue (END_DOC + `@PJL EOJ`) est écrit en `T_CLOSE_MS` au plus (5 s par défaut), mesuré par `poll`, sans signal d'horloge
    (il n'y a plus d'`alarm`), pour toutes les destinations : un backend qui n'avale plus fait échouer la clôture (sortie 1,
    `ERROR:` « l'imprimante n'a pas accepté la fin du travail en 5 s : éteignez puis rallumez l'imprimante, puis relancez
    l'impression »), il ne fait pas mourir le filtre.

## 7. Tramage et compression

- **Tramage** : tuile 12×12 × 3 seuils par position ; niveau 0..3 écrit sur 2 bits par pixel (VIDEO_BPP = 2) ; deux tables.
  0 bit d'écart prouvé sur texte, gris, coins, A4, deux modes. Lignes de remplissage et colonnes de remplissage à 0.
- **JBIG1** : codeur JBIG-KIT 2.1 dont l'appel `jbg_buf_remove_zeros` est neutralisé (HP garde les octets 00 de fin
  de chaque PSCD). Bandes de 128 lignes (`L0=128`). Voir `third_party/jbig/PATCH.md`.

## 8. Durcissements volontaires par rapport à HP

Titre PJL assaini (retours à la ligne, ESC, contrôles → espace ; 255 octets, coupe UTF-8 propre) · refus de toute entrée
hors périmètre (§1) · plafonds de dimension (largeur ≤ 20 000, hauteur ≤ 30 000 px) et de bitmap (256 Mio) · **plancher
de largeur de 13 px** : à 1 px de large, sur un pixel blanc, HP écrit des points noirs parasites dans la colonne de gauche
des lignes 1 à 11 de la bande (`sondes/dim-1x1`, seul écart de tout le jeu d'or) ; des essais non gelés à 1, 2, 3 et 12 px en
montrent aussi, à 13 px (`sondes/dim-13x7`) le flux redevient celui du modèle. Défaut de HP sur des pages d'un demi-millimètre,
non reproduit : refus (A6 = plus de 2 400 px) · gabarit
`*cupsPJL` à spécificateur inconnu OU qui n'écrit pas que des `@PJL SET` refusé · émission page-atomique (aucun octet
avant la 1re page complète ; erreur ensuite : épilogue propre, sauf page coupée au milieu, §6) · lecteur raster à mémoire bornée avant toute allocation (§11) · SIGTERM obéi même en attente
de l'entrée · `PAGE:` sur stderr · recto-verso manuel : travail gardé encodé avec plafonds, zéro octet sur erreur avant la
fin de l'entrée (§6) · ligne `@PJL ECHO <jeton>` de plus dans le préambule, seulement sur un canal retour vivant (§2).
Détail et justifications : `PLAN.md` §3 du dossier de session.

## 9. Jeu d'or

`tests/golden/` : pour chaque cas, le raster d'entrée gelé (`entrees/<famille>/<cas>.ras.gz` + `.cmd` = options, copies,
utilisateur, titre) et la sortie HP attendue (`captures/hp-<famille>/<cas>.zjs`). `tools/geler-golden.sh` les produit
contre le filtre HP vivant ET vérifie que la re-capture est identique à la capture stockée. **Familles gelées** :
matrice (48 cas d'options), a4-defaut (5), variantes (13), modes (4), sondes d'en-tête, banc (60 cas tirés par le banc
différentiel, dont 10 pages de plus de 64 Kio donc à plusieurs BID), duplex (19 cas : 3 de pages distinctes + 16 tirés par le
banc en recto-verso, de 2 à 6 pages, géométries mêlées).
**Familles de la v0.3.0** (les mêmes cas, joués avec le PPD de HP de la famille et le `rastertozjs` du paquet « HP Printer Drivers » 5.1.1 d'Apple,
même `LC_UUID` que celui de la M12w, lancé sous Rosetta ; l'oracle n'est pas dans le dépôt) : `p1100` (PPD `hp1100`, 25 cas), `p1100w` (PPD
`hp1100w`, 8 cas), `m1130` (PPD `hp1130`, 25 cas) et `m1210` (PPD `hp1210nf`, 8 cas) : A4 et Letter, 600 dpi, EconoMode, densité, copies,
recto-verso manuel sur A6 et, pour les jeux complets, les formats Legal, A5, Env10, le bac manuel, les bandes de gris (`cupsCompression` 401 et 1).
Au total 375 cas identiques (309 + 66) et 8 refus voulus. `tools/geler-golden.sh` les produit avec `HP_ORACLE=<dossier de l'oracle>`.
Les PPD de HP de ces familles ne diffèrent de celui de la M12w que par la casse d'un mot des `UIConstraints` : ce qui fait la différence
d'un modèle à l'autre est l'identité du PPD (nom, `*Product`, 1284), jamais un cas du filtre.
**Non rejouable** : `captures/hp-duplex/p1..p4s` (entrée d'origine perdue) — remplacée par la famille « duplex ».

## 10. Banc différentiel et temps

`tools/banc-differentiel.py` (`make bench`) passe le même travail dans le filtre HP vivant et dans `rastertom12w` et exige
des flux identiques à l'octet : bruit à toutes les valeurs de gris sur toute la tuile 12x12, largeurs et hauteurs aux
frontières (multiples de 4, 12, 128, ±1), pages dépassant 65 536 octets (plusieurs BID), travaux de 1 à 3 pages,
un septième d'entre eux en recto-verso manuel (2, 4 ou 6 pages : les nombres impairs plantent HP, donc non comparables),
combinaisons d'options, formats de la table DMPAPER ou à un point près. Mesuré à la clôture de P3 : plus de 8 000 cas
aléatoires, 0 écart. `--chrono` compare le temps de bout en bout (médiane et p95) : le filtre natif n'est jamais plus lent
que HP (1,3 à 2,0 fois plus rapide selon la page). Une optimisation exacte y contribue : `m12w_halftone_row` saute les
blocs de 64 px dont le gris est partout au-dessus du plus grand seuil de la ligne de tuile (255 n'est jamais inférieur à
un seuil `uint8`), qui ne produiraient que des pixels de niveau 0 ; `test_halftone.c` le prouve contre le calcul pixel à
pixel.

## 11. Lecteur raster d'entrée et robustesse

**Pourquoi `src/raster_in.c` ne s'appuie pas sur libcups.** Mesuré sur le libcups de macOS : `cupsRasterReadHeader2` alloue
`cupsBytesPerLine` octets (jusqu'à plusieurs Gio, remis à zéro) dès que l'en-tête est lu ; dans un flux compressé il lit
par blocs en avance (environ 2 × la ligne), si bien que l'en-tête d'une page arrive à libcups avant que nous ayons pu le
contrôler (un garde posé autour de son rappel de lecture laissait passer des en-têtes de page 2 à 4 Gio) ; il ne saute
pas les lignes non lues avant l'en-tête suivant ; il permute les échantillons 12/16 bits d'un flux permuté ; et macOS
n'applique pas `RLIMIT_AS`, qui aurait borné l'allocation. Lire nous-mêmes borne la mémoire AVANT d'allouer, rend les
troncatures exactes à l'octet, rend l'attente de l'entrée interruptible (`poll()` d'au plus 1 s + rappel d'arrêt : un
SIGTERM de cupsd la libère, l'arrêt est un `INFO:`, pas une `ERROR:`), et nous sort de l'API raster de libcups que CUPS 3
change. libcups reste lié pour `cupsParseOptions` seulement ; il sert aussi, **dans les tests**, d'écrivain de référence
(`tests/unit/rasgen.h`) et d'oracle de relecture.

**Périmètre.** Signatures `RaS3` (v3 brut, en-tête de 1796 octets), `RaSt` (v1 brut, 420 octets) et `RaS2` (v2 RLE, 1796
octets), dans les deux boutismes (un fichier gros-boutiste est lu en permutant les mots de l'en-tête). Le raster Apple
(`UNIR`) et tout autre flux sont refusés. Seuls les pixels « chunky » se lisent. Plafonds : `cupsBytesPerLine` ≤ 1 Mio au
lecteur (le filtre n'accepte de toute façon que `== cupsWidth ≤ 20 000`), hauteur ≤ 30 000, bitmap ≤ 256 Mio ; une erreur de
flux est définitive (les appels suivants rendent la même).

**Preuves.** `tests/unit/test_raster_ref.c` : relecture identique à libcups sur toutes les formes valides, dans les trois
modes d'écriture et les deux boutismes, troncature à chaque octet, flux hostiles, arrêt. `tests/e2e/test_robust.py` : le vrai
binaire, entrée coupée à chaque octet (brute et compressée), flux RaS2 identique au RaS3, arrivée par petits morceaux,
en-têtes à plusieurs Gio sans allocation (crête mémoire mesurée), SIGTERM en attente d'entrée / en milieu de page / entre
deux pages, lecteur lent ou mort, canal retour fd 3 bavard, fermé ou illisible.

**Fuzz** (`make fuzz`, ASan + UBSan, graines fixes, rejouable) : trois fuzzers, `fuzz_raster` (lecteur + encodeur, avec
le décodeur JBIG-KIT en oracle sur chaque page acceptée et libcups en oracle de relecture), `fuzz_options` (options et
gabarits `*cupsPJL`) et `fuzz_ppd` (lecteur de PPD). `FUZZ_N` (500 000 par défaut) et `FUZZ_GRAINE` (1) règlent la
campagne ; `make test` en joue 3 000 par fuzzer. Un cas fautif est écrit en `fuzz-fail-<nom>-<cas>.<ext>` avec la commande
qui le rejoue (`build/fuzz_raster 1 <graine> <cas>`). Mesuré à la clôture de P4 : 3 × 500 000 cas, 0 faute, environ deux minutes.

## 12. Le canal retour de l'imprimante : formes mesurées (27/10/2026)

Ce que la M12w dit sur le descripteur 3 du backend usb, octets bruts (CR LF, une trame finit par FF, 0x0C). Captures et chronologies
dans `tests/unit/retour-reel/` (README), relevés horodatés dans les notes de mesure de l'auteur. Rien de tout cela
n'entre dans le flux d'impression : c'est ce que le filtre LIT.

| Trame | Forme mesurée | Quand |
|---|---|---|
| état demandé | `@PJL INFO STATUS`, `CODE=10209`, `DISPLAY=""`, `ONLINE=TRUE` | réponse au préambule (16 à 95 ms) |
| écho | `@PJL ECHO <jeton>` | réponse à la ligne d'écho du filtre ; le jeton est propre à l'exécution : une réponse périmée porte celui d'une autre |
| état du dispositif | `@PJL USTATUS DEVICE`, `CODE=10023` (début d'impression) puis `10209` (retour au repos) | autour du travail |
| début de travail | `@PJL USTATUS JOB` puis la ligne `START` | tout de suite après les données du préambule |
| page imprimée | `@PJL USTATUS PAGE` puis la ligne `1` (le numéro de page seul, PAS `PAGES=1`) | à la sortie de la feuille |
| fin de travail | `@PJL USTATUS JOB` puis `END`, `RESULT=OK`, `PAGES=1` (cet ordre ; ni `NAME=` ni `ID=`) | 20 ms après la page |
| page tenue | `@PJL USTATUS DEVICE`, `CODE=41104`, `DISPLAY="Normal"`, `ONLINE=FALSE` | 0,34 s après le début, en `MediaPosition 4` (bac manuel) |

- Les réponses d'une session arrivent parfois dans la SUIVANTE (440 à 530 ms plus tard sur des sessions courtes) : d'où le jeton
  d'écho. Le DEVICE 10209 de fin tombe 90 ms APRÈS la fin de travail, hors session pour un filtre déjà sorti.
- `MediaPosition 7` (bac « Auto », `DMDEFAULTSOURCE` 7) : la page sort du bac principal sans geste, la fin de travail arrive en 6,9 s.
  `MediaPosition 4` (bac « Manual », `DMDEFAULTSOURCE` 4) : l'imprimante tient la page (41104, plage 41100-41199 = « feuille dans le
  bac manuel ») et ne dit plus rien pendant au moins 300 s. Les deux flux ne diffèrent que par `DMDEFAULTSOURCE`.
- Un UEL seul ne libère pas la page tenue ; le délai d'E/S de l'imprimante est de 120 s (`@PJL INQUIRE TIMEOUT`).
- **Jamais capturé** : ce qui suit un Go sur une page tenue, la forme d'une annulation par le panneau de l'imprimante (`RESULT=` ?),
  le code d'un bac principal vide en `Auto`. Le filtre ne devine aucune de ces trames : un END sans `RESULT=` lisible reste un signe de
  vie, jamais un succès (`src/printer.h`).
