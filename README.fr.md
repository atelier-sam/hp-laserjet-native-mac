# HP LaserJet native driver for Apple Silicon Macs

[![Licence : GPL-2.0-or-later](https://img.shields.io/badge/license-GPL--2.0--or--later-blue.svg)](LICENSE)
![Plateforme : macOS arm64](https://img.shields.io/badge/platform-macOS%20arm64-lightgrey.svg)
[![Faire un don avec GitHub Sponsors](https://img.shields.io/badge/faire%20un%20don-GitHub%20Sponsors-ea4aaa?logo=githubsponsors&logoColor=white)](https://github.com/sponsors/atelier-sam)

**Un pilote CUPS natif Apple Silicon (arm64) pour les HP LaserJet Pro M11 / M12 / M13, la série LaserJet Professional P1100 et les
multifonctions M1130 / M1210 (impression seulement), en USB.**
[English](README.md) | Français · Renommé deux fois, de `m12w-cups` puis `hp-laserjet-pro-m11-m13-mac` (les anciens liens redirigent).

Trois familles pour l'instant, un seul filtre : **M11-M13** (M12w, M12a, M11w...), **P1100** (P1102, P1102w, P1104... P1109w) et
**M1130 / M1210** (M1132, M1212nf...). Seule la M12w a été essayée sur papier ; tous les autres modèles sont *non testés, merci de nous dire*.

Le pilote de HP pour cette imprimante n'a que des filtres x86_64 (`rastertozjs`, `usbink`) : il a besoin de Rosetta. macOS 27
n'installe plus Rosetta par défaut et macOS 28 le supprime (vers septembre 2027) : c'est là que la M12w cesse d'imprimer sur
un Mac. Ce pilote remplace ce seul filtre (raster vers ZjStream) par un filtre arm64 natif ; le rendu des pages et le transport USB
restent ceux d'Apple.

## Pour qui

- Tu as une **HP LaserJet Pro M12w**, ou l'un des autres modèles listés ci-dessous (tous non testés), branchée **en USB**.
  Le Wi-Fi et AirPrint ne sont pas traités ici.
- Tu as un **Mac Apple Silicon** sous **macOS 27 ou plus récent**. Le filtre est compilé avec un plancher de déploiement macOS 27.0 et n'a
  été mesuré que sur macOS 27.2 (Apple M4, et une VM macOS 27.2 pour les essais Gatekeeper). Il n'est ni compilé ni testé pour macOS 26 ou avant.

## Imprimantes prises en charge

(Supported printers)

35 modèles, un PPD chacun (son nom, son `*Product` et son identifiant IEEE 1284, tels que HP les déclare) : chaque modèle se trouve donc par
son nom. Le même filtre les sert tous ; pour chaque famille, c'est à l'octet celui de HP (le même binaire pour les familles P1100 et
M1130 / M1210 que pour la M12w ; la preuve est dans « Statut »). **Seule la M12w a été essayée sur une vraie imprimante.** Pour tous les
autres, [dis-nous comment ça s'est passé](https://github.com/atelier-sam/hp-laserjet-native-mac/issues/new?template=printer_compat.yml)
(que ça marche ou non) : c'est ce retour qui fait passer un modèle à « testé ».

| Famille | Modèles | Statut |
|---|---|---|
| **M11 / M12 / M13** (USB `03f0:952a` pour les « w », `03f0:942a` pour les autres) | M12w | **Testée** : impression recto simple vérifiée sur papier |
| | M12a, M11a, M13c, M11w, M13cw | Non testées, merci de nous dire (untested, please report) |
| **P1100** (la P1102 est `03f0:002a`, la P1102w `03f0:102a`) | P1102, P1104, P1106, P1107, P1108, P1109 | Non testées, merci de nous dire (untested, please report) |
| | P1102w, P1104w, P1106w, P1107w, P1108w, P1109w | Non testées, merci de nous dire (untested, please report) |
| **Multifonctions M1130 / M1210**, impression seulement (la M1132 est `03f0:042a`, la M1212nf `03f0:052a`) | M1132, M1134, M1136, M1137, M1138, M1139 | Non testées, merci de nous dire (untested, please report) |
| | M1212nf, M1213nf, M1214nfh, M1216nfh, M1217nfw, M1218nf, M1219nf, M1218nfs, M1218nfg, M1219nfs, M1219nfg | Non testées, merci de nous dire (untested, please report) |

Quand un identifiant USB n'est pas donné, aucune source vérifiable ne le fournit ; l'installeur reconnaît alors le modèle au nom que
porte son adresse USB. Sur les multifonctions, seule l'**impression** est prise en charge (ni numérisation, ni télécopie). Les modèles Wi-Fi
(P1102w..., M1217nfw) ne sont servis qu'en USB ici.

## Autres modèles HP LaserJet

- **Famille LaserJet Pro P1100** (P1102, P1102w...) : ce projet la couvre désormais aussi, avec le même filtre de HP. Si tu préfères un projet
  fait pour cette famille, [Pawlash/p1100-macos-driver](https://github.com/Pawlash/p1100-macos-driver) (MIT) est une bonne alternative : il a
  été essayé sur une P1102, une P1109 (USB) et une P1109w (Wi-Fi), ce que nous ne pouvons pas dire ici. Merci à son auteur pour ce travail
  et pour avoir ouvert la voie à cette famille sur Apple Silicon.
- **Modèles qui parlent un autre langage ou chargent un firmware** (modèles XQX comme les P1005, P1006, P1505, LaserJet 1018 et 1020...) :
  hors périmètre ici. Sous Linux, [foo2zjs](https://github.com/koenkooi/foo2zjs) en couvre beaucoup.

## Démarrage rapide

**Un seul pilote pour toutes les familles** : l'installeur détecte l'imprimante branchée et choisit la description de CE modèle ; si aucune n'est branchée, choisis ton modèle dans Réglages Système › Imprimantes et scanners › Ajouter › Utiliser › Sélectionner un logiciel : la liste montre les 35 modèles, chacun sous son nom et le suffixe « (natif arm64) » (« HP LaserJet Pro M12w (natif arm64) », « HP LaserJet Professional P1102w (natif arm64) », « HP LaserJet Professional M1132 MFP (natif arm64) »...).

### 1. Télécharger l'installeur signé (.pkg) depuis la dernière Release

Prends le `.pkg` dans **[la dernière Release](https://github.com/atelier-sam/hp-laserjet-native-mac/releases/latest)** et ouvre-le, imprimante
branchée en USB. Il met en place la même file native que l'installation depuis les sources ci-dessous, à côté de toute file HP existante
(qui n'est jamais modifiée ; pour ton modèle : `HP_LaserJet_Pro_<modèle>_natif` pour les M11-M13, `HP_LaserJet_Professional_<modèle>_natif` pour les P1100 et M1130 / M1210, avec `_MFP` dans le nom d'un multifonction). Il pose aussi le script de diagnostic (voir
« Signaler un problème »). Il est signé Developer ID et notarisé par Apple : il s'ouvre sans avertissement de Gatekeeper. Sans
imprimante branchée, seul le pilote est installé : ajoute-la ensuite dans Réglages › Imprimantes et scanners, ou relance le paquet.

### 2. Compiler depuis les sources

Prérequis, sur le Mac lui-même :

- les Xcode Command Line Tools (`xcode-select --install`) : `make`, `cc` (qui compile aussi JBIG-KIT, embarqué), `python3`
- [rustup](https://rustup.rs), qui installe la chaîne Rust exacte épinglée dans `rust/rust-toolchain.toml` (1.99.1). Le premier
  `rustup show` demande le réseau une fois ; la compilation tourne en `--frozen --offline` et n'a **aucune crate tierce**
- l'imprimante branchée en USB (l'installeur lit l'adresse du périphérique sur le système)

```sh
git clone https://github.com/atelier-sam/hp-laserjet-native-mac.git && cd hp-laserjet-native-mac
(cd rust && rustup show)                # une fois : installe la chaîne épinglée
make livre                              # produit build/livre/rastertom12w (arm64)
sudo packaging/install.sh --a-blanc     # à blanc : vérifie tout, n'écrit rien
sudo packaging/install.sh               # installe le filtre et crée la file
```

Vérifier, puis imprimer une page (seule étape qui envoie quelque chose à l'imprimante) :

```sh
lpstat -p HP_LaserJet_Pro_M12w_natif
lp -d HP_LaserJet_Pro_M12w_natif -o PageSize=A4 un-fichier.pdf
```

Pour mettre à jour (après une mise à jour de macOS ou une nouvelle version) : `make livre && sudo packaging/install.sh`.

Compiler sur la machine compte : un binaire téléchargé par un navigateur porte la quarantaine de macOS, et un filtre non notarisé
avec cet attribut est suspendu par Gatekeeper. L'installeur refuse un tel binaire (code 78) plutôt que de rester figé.
Pas de `cargo` ? `make && sudo packaging/install.sh --binaire build/rastertom12w` installe le filtre C de référence.

Détail, options et dépannage : [docs/INSTALL.md](docs/INSTALL.md).

## Statut : ce qui est vérifié, et ce qui ne l'est pas

**Vérifié**

- Sortie identique à l'octet à celle du filtre de HP sur un jeu d'or gelé de **375 cas** : 309 pour les M11-M13, 33 pour les P1100 et 33 pour
  les M1130 / M1210 (un jeu complet sur le PPD sans « w », un jeu court sur le PPD avec « w » ; plus 8 refus voulus). Pour les deux familles
  récentes, le filtre de HP a été joué sous Rosetta avec le PPD de HP de cette famille, et sa sortie gelée ; les filtres C et Rust la
  reproduisent à l'octet. Le `rastertozjs` que fournit Apple pour les P1100 et pour les M1130 / M1210 porte le même `LC_UUID` que celui de la
  M12w : c'est le même programme, d'où les mêmes sorties identiques. Et, pour les M11-M13, sur des bancs différentiels (recto-verso
  manuel compris, sauf le nombre impair de pages, où HP plante). Une seule ligne diffère : sous `cupsd`, quand le backend ouvre un
  canal retour, le filtre ajoute `@PJL ECHO <jeton>` pour s'assurer que l'imprimante répond (`docs/FORMAT-ZJS-M12W.md`).
- Le filtre tourne sous un vrai `cupsd`, sans imprimante (`packaging/systeme/verifier.sh`).
- Un vrai document d'une page, recto simple, est sorti par la file native sur une M12w réelle (avec le filtre C).
- Les états de l'imprimante (papier absent, porte ouverte, bourrage…) sont relus et traduits en états CUPS, mesurés sur la machine réelle.
- Il résiste aux entrées hostiles et s'installe à côté de la file HP sans la toucher.

**Pas encore vérifié**

- **Le recto-verso manuel sur papier.** Les tests le couvrent sans imprimante et collent au flux de HP, mais aucune feuille réelle n'a
  été retournée. Pour un nombre impair de pages, HP plante ; ici la page blanche finale est un choix du projet, sans oracle HP. Si tu
  essaies le recto-verso, [ouvre un ticket](https://github.com/atelier-sam/hp-laserjet-native-mac/issues/new/choose) et dis-nous comment ça s'est passé.
- **Le filtre Rust, que l'installeur pose par défaut**, n'a pas encore été essayé sur papier. Il est prouvé identique à l'octet au
  filtre C, qui reste la référence et le repli (voir plus haut).
- Une seule imprimante et un seul Mac, ceux de l'auteur : une M12w. **Aucune P1100, M1130 ou M1210 n'a été essayée**, ni aucun autre modèle M11-M13 : pour ceux-là nous savons seulement que notre filtre produit ce que produit celui de HP pour la même entrée. Les autres Mac et les versions 27.x de macOS ne sont pas essayés.
- Linux ne sert qu'à la suite de tests (Debian 12) : les cibles Rust sont vertes ; la suite C l'est à une vérification près,
  connue (`tests/unit/test_emit.c`, un cas `POLLHUP` que Linux rend et pas macOS).

## Signaler un problème

Lance d'abord le diagnostic : il est en lecture seule, n'imprime rien, masque ton numéro de série, ton nom d'utilisateur et le nom
de ta machine, et met un bloc prêt à coller dans le presse-papiers. Depuis la v0.2.0, le `.pkg` le pose :

```sh
/Library/Printers/pilote-hp-m12w/diagnostic.sh --copier
```

Depuis un clone : `packaging/diagnostic.sh --copier`. Avec le `.pkg` de la v0.1.0, qui ne pose pas le script, cette ligne le télécharge :

```sh
bash <(curl -fsSL https://raw.githubusercontent.com/atelier-sam/hp-laserjet-native-mac/main/packaging/diagnostic.sh) --copier
```

Puis [ouvre un ticket](https://github.com/atelier-sam/hp-laserjet-native-mac/issues/new/choose) avec le formulaire qui convient (bug, « mon
modèle d'imprimante marche / ne marche pas », idée) et colle le bloc dans **Diagnostic output**. Ajoute `--capture` pour garder aussi
ce que le filtre produit pour une mire de test (jamais un de tes documents), dans un petit fichier à joindre.

## Désinstaller

```sh
sudo /Library/Printers/pilote-hp-m12w/uninstall.sh
```

Retire la file d'abord, puis seulement les fichiers qu'il a posés, et dit s'il reste autre chose dans le dossier. Il refuse (code 75)
tant que des travaux attendent : les laisser finir, ou `cancel -a HP_LaserJet_Pro_<modèle>_natif` d'abord. La file HP d'origine reste comme elle était.

## Comment ça marche

CUPS transforme un PDF en raster avec le `cgpdftoraster` d'Apple, puis le passe à un filtre qui produit le langage de l'imprimante,
ZjStream (pages compressées en JBIG dans un petit habillage). `rastertom12w` est ce filtre, écrit en Rust (la version C d'origine sert
de référence), avec un PPD et un installeur qui crée une file *neuve* à côté de celle de HP. L'installeur a des garde-fous : il ne
modifie jamais la file HP (empreinte avant et après), refuse les dossiers et files qui ne sont pas les siens, et son désinstalleur
marche sans le dépôt.

## Interopérabilité, et aucune affiliation avec HP

Le flux ZjStream a été déduit en boîte noire : un même raster est présenté au filtre HP avec un seul champ modifié à la fois, et on
lit ce qui change dans la sortie. Seule la table des codes d'état de l'imprimante (code PJL vers raison CUPS) a été lue, par analyse
statique du binaire HP (désassemblage et tables de données, rien d'exécuté), à des fins d'interopérabilité. Aucun code de HP n'est
repris ni copié, seuls des faits le sont. Le tramage (tuile 12×12, 3 seuils, 2 bits par pixel) et l'enveloppe sont reproduits à
l'octet (`captures/`, `tests/golden/`).

Ce que contient `captures/` est la *sortie* du filtre de HP sur des mires de test produites pour ce projet (quelques pages de traits, de
dégradés et de texte dessinés par nos scripts, jamais le document de quelqu'un), gardée comme mesure pour qu'un test puisse dire « mêmes
octets que HP ». Les fichiers de HP eux-mêmes (ses filtres, ses PPD, son paquet d'installation) ne sont **pas** dans ce dépôt et ne sont
pas redistribués ; les captures des P1100 et M1130 / M1210 ont été faites comme celles de la M12w, depuis le paquet de pilotes de HP tel
qu'Apple le publie.

Projet indépendant, **non affilié à HP, ni approuvé ni soutenu par HP**. « HP » et « LaserJet » sont des marques de leur titulaire.
Le logiciel est fourni sans garantie (voir la licence).

## Documentation

- [docs/INSTALL.md](docs/INSTALL.md) : installer, désinstaller, vérifier, dépanner
- [docs/FORMAT-ZJS-M12W.md](docs/FORMAT-ZJS-M12W.md) : le format du flux, mesuré, avec ses preuves
- [docs/PPD.md](docs/PPD.md) : dérivation du PPD
- [docs/PERFORMANCE.md](docs/PERFORMANCE.md) : C contre Rust, durées
- [docs/dev/](docs/dev) : notes d'ingénierie (architecture Rust, mesure Gatekeeper, pré-vol de la chaîne)

Plan du dépôt : `src/` (filtre C de référence), `rust/` (le filtre livré), `packaging/` (installeur, PPD, épreuve système),
`tests/` (unitaires, e2e, jeu d'or, différentiel), `captures/` (sorties de HP, l'oracle), `third_party/jbig/` (JBIG-KIT 2.1).

## Soutenir le projet

Ce pilote est gratuit. S'il a évité à votre imprimante de partir à la benne, vous pouvez [faire un don](https://github.com/sponsors/atelier-sam), ponctuel ou mensuel, du montant de votre choix (un compte GitHub est nécessaire).
Un don ne donne droit ni à une assistance ni à des fonctions en plus.

## Licence

GPL-2.0-ou-plus, voir [LICENSE](LICENSE). Le dépôt embarque JBIG-KIT (Markus Kuhn, GPL-2.0-ou-plus).
