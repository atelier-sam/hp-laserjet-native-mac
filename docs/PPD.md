# Le PPD natif de la M12w (et des 34 autres modèles)

**v0.3.0 : 35 PPD, un par modèle.** Les six M11-M13 (`packaging/m12w-natif.ppd`, `m11w-natif.ppd`, `m13cw-natif.ppd`, `m12a-natif.ppd`,
`m11a-natif.ppd`, `m13c-natif.ppd`), les douze P1100 (`p1102-natif.ppd` ... `p1109w-natif.ppd`) et les dix-sept M1130 / M1210
(`m1132-natif.ppd` ... `m1219nfg-natif.ppd`), tous générés par `cargo xtask ppd` depuis les enregistrements `famille|` et `modele|` de
`data/options-m12w.txt` (un `modele|` par `famille|`, imposé par le lecteur ; un identifiant USB peut être partagé par plusieurs PPD, ou
valoir `-` quand aucune source vérifiable ne le donne). Chaque PPD porte le `*ModelName`, le `*NickName` (« HP LaserJet Pro M13cw (natif arm64) »,
« HP LaserJet Professional P1102 (natif arm64) », « HP LaserJet Professional M1132 MFP (natif arm64) » : le nom de HP, sans suffixe de
révision, `*FileVersion` le porte), le `*Product` et le `*1284DeviceID` de SON modèle, tels que le PPD de HP les déclare. La même commande écrit
le tableau des modèles de `packaging/lib-m12w.sh` (entre `# >>> TABLEAU DES MODELES` et `# <<< FIN DU TABLEAU DES MODELES`) que lisent
l'installeur, le désinstalleur et le diagnostic ; `cargo xtask verifier` refuse tout écart. Seule la M12w a été essayée sur papier. Le reste
de cette page décrit le PPD de la M12w ; les autres en diffèrent par ces seules lignes d'identité (`*PCFileName`, `*Product`, `*ModelName`,
`*ShortNickName`, `*NickName`, `*1284DeviceID`). Les PPD de HP des P1100 (`hp1100`, `hp1100w`) et des M1130 / M1210 (`hp1130`, `hp1210nf`) ont
les mêmes options et les mêmes choix que celui de la M12w : ce qui change d'un modèle à l'autre est donc l'identité, jamais une option.

`packaging/m12w-natif.ppd` est le PPD de la file d'impression du filtre natif. Il est **écrit pour ce dépôt** et **commité**.
Ce n'est plus une copie retouchée du PPD de HP : `packaging/derive-ppd.py`, qui jouait ce rôle, est **retiré** (l'installeur v2
installe ce PPD-ci, voir §Chemin du filtre ; ce qui a été repris ou abandonné de ses exigences et de ses 42 tests est écrit plus bas).

```
data/options-m12w.txt  --cargo xtask ppd-->  packaging/m12w-natif.ppd  --cargo xtask verifier-->  make portes
   (seule source)           (généré, commité)                              (refuse tout écart)
```

Rien n'est retouché à la main dans le PPD : `cargo xtask verifier` le régénère en mémoire et sort en code 1 au premier octet
qui diffère du fichier commité, en disant la ligne.

## Fichier de données

`data/options-m12w.txt` : une ligne = un enregistrement `genre|champ|champ|...`. Le format est volontairement nu (ni TOML, ni
JSON, ni crate : zéro dépendance, et le cœur Rust du filtre pourra le relire tel quel). Il est **strict** : le lecteur
(`rust/xtask/src/donnees.rs`) refuse tout ce qu'il ne reconnaît pas plutôt que de le deviner.

- lignes vides et lignes `#...` ignorées ; rien d'autre n'est toléré (espace en début ou fin de ligne ou de champ, tabulation,
  retour chariot, dernière ligne sans LF, UTF-8 invalide) ;
- nombres : chiffres décimaux seuls, sans zéro initial ; noms d'options et de choix : `[A-Za-z0-9_.+-]`, 1 à 47 octets
  (la règle `token_ok` de `src/ppdmin.c`) ; libellés : sans `|`, `:`, `/` ni guillemet ;
