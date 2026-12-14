# Installer le filtre natif (macOS) et le retirer

Ce que l'installation fait : poser `rastertom12w` dans `/Library/Printers/pilote-hp-m12w/` et créer **une file d'impression
neuve**, `HP_LaserJet_Pro_M12w_natif`, vers le périphérique USB de la M12w. **Elle n'a besoin ni de python3 ni du pilote de HP** :
le PPD est celui de ce dépôt (`packaging/m12w-natif.ppd`), l'adresse du périphérique est lue sur le système (voir 3 plus bas). S'il
existe une file HP d'origine, elle **n'est jamais modifiée** : ni sa configuration, ni son PPD, ni les fichiers de HP. On peut
donc revenir à elle à tout instant, et la désinstallation laisse la machine comme avant.

Les scripts tournent sous `sudo`, lancés par toi : rien n'élève ses droits seul.

**Noms qui ne changent pas** : le dépôt s'appelle `hp-laserjet-native-mac` (anciennement `hp-laserjet-pro-m11-m13-mac`, et avant `m12w-cups`), mais le dossier installé `/Library/Printers/pilote-hp-m12w/`, le filtre `rastertom12w`, les noms des PPD et des files CUPS restent ceux des v0.1.0 et v0.2.0, déjà installées chez des gens : la désinstallation et les mises à jour doivent les retrouver.

## Avant de commencer

```
make livre                 # produit build/livre/rastertom12w : le filtre Rust (arm64), celui que l'installeur pose
make test                  # le filtre C de référence et la suite de l'installeur sur un faux CUPS (sans cargo)
make portes                # LA porte de livraison : C et Rust, dont le vérificateur sur le binaire livré
sudo packaging/install.sh --a-blanc
```

`make livre` demande `cargo` et le `rustc` 1.99.1 que `rust-toolchain.toml` épingle (avec rustup, sur une machine neuve :
`rustup show` l'installe ; le projet n'a aucune dépendance de crate à télécharger, le build tourne en `--frozen --offline`). Sans cargo, le filtre C se compile toujours avec `make` seul et
s'installe par `sudo packaging/install.sh --binaire build/rastertom12w` : même PPD, même file, mêmes garde-fous. Le C reste la
**référence** des bancs (le Rust y est prouvé octet pour octet) et le repli tant que le Rust n'a pas imprimé sur papier.