- chaque libellé existe en anglais puis en français ; la première ligne utile est `format|1` (un autre numéro est refusé) ;
- les genres connus sont ceux du fichier lui-même (en-tête commenté) : `modele`, `version`, `marque`, `filtre`, `marges`,
  `papier-perso`, `option`, `groupe`, `defaut`, `papier`, `choix`, `incompatible`, `bac`, `support`, `pjl`, `resolution` ;
- cohérences exigées au chargement : chaque défaut est un de ses choix, `ImageableArea` = `PaperDimension` moins les marges,
  `PaperDimension` à un demi-point du `PageSize` entier, mêmes ensembles de choix que ceux que le générateur sait écrire.

Pour ajouter une langue ou une colonne : passer à `format|2` (voir §Langues). Pour changer une valeur : modifier le fichier,
`cargo xtask ppd`, commiter les deux.

## Exigences reprises de `derive-ppd.py` (retiré)

`derive-ppd.py` faisait cinq modifications au PPD de HP. Chacune est ici une **exigence écrite**, avec ce qui la tient.

| # | Exigence | Dans le PPD natif | Ce qui la tient |
|---|---|---|---|
| 1 | La ligne `*cupsFilter:` du raster vise NOTRE binaire, par chemin absolu | `*cupsFilter: "application/vnd.cups-raster 100 /Library/Printers/pilote-hp-m12w/rastertom12w"` (une seule ligne de filtre) | `verifier` (PPD = régénération de `filtre\|...`) ; contrat `est_a_nous` de `lib-m12w.sh` (même chemin relu par `filtre_raster_du_ppd`) |
| 2 | Pas de filtre de commande `usbink` (niveaux d'encre, hors V1) | absent : le générateur n'écrit aucun `application/vnd.cups-command` | test `ppd::le_ppd_n_a_ni_usbink_ni_commandes` ; `verifier` |
| 3 | Pas de ligne `*cupsCommands:` | absente, même raison (une commande ne doit jamais viser un filtre absent) | idem |
| 4 | `*NickName` et `*ShortNickName` suffixés, pour distinguer notre file dans les dialogues | `HP LaserJet Pro M12w (natif arm64)` (sans « , révision » depuis la v0.2.2) et `HP LaserJet M12w (arm64)` | test `ppd::le_ppd_porte_la_marque...` ; `est_a_nous` cherche `(natif arm64)` |
| 5 | Bac `Auto` (`MediaPosition 7`, la source automatique de `src/page.c`) à côté de `Manual` (`MediaPosition 4`), **par défaut**, traduit dans chaque langue déclarée | `*DefaultInputSlot: Auto`, `*InputSlot Auto/...` puis `Manual/...`, traduits en `fr` | `cupstestppd` strict (une traduction manquante est un ÉCHEC) ; test `cupsfilter` (en-tête du raster : `MediaPosition 7`) |

Les post-conditions de `derive-ppd.py` se retrouvent ainsi :

- « exactement un filtre raster » : vrai par construction (le générateur en écrit un) ;
- « pas d'`Auto` déjà présent », « bloc des bacs de la forme que HP livre », « langue déclarée sans libellé `Auto` » : **sans objet**,
  il n'y a plus de PPD d'entrée à reconnaître ; leur rôle (ne jamais livrer un PPD à moitié conforme) est tenu par
  `verifier` + `cupstestppd` ;
- « `Manual` puis `Auto`, dans cet ordre » : **abandonné**. Cet ordre venait de l'insertion d'une ligne après celle de HP.
  Ici `Auto` (le défaut) est listé en premier.

## Les 42 tests retirés avec `derive-ppd.py`

`tests/packaging/test_derive_ppd.py` (42 tests : `TestDerive` 12, `TestBacAuto` 11, `TestRefus` 17, `TestLigneDeCommande` 2) est retiré avec le
script qu'il éprouvait, dans le même commit que lui. Aucun n'a été supprimé « pour passer au vert » : chacun est **repris** (là où la
question existe encore), **remplacé** (par un contrôle d'un autre outil) ou **abandonné** (la question a disparu), et la raison est
écrite. `ppd_pour_dossier` (`lib-m12w.sh`) est testé par `tests/packaging/test_ppd_pour_dossier.py`.

| Retiré | Sort | Où c'est tenu maintenant |
|---|---|---|
| `TestDerive` : `test_nominal`, `lignes_non_concernees_identiques`, `ppd_reel_seules_cinq_familles_de_lignes_changent` | repris | `test_ppd_pour_dossier.py` : sur neuf formes de dossier, **une seule** ligne du PPD change (cinq familles de lignes changeaient) ; `test_install_sans_hp.py` : le PPD installé = celui du dépôt au seul chemin du filtre près |
| `TestDerive` : `fins_de_ligne_crlf_conservees`, `cout_du_filtre_conserve`, `deterministe` | repris | `test_ppd_pour_dossier.py` : CRLF conservées sans LF nu, coût `0 / 100 / 250 / 9999` conservé, deux passages = mêmes octets |
| `TestDerive` : `deux_filtres_raster_refuse`, `zero_filtre_raster_refuse`, `filtre_de_type_inconnu_refuse`, `chemin_relatif_ou_piege_refuse` | repris | `test_ppd_pour_dossier.py::TestRefus` : deux filtres, aucun, un filtre de commande, huit chemins (HP, relatif, `..`, qui prolonge le nôtre, vide...) sont refusés, chacun contre un contrôle positif ; de bout en bout, `install.sh` sort en 66 sans rien écrire |
| `TestDerive` : `ppd_reel_derive_reste_conforme_pour_cupstestppd` | remplacé | `test_cupsfilter_ppd.py` : `cupstestppd` sur le PPD du dépôt (même contrôle qu'avant sur le même contenu, à ceci près que ce PPD n'est plus dérivé). Non mesuré : `cupstestppd` sur un PPD à dossier substitué (seule la ligne du filtre diffère, et elle est relue par `filtre_raster_du_ppd`) |
| `TestDerive` : `entree_trop_grosse_refusee` | abandonné | la borne protégeait la lecture, en mémoire, d'un PPD de HP venu de la machine ; `sed` lit en flux, et `--ppd` est donné par la personne qui lance `sudo`. **Aucun test d'un très gros `--ppd`** |
| `TestBacAuto` : `auto_present_avec_media_position_7`, `manual_toujours_present_avec_media_position_4`, `defaut_est_auto` | remplacé | `ppd::le_ppd_porte_la_marque_le_filtre_et_le_bac_auto_par_defaut` (`Auto` = 7, `Manual` = 4, `Auto` par défaut), `cargo xtask verifier`, et `test_cupsfilter_ppd.py` (le raster sort avec `MediaPosition 7`) |
| `TestBacAuto` : `traduction_dans_chaque_langue_declaree_juste_apres_manual`, `toutes_les_langues_de_la_m12w_sont_traduites`, `sans_langue_declaree_pas_de_traduction` | remplacé | `cupstestppd` en mode strict (une traduction manquante est un ÉCHEC : voir §Langues) ; une seule langue déclarée, le français, écrite pour ce dépôt |
| `TestBacAuto` : `la_constante_pilote_le_defaut`, `auto_dans_le_bloc_juste_apres_manual`, `post_condition_voit_un_bac_mal_place_ou_absent`, `la_post_condition_garde_la_sortie_de_deriver`, `deux_derivations_donnent_les_memes_octets_et_la_seconde_est_refusee` | abandonné | pas de constante Python, pas d'insertion après la ligne de HP (l'ordre `Manual` puis `Auto` est abandonné, voir §Exigences), pas de dérivation rejouable sur sa propre sortie. Le rôle de la post-condition (ne jamais livrer un PPD à moitié conforme) est tenu par `verifier` (octet pour octet) |
| `TestRefus` : les 17 (bloc des bacs absent, non fermé, en double ; `Manual` absent, déplacé, en double, d'une autre position ; défaut absent, en double, différent ; langue sans traduction ; deux `*cupsLanguages` ; `Auto` déjà présent ; dernière ligne sans fin de ligne) | abandonné | ils décrivaient la **reconnaissance d'un PPD de HP** en entrée ; il n'y en a plus. Un PPD qui n'est pas le nôtre est refusé d'un bloc par `ppd_pour_dossier` (`test_install_sans_hp.py::test_ppd_de_hp_refuse_comme_source` avec le PPD de HP du faux CUPS), et le nôtre est généré, donc sans ces défauts (`verifier`) |
| `TestLigneDeCommande` : `nominal_ecrit_ce_que_deriver_rend`, `refus_code_65_sans_rien_ecrire` | remplacé | `install.sh` : PPD installé = celui du dépôt (nominal) ; PPD refusé = code 66, rien d'installé, aucune commande qui modifie CUPS (`test_ppd_de_hp_refuse_comme_source`) |

## Ce que le PPD natif ne porte pas

`derive-ppd.py` recopiait tout le reste du PPD de HP (il est retiré). Le PPD natif n'a que ce que le filtre, CUPS et `cupstestppd` utilisent.

| Absent | Raison |
|---|---|
| `*cupsIPPReason` (15 raisons propres à HP) | le filtre n'émet que des raisons IPP standard (`media-empty`, `media-jam`, `media-needed`, `cover-open`, `toner-empty`, `other`, `connecting-to-device` : `src/states.c`), qui n'ont pas besoin de texte propre |
| `*cupsModelNumber` | ni le filtre ni l'installeur ne le lisent |
| `*APPrinterIconPath`, `*APPrinterUtilityPath` | pointent vers l'utilitaire et l'icône de HP, que la file native n'installe pas |
| `*Font`, `*TTRasterizer` | le filtre reçoit un raster, jamais du PostScript ; `cupstestppd` est conforme sans |
| `*Product`/`*1284DeviceID` des M11w et M13cw | (avant la v0.2.0) la file était celle de la M12w ; depuis la v0.2.0 ils sont repris de HP |
| traductions dans 13 langues | voir §Langues |
| six noms de formats | voir §Noms de formats |

## Noms de formats

Dix-huit formats, dimensions du filtre (`PAPIERS[]` de `src/page.c`) : le `PageSize` envoyé au travail est toujours **l'entier**
que le filtre sait mettre en face d'un code DMPAPER (`cargo xtask verifier` recoupe le fichier de données et ce tableau, dans les
deux sens). Les trois formats « 16K » n'ont pas de code DMPAPER (code 0, comme pour HP).

Six noms de choix ne sont pas ceux de la file de HP (liste complète dans le rapport de comparaison, hors dépôt) : le PPD natif
suit les noms Adobe standard, que `cupstestppd` signale sinon (`WARN La taille « ... » devrait porter le nom Adobe standard`,
mesuré sur une copie jetable). Conséquence : `lp -o PageSize=<ancien nom HP>` n'est plus reconnu sur la file native. Le filtre
lit le format dans l'en-tête du raster, jamais dans le nom du choix : aucun effet sur le flux.

## Langues

Le PPD déclare `*cupsLanguages: "fr"` et porte **toutes** les traductions françaises (groupes, options, choix), écrites pour ce
dépôt (UTF-8, préfixe `*fr.`). L'anglais est la langue de base.

**Critère** : `cupstestppd` (mode strict, sans `-W`) doit rendre le PPD valide sans une seule ligne de plus que le verdict.
Mesuré sur des copies jetables : avec `fr` complet, exit 0 et une ligne ; avec `*cupsLanguages: "fr de"` sans traductions `de`,
ou avec `fr` déclaré sans lignes `*fr.`, exit 4 et 54 lignes (« Chaîne de traduction manquante » pour chaque option et chaque
choix). Une langue n'est donc déclarée que si elle est complète.

Les 13 langues de HP (`da de es fi fr it ko nl no sv pt zh_CN zh_TW`) ne sont **pas** reprises : `derive-ppd.py` n'avait écrit
que le mot « Automatique » dans chacune, le reste étant le texte de HP, qu'on ne redistribue pas. Une langue absente retombe sur
l'anglais (mesuré avec `ppdLocalize` de libcups : locale `fr` = libellés français, accents intacts ; `en` et `de` = libellés
anglais). Ajouter une langue = une colonne de plus dans le fichier de données (`format|2`), pas une retouche du PPD.

## Chemin du filtre

Le chemin canonique est celui de l'installeur par défaut : `/Library/Printers/pilote-hp-m12w/rastertom12w` (ligne `filtre|...`
du fichier de données). `lib-m12w.sh` (`est_a_nous`) compare ce chemin à `$DOSSIER/rastertom12w`.

Avec `--dossier DIR`, l'installeur substitue le chemin dans la copie du PPD qu'il passe à `lpadmin`, sans toucher au PPD commité
(`ppd_pour_dossier` de `packaging/lib-m12w.sh`, aucun python3) :

```sh
sed "s|^\(\*cupsFilter:[[:space:]]*\"application/vnd\.cups-raster[[:space:]][0-9]*[[:space:]]\)/Library/Printers/pilote-hp-m12w/rastertom12w\"|\1$DOSSIER/rastertom12w\"|" \
    packaging/m12w-natif.ppd > natif.ppd
```

`valider_dossier` borne `$DOSSIER` (sous `/Library/Printers`, nom `pilote-hp-m12w*`, ni `..` ni espace, ni guillemet ni caractère de
contrôle) mais n'écarte ni `&` ni `\` ni `|` : `ppd_pour_dossier` les **échappe** avant de les passer à `sed`, et ne croit pas
le `sed`, il vérifie le résultat : une seule ligne `*cupsFilter` de type raster, qui désigne `$DOSSIER/rastertom12w` (relu par
`filtre_raster_du_ppd`), et la marque `(natif arm64)` que `est_a_nous` cherche. Un autre PPD (celui de HP, un chemin relatif ou qui
prolonge le nôtre) est donc **refusé** (`install.sh` sort en 66) et jamais installé « à moitié substitué ». Verrouillé par
`tests/packaging/test_ppd_pour_dossier.py` (substitution mot pour mot sur neuf formes de dossier, chemin canonique octet pour octet,
coût et CRLF conservés, un commentaire qui recopie la ligne du filtre laissé tel quel, sept refus éprouvés chacun contre un contrôle
positif ; 14 tests) et, de bout en bout, par
`tests/packaging/test_install_sans_hp.py` (le PPD installé est celui du dépôt au seul chemin du filtre près).