`--a-blanc` fait **toutes** les vérifications (binaire sans quarantaine et exécutable ici, PPD lisible, adresse du périphérique
trouvée, rien d'étranger ni de douteux sur le chemin) et affiche ce qu'il ferait, sans rien écrire. À lancer d'abord, toujours.
Le binaire est lancé une fois, sans argument, par un auto-test borné à 20 s (voir « Gatekeeper et quarantaine » plus bas).

## Installer

```
sudo packaging/install.sh
```

1. Pose `build/livre/rastertom12w` dans `/Library/Printers/pilote-hp-m12w/` (dossier et binaire `root:wheel`, `0755` : cupsd refuse
   un filtre que d'autres que root peuvent écrire, et `/usr/libexec/cups/filter` est sous SIP). La pose se fait par écriture
   puis renommage : un travail qui démarre à cet instant voit l'ancien binaire ou le nouveau, jamais un binaire à moitié écrit.
   Y sont copiés aussi `uninstall.sh` et `lib-m12w.sh` : le retrait se fait sans le dépôt (voir « Désinstaller »). **Avant d'écrire
   quoi que ce soit dans un dossier déjà là**, le script contrôle qu'il est digne d'un binaire que cupsd lancera en root : pas un
   lien symbolique, propriétaire `root:wheel`, mode exactement `0755`, marqueur à nous et lui aussi à root. Sinon il **refuse**
   (code 73) et dit lequel des contrôles a échoué, sans rien modifier.
2. Installe le PPD **du dépôt** (`--ppd CHEMIN` pour un autre). Seul le chemin du filtre y est remplacé, par `sed`, quand
   `--dossier` n'est pas le dossier par défaut (docs/PPD.md) ; le résultat est vérifié, et un PPD qui n'est pas le nôtre (celui de
   HP, par exemple) est refusé (code 66). Rien de HP n'est lu ni redistribué. Ses particularités : le filtre raster vise notre
   binaire, il n'y a pas de filtre d'encre `usbink` (hors V1), les noms sont suffixés « (natif arm64) », et le bac « Auto »
   (`MediaPosition 7`, traduit en français) est offert à côté de « Manual », et c'est lui le bac **par défaut** de notre file (HP :
   « Manual »). Mesuré sur la M12w le 27/10 : en « Manual » l'imprimante tient la page (LED orange, `CODE=41104`) jusqu'à une feuille
   dans le bac manuel puis le bouton Go ; en « Auto » la page sort du bac principal sans aucun geste. « Manual » reste choisissable
   (`lp -o InputSlot=Manual`, ou le menu du dialogue d'impression). Une file déjà installée garde son PPD (donc « Manual » si elle
   date d'avant le 27/10) jusqu'à la prochaine installation.
3. Crée la file `HP_LaserJet_Pro_M12w_natif`, non partagée. Son adresse (URI) est **lue, jamais construite**, dans cet ordre :
   `--uri URI` si tu en imposes une · la file HP, si elle existe (même périphérique qu'elle) · `lpinfo --include-schemes usb -v`
   (la M12w branchée en USB ; si **plusieurs** sont branchées, le script refuse, code 64, et ne choisit pas pour toi) · l'URI de
   notre file actuelle, gardée. Si rien de tout cela (imprimante débranchée et pas de file HP), il **refuse** (code 66) en disant
   quoi faire : brancher l'imprimante et relancer, ou `--uri URI`, ou `--en-attente`.
   **`--en-attente`** crée la file sur l'URI d'attente `usb://HP/HP%20LaserJet%20Pro%20M12w` (la forme que `lpinfo -v` annonce
   sans numéro de série) et le dit en fin de sortie (`ATTENTION`). **Non mesuré** : que CUPS rattache cette file à l'imprimante une
   fois branchée (il y faut l'imprimante). Relancer le script imprimante branchée remplace cette URI par la vraie.
4. Vérifie après coup : la file existe et est à nous, même périphérique, droits `root:wheel 0755`, et, s'il y a une file HP,
   son **état est identique à l'octet près** à celui d'avant (voir « Les garde-fous »).

**Mettre à jour = relancer** `make livre && sudo packaging/install.sh` (aussi après une mise à jour de macOS). Chaque fichier est remplacé
par renommage (atomique), la file gardée si elle est à nous, l'état d'origine de la file HP gardé (pris à la toute première
installation). Le marqueur `.pilote-hp-m12w` du dossier porte la version installée (`version=`, lue dans `VERSION` à la racine d'une
archive, sinon `git describe`, sinon « inconnue ») et l'empreinte SHA-256 du binaire ; la sortie dit `ancienne -> nouvelle`.

Essai : `lp -d HP_LaserJet_Pro_M12w_natif -o PageSize=A4 fichier.pdf` (ou la file « HP LaserJet Pro M12w (pilote natif arm64) »
dans les dialogues d'impression). **C'est la seule étape qui envoie une page à l'imprimante.**

Options : `--file NOM`, `--dossier DIR` (sous `/Library/Printers`, nom commençant par `pilote-hp-m12w`), `--hp NOM` (la file HP
d'origine, facultative), `--binaire CHEMIN`, `--ppd CHEMIN` (le PPD à installer, qui doit être le nôtre), `--uri URI` (impose le
périphérique : sert au vérificateur pour viser un écouteur local), `--en-attente` (voir 3 ; s'exclut avec `--uri`), `--sans-file` (pose le filtre et le PPD, ne crée aucune file ; s'exclut avec `--uri` et `--en-attente` ; c'est le repli du paquet .pkg, voir plus bas).

## Le paquet .pkg (signé et notarisé)

La Release GitHub porte `hp-laserjet-native-mac-X.Y.Z.pkg` et son SHA-256 : double-clic, mot de passe du programme d'installation, rien d'autre
(ni Terminal ni outils de compilation). Le filtre est signé « Developer ID Application », le paquet « Developer ID Installer », et
Apple l'a notarisé (le ticket est agrafé : il passe Gatekeeper hors ligne).

Le paquet n'a **pas de charge utile** : son dossier de scripts contient le filtre signé et ce `packaging/install.sh` même, que son
`postinstall` lance en root. Il fait donc exactement ce que fait une installation depuis les sources : mêmes chemins, `root:wheel 0755`,
même PPD, même file `HP_LaserJet_Pro_M12w_natif`, mêmes garde-fous (la file HP existante n'est jamais modifiée).

- **Une imprimante des 35 modèles est branchée en USB** : la file est créée.
- **Aucune** (ou plusieurs) : `install.sh --sans-file` pose le filtre et les 35 PPD, sans file. Les PPD sont aussi copiés dans
  `/Library/Printers/PPDs/Contents/Resources/`, d'où macOS les propose dans Réglages > Imprimantes > Ajouter (rubrique « Utiliser » >
  « Sélectionner un logiciel »). La liste montre **les 35 modèles**, chacun sous son nom de HP et le suffixe « (natif arm64) » : « HP LaserJet Pro M12w (natif arm64) »,
  « HP LaserJet Professional P1102w (natif arm64) », « HP LaserJet Professional M1132 MFP (natif arm64) »… Relancer le paquet, imprimante branchée, crée la file.
  `uninstall.sh` retire ce PPD, et aussi les files ajoutées ainsi (leur filtre disparaît avec lui), jamais la file HP.
- Désinstaller : `sudo /Library/Printers/pilote-hp-m12w/uninstall.sh`, comme plus bas.

Le `postinstall` vérifie que le filtre porte bien notre identité de développeur (équipe YU42B35YS4) avant de le lancer en root, et ne retire
la quarantaine, le cas échéant, que des fichiers de ce paquet. Construire le paquet : `make pkg PKG_VERSION=X.Y.Z` (certificats
Developer ID Application et Installer dans le trousseau ; clé API App Store Connect dans `ASC_KEY_PATH`, `ASC_KEY_ID`, `ASC_ISSUER_ID`),
voir `packaging/pkg/build-pkg.sh`.

**Éprouvé** : signature (`pkgutil --check-signature`), notarisation (statut Accepted), agrafe (`stapler validate`), `spctl -a -vv -t install`,
contenu du paquet (`pkgutil --expand`), et l'enchaînement du `postinstall` contre le faux CUPS (`tests/packaging/test_postinstall_pkg.py`).
**Non éprouvé** : une installation de bout en bout du `.pkg` par Installer.app sur un Mac neuf (en particulier que macOS ne pose pas la
quarantaine sur les fichiers dépaquetés, ce que le `postinstall` tolère) ; ouvrir un ticket si quelque chose diffère.

## Gatekeeper et quarantaine

Mesuré le 08/11/2026 (`docs/dev/MESURE-GATEKEEPER.md`) : VM macOS 27 d'une image tierce, Gatekeeper réactivé à la main, quarantaine
**simulée** (`xattr -w`), sans affichage (l'invite n'a jamais été vue).

- Sans quarantaine, `cupsd` lance le filtre quelle que soit sa signature (lieur, ad hoc, Developer ID non notarisé). Un binaire compilé
  sur la machine (`make livre`, ou `make` pour le C) n'en porte pas (compiler dans la VM n'a pas été rejoué : les binaires de la mesure venaient de l'hôte).
- Avec `com.apple.quarantine` (archive reçue par un navigateur, AirDrop, courriel), un binaire non notarisé est **suspendu** par macOS,
  qui attend une réponse à une invite : l'auto-test d'`install.sh` restait figé. Le script lit donc l'attribut **avant** de lancer le
  binaire et **refuse** (code 78), sans rien écrire ; il ne retire jamais la quarantaine lui-même.
- Voies : compiler soi-même, ou le paquet signé et notarisé de la Release (voir « Le paquet .pkg »). Si tu fais confiance à une archive dont tu as vérifié la provenance,
  `xattr -d com.apple.quarantine <binaire>` est ton geste, pas celui du script : il désactive, pour ce fichier, une protection de macOS
  contre les programmes téléchargés, et `cupsd` le lancera ensuite. La mesure ne joue pas cette commande, seulement l'absence d'attribut.
- L'auto-test est aussi borné à 20 s : au-delà, le script arrête CE processus, n'écrit rien et sort en 69 (macOS attend peut-être une réponse).
- Non mesuré : Installer.app (`installer -pkg` n'a pas propagé la quarantaine du paquet à la charge utile), un binaire notarisé, un Mac physique.

## Désinstaller

```
sudo /Library/Printers/pilote-hp-m12w/uninstall.sh [--a-blanc]
```

C'est la copie que l'installation a posée : elle marche **sans le dépôt, sans python3 et sans argument** (le dossier est le sien ;
la file et la file HP viennent du marqueur). Avec le dépôt, `sudo packaging/uninstall.sh [--a-blanc] [--file NOM] [--dossier DIR]
[--hp NOM]` fait la même chose.

Retire la file d'abord (cupsd ne doit jamais pointer vers un filtre qui disparaît), puis **nos** fichiers un par un
(`rastertom12w`, `hp-avant.txt`, le marqueur, puis lui-même et sa bibliothèque), puis le dossier s'il est vide ; s'il reste des
fichiers qui ne sont pas à nous, il le laisse et le dit. Relançable : s'il n'y a rien, il sort en 0. **Tant que des travaux attendent
dans la file il refuse (code 75) et ne coupe rien**, et le dit : les laisser finir, ou `cancel -a HP_LaserJet_Pro_M12w_natif`
d'abord. Il refuse aussi un dossier douteux (mêmes contrôles qu'à l'installation : `rm` y suivrait un lien ou effacerait chez un
autre), et, si le marqueur nomme une autre file qui est à nous, te demande de désigner laquelle (`--file`) plutôt que de la laisser
orpheline. À la fin il compare la file HP (s'il y en a une) à son état d'avant la toute première installation et le dit ; une
différence due à un changement que tu as fait entre-temps (pause, réactivation) est signalée mais n'est pas une faute du script.

## Les garde-fous (ce qui est éprouvé, et comment)

Cinq, tous dans `packaging/lib-m12w.sh`, chacun verrouillé par `tests/packaging/test_install*.py` et `test_uninstall_installe.py`
(mutés un à un : chaque garde retirée fait échouer au moins un test) :

1. **On ne lit jamais un message de CUPS.** Ils sont traduits selon la langue du Mac et `LC_ALL=C` n'y change rien (mesuré).
   Seuls les codes de retour et `lpoptions -p` (« clé=valeur ») servent.
2. **Toute commande qui modifie CUPS passe par `muter`** : liste fermée (`lpadmin`, `cancel`, `cupsenable`…), refus net
   de tout argument qui désigne la file HP (son nom sans tenir compte de la casse : CUPS ne la distingue pas ; collé à une
   option, `-pNOM` ; ou un de ses travaux, `NOM-482`), et seules les formes qui NOMMENT une file sont permises
   (`lpadmin -p|-x NOM`, `cancel -a NOM`, `lp -d NOM`) : sans file nommée, la commande viserait la file par défaut, qui est
   celle de HP (`lp fichier`, `cancel 482`, `cancel -u sam`). Ce que ces formes NOMMENT doit être un nom de file (lettres,
   chiffres, `_`, 63 au plus) : `cancel -a -x` a la bonne forme et annulerait les travaux de TOUTES les files, HP comprise.
3. **La file HP est photographiée avant et après** (`lpoptions -p`, options du PPD, empreintes du PPD et du filtre HP) ; une
   différence est une erreur (code 70).
4. **On ne touche une file ou un dossier existant que s'il porte nos deux marques** : PPD « natif arm64 » *et* filtre dans
   notre dossier ; marqueur `.pilote-hp-m12w` dans le dossier. Une file qui n'a que l'une des deux n'est pas à nous.
5. **On n'écrit pas dans un dossier d'installation douteux** (`raison_dossier_douteux`) : lien symbolique, autre propriétaire ou
   groupe que `root:wheel`, mode autre que `0755` (inscriptible par un autre : il y remplacerait le filtre), marqueur en lien
   symbolique ou d'un autre propriétaire. L'installation **et** la désinstallation refusent (code 73) avant toute écriture. Les
   cas qui exigent d'être root pour créer un autre propriétaire sont écrits mais **sautés avec un message sonore** hors root
   (`SAUT <test> : … (exige root ; joué dans la VM, T5)`) : ils sont à jouer dans la VM.

Codes de sortie : `0` fait · `64` arguments (nom de file ou dossier dangereux, URI invalide, plusieurs M12w branchées) · `66` entrée
introuvable (binaire, PPD refusé, aucune imprimante trouvée) · `69` l'auto-test du binaire n'a pas répondu dans les 20 s (arrêté ;
rien n'est écrit) · `70` garde-fou ou état inattendu (par exemple la file HP a changé,
`lpinfo` en échec) · `73` pas à nous ou douteux (rien n'est modifié) ·
`74` écriture système en échec (ce que le passage avait créé est retiré) · `75` travaux en attente (désinstallation) · `77`
pas root · `78` le binaire porte la quarantaine de macOS (refusé avant d'être lancé ; rien n'est écrit).

## Épreuve sur le vrai système

```
sudo packaging/systeme/verifier.sh 2>&1 | tee build/verifier-systeme.log
```

Sur le vrai cupsd, avec la vraie file HP, **sans envoyer un octet à l'imprimante** (les files d'essai visent des écouteurs
locaux `socket://127.0.0.1:…`) :

- A. photographie de la file HP, par un code indépendant de celui de l'installeur ;
- B. refus : noms dangereux (dont le nom de la file HP en minuscules : CUPS ignore la casse), dossier étranger, file
  étrangère (installation *et* désinstallation) ;
- C. `install.sh` pour de vrai, avec les noms d'essai `SYSTEME_M12W` et `/Library/Printers/pilote-hp-m12w-systeme` ;
- D. deux travaux imprimés par cupsd : une page simple, et un recto-verso de 3 pages (nombre impair : page blanche ajoutée).
  Une file de **capture** garde le raster et les arguments que cupsd donne réellement à un filtre. Sous cupsd et le backend
  `socket` (mesuré le 27/10), notre filtre est **armé** : il reçoit `DEVICE_URI` et un canal retour (descripteur 3), ajoute la
  ligne `@PJL ECHO <jeton>` juste après `@PJL INFO STATUS` et attend que l'imprimante la lui renvoie avant d'écrire la suite.
  L'écouteur local (`packaging/systeme/ecouteur-m12w.py`) joue ce rôle : il renvoie la ligne suivie d'un saut de page, la forme
  mesurée sur la M12w, puis, 0,5 s après l'épilogue `@PJL EOJ`, la vraie fin de travail (`@PJL USTATUS JOB / END / RESULT=OK / PAGES=1`,
  mesurée le 27/10), et ne répond à rien d'autre. Le vérificateur exige donc, dans les octets reçus, UNE ligne d'écho juste
  après `INFO STATUS` (jeton `[0-9a-f-]`, 40 caractères au plus), la retire, et compare le reste à notre filtre rejoué sur ce
  raster hors cupsd (où il ne s'arme pas) et, si Rosetta existe encore, à celui de HP. Pas d'écho (le filtre n'a pas été
  armé), deux, ou une ligne mal placée : rouge. Le filtre garde la sortie ouverte jusqu'à la fin de travail : l'écouteur la donne, le
  filtre sort aussitôt et cupsd ne journalise plus d'avertissement (avant le 27/10 soir, l'écouteur ne la donnait pas : 60 s
  d'attente et un « l'imprimante n'a pas confirmé la fin du travail … » par travail). Compter moins d'une minute pour toute l'épreuve
  (47 s mesurées le 27/10, 54 contrôles verts) ;
- E. `uninstall.sh` pour de vrai, deux fois ;
- F. la photographie de la file HP est identique à celle du début, et aucun des travaux qui y attendaient n'a disparu. Les
  travaux **ajoutés** à la file HP pendant l'épreuve par un autre programme sont comptés (ligne `(info)`), jamais rouges :
  ils ne sont pas dans la photo, qui est comparée à l'octet.

Les contrôles échouent à part : tout ce qui ne va pas apparaît en un seul passage. `sudo packaging/systeme/verifier.sh --nettoyer`
retire ce qu'un essai interrompu aurait laissé, et seulement ce qui est reconnu comme à nous. La logique du vérificateur est
elle-même répétée contre un faux cupsd (`tests/packaging/test_verifier.py`) avec le vrai binaire et de vrais rasters ; ce faux
cupsd arme le filtre comme le vrai (`FAKECUPS_ARME` : `DEVICE_URI`, descripteur 3, backend qui copie dans les deux sens).

Ce que seul le vrai cupsd prouve, et que la répétition ne couvre pas : l'exécution sous le bac à sable de cupsd,
`root:wheel`, le journal de cupsd, et que le backend `socket` relaie bien sur le descripteur 3 ce que l'imprimante renvoie.

## Les autres modèles (v0.2.0 : M11-M13 ; v0.3.0 : P1100 et M1130 / M1210 ; un PPD par modèle depuis la v0.2.2)

35 modèles sont reconnus, dans le tableau généré de `packaging/lib-m12w.sh` (source unique : les enregistrements `famille|` et
`modele|` de `data/options-m12w.txt`) : la M12w (**testée**) ; les M12a, M11a, M11w, M13c, M13cw ; les **douze P1100** (P1102, P1104, P1106,
P1107, P1108, P1109 et leurs versions « w ») ; les **dix-sept multifonctions M1130 / M1210** (M1132, M1134, M1136, M1137, M1138, M1139,
M1212nf, M1213nf, M1214nfh, M1216nfh, M1217nfw, M1218nf, M1219nf, M1218nfs, M1218nfg, M1219nfs, M1219nfg), **impression seulement** : ni
numérisation ni télécopie. Tous sont **non testés** : même filtre, et, pour les P1100 et les M1130 / M1210, le `rastertozjs` de HP est le même
programme que celui de la M12w (même `LC_UUID`), avec des sorties identiques à l'octet sur 33 cas gelés par famille. Depuis la v0.2.2,
**UN PPD PAR MODÈLE** (`cargo xtask ppd` en génère 35, depuis la même table) : chacun porte le NickName (« HP LaserJet Pro M13cw (natif arm64) »
ou « HP LaserJet Professional P1102 (natif arm64) », sans suffixe de révision), le `*Product` et le 1284DeviceID de son modèle, tels que HP
les déclare, si bien que Réglages propose chaque modèle par son nom. La v0.2.0 n'en avait que deux (un par identifiant USB, `03f0:952a` et
`03f0:942a`), et un propriétaire de M13cw ou de M11a n'y trouvait pas son modèle. Les identifiants USB des nouveaux modèles ne sont pas tous
établis : la colonne du tableau porte `-` quand aucune source vérifiable ne les donne (usb.ids donne `03f0:002a` pour la P1102, `03f0:102a`
pour la P1102w, `03f0:042a` pour la M1132 et `03f0:052a` pour la M1212nf), et le modèle se reconnaît alors au nom de l'URI USB seulement.

Les files des nouveaux modèles portent le nom que HP donne au modèle, les espaces remplacées par des soulignés : `HP_LaserJet_Professional_P1102_natif`,
`HP_LaserJet_Professional_M1132_MFP_natif` (les six M11-M13 gardent `HP_LaserJet_Pro_<MDL>_natif`).

**Mise à jour depuis la v0.2.0 : les noms de PPD ne changent pas, on les garde.** Les PPD de la M12w et de la M12a gardent les noms
`HP_LaserJet_Pro_M12w_natif.ppd` et `HP_LaserJet_Pro_M12a_natif.ppd` (ceux que la v0.2.0 posait) : ils sont simplement remplacés par la
version exacte du modèle, et les quatre autres (`HP_LaserJet_Pro_M11w_natif.ppd`, `..._M13cw_...`, `..._M11a_...`, `..._M13c_...`) s'y ajoutent.
Pour une file DÉJÀ créée (en v0.2.0 elle porte le PPD « famille » de ses trois `*Product`), il suffit de relancer l'installeur, imprimante
branchée ou la file déjà là : `install.sh` reconnaît la file à nous, la garde et lui remplace son PPD par `lpadmin -P` (la file n'est ni
supprimée ni recréée, son URI et ses réglages de file ne bougent pas), et la sortie dit « mise à jour de notre file ». Une file ajoutée par
l'utilisateur dans Réglages avec l'ancien PPD continue de marcher telle quelle (le filtre et les options n'ont pas changé) ; elle n'a pas de
raison d'être recréée. `uninstall.sh` retire les PPD à nous d'avant comme d'après (il cherche les noms du tableau, à la marque « natif arm64 »).

- `install.sh` cherche sur l'USB une imprimante dont le nom contient l'un des modèles du tableau, en MOT ENTIER (« P1102 » n'est donc jamais pris pour « P1102w ») (le numéro de série n'est
  jamais lu) ; si plusieurs modèles différents sont branchés, il refuse (code 64) et demande `--modele MDL`. Il crée la file
  `HP_LaserJet_Pro_<MDL>_natif` (`HP_LaserJet_Professional_<MDL>_natif` pour les P1100 et M1130 / M1210, `_MFP` compris pour un multifonction)
  avec le PPD de ce modèle, et la file HP de même nom sans `_natif` n'est jamais modifiée.
- `--sans-file` seul pose les 35 PPD ; avec `--modele MDL`, celui du modèle. `uninstall.sh` retire ceux qui sont à nous, jamais la file HP.
- `diagnostic.sh` reconnaît les 35 modèles (`--modele MDL` pour en imposer un) et écrit `untested model` pour tous sauf la M12w.

## Diagnostic à coller dans une issue

```
packaging/diagnostic.sh --copier     # masqué par défaut, copié dans le presse-papiers : à coller dans le champ « Diagnostic output »
packaging/diagnostic.sh --complet    # tout afficher, pour toi seul (avertissement visible)
packaging/diagnostic.sh --fichier    # écrit aussi le bloc dans ~/m12w-diagnostic-<date>.md (n'écrase rien)
packaging/diagnostic.sh --capture    # garde le flux du filtre pour une mire de test, dans ~/m12w-capture-<date>-<pid>.zjs.gz
```

Depuis la v0.2.0, le paquet `.pkg` (et `install.sh`) pose ce script : `/Library/Printers/pilote-hp-m12w/diagnostic.sh --copier`. Avec le
`.pkg` de la v0.1.0, qui ne le pose pas, et sans clone : `bash <(curl -fsSL https://raw.githubusercontent.com/atelier-sam/hp-laserjet-native-mac/main/packaging/diagnostic.sh) --copier`
(il prend alors la bibliothèque que l'installation a posée dans `/Library/Printers/pilote-hp-m12w`). La sortie est un bloc markdown
(`<details>` et bloc de code) prêt à coller ; les formulaires de ticket le demandent.

**Lecture seule par défaut** : sans option, il n'imprime rien, n'écrit aucun fichier, ne demande pas `sudo`. Il rapporte le système
(macOS, puce, modèle de Mac, présence de Rosetta), la version installée (marqueur et reçu du `.pkg`) et celle du dépôt (fichier
`VERSION` seulement : lire git écrirait dans l'index), la somme SHA-256 du binaire comparée à celle notée à l'installation,
`codesign -dv`, l'attribut de quarantaine, l'état du dossier d'installation (les mêmes contrôles que l'installeur), chaque file HP ou à
nous avec son PPD (nom, version du PPD, filtre, `1284DeviceID`), la file neuve et la file HP (adresse, état, **nombre** de travaux), le
texte de `lpstat -p`, et si la M12w est vue sur l'USB (`ioreg`, qui lit le registre du système sans parler à l'imprimante) avec la
comparaison de son numéro de série à celui des files. Il ajoute ce qui sert à corriger le pilote ou à ajouter un modèle :
le VID:PID (`system_profiler SPUSBDataType`, filtré sur HP), l'identifiant IEEE 1284 MFG/MDL/CMD (`lpinfo -l -v`, qui demande parfois
`sudo` : il le dit, et c'est la MÊME commande précédée de `sudo`, toujours en lecture seule), l'état du dernier travail terminé
(`lpstat -W completed -l`, sans propriétaire ni titre de document) et les lignes du journal CUPS qui nomment notre filtre (quand
`/var/log/cups/error_log` est lisible sans `sudo`, sinon il donne la commande pour l'obtenir ; les lignes qui portent un titre sont retirées).

Le masque remplace, dans tout le rapport : le numéro de série de l'imprimante (adresse, USB, identifiant IEEE 1284), le nom d'utilisateur
(le tien, celui de `sudo`, et tout propriétaire de fichier rapporté), le nom de la machine (`hostname`, `scutil`), les chemins personnels
(`$HOME`, `/Users/<nom>`, `/home/<nom>` deviennent `~`) et le nom d'un signataire. Le rapport n'affiche que des champs choisis : jamais la
sortie brute de `lpoptions` (lieu et description saisis par l'utilisateur) ni la liste des travaux (noms de leurs propriétaires).
Limites : un numéro de série de moins de 4 caractères n'est masqué que dans sa forme `?serial=…` ou `SN:…` ; un nom d'utilisateur n'est
masqué que comme mot entier ; un nom de machine de moins de 4 caractères n'est pas masqué. Relire quand même avant de coller.
Éprouvé par `tests/packaging/test_diagnostic.py` (chaque famille de motifs : présente avec `--complet`, absente par défaut).

**`--capture`** lance le filtre installé, DIRECTEMENT (sans `cupsd`, sans backend, sans imprimante, sans `sudo`), sur le raster d'une
**mire** que le script fabrique lui-même (une page A4 grise à 600 dpi, jamais un document de la personne), et garde le flux ZjStream
produit dans un `.zjs.gz` à joindre au ticket (GitHub n'accepte pas l'extension `.zjs`). Le filtre tourne sous ton compte, avec un
environnement vide, sous le compte fictif `diagnostic` et le titre `m12w-diagnostic-mire` : rien de personnel n'entre dans le flux.
Refusé sous root, et refusé si le binaire porte la quarantaine de macOS (il serait suspendu : voir plus haut) ; borné à 120 s.


## Dépannage

| Symptôme | Cause probable |
|---|---|
| `73 … n'est pas à nous` | une file ou un dossier du même nom existe sans nos marques : à examiner à la main, rien n'a été touché |
| `75 des travaux attendent` | la désinstallation n'a **rien coupé** : laisser finir, ou `cancel -a HP_LaserJet_Pro_M12w_natif`, puis relancer |
| `66 aucune imprimante M12w trouvée` | brancher l'imprimante et relancer ; sinon `--uri URI` ou `--en-attente` |
| `64 plusieurs M12w sont branchées` | n'en laisser qu'une, ou `--uri URI` (le script ne choisit pas) |
| `78 … quarantaine` | le binaire a été reçu par téléchargement : le compiler soi-même (`make livre`) ou prendre le paquet .pkg signé de la Release ; voir « Gatekeeper et quarantaine ». Rien n'a été lancé ni écrit |
| `69 … n'a pas répondu` | l'auto-test a dépassé 20 s et a été arrêté : macOS attend peut-être une réponse (invite cachée derrière d'autres fenêtres), ou le binaire n'est pas celui de cette machine ; rien n'a été écrit |
| `73 … est douteux (…)` | le dossier d'installation a un autre propriétaire, un mode ≠ 755 ou un lien : à examiner à la main, rien n'a été écrit |
| `70 … la file HP a changé` | le script n'y écrit jamais : chercher la cause (autre processus, impression en cours) ; lire le `diff` affiché |
| rien ne sort de la file | `tail /var/log/cups/error_log` ; vérifier `ls -l /Library/Printers/pilote-hp-m12w` (`root:wheel`) |
| le filtre n'est pas lancé par cupsd | `error_log` : « insecure filter » ou droits du dossier ; relancer `install.sh` (il remet les droits) |

## Messages d'impression : imprimante muette, bloquée ou en panne

Sur une file qui vise l'USB ou un `socket:`, le filtre lit ce que l'imprimante répond. Quand il renonce, il sort 1 et cupsd garde son
`ERROR:` dans `/var/log/cups/error_log`. Les durées citées sont les valeurs de départ du plan, pas encore confirmées par une mesure
sur l'imprimante.

| Message | Ce qu'il veut dire | À faire |
|---|---|---|
| `l'imprimante ne répond pas (aucune réponse en 45 s) : vérifiez qu'elle est allumée et reliée à ce Mac, éteignez-la puis rallumez-la, puis relancez l'impression` | le filtre a posé une question de vie (`@PJL ECHO`) et rien n'est revenu ; aucune donnée du travail n'est partie | allumer, vérifier le câble USB, éteindre puis rallumer, relancer |
| `l'imprimante signale une panne qu'attendre ne règle pas : <état> ; le travail est abandonné` | l'imprimante a annoncé une panne (moteur, four…) | corriger la cause indiquée, puis relancer |
| `intervention non faite après 10 minutes : <état> ; le travail est abandonné, relancez-le une fois l'imprimante prête` | papier, porte, bourrage… : l'imprimante a attendu une intervention 10 minutes avant le premier octet ; aucune donnée du travail n'est partie | faire l'intervention, relancer |
| `intervention non faite après 10 minutes : <état> ; le travail est clos là où il en est, relancez-le …` | même attente, entre deux pages : le flux commencé est clos proprement, la suite n'est pas envoyée | faire l'intervention, relancer le travail |
| `l'imprimante n'accepte plus de données, éteignez-la puis rallumez-la (aucun octet accepté en 10 minutes) : le travail est interrompu et la dernière page peut être coupée` | pendant l'envoi, le backend n'a rien pu écrire pendant 10 minutes ; la fin du travail n'est pas envoyée, l'imprimante garde un travail ouvert | éteindre puis rallumer, relancer |
| `l'imprimante n'a pas accepté la fin du travail en 5 s : éteignez puis rallumez l'imprimante, puis relancez l'impression` | les pages sont parties mais la fin du flux (`END_DOC` + `@PJL EOJ`) n'a pas pu être écrite en 5 s ; le travail reste ouvert dans l'imprimante | éteindre puis rallumer, relancer |

## Linux (CUPS)

L'installeur est macOS seulement (`/Library/Printers`, SIP, `root:wheel`). Sous Linux, à la main, avec le PPD du dépôt dont on
remplace le chemin du filtre (même `sed` que `ppd_pour_dossier`, voir docs/PPD.md §Chemin du filtre) :

```
make
sudo install -m 0755 build/rastertom12w /usr/lib/cups/filter/rastertom12w
sed 's|/Library/Printers/pilote-hp-m12w/rastertom12w|/usr/lib/cups/filter/rastertom12w|' packaging/m12w-natif.ppd > /tmp/natif.ppd
sudo lpadmin -p M12w_natif -E -v <uri usb> -P /tmp/natif.ppd     # l'URI : lpinfo -v
```

(Les tests de l'installeur tournent sous Linux contre le faux CUPS ; l'installation à la main ci-dessus n'a pas été rejouée sur un
vrai CUPS Linux.)

### Construire et éprouver sous Linux depuis le Mac

Le Mac n'a pas de Docker : `tools/build-linux.sh` envoie l'arbre du projet à un hôte Docker distant (alias ssh, `--hote`) et y lance
un conteneur **jetable et borné** (Debian 12, gcc 12, libcups 2.4), qui compile `rastertom12w` avec les mêmes drapeaux
`-Werror` que sur le Mac puis déroule `make all test sanitize golden` sous un utilisateur non root.

```
export M12W_SONDE_URL=http://<hôte>:<port>/   # une URL qui répond vite sur l'hôte Docker (ou `--sonde URL`), obligatoire
tools/build-linux.sh --a-blanc      # montre la commande et le script du conteneur, ne se connecte à rien
tools/build-linux.sh                # l'arbre du disque (fichiers non commités compris)
tools/build-linux.sh --commit       # le dernier commit seulement : pour une preuve datée
tools/build-linux.sh --cibles "test-rust e2e-rust golden-rust"   # le filtre RUST sous Linux x86_64 glibc (voir ci-dessous)
```

**Le filtre Rust sous Linux.** Les cibles `test-rust`, `e2e-rust` et `golden-rust` (le nom de la cible du Makefile qu'elles lancent)
prennent d'elles-mêmes l'image `rust:1.99.1-slim-bookworm` (Debian 12 + la chaîne exacte de `rust/rust-toolchain.toml` ; `--image` en
impose une autre, et le script REFUSE, code 70, un `rustc` d'une autre version : une version « à peu près » ne prouve rien sur celle
qu'on livre). Les mêmes plafonds s'appliquent : le garde mémoire (`tools/garde-memoire.py`, qui lit les processus par `ps`, donc le
script installe `procps`) enveloppe chaque ligne `cargo` et `unittest`, et ces cibles tournent en `make -j1` (cargo règle seul son
parallélisme). Seul **Linux x86_64 glibc** est pris en charge et prouvé ; Linux arm64 et musl restent refusés à la compilation
(`compile_error!` de `m12w-sys`), faute de pouvoir les éprouver ici. Le banc de performance (`make perf`) est un banc du Mac
(`/usr/bin/time -l`) et ne se rejoue pas sous Linux.

Bornes (l'hôte porte ~170 conteneurs ; des travaux sans plafond y ont déjà couché le site) : un seul conteneur à la fois,
`--memory` = `--memory-swap` (3 Go), `--cpus 2`, `--pids-limit`, `--init`, `--name` unique, `--rm`, aucun volume ni port ;
la mémoire disponible de l'hôte est lue avant (le double du plafond, sinon code 75 et rien n'est lancé) ; une sonde sur
un service de l'hôte toutes les 15 s arrête NOTRE conteneur après trois échecs (code 70). Le journal complet va dans
`build/linux-<date>.log`.

Les tests de l'installeur et du vérificateur (`test_install.py`, `test_verifier.py`) tournent aussi sous Linux, contre le faux
CUPS (un faux `uname` répond « Darwin » : les scripts sont faits pour macOS). Seule l'épreuve sur le vrai cupsd reste à faire
sur le Mac. Les tests de `build-linux.sh` lui-même sont annoncés « ignorés » dans le conteneur (pas de git : c'est un outil du
poste de développement). Le jeu d'or lit le PPD minimal du dépôt (`tests/fixtures/m12w-min.ppd`) : mêmes octets que le PPD de HP
sur le Mac (375 identiques : 309 M11-M13, 33 P1100, 33 M1130 / M1210).