## Comparaison avec le PPD de HP

Lecture seule de `/etc/cups/ppd/HP_LaserJet_Pro_M12w.ppd`, jamais copié ici. Le détail option par option (noms, charges utiles)
est dans le rapport de session, **hors dépôt**. Seuls les comptes sont consignés. Définitions : une option est identique si les
deux PPD la déclarent ; un choix est le triplet (option, nom, charge utile) et une charge qui diffère compte pour un choix retiré
(HP) et un choix ajouté (nous) ; un format est le triplet (nom, `PaperDimension`, `ImageableArea`), comparé à 0,01 point.

| catégorie | identiques | ajoutés (chez nous seulement) | retirés (chez HP seulement) |
|---|---|---|---|
| options | 9 | 0 | 0 |
| choix | 55 | 13 | 12 |
| formats | 12 | 6 | 6 |

Libellés (textes lisibles, anglais de base et traductions) : 160 chez nous, dont **59 identiques mot pour mot** à ceux de HP. 25 de
ces 59 ne sont que le nom du choix (`A4/A4`, `1/1`) ; les 34 autres sont des termes d'usage courant : 18 en anglais
(`Yes`/`No`, `Envelope` et les noms d'enveloppes Adobe, `Labels`, `Vellum`...) et 16 en français (`Oui`/`Non`, `Enveloppe`,
`Papier`, `Résolution`, et huit expressions : « Impression recto verso », « Densité d'impression », « Reprise après bourrage »,
« Alimentation manuelle »...). Le PPD est généré depuis notre fichier de données ; ces coïncidences sont la traduction
naturelle des mêmes mots, pas une copie, mais **elles existent** : si zéro coïncidence est exigé, c'est une édition de ces
lignes du fichier de données et une régénération.

Les 13 choix ajoutés sont le bac `Auto` (exigence 5) et les 6 noms de formats renommés, comptés dans `PageSize` et dans
`PageRegion`. Les 12 retirés sont les anciens noms de ces 6 formats, dans les deux options.

## Contrôles

| Contrôle | Où | Ce qu'il refuse |
|---|---|---|
| `cargo xtask verifier` | `make portes` | PPD commité ≠ régénération ; formats du fichier de données ≠ `PAPIERS[]` ; gabarit `*cupsPJL`, défaut ou choix que le lecteur du filtre (`src/ppdmin.c`, bornes de `src/ppdmin.h`) lirait autrement ; règle `token_ok` du C qui aurait changé de forme |
| `cargo test` (`rust/xtask`) | `make portes` | le lecteur de données strict, le générateur, les mutations du vérificateur (octet du PPD, valeur de données, taille de `PAPIERS[]`) |
| `tests/packaging/test_cupsfilter_ppd.py` | `make test` | `cupsfilter -p m12w-natif.ppd -m application/vnd.cups-raster` sur les 22 PDF de `tests/entrees/` (une page par taille du PPD, plus quatre A4) ne rend pas du gris 8 bits, compression 401, 600 x 600 dpi, bac Auto, avec la taille de page et la zone imprimable (à un pixel près) que le fichier de données écrit ; `cupstestppd` non conforme |
| `tests/packaging/test_ppd_pour_dossier.py` | `make test` | la substitution du chemin du filtre (`ppd_pour_dossier`) qui change autre chose qu'une ligne, ne vise pas `<dossier>/rastertom12w` mot pour mot, perd le coût ou les fins de ligne, ou qui ACCEPTE une source qui n'est pas notre PPD (deux filtres, aucun, autre chemin, marque absente) |
| `make golden` avec `PPD_M12W=packaging/m12w-natif.ppd` | à la main | un cas du jeu d'or qui ne sortirait plus à l'octet près avec ce PPD |

`cupstestppd` contrôle aussi que le fichier désigné par `*cupsFilter` existe, appartient à root et n'est pas inscriptible (mesuré :
`ÉCHEC Fichier cupsFilter manquant`, puis `Permissions du fichier cupsFilter incorrectes` avec un faux dossier racine `-R` posé par
un utilisateur ordinaire). Une machine qui n'a pas installé le filtre échouerait donc pour une raison étrangère au PPD : le test
lance `cupstestppd -W filters`, qui rend ces constats-là avertissements, et n'accepte aucune autre ligne que celles qui nomment
`cupsFilter`.

Le test de la chaîne ne lance pas le filtre `*cupsFilter` (`-m application/vnd.cups-raster` s'arrête au raster) : il mesure ce que
notre filtre recevrait de `cgpdftoraster`, l'étage d'Apple que le PPD pilote. Deux contrôles positifs, qui ne conditionnent pas le
reste : le PPD minimal du dépôt (`tests/fixtures/m12w-min.ppd`) rend du 1 bit, et `cupstestppd` le refuse. Si `cupsfilter` est
absent, ou ne rend aucun raster même pour ce PPD minimal (Linux sans cups-filters, bac à sable), le test SAUTE et l'écrit sur la
sortie d'erreur (`SAUT test_cupsfilter_ppd : ...`) ; si le PPD minimal passe et que le natif échoue, c'est un échec, jamais un
saut. Un saut veut dire « le PPD natif n'a pas été éprouvé par la chaîne CUPS » : à lire dans le rapport de la porte, pas à
ignorer.

## Ce qui reste à faire ailleurs

- taille par défaut : `Letter`, comme HP. `A4` serait plus naturel en France ; c'est la ligne `defaut|PageSize|...` et une
  régénération, à trancher avec l'installeur ;
- l'interface d'impression de macOS elle-même (boîte de dialogue) n'a pas été regardée : seuls `cupstestppd`, `ppdLocalize` et
  `cupsfilter` ont mesuré ce PPD.
