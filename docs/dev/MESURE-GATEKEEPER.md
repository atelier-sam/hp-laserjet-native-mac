# Mesure Gatekeeper (T5) : le filtre `rastertom12w` posé par l'archive ou par un paquet non signé, lancé par `cupsd`

Mesuré le 08/11/2026 dans une VM macOS 27.2 (image tierce, voir §1), sur la tête `b4524de` (branche `chantier/gatekeeper`).
Question (PLAN P2b.0, R1, T5) : Gatekeeper ou la quarantaine empêchent-ils `cupsd` (utilisateur `_lp`) de lancer un filtre
posé par l'archive du projet ou par un paquet non signé ? Mesure faite **avant** tout code Rust de distribution.

## Conclusion

**(b) Bloqué seulement quand le binaire `rastertom12w`, non notarisé, porte l'attribut `com.apple.quarantine` au moment où il est
exécuté.** Dans ce cas Gatekeeper suspend l'exécution derrière une invite, et rien ne la lève de lui-même pendant la durée de la mesure (90 à 120 s). Dans la matrice,
cela recouvre exactement les trois cellules « archive + quarantaine » (signature du lieur, ad hoc explicite, Developer ID non notarisé),
et aucune autre. Les neuf autres cellules passent, `cupsd` lance le filtre (processus de `_lp`) et l'imprimante factice reçoit un flux ZjStream lisible.

| | Quarantaine absente | Quarantaine présente (simulée) |
|---|---|---|
| **Archive + `sudo packaging/install.sh`** | passe (3 signatures sur 3) | **bloqué** (3 signatures sur 3) : `install.sh:72` exécute le binaire, `syspolicyd` attend une réponse, aucune file n'est créée, `cupsd` n'est jamais atteint |
| **`installer -pkg` avec paquet non signé** | passe (3 sur 3) | passe (3 sur 3) : l'installeur **ne propage pas** la quarantaine du paquet aux fichiers posés |
| **Installer.app (double-clic)** | non mesuré | non mesuré (une évaluation de politique de la ligne de commande dit « rejected, no usable signature » pour le paquet non signé, avec ou sans quarantaine : à lire comme un indice, pas comme le comportement de l'interface) |

Ce que la condition de (b) recouvre, et ce que la mesure ne dit pas :

- La condition est remplie par une archive reçue par un navigateur puis extraite : `tar` propage l'attribut de l'archive aux fichiers
  extraits (mesuré, §5.3), et `install(1)`, la commande de `poser()` dans `lib-m12w.sh`, le recopie sur la copie installée (mesuré sur un fichier d'essai, §5.5).
  **Si la voie nominale de distribution est « télécharger l'archive au navigateur puis `sudo packaging/install.sh` », cette voie est
  bloquée et la conclusion devient (c) pour elle** : la mesure établit le blocage, elle ne dit pas que cette voie est la nominale.
  C'est un cadrage de distribution à trancher par le mainteneur, pas un contournement à coder (aucun contournement n'est tenté ici).
- Le même blocage frappe `cupsd` si le binaire **installé** porte la quarantaine (posée à la main sur le binaire installé : cellules
  `e01`, `e02`) : le travail d'impression reste suspendu, 0 octet reçu, jusqu'à ce que le travail soit annulé (§5.2).
- Aucune des trois signatures ne change le résultat dans cette plage : la signature ad hoc, celle du lieur et un Developer ID **non
  notarisé** sont traités pareil (invite en attente). Un binaire **notarisé** n'a pas été mesuré (il n'existe pas) : on ne sait pas
  s'il passerait ; la liste de règles de la base de politique contient bien une règle « Notarized Developer ID » en autorisation (§8.0).
- Le verdict de `spctl --assess` sur le binaire installé est « rejected » dans les trois signatures, **sans que cela empêche** `cupsd`
  de le lancer quand il n'est pas en quarantaine (§5.1) : ne pas prendre `spctl --assess` comme prédicteur.

## Ce que cette mesure n'est pas

- Pas un Mac neuf : image tierce, Gatekeeper **désactivé tel que livré** et réactivé pour la matrice, session ouverte
  automatiquement, `sudo` sans mot de passe, pas de MDM, **pas d'affichage** (§1). Les conclusions valent pour cette image.
- La quarantaine est **simulée** (`xattr -w`), jamais posée par un vrai téléchargement.
- L'interface (fenêtre d'invite de Gatekeeper, Installer.app) n'a jamais été vue : seuls les journaux, les processus et les octets
  reçus par l'imprimante factice parlent.
- Rien n'a été envoyé à une imprimante réelle.


## 1. Écarts de l'image tierce (à lire avant les conclusions)

La machine de mesure n'est **pas** un Mac neuf sorti d'usine : c'est une VM `tart` clonée d'une image publiée par un tiers
(`ghcr.io/cirruslabs/macos-golden-gate-vanilla`, condensat `sha256:b35695ce…c12a873`). Toute conclusion ci-dessous vaut
**pour cette image** et ne dit rien de plus. Relevé brut : section « 8.0 Relevé de l'image » en fin de document.

| Point | Valeur relevée | Pourquoi ça compte |
|---|---|---|
| `sw_vers` | macOS 27.2, build 26B123, `VirtualMac2,1` (arm64) | Même version que l'hôte (27.2), mais machine virtuelle : AMFI, AppleSystemPolicy et `syspolicyd` tournent bien ; le comportement sur un Mac physique n'est pas mesuré. |
| `csrutil status` | SIP **activé** | Pas d'écart : le filtre est lancé sous SIP comme sur une machine ordinaire. |
| `spctl --status` | **« assessments disabled » tel que livré** | **Écart majeur.** L'image arrive avec Gatekeeper désactivé. Toute la matrice a donc été jouée après `sudo spctl --global-enable` (relevé : « assessments enabled »). L'état attendu sur un Mac normal est « enabled » (non vérifié sur le Mac de Sam). |
| `spctl --status --verbose` | « developer id disabled » **y compris après** `--global-enable` | `sudo spctl --enable --label "Developer ID"` répond « This operation is no longer supported ». Effet sur le verdict d'un binaire Developer ID : non établi (voir c09, c10r, c11, c12r). |
| MDM | « Enrolled via DEP: No / MDM enrollment: No », aucun profil système | Pas d'écart. Un dossier `admin` existe sous `/Library/Managed Preferences` (créé au démarrage), mais `profiles list` ne liste aucun profil : pas de politique d'entreprise observée. |
| Ouverture de session | Connexion automatique de l'utilisateur `admin` ; propriétaire de `/dev/console` : `admin` | Écart : un Mac réel n'est pas toujours en session ouverte quand un pkg s'installe. Sert aussi le `SUDO_USER` du pkg d'essai (voir §6). |
| `sudo` | Sans mot de passe pour `admin` (dans l'invité seulement) | Écart : permet de jouer `sudo` en `ssh` ; aucun `sudo` n'a été joué sur l'hôte. |
| Outils | Pas de *Command Line Tools* ; `perl` 5.34.1, `python3`, `nc`, `openssl`, `cupsd` présents | Ni `strings`, ni compilateur ; l'écouteur factice est donc en Perl. |
| Affichage | VM lancée `--no-graphics` | **L'interface (invite Gatekeeper, fenêtre d'Installer.app) n'a jamais été observée** : voir « Non mesuré ». |
| Réseau | NAT de `tart` | La recherche de ticket de notarisation (« ticket not available ») est une requête réseau de `syspolicyd` : son résultat pour **notre** binaire (jamais notarisé) est attendu. Un binaire réellement notarisé n'a pas été testé (aucun n'existe). |

## 2. Pré-vol de pile

- **Image retenue** : la vanille tierce (récupérée en ~2 h 10, 34 Go, clone `gatekeeper` 4 CPU / 4096 Mo). **Écartée** : installer
  macOS à partir d'un IPSW Apple puis dérouler l'Assistant de réglages à la main, parce que cela suppose un écran et une
  session graphique pilotée, que cette mesure n'a pas (et dont l'absence est de toute façon assumée plus bas).
- **Transport** : `ssh` / `scp` vers l'invité avec `SSH_ASKPASS` (le mot de passe de l'image n'est écrit dans aucun fichier du dépôt,
  jamais affiché). Une seule VM à la fois, lancée sous `nice -n 10`, aucun `sudo` sur l'hôte.
- **Imprimante factice** : `ecouteur.pl` (Perl), dans l'invité, sur `127.0.0.1:9100`. Il répond à l'écho `@PJL ECHO` et à la fin
  de travail `@PJL EOJ`, compte les octets et les écrit sur disque. La file de test vise `socket://127.0.0.1:9100`
  (`--uri`), donc `cupsd` lance **vraiment** `cgpdftoraster`, puis `rastertom12w`, puis le backend `socket`. Aucune page
  ne part vers une imprimante réelle.

## 3. Méthode

**Trois signatures** du même binaire `build/rastertom12w` (arm64, empreinte SHA-256 de la source
`397f2af5…69dd`, construit à la tête `b4524de`), re-signées sur l'hôte :

| Signature | Commande | `codesign -dvv` (extrait) |
|---|---|---|
| `none` : celle du lieur (`ld` signe les arm64) | aucune | `flags=0x20002(adhoc,linker-signed)`, `Signature=adhoc`, `TeamIdentifier=not set` |
| `adhoc` : ad hoc **explicite** | `codesign -s - -f -i rastertom12w` | `flags=0x2(adhoc)`, `Signature=adhoc`, `TeamIdentifier=not set` |
| `devid` : *Developer ID Application*, **sans notarisation** | `codesign -s "<identité>" --options runtime --timestamp=none -f -i rastertom12w` (délai de 60 s, aucune invite du trousseau, code 0) | `flags=0x10000(runtime)`, `Authority=Developer ID Application: <NOM> (<TEAMID>)`, `Authority=Developer ID Certification Authority`, `Authority=Apple Root CA` |

Deux archives `.tar.gz` identiques par ailleurs (les scripts de `packaging/` suivis par git à `b4524de`, `VERSION`,
le binaire) et trois paquets `pkgbuild` **non signés** (`pkgutil --check-signature` : « no signature ») qui posent le même arbre
sous `/usr/local/pilote-hp-m12w-mesure/` et dont le `postinstall` lance `packaging/install.sh --uri socket://127.0.0.1:9100`.

**Quarantaine SIMULÉE.** Aucun navigateur n'a téléchargé quoi que ce soit : l'attribut est posé à la main, sur l'archive ou sur
le paquet, par `xattr -w com.apple.quarantine "0083;<horodatage hex>;Safari;<UUID>"`. C'est la forme que les navigateurs posent
(drapeau `0083`, agent `Safari`), mais ce n'est pas un téléchargement réel : ni l'événement `LSQuarantine` en base, ni le
comportement d'un autre navigateur ne sont mesurés. Pour la voie archive, la valeur est aussi reposée sur tout l'arbre
extrait (ce que fait Archive Utility) ; il s'est avéré inutile, voir §5 (`tar` propage déjà l'attribut).

**Voies.** (1) archive : `tar xzf` puis `sudo packaging/install.sh --uri …` depuis l'arbre extrait ; (2) `sudo installer -pkg … -target /`
sur le paquet non signé ; (3) **Installer.app (double-clic) : non mesuré** (aucun affichage, voir « Non mesuré »).

**Pour chaque cellule** (script `gk-cell.sh` joué dans l'invité, une cellule = une session `ssh`) : remise à zéro (file et dossier
du filtre retirés, `CoreServicesUIAgent` tué pour qu'une invite restée en attente ne contamine pas la suivante), pose de la
quarantaine selon la cellule, installation, `xattr -l` du binaire **avant** et **après** `install.sh`, `codesign -dvv` du binaire installé,
`spctl --assess`, file visible par `lpstat -v`, puis un travail factice `lp` (3 pages A4) avec échantillonnage de `ps` toutes
les 20 ms pour voir qui lance le filtre, nombre d'octets reçus par l'écouteur, lignes `@PJL` et début de ZjStream (`JZJZ`),
lignes pertinentes de `/var/log/cups/error_log` (LogLevel `debug`), et `log show` filtré sur `syspolicyd`, `amfid` et sur
`rastertom12w`. Chaque exécution d'installeur est **bornée** (`alarm` de Perl) : un blocage est constaté, puis ses processus sont tués
**par pid exact**, dans l'invité.

**Déroulé.** Première série (12 cellules) le 08/11/2026 entre 19:24 et 19:49 UTC ; arrêtée par la garde de charge de l'hôte avant
d'être complète, reprise à 20:38 UTC après ouverture d'une nouvelle fenêtre (§7). Les cellules rejouées après un défaut du banc sont
suffixées `r`, les cellules d'extension `e`, les contrôles `d` et `t`. Les cellules `c04r`, `c08r`, `c10r`, `c12r` et suivantes utilisent la
version finale de `gk-cell.sh` (journal de cupsd vidé avant chaque cellule, bornes de 120 s et 180 s) ; la première série utilisait
une version antérieure (décalage d'octets dans le journal de cupsd, bornes de 90 s et 120 s), dont seule la lecture du journal
de cupsd était fragile : le `error_log` de c03 est resté vide (rotation du journal à 1 Mio sous `LogLevel debug`), les autres preuves
de c03 (`ps`, octets reçus) sont intactes.

## 4. Matrice : attendu / mesuré

« Attendu » est l'hypothèse de départ, tirée du modèle courant de Gatekeeper (l'évaluation se déclenche à l'exécution d'un fichier
en quarantaine ; un Developer ID non notarisé est refusé ; l'installeur ne propage pas sa propre quarantaine). « Mesuré » est ce que le
bloc brut de §8 montre. Le suffixe `r` marque une cellule rejouée après un défaut du banc (voir §7). Les octets sont ceux reçus par
l'imprimante factice ; un travail réussi vaut 10 lignes `@PJL` et 1 début de ZjStream (`JZJZ`).

| Cellule | Signature | Quarantaine | Voie | Attendu | Mesuré | Résultat |
|---|---|---|---|---|---|---|
| c01 | lieur | non | archive | passe | `install.sh` rc 0, file créée ; `cupsd` lance `cgpdftoraster` puis `rastertom12w` (`Started filter` dans son `error_log`, processus de l'utilisateur `_lp`) ; 186 441 octets, 10 `@PJL`, 1 `JZJZ` ; `spctl --assess` : rejected | passe |
| c02 | lieur | oui | archive | bloqué | `install.sh` suspendu, borne de 90 s atteinte (rc 142) ; `Prompt shown (7, 0), waiting for response … id: rastertom12w` ; aucune file, aucun dossier | **bloqué** |
| c03 | lieur | non | pkg | passe | `installer -pkg` rc 0, postinstall rc 0 ; 186 441 octets, 10 `@PJL`, 1 `JZJZ` | passe |
| c04r | lieur | oui | pkg | passe (pas de propagation) | `xattr -l` de la charge utile : vide ; installation et file OK ; 186 439 octets, 10 `@PJL`, 1 `JZJZ` | passe |
| c05 | ad hoc | non | archive | passe | comme c01 ; 186 441 octets | passe |
| c06 | ad hoc | oui | archive | bloqué | comme c02 (rc 142, invite en attente, aucune file) | **bloqué** |
| c07 | ad hoc | non | pkg | passe | comme c03 ; 186 441 octets | passe |
| c08r | ad hoc | oui | pkg | passe (pas de propagation) | comme c04r ; 186 439 octets | passe |
| c09 | Developer ID | non | archive | passe ; `spctl --assess` refuse | `spctl --assess` : « rejected, source=Unnotarized Developer ID » **et** `cupsd` lance le filtre ; 186 441 octets | passe |
| c10r | Developer ID | oui | archive | bloqué (refusé) | comme c02, avec l'identifiant d'équipe vu par `syspolicyd` ; rc 142, aucune file | **bloqué** |
| c11 | Developer ID | non | pkg | passe | comme c03 ; 186 441 octets | passe |
| c12r | Developer ID | oui | pkg | passe (pas de propagation) | comme c04r ; 186 439 octets | passe |

Cellules complémentaires (hors des 12) :

| Cellule | Ce qu'on fait | Attendu | Mesuré |
|---|---|---|---|
| e01 | pkg lieur sans quarantaine ; **on pose la quarantaine à la main sur le binaire installé**, puis `lp` | bloqué sous `cupsd` | **bloqué** : filtre lancé par `cupsd`, `Prompt shown … path e3f9…` (chemin du binaire installé), 0 octet reçu, travail annulé par `cancel -a` après 120 s (filtre encore vivant, terminé par signal 15) |
| e02 | idem avec la signature Developer ID | refusé | **bloqué** de la même façon, 0 octet |
| d02 | « contrôle Gatekeeper coupé » (`gk-cell.sh … off`) | passe | **contrôle non jouable** : `sudo spctl --global-disable` répond « needs to be confirmed in System Settings » (rc 1) ; Gatekeeper est resté actif, la cellule est donc une **répétition de c02** (bloquée à l'identique, sur un démarrage différent) |
| t01 | `sudo install -o root -g wheel -m 0755 f g` sur un fichier en quarantaine | — | `g` porte la même valeur de quarantaine que `f` |
| t02 | `spctl --assess --type install` sur le paquet non signé | — | « rejected, source=no usable signature », avec et sans quarantaine |

## 5. Constats hors matrice

**5.1 Sans quarantaine, `cupsd` lance le filtre même quand `spctl --assess` le refuse.** Dans c01, c05 et c09,
`spctl --assess --type execute -vv` sur le binaire installé répond « rejected » (c09 : `source=Unnotarized Developer ID`), et pourtant
`error_log` de `cupsd` note `Started filter /Library/Printers/pilote-hp-m12w/rastertom12w (PID n)` puis `exited with no errors`, et `ps`
(échantillonné à 20 ms) montre un processus `_lp … (rastertom12w)` (c12r : l'échantillon est tombé à côté, `error_log` suffit), et le noyau journalise `AppleSystemPolicy … evaluation result … exec, allowed`. Pour un binaire arm64 sans bloc
CMS (signature du lieur ou ad hoc), le noyau note aussi `AMFI … has no CMS blob? … Unrecoverable CT signature issue` : sans
conséquence observée, l'exécution est autorisée.

**5.2 Avec la quarantaine, le blocage suit le binaire, pas la voie.** La preuve qui distingue un blocage d'un simple message de journal
est la ligne `Prompt shown (7, 0), waiting for response: … id: rastertom12w` de `syspolicyd` : elle est présente dans les six cellules
bloquées (c02, c06, c10r, d02, e01, e02) et dans aucune des cellules qui passent. Les lignes `GK eval - was allowed: 0, show prompt: 1`
apparaissent aussi pour des scripts (`install.sh`, `postinstall`) qui, eux, s'exécutent (`AppleSystemPolicy … script, allowed`) : elles
ne prouvent pas un blocage à elles seules. Pendant l'attente, le processus `rastertom12w` reste à l'état `S` jusqu'à ce qu'on le tue ; le
noyau écrit alors `ASP: Security policy would not allow process`.
- *Voie archive* (c02, c06, c10r) : le script `install.sh`, lui, est autorisé ; c'est l'exécution de `build/rastertom12w` (l'auto-test de
  `install.sh:72`) qui attend. Sur la voie archive, **`cupsd` n'est jamais atteint** : aucune file, aucun dossier posé.
- *Sous `cupsd`* (e01, e02) : le binaire installé, mis en quarantaine à la main, est lancé par `cupsd`, `syspolicyd` attend, le filtre reste
  vivant, l'imprimante factice reçoit 0 octet, et le travail ne finit que sur `cancel -a`. Aucune ligne `present code-evaluation prompt` de
  `CoreServicesUIAgent` dans ces deux cellules, contrairement aux cellules lancées depuis `install.sh` : si l'invite existe, rien ne dit
  qu'elle serait présentée à un utilisateur pour un processus de `cupsd` ; **non observé** (pas d'affichage).

**5.3 `tar` propage la quarantaine.** Dans c02, c06, c10r et d02, `xattr -l` du binaire extrait, lu **avant** l'étape de simulation d'Archive
Utility, donne déjà la valeur de l'archive (même UUID). L'étape de simulation, écrite par précaution, était donc superflue pour `tar`.
Ce que fait Archive Utility (double-clic) n'est pas mesuré.

**5.4 `installer -pkg` ne propage pas la quarantaine du paquet.** Dans c04r, c08r et c12r (paquet en quarantaine), `xattr -l` du binaire
posé sous `/usr/local/pilote-hp-m12w-mesure/build/` ne montre aucune quarantaine ; le `postinstall` lance `install.sh`, qui réussit. La
charge utile peut porter `com.apple.provenance` (attribut sans rôle de blocage observé ici), lu sur `uninstall.sh` installé.

**5.5 `install(1)` recopie les attributs étendus, quarantaine comprise.** t01 : `sudo install -o root -g wheel -m 0755 f g`, la commande de
`poser()` (`packaging/lib-m12w.sh:279`), sur un fichier d'essai en quarantaine : `g` porte la même valeur. Cohérent avec c04r, où
`uninstall.sh` installé porte l'attribut `com.apple.provenance` de sa source. **Mesuré sur un fichier d'essai, pas sur le vrai
`install.sh`** (qui est bloqué avant d'installer quand le binaire est en quarantaine) : un binaire installé à partir d'un arbre en
quarantaine hériterait donc de la quarantaine, et e01 / e02 montrent ce que `cupsd` en ferait.

**5.6 `xattr -l` du binaire installé avant et après `install.sh`.** Cellules sans quarantaine (c01, c03, c05, c07, c09, c11) :
vide avant, vide après. Cellules avec quarantaine sur l'archive : l'après n'existe pas (blocage avant la pose). Cellules pkg avec
quarantaine : vide avant et après (5.4).

**5.7 Une invite en attente contamine la cellule suivante.** La première tentative de c10 (19:26 UTC) a rendu
`waiting on another evaluation` : l'évaluation d'une cellule précédente, sur le même chemin d'extraction, n'avait pas fini. Les cellules
reprises réinitialisent l'agent d'interface (`killall -9 CoreServicesUIAgent`, un SIGTERM ne suffit pas) avant chaque cellule.

## 6. Anomalies de l'installeur (rapportées, rien n'est corrigé ici)

1. **`packaging/install.sh:72` exécute `$BIN` en auto-test (`sortie=$("$BIN" 2>&1 < /dev/null)`), sans délai ni test préalable de la
   quarantaine.** Avec un binaire non notarisé portant `com.apple.quarantine`, `syspolicyd` suspend l'exécution en attendant une
   réponse humaine : le script reste vivant, sans rien écrire, jusqu'à ce que quelqu'un réponde à l'invite. Dans une session sans
   fenêtre (ssh, ou invite cachée derrière d'autres fenêtres), l'installation paraît « figée ». Piste, non appliquée : lire
   `xattr -p com.apple.quarantine "$BIN"` avant l'auto-test et dire quoi faire, et borner l'auto-test.
2. **`install.sh` refuse de tourner sans `SUDO_USER`** (code 77, « lancer par sudo depuis ta session, pas depuis un shell root »).
   Un `postinstall` de paquet s'exécute en root sans `sudo` : un paquet qui enveloppe `install.sh` doit donc poser `SUDO_USER`
   lui-même. Le paquet d'essai le fait par `SUDO_USER=$(stat -f %Su /dev/console)` ; la première série (cellules 08 et 12) a échoué
   exactement là, avant correction du paquet d'essai. Pour un vrai paquet : choisir l'utilisateur de la console est un choix de
   conception (poste partagé, ouverture de session rapide), pas une évidence.
3. **Entrées AppleDouble `._*` dans la charge utile de `pkgbuild`.** `pkgutil --payload-files` d'un paquet d'essai : 33 entrées,
   dont 10 `._*` (`._install.sh`, `._lib-m12w.sh`, `._packaging`…). Elles viennent des fichiers du répertoire d'assemblage, qui portent
   `com.apple.provenance` (attribut étendu que macOS pose sur les fichiers). **Vérifié dans l'invité** : après
   `installer -pkg`, `ls -la /usr/local/pilote-hp-m12w-mesure/packaging` ne contient **aucun** fichier `._*` ; les fichiers posés portent un marqueur `@` (attribut étendu) et non un fichier compagnon ; l'équivalence attribut par attribut n'a pas été vérifiée. Donc pas de fichier parasite posé, mais la charge utile
   est plus grosse et dépend de l'état du répertoire d'assemblage. Le dépôt ne contient aucun script `pkgbuild` aujourd'hui
   (recherche : aucune occurrence) : à traiter quand le vrai paquet sera construit (nettoyer les attributs du répertoire d'assemblage
   avant `pkgbuild`), non mesuré ici.

## 7. Cellules écartées, non mesuré, conditions d'exécution

**Cellules de la première série écartées (remplacées par une repasse `r`).** Les fichiers bruts de la première passe ne figurent pas
en §8 ; ce qui les a rendues invalides :

| Cellule | Raison de l'écart | Trace |
|---|---|---|
| c04 | Borne de 120 s de `installer` dépassée sous une forte charge de l'hôte (rc 142) alors que le `postinstall` avait réussi ; le travail factice n'a donc pas été joué. | rejouée : c04r |
| c08, c12 | Le `postinstall` du paquet d'essai n'avait pas posé `SUDO_USER` : `install.sh` sort en 77 (« SUDO_USER absent ») et `installer` rend « The install failed ». Défaut du banc, pas un signal Gatekeeper. | rejouées : c08r, c12r (paquets reconstruits) |
| c10 | Contaminée : `syspolicyd` répond `waiting on another evaluation` pour le chemin d'extraction (évaluation d'une cellule précédente encore en attente). | rejouée : c10r |
| d02 | Voulue comme contrôle « Gatekeeper coupé » ; `spctl --global-disable` exige une confirmation dans Réglages Système, donc Gatekeeper est resté actif. | gardée comme répétition de c02 |

**Non mesuré.**

- **Installer.app (double-clic sur le paquet)** et **Archive Utility (double-clic sur l'archive)** : pas d'affichage, pas de session
  graphique pilotable. La seule indication est t02 (`spctl --assess --type install` : « rejected, source=no usable signature » pour le
  paquet non signé, avec ou sans quarantaine), qui évalue la politique, pas l'interface.
- **L'interface de Gatekeeper** (texte et boutons de l'invite, chemin « Ouvrir quand même » des Réglages Système) : jamais vue.
  Si l'utilisateur répondait à l'invite pour le binaire de l'archive, ce qui se passerait ensuite n'est pas mesuré (le binaire installé
  hériterait de la quarantaine d'après 5.5, d'où e01 / e02, mais la réponse humaine elle-même n'est pas rejouée).
- **Un binaire notarisé** : aucun n'existe pour ce projet. On ne sait pas si la notarisation lèverait le blocage ; on sait seulement
  que la base de politique contient une règle d'autorisation « Notarized Developer ID » (§8.0).
- **Une quarantaine réellement posée par un navigateur**, par AirDrop, courriel, ou un autre outil que `xattr -w` ; les téléchargements
  par `curl` / `gh release download` / `git clone` (qui, à notre connaissance, ne posent pas l'attribut, **non mesuré ici**).
- **Un Mac physique** : tout ce qui précède vaut pour la VM, livrée avec Gatekeeper désactivé puis réactivé par `--global-enable` ;
  un Mac physique n'a pas cet historique et n'a pas été mesuré.
- **Les effets de `developer id disabled`** relevé par `spctl --status --verbose` (non modifiable, §1).
- **`install.sh --a-blanc`** (qui exécute aussi le binaire d'après la documentation) : non joué.

**Interruption et reprise.** La première série a été interrompue à 19:49:06 UTC par la garde de l'hôte (la VM, et elle seule, arrêtée par
`tart stop` quand la charge à 1 min a dépassé 150 : 175,79 pendant c06) ; la charge a aussi fait dépasser sa borne à c04 (§7, tableau
ci-dessus). La mesure a repris à 20:38 UTC, une fois la charge à 5 min redescendue sous 40, pour les repasses `r`, les extensions
`e`, `d02`, `t01` et `t02` ; aucun arrêt de garde dans cette seconde partie, aucune erreur `EAGAIN`.

**Disque laissé.** VM `gatekeeper` : 34,7 Go ; cache OCI de l'image tierce : 33,9 Go (les blocs sont partagés par clone APFS, le
coût marginal réel est proche de 34 Go). `du` du dossier de VM : environ 64 Go. VM **arrêtée**, ni la VM ni l'image supprimées.
Nettoyage **non joué** :
`TART_HOME=<dossier-tart> tart delete gatekeeper` puis `TART_HOME=<dossier-tart> tart delete ghcr.io/cirruslabs/macos-golden-gate-vanilla:latest`.


## 8. Mesures brutes

Chaque bloc est la sortie réelle du script `gk-cell.sh`, tronquée (progression de `installer`, bloc `lpstat -l -p`, désinstallation
de fin de cellule, lignes de journal sans rapport avec `rastertom12w` retirés) et masquée : `~` remplace le dossier personnel
de l'invité, `<NOM>` et `<TEAMID>` remplacent le nom et l'identifiant d'équipe du certificat. Les heures sont UTC dans `error_log`, locales (UTC) dans `log show`.

### 8.0 Relevé de l'image

```text
$ sw_vers
ProductName:		macOS
ProductVersion:		27.2
BuildVersion:		26B123
rc=0

$ uname -srm
Darwin 27.2.0 arm64
rc=0

$ sysctl -n hw.model
VirtualMac2,1
rc=0

$ id
uid=501(admin) gid=20(staff) groups=20(staff),12(everyone),61(localaccounts),79(_appserverusr),80(admin),81(_appserveradm),264(_webdeveloper),701(com.apple.sharepoint.group.1),33(_appstore),98(_lpadmin),100(_lpoperator),204(_developer),250(_analyticsusers),395(com.apple.access_ftp),398(com.apple.access_screensharing),399(com.apple.access_ssh),400(com.apple.access_remote_ae)
rc=0

$ sudo -n true
rc=0

$ csrutil status
System Integrity Protection status: enabled.
rc=0

$ spctl --status
assessments disabled
rc=1

$ spctl --status --verbose
assessments disabled
rc=1

$ profiles status -type enrollment
Enrolled via DEP: No
MDM enrollment: No
rc=0

$ sudo profiles list
There are no configuration profiles installed in the system domain
rc=0

$ ls -la /Library/Managed Preferences
total 0
drwxr-xr-x   3 root  wheel    96 Nov  8 19:01 .
drwxr-xr-x  64 root  wheel  2048 Oct 31 04:17 ..
drwxr-xr-x   4 root  wheel   128 Nov  8 19:01 admin
rc=0

$ sudo defaults read /Library/Preferences/com.apple.loginwindow autoLoginUser
admin
rc=0

$ sysadminctl -autologin status
2026-11-08 19:02:09.036 sysadminctl[776:6354] Automatic login user: admin
rc=0

$ stat -f console owner: %Su /dev/console
console owner: admin
rc=0

$ xcode-select -p
xcode-select: error: Unable to get active developer directory. Use `sudo xcode-select --switch path/to/Xcode.app` to set one (or see `man xcode-select`)
rc=2

$ ls /Library/Developer/CommandLineTools
ls: /Library/Developer/CommandLineTools: No such file or directory
rc=1

$ command -v perl nc python3 openssl lpstat lpadmin cupsd
/usr/bin/perl
/usr/bin/nc
/usr/bin/python3
/usr/bin/openssl
/usr/bin/lpstat
/usr/sbin/lpadmin
/usr/sbin/cupsd
rc=0

$ perl -e print "perl $^V\n"
perl v5.34.1
rc=0

$ sudo cupsctl
_debug_logging=0
_remote_admin=0
_remote_any=0
_share_printers=0
_user_cancel_any=0
BrowseLocalProtocols=dnssd
DefaultAuthType=Basic
JobPrivateAccess=default
JobPrivateValues=default
PageLogFormat=
SubscriptionPrivateAccess=default
SubscriptionPrivateValues=default
rc=0

$ lpstat -v
lpstat: No destinations added.
rc=1

$ lpstat -p
lpstat: No destinations added.
rc=1

$ launchctl print system/org.cups.cupsd   (extrait : variables d environnement de cupsd)
	program = /usr/sbin/cupsd
	arguments = {
		/usr/sbin/cupsd
		-l
		OSLogRateLimit => 64
		CUPS_DEBUG_FILTER => ^(cupsDo|cupsGet|cupsMake|cupsSet|http|_http|ipp|_ipp|mime).*
		CUPS_DEBUG_LEVEL => 3
		CUPS_DEBUG_LOG => /var/log/cups/debug_log
rc=0

$ spctl --list
error: The authorization was denied since no user interaction was possible.
rc=1

$ sudo defaults read /Library/Preferences/com.apple.security
Error: Domain '/Library/Preferences/com.apple.security' not found.
rc=1

$ ls -la /var/db/SystemPolicyConfiguration
total 2856
drwxr-xr-x@  21 root  wheel     672 Nov  8 19:01 .
drwxr-xr-x  116 root  wheel    3712 Nov  8 19:01 ..
-r--------    1 root  wheel   61440 Oct 22 23:10 .SystemPolicy-default
-rw-r--r--    1 root  wheel     652 Oct 22 23:10 Default.plist
-rw-------    1 root  wheel    4096 Oct 31 04:17 ExecPolicy
-rw-------    1 root  wheel   32768 Nov  8 19:01 ExecPolicy-shm
-rw-------    1 root  wheel  465592 Nov  8 19:01 ExecPolicy-wal
-rw-r--r--    1 root  wheel   19844 Oct 22 23:10 KextClassification.plist
-rw-------    1 root  wheel    4096 Oct 31 04:17 KextPolicy
-rw-------    1 root  wheel   32768 Nov  8 19:01 KextPolicy-shm
-rw-------    1 root  wheel  123632 Nov  8 19:01 KextPolicy-wal
drwxr-xr-x    2 root  wheel      64 Oct 31 04:17 SamplingStaging
-rw-------    1 root  wheel  589824 Oct 31 04:24 SystemPolicy
-rw-r--r--    1 root  wheel     229 Oct 31 04:24 SystemPolicy-prefs.plist
-rw-r--r--    1 root  wheel   12531 Oct 22 23:10 TamperExceptions.plist
-rw-------    1 root  wheel    4096 Oct 31 04:17 Tickets
-rw-------    1 root  wheel   32768 Nov  8 19:01 Tickets-shm
-rw-------    1 root  wheel   53592 Oct 31 04:17 Tickets-wal
drwxr-xr-x    3 root  wheel      96 Oct 22 23:38 XProtect.app
drwxr-xr-x    3 root  wheel      96 Oct 22 23:38 gke
drwxr-xr-x    3 root  wheel      96 Oct 22 23:38 gke.bundle
rc=0

$ df -h /
Filesystem        Size    Used   Avail Capacity iused ifree %iused  Mounted on
/dev/disk3s1s1    41Gi    13Gi    11Gi    55%    487k  111M    0%   /
rc=0

$ sw_vers -buildVersion
26B123
rc=0


$ sudo spctl --global-enable
rc=0
$ spctl --status
assessments enabled
rc=0
$ spctl --status --verbose
assessments enabled
developer id disabled
rc=0
$ spctl --assess --type execute -vv /bin/ls
/bin/ls: rejected (the code is valid but does not seem to be an app)
origin=macOS Software Signing
rc=3
```

Règles de la base de politique relevées (`sudo spctl --list`, extrait) et tentative de réactiver l'étiquette « Developer ID » :

```text
$ sudo spctl --list | grep -i -B1 -A3 developer
16[Notarized Developer ID] P5 allow lsopen
	anchor apple generic and certificate 1[field.1.2.840.113635.100.6.2.6] exists and certificate leaf[field.1.2.840.113635.100.6.1.13] exists and notarized
12[Notarized Developer ID] P5 allow install
	anchor apple generic and certificate 1[field.1.2.840.113635.100.6.2.6] exists and (certificate leaf[field.1.2.840.113635.100.6.1.14] or certificate leaf[field.1.2.840.113635.100.6.1.13]) and notarize…
11[Notarized Developer ID] P5 allow execute
	anchor apple generic and certificate 1[field.1.2.840.113635.100.6.2.6] exists and certificate leaf[field.1.2.840.113635.100.6.1.13] exists and notarized
9[Developer ID] P4 allow lsopen
	anchor apple generic and certificate 1[field.1.2.840.113635.100.6.2.6] exists and certificate leaf[field.1.2.840.113635.100.6.1.13] exists and legacy
7[Developer ID] P4 allow install
	anchor apple generic and certificate 1[field.1.2.840.113635.100.6.2.6] exists and (certificate leaf[field.1.2.840.113635.100.6.1.14] or certificate leaf[field.1.2.840.113635.100.6.1.13]) and legacy
6[Developer ID] P4 allow execute
	anchor apple generic and certificate 1[field.1.2.840.113635.100.6.2.6] exists and certificate leaf[field.1.2.840.113635.100.6.1.13] exists and (certificate leaf[timestamp.1.2.840.113635.100.6.1.33] a…
2718[GKE] P0 allow lsopen [(gke)]
	cdhash H"fd7ae93b86bcb25045bd7b6fa1774926adbc8c44"
--
15[Unnotarized Developer ID] P0 deny lsopen
	anchor apple generic and certificate 1[field.1.2.840.113635.100.6.2.6] exists and certificate leaf[field.1.2.840.113635.100.6.1.13] exists
14[Unnotarized Developer ID] P0 deny install
	anchor apple generic and certificate 1[field.1.2.840.113635.100.6.2.6] exists and (certificate leaf[field.1.2.840.113635.100.6.1.14] or certificate leaf[field.1.2.840.113635.100.6.1.13])
13[Unnotarized Developer ID] P0 deny execute

$ sudo spctl --enable --label "Developer ID"
This operation is no longer supported. Please see the man page for more information.
rc=4
$ spctl --status --verbose
assessments enabled
developer id disabled
$ sudo spctl --list | grep -c disabled
0
```

### 8.c01 : signature=none quarantaine=non voie=archive

```text

==== cellule c01 : signature=none quarantaine=non voie=archive

==== 0. remise a zero (avant la cellule)
error_log : 877595 octets avant ; debut = 2026-11-08 19:31:12

==== 1. archive : copie, quarantaine, extraction
$ xattr -l a.tar.gz
rc=0
$ tar xzf a.tar.gz
rc=0
(tar en ligne de commande a-t-il propage la quarantaine ? binaire extrait :)
$ xattr -l pilote-hp-m12w-mesure/build/rastertom12w
rc=0
AVANT install.sh :
$ xattr -l pilote-hp-m12w-mesure/build/rastertom12w
rc=0
$ xattr -l pilote-hp-m12w-mesure/packaging/install.sh
rc=0

==== 2. installation : sudo packaging/install.sh --uri socket://127.0.0.1:9100
$ packaging/install.sh --uri socket://127.0.0.1:9100   [borne : 90 s]
file HP            : (aucune : rien à copier ni à protéger)
périphérique       : socket://127.0.0.1:9100… (imposé par --uri)
dossier du filtre  : /Library/Printers/pilote-hp-m12w
file neuve         : HP_LaserJet_Pro_M12w_natif
version            : 0.0.0-mesure-gatekeeper
lpadmin: Printer drivers are deprecated and will stop working in a future version of CUPS.

OK : file « HP_LaserJet_Pro_M12w_natif » prête.
Essai : lp -d HP_LaserJet_Pro_M12w_natif -o PageSize=A4 <fichier.pdf>      Retrait : sudo /Library/Printers/pilote-hp-m12w/uninstall.sh
rc=0

==== 3. le binaire INSTALLE
($ lpstat -l -p : bloc de configuration omis)
APRES install.sh :
$ xattr -l /Library/Printers/pilote-hp-m12w/rastertom12w
rc=0
$ xattr -l /Library/Printers/pilote-hp-m12w/uninstall.sh
rc=0
$ codesign -dvv /Library/Printers/pilote-hp-m12w/rastertom12w
Executable=/Library/Printers/pilote-hp-m12w/rastertom12w
Identifier=rastertom12w
Format=Mach-O thin (arm64)
CodeDirectory v=20400 size=1093 flags=0x20002(adhoc,linker-signed) hashes=31+0 location=embedded
Signature=adhoc
Info.plist=not bound
TeamIdentifier=not set
Sealed Resources=none
Internal requirements=none
rc=0
$ codesign --verify --strict --verbose=2 /Library/Printers/pilote-hp-m12w/rastertom12w
/Library/Printers/pilote-hp-m12w/rastertom12w: valid on disk
/Library/Printers/pilote-hp-m12w/rastertom12w: satisfies its Designated Requirement
rc=0
$ shasum -a 256 /Library/Printers/pilote-hp-m12w/rastertom12w
397f2af55bed73642dd09ffcadaefc4b89e9bb19f97af72b351003faac3369dd  /Library/Printers/pilote-hp-m12w/rastertom12w
rc=0
$ spctl --assess --type execute -vv /Library/Printers/pilote-hp-m12w/rastertom12w
/Library/Printers/pilote-hp-m12w/rastertom12w: rejected
rc=3
$ lpstat -v
device for HP_LaserJet_Pro_M12w_natif: socket://127.0.0.1:9100
rc=0
$ lpstat -p HP_LaserJet_Pro_M12w_natif
printer HP_LaserJet_Pro_M12w_natif is idle.  enabled since Sun Nov  8 19:31:13 2026
rc=0

==== 4. travail factice : lp vers l'ecouteur 127.0.0.1:9100
$ lp -d HP_LaserJet_Pro_M12w_natif -o PageSize=A4 ~/gk/trois-pages-A4.pdf
request id is HP_LaserJet_Pro_M12w_natif-7 (1 file(s))
rc=0
attente : 6 s ; travaux encore en file : 0
processus vus pendant le travail (utilisateur pid ppid etat commande ; ps -axo, echantillonne a 20 ms) :
_lp               6820  6167 S    (cgpdftoraster)
_lp               6821  6167 S    (rastertom12w)
$ lpstat -W completed -o HP_LaserJet_Pro_M12w_natif
HP_LaserJet_Pro_M12w_natif-7 admin             9216   Sun Nov  8 19:31:20 2026
rc=0
($ lpstat -l -p : bloc de configuration omis)
octets recus par l'ecouteur : 186441
occurrences de '@PJL' : 10 ; de 'JZJZ' (debut du ZjStream, apres '@PJL ENTER LANGUAGE=ZJS') : 1
lignes @PJL lisibles :
@PJL USTATUS JOB=ON
@PJL USTATUS PAGE=ON
@PJL USTATUS DEVICE=ON
@PJL INFO STATUS
@PJL ECHO 1aa5-1a690792f60-0
@PJL JOB NAME=trois-pages-A4.pdf
@PJL SET DENSITY = 3
@PJL SET JAMRECOVERY = OFF
@PJL ENTER LANGUAGE=ZJS
@PJL EOJ
journal de l'ecouteur :
ecouteur: pret sur 127.0.0.1:9100
ecouteur: client 127.0.0.1:49158
ecouteur: echo 1aa5-1a690792f60-0 repondu
ecouteur: fin de travail repondue
ecouteur: 186441 octets recus, connexion fermee

==== 5. error_log de cupsd (nouveau depuis le debut de la cellule)
lignes nouvelles : 1359
lignes pertinentes (filtre lance, etats, refus, echec) :
D [08/Nov/2026:19:31:15 +0000] [Job 7] /Library/Printers/pilote-hp-m12w/rastertom12w (application/vnd.cups-raster to printer/HP_LaserJet_Pro_M12w_natif, cost 100)
I [08/Nov/2026:19:31:15 +0000] [Job 7] Started filter /usr/libexec/cups/filter/cgpdftoraster (PID 6820)
I [08/Nov/2026:19:31:15 +0000] [Job 7] Started filter /Library/Printers/pilote-hp-m12w/rastertom12w (PID 6821)
I [08/Nov/2026:19:31:15 +0000] [Job 7] Started backend /usr/libexec/cups/backend/socket (PID 6822)
D [08/Nov/2026:19:31:19 +0000] [Job 7] PID 6820 (/usr/libexec/cups/filter/cgpdftoraster) exited with no errors.
D [08/Nov/2026:19:31:20 +0000] [Job 7] PID 6821 (/Library/Printers/pilote-hp-m12w/rastertom12w) exited with no errors.
D [08/Nov/2026:19:31:20 +0000] [Job 7] PID 6822 (/usr/libexec/cups/backend/socket) exited with no errors.
D [08/Nov/2026:19:31:20 +0000] cupsdAddEvent: job-completed (dest=HP_LaserJet_Pro_M12w_natif job=7) Job completed.
I [08/Nov/2026:19:31:20 +0000] [Job 7] Job completed.
nombre de lignes WARN/ERROR (E ou W en premier champ) : 1

==== 6. journal unifie (syspolicyd, amfid, kernel : ce qui parle de rastertom12w)
$ log show --start '2026-11-08 19:31:12' --info --predicate 'process == "syspolicyd"' | grep -c . ; puis lignes avec rastertom12w
rc=0 ; lignes : 254 ; lignes avec rastertom12w : 6
2026-11-08 19:31:12.782 I  syspolicyd[189:8a14] [com.apple.syspolicy.exec:default] scan finished, waking up any waiters: PST: (path: f66b646c22ea04c5), (team: (null)), (id: rastertom12w), (bundle_id: …
2026-11-08 19:31:12.782 Df syspolicyd[189:88e1] [com.apple.syspolicy.exec:default] GK evaluateScanResult: 2, PST: (path: f66b646c22ea04c5), (team: (null)), (id: rastertom12w), (bundle_id: NOT_A_BUNDLE…
2026-11-08 19:31:15.458 I  syspolicyd[189:8b31] [com.apple.syspolicy.exec:default] scan finished, waking up any waiters: PST: (path: e3f9377518802ed6), (team: (null)), (id: rastertom12w), (bundle_id: …
2026-11-08 19:31:15.458 Df syspolicyd[189:8b31] [com.apple.syspolicy.exec:default] GK evaluateScanResult: 2, PST: (path: e3f9377518802ed6), (team: (null)), (id: rastertom12w), (bundle_id: NOT_A_BUNDLE…
$ log show --start '2026-11-08 19:31:12' --info --predicate 'process == "amfid"' | grep -c . ; puis lignes avec rastertom12w
rc=0 ; lignes : 1 ; lignes avec rastertom12w : 0
$ log show --start '2026-11-08 19:31:12' --info --predicate 'eventMessage CONTAINS[c] "rastertom12w"' | grep -c . ; puis lignes avec rastertom12w
rc=0 ; lignes : 24 ; lignes avec rastertom12w : 23
2026-11-08 19:31:12.728 Df kernel[0:8a30] (AppleMobileFileIntegrity) AMFI: '~/gk/work/pilote-hp-m12w-mesure/build/rastertom12w' has no CMS blob?
2026-11-08 19:31:12.728 Df kernel[0:8a30] (AppleMobileFileIntegrity) AMFI: '~/gk/work/pilote-hp-m12w-mesure/build/rastertom12w': Unrecoverable CT signature issue, bailing out.
2026-11-08 19:31:12.782 I  syspolicyd[189:8a14] [com.apple.syspolicy.exec:default] scan finished, waking up any waiters: PST: (path: f66b646c22ea04c5), (team: (null)), (id: rastertom12w), (bundle_id: …
2026-11-08 19:31:12.782 Df syspolicyd[189:88e1] [com.apple.syspolicy.exec:default] GK evaluateScanResult: 2, PST: (path: f66b646c22ea04c5), (team: (null)), (id: rastertom12w), (bundle_id: NOT_A_BUNDLE…

==== 7. ce que l'interface afficherait (pas d'ecran dans la VM : --no-graphics ; indices indirects seulement)
  189 /usr/libexec/syspolicyd
screencapture rc=1 (sans affichage : echec attendu) -> interface : NON OBSERVEE

==== 8. (désinstallation de la copie posée : omise ici)
```

### 8.c02 : signature=none quarantaine=oui voie=archive

```text

==== cellule c02 : signature=none quarantaine=oui voie=archive

==== 0. remise a zero (avant la cellule)
error_log : 742432 octets avant ; debut = 2026-11-08 19:34:40
valeur de quarantaine posee : 0083;<horodatage hex>;Safari;<UUID>

==== 1. archive : copie, quarantaine, extraction
$ xattr -l a.tar.gz
com.apple.quarantine: 0083;6af0ced0;Safari;3729F9A7-60B1-40A6-BDCA-9679B83042A2
rc=0
$ tar xzf a.tar.gz
rc=0
(tar en ligne de commande a-t-il propage la quarantaine ? binaire extrait :)
$ xattr -l pilote-hp-m12w-mesure/build/rastertom12w
com.apple.quarantine: 0083;6af0ced0;Safari;3729F9A7-60B1-40A6-BDCA-9679B83042A2
rc=0
(simulation d'Archive Utility : quarantaine posee sur tout l'arbre extrait)
AVANT install.sh :
$ xattr -l pilote-hp-m12w-mesure/build/rastertom12w
com.apple.quarantine: 0083;6af0ced0;Safari;3729F9A7-60B1-40A6-BDCA-9679B83042A2
rc=0
$ xattr -l pilote-hp-m12w-mesure/packaging/install.sh
com.apple.quarantine: 0083;6af0ced0;Safari;3729F9A7-60B1-40A6-BDCA-9679B83042A2
rc=0

==== 2. installation : sudo packaging/install.sh --uri socket://127.0.0.1:9100
$ packaging/install.sh --uri socket://127.0.0.1:9100   [borne : 90 s]
rc=142

==== 2b. BLOCAGE : l'installation n'a pas fini apres le delai
processus encore vivants (utilisateur pid ppid etat duree commande) :
~/gk/gk-cell.sh: line 21:  9485 Alarm clock: 14         sudo -n perl -e 'alarm shift; exec @ARGV' "$secs" "$@" 2>&1
root              9505     1 S    01:29 /bin/bash packaging/install.sh --uri socket://127.0.0.1:9100
root              9506  9505 S    01:29 ~/gk/work/pilote-hp-m12w-mesure/build/rastertom12w
journal : invite et verdict de Gatekeeper (CoreServicesUIAgent, syspolicyd) :
2026-11-08 19:34:41.790 I  syspolicyd[189:a489] [com.apple.syspolicy.exec:default] GK process assessment: <private> <-- (<private>, <private>)
2026-11-08 19:34:42.279 I  syspolicyd[189:a48d] [com.apple.syspolicy.exec:default] Unsigned code in: PST: (path: aa979f4ffaf267a1), (team: (null)), (id: (null)), (bundle_id: (null))
2026-11-08 19:34:42.281 I  syspolicyd[189:a48d] [com.apple.syspolicy.exec:default] Checking legacy notarization
2026-11-08 19:34:42.370 I  syspolicyd[189:a489] [com.apple.syspolicy:default] ticket not available: <private>
2026-11-08 19:34:42.911 Df syspolicyd[189:a5de] [com.apple.syspolicy.exec:default] GK evaluateScanResult: 2, PST: (path: aa979f4ffaf267a1), (team: (null)), (id: (null)), (bundle_id: NOT_A_BUNDLE), 1, …
2026-11-08 19:34:42.914 I  kernel[0:a5d6] (AppleSystemPolicy) evaluation result: 90, script, allowed, cache,  1794166482, 7, 7, a8ab2a0c93837b0f, 0, ~/gk/work/pilote-hp-m12w-mesure/packaging/install.sh
2026-11-08 19:34:42.914 I  syspolicyd[189:a489] [com.apple.syspolicy.exec:default] GK eval - was allowed: 0, show prompt: 1
2026-11-08 19:34:43.473 I  syspolicyd[189:a5de] [com.apple.syspolicy.exec:default] GK process assessment: <private> <-- (<private>, <private>)
2026-11-08 19:34:43.730 I  syspolicyd[189:a48d] [com.apple.syspolicy:default] ticket not available: <private>
2026-11-08 19:34:43.894 I  syspolicyd[189:a5df] [com.apple.syspolicy:default] ticket not available: <private>
2026-11-08 19:34:45.884 Df syspolicyd[189:a5de] [com.apple.syspolicy.exec:default] GK evaluateScanResult: 1, PST: (path: f66b646c22ea04c5), (team: (null)), (id: rastertom12w), (bundle_id: NOT_A_BUNDLE…
2026-11-08 19:34:45.884 I  syspolicyd[189:a5de] [com.apple.syspolicy.exec:default] GK eval - was allowed: 0, show prompt: 1
2026-11-08 19:34:52.765 A  CoreServicesUIAgent[9510:a63c] present code-evaluation prompt
restes tues dans l'invite : 9505 9506 

==== 3-4. binaire installe et travail factice : NON JOUES
(l'installation n'a pas abouti : pas de filtre installe a faire lancer par cupsd)
$ lpstat -v
lpstat: No destinations added.
rc=1
$ ls -la /Library/Printers/pilote-hp-m12w
ls: /Library/Printers/pilote-hp-m12w: No such file or directory
rc=1

==== 5. error_log de cupsd (nouveau depuis le debut de la cellule)
lignes nouvelles : 110
lignes pertinentes (filtre lance, etats, refus, echec) :
D [08/Nov/2026:19:36:06 +0000] cupsdAddEvent: server-stopped Scheduler shutting down normally.
nombre de lignes WARN/ERROR (E ou W en premier champ) : 0

==== 6. journal unifie (syspolicyd, amfid, kernel : ce qui parle de rastertom12w)
$ log show --start '2026-11-08 19:34:40' --info --predicate 'process == "syspolicyd"' | grep -c . ; puis lignes avec rastertom12w
rc=0 ; lignes : 246 ; lignes avec rastertom12w : 4
2026-11-08 19:34:45.883 I  syspolicyd[189:a5de] [com.apple.syspolicy.exec:default] scan finished, waking up any waiters: PST: (path: f66b646c22ea04c5), (team: (null)), (id: rastertom12w), (bundle_id: …
2026-11-08 19:34:45.884 Df syspolicyd[189:a5de] [com.apple.syspolicy.exec:default] GK evaluateScanResult: 1, PST: (path: f66b646c22ea04c5), (team: (null)), (id: rastertom12w), (bundle_id: NOT_A_BUNDLE…
2026-11-08 19:34:46.030 Df syspolicyd[189:a5de] [com.apple.syspolicy.exec:default] Prompt shown (7, 0), waiting for response: PST: (path: f66b646c22ea04c5), (team: (null)), (id: rastertom12w), (bundle…
$ log show --start '2026-11-08 19:34:40' --info --predicate 'process == "amfid"' | grep -c . ; puis lignes avec rastertom12w
rc=0 ; lignes : 1 ; lignes avec rastertom12w : 0
$ log show --start '2026-11-08 19:34:40' --info --predicate 'eventMessage CONTAINS[c] "rastertom12w"' | grep -c . ; puis lignes avec rastertom12w
rc=0 ; lignes : 9 ; lignes avec rastertom12w : 8
2026-11-08 19:34:43.472 Df kernel[0:a613] (AppleMobileFileIntegrity) AMFI: '~/gk/work/pilote-hp-m12w-mesure/build/rastertom12w' has no CMS blob?
2026-11-08 19:34:43.472 Df kernel[0:a613] (AppleMobileFileIntegrity) AMFI: '~/gk/work/pilote-hp-m12w-mesure/build/rastertom12w': Unrecoverable CT signature issue, bailing out.
2026-11-08 19:34:45.883 I  syspolicyd[189:a5de] [com.apple.syspolicy.exec:default] scan finished, waking up any waiters: PST: (path: f66b646c22ea04c5), (team: (null)), (id: rastertom12w), (bundle_id: …
2026-11-08 19:34:45.884 Df syspolicyd[189:a5de] [com.apple.syspolicy.exec:default] GK evaluateScanResult: 1, PST: (path: f66b646c22ea04c5), (team: (null)), (id: rastertom12w), (bundle_id: NOT_A_BUNDLE…
2026-11-08 19:34:46.030 Df syspolicyd[189:a5de] [com.apple.syspolicy.exec:default] Prompt shown (7, 0), waiting for response: PST: (path: f66b646c22ea04c5), (team: (null)), (id: rastertom12w), (bundle…

==== 7. ce que l'interface afficherait (pas d'ecran dans la VM : --no-graphics ; indices indirects seulement)
  189 /usr/libexec/syspolicyd
 9510 CoreServicesUIAgent
2026-11-08 19:34:47.108 A  CoreServicesUIAgent[9510:a639] (libsystem_info.dylib) Retrieve User by ID
2026-11-08 19:34:47.152 Df CoreServicesUIAgent[9510:a639] [com.apple.xpc:connection] [0x10527e120] activating connection: mach=true listener=false peer=false name=com.apple.cfprefsd.daemon
2026-11-08 19:34:47.152 Df CoreServicesUIAgent[9510:a63c] [com.apple.xpc:connection] [0x10527f110] activating connection: mach=true listener=false peer=false name=com.apple.cfprefsd.agent
2026-11-08 19:34:47.347 A  CoreServicesUIAgent[9510:a63c] (CoreFoundation) Loading Preferences From User CFPrefsD
2026-11-08 19:34:47.420 Df CoreServicesUIAgent[9510:a639] [com.apple.xpc:connection] [0x10527fd60] activating connection: mach=true listener=false peer=false name=com.apple.distributed_notifications@Uv3
2026-11-08 19:34:47.479 Df CoreServicesUIAgent[9510:a639] [com.apple.xpc:connection] [0x7903074000] activating connection: mach=true listener=false peer=false name=com.apple.pasteboard.1
2026-11-08 19:34:49.182 Df CoreServicesUIAgent[9510:a639] [com.apple.AppKit:AutomaticTermination] void _NSDisableAutomaticTerminationAndLog(NSString *) No windows open yet
2026-11-08 19:34:49.192 A  CoreServicesUIAgent[9510:a639] (TCC) TCCAccessRequest() IPC
screencapture rc=1 (sans affichage : echec attendu) -> interface : NON OBSERVEE

==== 8. (désinstallation de la copie posée : omise ici)
```

### 8.c03 : signature=none quarantaine=non voie=pkg

```text

==== cellule c03 : signature=none quarantaine=non voie=pkg

==== 0. remise a zero (avant la cellule)
error_log : 1028662 octets avant ; debut = 2026-11-08 19:31:31

==== 1. paquet : copie et quarantaine
$ pkgutil --check-signature p.pkg
Package "p.pkg":
   Status: no signature
rc=1
$ xattr -l p.pkg
rc=0

==== 2. installation : sudo installer -pkg p.pkg -target /
$ /usr/sbin/installer -pkg ./p.pkg -target / -verbose   [borne : 120 s]
installer: Package name is p
installer: Installing at base path /
installer: Finishing the Installation….....
installer: The software was successfully installed......
installer: The install was successful.
rc=0
journal du postinstall :
$ sudo cat /var/tmp/m12w-postinstall.log
postinstall 2026-11-08T19:31:32Z uid=0 SUDO_USER=<utilisateur de la console>
file HP            : (aucune : rien à copier ni à protéger)
périphérique       : socket://127.0.0.1:9100… (imposé par --uri)
dossier du filtre  : /Library/Printers/pilote-hp-m12w
file neuve         : HP_LaserJet_Pro_M12w_natif
version            : 0.0.0-mesure-gatekeeper
lpadmin: Printer drivers are deprecated and will stop working in a future version of CUPS.

OK : file « HP_LaserJet_Pro_M12w_natif » prête.
Essai : lp -d HP_LaserJet_Pro_M12w_natif -o PageSize=A4 <fichier.pdf>      Retrait : sudo /Library/Printers/pilote-hp-m12w/uninstall.sh
install.sh rc=0
rc=0
charge utile posee par installer (le binaire de l'arbre, AVANT que install.sh le copie) :
$ xattr -l /usr/local/pilote-hp-m12w-mesure/build/rastertom12w
rc=0
$ xattr -l /usr/local/pilote-hp-m12w-mesure/packaging/install.sh
rc=0
$ ls -la /usr/local/pilote-hp-m12w-mesure/packaging
total 176
drwxr-xr-x@ 8 root  wheel    256 Nov  8 15:21 .
drwxr-xr-x@ 5 root  wheel    160 Nov  8 15:21 ..
-rwxr-xr-x@ 1 root  wheel  17960 Nov  8 15:21 diagnostic.sh
-rwxr-xr-x  1 root  wheel  13506 Nov  8 15:21 install.sh
-rw-r--r--@ 1 root  wheel  20733 Nov  8 15:21 lib-m12w.sh
-rw-r--r--@ 1 root  wheel  14623 Nov  8 15:21 m12w-natif.ppd
drwxr-xr-x@ 5 root  wheel    160 Nov  8 15:21 systeme
-rwxr-xr-x@ 1 root  wheel   9007 Nov  8 15:21 uninstall.sh
rc=0

==== 3. le binaire INSTALLE
($ lpstat -l -p : bloc de configuration omis)
APRES install.sh :
$ xattr -l /Library/Printers/pilote-hp-m12w/rastertom12w
rc=0
$ xattr -l /Library/Printers/pilote-hp-m12w/uninstall.sh
com.apple.provenance: 
rc=0
$ codesign -dvv /Library/Printers/pilote-hp-m12w/rastertom12w
Executable=/Library/Printers/pilote-hp-m12w/rastertom12w
Identifier=rastertom12w
Format=Mach-O thin (arm64)
CodeDirectory v=20400 size=1093 flags=0x20002(adhoc,linker-signed) hashes=31+0 location=embedded
Signature=adhoc
Info.plist=not bound
TeamIdentifier=not set
Sealed Resources=none
Internal requirements=none
rc=0
$ codesign --verify --strict --verbose=2 /Library/Printers/pilote-hp-m12w/rastertom12w
/Library/Printers/pilote-hp-m12w/rastertom12w: valid on disk
/Library/Printers/pilote-hp-m12w/rastertom12w: satisfies its Designated Requirement
rc=0
$ shasum -a 256 /Library/Printers/pilote-hp-m12w/rastertom12w
397f2af55bed73642dd09ffcadaefc4b89e9bb19f97af72b351003faac3369dd  /Library/Printers/pilote-hp-m12w/rastertom12w
rc=0
$ spctl --assess --type execute -vv /Library/Printers/pilote-hp-m12w/rastertom12w
/Library/Printers/pilote-hp-m12w/rastertom12w: rejected
rc=3
$ lpstat -v
device for HP_LaserJet_Pro_M12w_natif: socket://127.0.0.1:9100
rc=0
$ lpstat -p HP_LaserJet_Pro_M12w_natif
printer HP_LaserJet_Pro_M12w_natif is idle.  enabled since Sun Nov  8 19:31:33 2026
rc=0

==== 4. travail factice : lp vers l'ecouteur 127.0.0.1:9100
$ lp -d HP_LaserJet_Pro_M12w_natif -o PageSize=A4 ~/gk/trois-pages-A4.pdf
request id is HP_LaserJet_Pro_M12w_natif-8 (1 file(s))
rc=0
attente : 6 s ; travaux encore en file : 0
processus vus pendant le travail (utilisateur pid ppid etat commande ; ps -axo, echantillonne a 20 ms) :
_lp               7354  6167 S    (cgpdftoraster)
_lp               7355  6167 S    (rastertom12w)
$ lpstat -W completed -o HP_LaserJet_Pro_M12w_natif
HP_LaserJet_Pro_M12w_natif-8 admin             9216   Sun Nov  8 19:31:42 2026
rc=0
($ lpstat -l -p : bloc de configuration omis)
octets recus par l'ecouteur : 186441
occurrences de '@PJL' : 10 ; de 'JZJZ' (debut du ZjStream, apres '@PJL ENTER LANGUAGE=ZJS') : 1
lignes @PJL lisibles :
@PJL USTATUS JOB=ON
@PJL USTATUS PAGE=ON
@PJL USTATUS DEVICE=ON
@PJL INFO STATUS
@PJL ECHO 1cbb-1abb144f1e8-0
@PJL JOB NAME=trois-pages-A4.pdf
@PJL SET DENSITY = 3
@PJL SET JAMRECOVERY = OFF
@PJL ENTER LANGUAGE=ZJS
@PJL EOJ
journal de l'ecouteur :
ecouteur: pret sur 127.0.0.1:9100
ecouteur: client 127.0.0.1:49159
ecouteur: echo 1cbb-1abb144f1e8-0 repondu
ecouteur: fin de travail repondue
ecouteur: 186441 octets recus, connexion fermee

==== 5. error_log de cupsd (nouveau depuis le debut de la cellule)
lignes nouvelles : 0
lignes pertinentes (filtre lance, etats, refus, echec) :
nombre de lignes WARN/ERROR (E ou W en premier champ) : 0

==== 6. journal unifie (syspolicyd, amfid, kernel : ce qui parle de rastertom12w)
$ log show --start '2026-11-08 19:31:31' --info --predicate 'process == "syspolicyd"' | grep -c . ; puis lignes avec rastertom12w
rc=0 ; lignes : 390 ; lignes avec rastertom12w : 7
2026-11-08 19:31:32.838 I  syspolicyd[189:8dce] [com.apple.syspolicy.exec:default] scan finished, waking up any waiters: PST: (path: f47546b31fe78412), (team: (null)), (id: rastertom12w), (bundle_id: …
2026-11-08 19:31:32.838 Df syspolicyd[189:8dcd] [com.apple.syspolicy.exec:default] GK evaluateScanResult: 2, PST: (path: f47546b31fe78412), (team: (null)), (id: rastertom12w), (bundle_id: NOT_A_BUNDLE…
2026-11-08 19:31:32.839 Df syspolicyd[189:8dcd] [com.apple.syspolicy.exec:default] Found provenance data on target: TA(af4268c19083b8c6, 2), PST: (path: f47546b31fe78412), (team: (null)), (id: rastert…
2026-11-08 19:31:37.450 I  syspolicyd[189:88e1] [com.apple.syspolicy.exec:default] scan finished, waking up any waiters: PST: (path: e3f9377518802ed6), (team: (null)), (id: rastertom12w), (bundle_id: …
2026-11-08 19:31:37.450 Df syspolicyd[189:8dcd] [com.apple.syspolicy.exec:default] GK evaluateScanResult: 2, PST: (path: e3f9377518802ed6), (team: (null)), (id: rastertom12w), (bundle_id: NOT_A_BUNDLE…
$ log show --start '2026-11-08 19:31:31' --info --predicate 'process == "amfid"' | grep -c . ; puis lignes avec rastertom12w
rc=0 ; lignes : 1 ; lignes avec rastertom12w : 0
$ log show --start '2026-11-08 19:31:31' --info --predicate 'eventMessage CONTAINS[c] "rastertom12w"' | grep -c . ; puis lignes avec rastertom12w
rc=0 ; lignes : 25 ; lignes avec rastertom12w : 24
2026-11-08 19:31:32.728 Df kernel[0:8ee1] (AppleMobileFileIntegrity) AMFI: '/usr/local/pilote-hp-m12w-mesure/build/rastertom12w' has no CMS blob?
2026-11-08 19:31:32.728 Df kernel[0:8ee1] (AppleMobileFileIntegrity) AMFI: '/usr/local/pilote-hp-m12w-mesure/build/rastertom12w': Unrecoverable CT signature issue, bailing out.
2026-11-08 19:31:32.838 I  syspolicyd[189:8dce] [com.apple.syspolicy.exec:default] scan finished, waking up any waiters: PST: (path: f47546b31fe78412), (team: (null)), (id: rastertom12w), (bundle_id: …

==== 7. ce que l'interface afficherait (pas d'ecran dans la VM : --no-graphics ; indices indirects seulement)
  189 /usr/libexec/syspolicyd
screencapture rc=1 (sans affichage : echec attendu) -> interface : NON OBSERVEE

==== 8. (désinstallation de la copie posée : omise ici)
```

### 8.c04r : signature=none quarantaine=oui voie=pkg gatekeeper=on quarantaine-sur-binaire-installe=non

```text

==== cellule c04r : signature=none quarantaine=oui voie=pkg gatekeeper=on quarantaine-sur-binaire-installe=non

==== 0. remise a zero (avant la cellule)
$ sudo -n spctl --global-enable
rc=0
$ spctl --status
assessments enabled
rc=0
error_log vide avant la cellule ; debut = 2026-11-08 20:40:36
valeur de quarantaine posee : 0083;<horodatage hex>;Safari;<UUID>

==== 1. paquet : copie et quarantaine
$ pkgutil --check-signature p.pkg
Package "p.pkg":
   Status: no signature
rc=1
$ xattr -l p.pkg
com.apple.quarantine: 0083;6af0de44;Safari;AA5D055E-D50D-415C-8CFA-78D03073444D
rc=0

==== 2. installation : sudo installer -pkg p.pkg -target /
$ /usr/sbin/installer -pkg ./p.pkg -target / -verbose   [borne : 180 s]
installer: Package name is p
installer: Upgrading at base path /
installer: Finishing the Installation….....
installer: The software was successfully installed......
installer: The upgrade was successful.
rc=0
journal du postinstall :
$ sudo cat /var/tmp/m12w-postinstall.log
postinstall 2026-11-08T20:40:37Z uid=0 SUDO_USER=<utilisateur de la console>
file HP            : (aucune : rien à copier ni à protéger)
périphérique       : socket://127.0.0.1:9100… (imposé par --uri)
dossier du filtre  : /Library/Printers/pilote-hp-m12w
file neuve         : HP_LaserJet_Pro_M12w_natif
version            : 0.0.0-mesure-gatekeeper
lpadmin: Printer drivers are deprecated and will stop working in a future version of CUPS.

OK : file « HP_LaserJet_Pro_M12w_natif » prête.
Essai : lp -d HP_LaserJet_Pro_M12w_natif -o PageSize=A4 <fichier.pdf>      Retrait : sudo /Library/Printers/pilote-hp-m12w/uninstall.sh
install.sh rc=0
rc=0
charge utile posee par installer (le binaire de l'arbre, AVANT que install.sh le copie) :
$ xattr -l /usr/local/pilote-hp-m12w-mesure/build/rastertom12w
rc=0
$ xattr -l /usr/local/pilote-hp-m12w-mesure/packaging/install.sh
rc=0
$ ls -la /usr/local/pilote-hp-m12w-mesure/packaging
total 176
drwxr-xr-x@ 8 root  wheel    256 Nov  8 15:21 .
drwxr-xr-x@ 5 root  wheel    160 Nov  8 15:21 ..
-rwxr-xr-x@ 1 root  wheel  17960 Nov  8 15:21 diagnostic.sh
-rwxr-xr-x  1 root  wheel  13506 Nov  8 15:21 install.sh
-rw-r--r--@ 1 root  wheel  20733 Nov  8 15:21 lib-m12w.sh
-rw-r--r--@ 1 root  wheel  14623 Nov  8 15:21 m12w-natif.ppd
drwxr-xr-x@ 5 root  wheel    160 Nov  8 15:21 systeme
-rwxr-xr-x@ 1 root  wheel   9007 Nov  8 15:21 uninstall.sh
rc=0

==== 3. le binaire INSTALLE
($ lpstat -l -p : bloc de configuration omis)
APRES install.sh :
$ xattr -l /Library/Printers/pilote-hp-m12w/rastertom12w
rc=0
$ xattr -l /Library/Printers/pilote-hp-m12w/uninstall.sh
com.apple.provenance: 
rc=0
$ codesign -dvv /Library/Printers/pilote-hp-m12w/rastertom12w
Executable=/Library/Printers/pilote-hp-m12w/rastertom12w
Identifier=rastertom12w
Format=Mach-O thin (arm64)
CodeDirectory v=20400 size=1093 flags=0x20002(adhoc,linker-signed) hashes=31+0 location=embedded
Signature=adhoc
Info.plist=not bound
TeamIdentifier=not set
Sealed Resources=none
Internal requirements=none
rc=0
$ codesign --verify --strict --verbose=2 /Library/Printers/pilote-hp-m12w/rastertom12w
/Library/Printers/pilote-hp-m12w/rastertom12w: valid on disk
/Library/Printers/pilote-hp-m12w/rastertom12w: satisfies its Designated Requirement
rc=0
$ shasum -a 256 /Library/Printers/pilote-hp-m12w/rastertom12w
397f2af55bed73642dd09ffcadaefc4b89e9bb19f97af72b351003faac3369dd  /Library/Printers/pilote-hp-m12w/rastertom12w
rc=0
$ spctl --assess --type execute -vv /Library/Printers/pilote-hp-m12w/rastertom12w
/Library/Printers/pilote-hp-m12w/rastertom12w: rejected
rc=3
$ lpstat -v
device for HP_LaserJet_Pro_M12w_natif: socket://127.0.0.1:9100
rc=0
$ lpstat -p HP_LaserJet_Pro_M12w_natif
printer HP_LaserJet_Pro_M12w_natif is idle.  enabled since Sun Nov  8 20:40:38 2026
rc=0

==== 4. travail factice : lp vers l'ecouteur 127.0.0.1:9100
$ lp -d HP_LaserJet_Pro_M12w_natif -o PageSize=A4 ~/gk/trois-pages-A4.pdf
request id is HP_LaserJet_Pro_M12w_natif-13 (1 file(s))
rc=0
attente : 6 s ; travaux encore en file : 0
processus vus pendant le travail (utilisateur pid ppid etat commande ; ps -axo, echantillonne a 20 ms) :
_lp               1199   905 S    (rastertom12w)
$ lpstat -W completed -o HP_LaserJet_Pro_M12w_natif
HP_LaserJet_Pro_M12w_natif-13 admin             9216   Sun Nov  8 20:40:45 2026
rc=0
($ lpstat -l -p : bloc de configuration omis)
octets recus par l'ecouteur : 186439
occurrences de '@PJL' : 10 ; de 'JZJZ' (debut du ZjStream, apres '@PJL ENTER LANGUAGE=ZJS') : 1
lignes @PJL lisibles :
@PJL USTATUS JOB=ON
@PJL USTATUS PAGE=ON
@PJL USTATUS DEVICE=ON
@PJL INFO STATUS
@PJL ECHO 4af-2a1605d378-0
@PJL JOB NAME=trois-pages-A4.pdf
@PJL SET DENSITY = 3
@PJL SET JAMRECOVERY = OFF
@PJL ENTER LANGUAGE=ZJS
@PJL EOJ
journal de l'ecouteur :
ecouteur: pret sur 127.0.0.1:9100
ecouteur: client 127.0.0.1:49152
ecouteur: echo 4af-2a1605d378-0 repondu
ecouteur: fin de travail repondue
ecouteur: 186439 octets recus, connexion fermee

==== 5. error_log de cupsd (nouveau depuis le debut de la cellule)
lignes nouvelles : 1134
lignes pertinentes (filtre lance, etats, refus, echec) :
D [08/Nov/2026:20:40:40 +0000] [Job 13] /Library/Printers/pilote-hp-m12w/rastertom12w (application/vnd.cups-raster to printer/HP_LaserJet_Pro_M12w_natif, cost 100)
I [08/Nov/2026:20:40:40 +0000] [Job 13] Started filter /usr/libexec/cups/filter/cgpdftoraster (PID 1198)
I [08/Nov/2026:20:40:40 +0000] [Job 13] Started filter /Library/Printers/pilote-hp-m12w/rastertom12w (PID 1199)
I [08/Nov/2026:20:40:40 +0000] [Job 13] Started backend /usr/libexec/cups/backend/socket (PID 1200)
D [08/Nov/2026:20:40:44 +0000] [Job 13] PID 1198 (/usr/libexec/cups/filter/cgpdftoraster) exited with no errors.
D [08/Nov/2026:20:40:45 +0000] [Job 13] PID 1199 (/Library/Printers/pilote-hp-m12w/rastertom12w) exited with no errors.
D [08/Nov/2026:20:40:45 +0000] [Job 13] PID 1200 (/usr/libexec/cups/backend/socket) exited with no errors.
D [08/Nov/2026:20:40:45 +0000] cupsdAddEvent: job-completed (dest=HP_LaserJet_Pro_M12w_natif job=13) Job completed.
I [08/Nov/2026:20:40:45 +0000] [Job 13] Job completed.
nombre de lignes WARN/ERROR (E ou W en premier champ) : 1

==== 6. journal unifie (syspolicyd, amfid, kernel : ce qui parle de rastertom12w)
$ log show --start '2026-11-08 20:40:36' --info --predicate 'process == "syspolicyd"' | grep -c . ; puis lignes avec rastertom12w
rc=0 ; lignes : 895 ; lignes avec rastertom12w : 7
2026-11-08 20:40:38.067 I  syspolicyd[235:1dae] [com.apple.syspolicy.exec:default] scan finished, waking up any waiters: PST: (path: f47546b31fe78412), (team: (null)), (id: rastertom12w), (bundle_id: …
2026-11-08 20:40:38.067 Df syspolicyd[235:1784] [com.apple.syspolicy.exec:default] GK evaluateScanResult: 2, PST: (path: f47546b31fe78412), (team: (null)), (id: rastertom12w), (bundle_id: NOT_A_BUNDLE…
2026-11-08 20:40:38.067 Df syspolicyd[235:1784] [com.apple.syspolicy.exec:default] Found provenance data on target: TA(af4268c19083b8c6, 2), PST: (path: f47546b31fe78412), (team: (null)), (id: rastert…
2026-11-08 20:40:40.880 I  syspolicyd[235:1785] [com.apple.syspolicy.exec:default] scan finished, waking up any waiters: PST: (path: e3f9377518802ed6), (team: (null)), (id: rastertom12w), (bundle_id: …
2026-11-08 20:40:40.880 Df syspolicyd[235:1e99] [com.apple.syspolicy.exec:default] GK evaluateScanResult: 2, PST: (path: e3f9377518802ed6), (team: (null)), (id: rastertom12w), (bundle_id: NOT_A_BUNDLE…
$ log show --start '2026-11-08 20:40:36' --info --predicate 'process == "amfid"' | grep -c . ; puis lignes avec rastertom12w
rc=0 ; lignes : 1 ; lignes avec rastertom12w : 0
$ log show --start '2026-11-08 20:40:36' --info --predicate 'eventMessage CONTAINS[c] "rastertom12w"' | grep -c . ; puis lignes avec rastertom12w
rc=0 ; lignes : 26 ; lignes avec rastertom12w : 25
2026-11-08 20:40:37.923 Df kernel[0:1f45] (AppleMobileFileIntegrity) AMFI: '/usr/local/pilote-hp-m12w-mesure/build/rastertom12w' has no CMS blob?
2026-11-08 20:40:37.923 Df kernel[0:1f45] (AppleMobileFileIntegrity) AMFI: '/usr/local/pilote-hp-m12w-mesure/build/rastertom12w': Unrecoverable CT signature issue, bailing out.
2026-11-08 20:40:38.067 I  syspolicyd[235:1dae] [com.apple.syspolicy.exec:default] scan finished, waking up any waiters: PST: (path: f47546b31fe78412), (team: (null)), (id: rastertom12w), (bundle_id: …

==== 7. ce que l'interface afficherait (pas d'ecran dans la VM : --no-graphics ; indices indirects seulement)
  235 /usr/libexec/syspolicyd
screencapture rc=1 (sans affichage : echec attendu) -> interface : NON OBSERVEE

==== 8. (désinstallation de la copie posée : omise ici)
```

### 8.c05 : signature=adhoc quarantaine=non voie=archive

```text

==== cellule c05 : signature=adhoc quarantaine=non voie=archive

==== 0. remise a zero (avant la cellule)
error_log : 124891 octets avant ; debut = 2026-11-08 19:31:53

==== 1. archive : copie, quarantaine, extraction
$ xattr -l a.tar.gz
rc=0
$ tar xzf a.tar.gz
rc=0
(tar en ligne de commande a-t-il propage la quarantaine ? binaire extrait :)
$ xattr -l pilote-hp-m12w-mesure/build/rastertom12w
rc=0
AVANT install.sh :
$ xattr -l pilote-hp-m12w-mesure/build/rastertom12w
rc=0
$ xattr -l pilote-hp-m12w-mesure/packaging/install.sh
rc=0

==== 2. installation : sudo packaging/install.sh --uri socket://127.0.0.1:9100
$ packaging/install.sh --uri socket://127.0.0.1:9100   [borne : 90 s]
file HP            : (aucune : rien à copier ni à protéger)
périphérique       : socket://127.0.0.1:9100… (imposé par --uri)
dossier du filtre  : /Library/Printers/pilote-hp-m12w
file neuve         : HP_LaserJet_Pro_M12w_natif
version            : 0.0.0-mesure-gatekeeper
lpadmin: Printer drivers are deprecated and will stop working in a future version of CUPS.

OK : file « HP_LaserJet_Pro_M12w_natif » prête.
Essai : lp -d HP_LaserJet_Pro_M12w_natif -o PageSize=A4 <fichier.pdf>      Retrait : sudo /Library/Printers/pilote-hp-m12w/uninstall.sh
rc=0

==== 3. le binaire INSTALLE
($ lpstat -l -p : bloc de configuration omis)
APRES install.sh :
$ xattr -l /Library/Printers/pilote-hp-m12w/rastertom12w
rc=0
$ xattr -l /Library/Printers/pilote-hp-m12w/uninstall.sh
rc=0
$ codesign -dvv /Library/Printers/pilote-hp-m12w/rastertom12w
Executable=/Library/Printers/pilote-hp-m12w/rastertom12w
Identifier=rastertom12w
Format=Mach-O thin (arm64)
CodeDirectory v=20400 size=421 flags=0x2(adhoc) hashes=8+2 location=embedded
Signature=adhoc
Info.plist=not bound
TeamIdentifier=not set
Sealed Resources=none
Internal requirements count=0 size=12
Total signatures=1
Chosen signature=1
rc=0
$ codesign --verify --strict --verbose=2 /Library/Printers/pilote-hp-m12w/rastertom12w
/Library/Printers/pilote-hp-m12w/rastertom12w: valid on disk
/Library/Printers/pilote-hp-m12w/rastertom12w: satisfies its Designated Requirement
rc=0
$ shasum -a 256 /Library/Printers/pilote-hp-m12w/rastertom12w
b352e3eb7ef77c73b33da6b8e6b559798c1a91af465adad1208eeb1917d19011  /Library/Printers/pilote-hp-m12w/rastertom12w
rc=0
$ spctl --assess --type execute -vv /Library/Printers/pilote-hp-m12w/rastertom12w
/Library/Printers/pilote-hp-m12w/rastertom12w: rejected
rc=3
$ lpstat -v
device for HP_LaserJet_Pro_M12w_natif: socket://127.0.0.1:9100
rc=0
$ lpstat -p HP_LaserJet_Pro_M12w_natif
printer HP_LaserJet_Pro_M12w_natif is idle.  enabled since Sun Nov  8 19:31:54 2026
rc=0

==== 4. travail factice : lp vers l'ecouteur 127.0.0.1:9100
$ lp -d HP_LaserJet_Pro_M12w_natif -o PageSize=A4 ~/gk/trois-pages-A4.pdf
request id is HP_LaserJet_Pro_M12w_natif-9 (1 file(s))
rc=0
attente : 6 s ; travaux encore en file : 0
processus vus pendant le travail (utilisateur pid ppid etat commande ; ps -axo, echantillonne a 20 ms) :
_lp               7826  6167 R    (rastertom12w)
$ lpstat -W completed -o HP_LaserJet_Pro_M12w_natif
HP_LaserJet_Pro_M12w_natif-9 admin             9216   Sun Nov  8 19:32:02 2026
rc=0
($ lpstat -l -p : bloc de configuration omis)
octets recus par l'ecouteur : 186441
occurrences de '@PJL' : 10 ; de 'JZJZ' (debut du ZjStream, apres '@PJL ENTER LANGUAGE=ZJS') : 1
lignes @PJL lisibles :
@PJL USTATUS JOB=ON
@PJL USTATUS PAGE=ON
@PJL USTATUS DEVICE=ON
@PJL INFO STATUS
@PJL ECHO 1e92-1b03450afd8-0
@PJL JOB NAME=trois-pages-A4.pdf
@PJL SET DENSITY = 3
@PJL SET JAMRECOVERY = OFF
@PJL ENTER LANGUAGE=ZJS
@PJL EOJ
journal de l'ecouteur :
ecouteur: pret sur 127.0.0.1:9100
ecouteur: client 127.0.0.1:49160
ecouteur: echo 1e92-1b03450afd8-0 repondu
ecouteur: fin de travail repondue
ecouteur: 186441 octets recus, connexion fermee

==== 5. error_log de cupsd (nouveau depuis le debut de la cellule)
lignes nouvelles : 1174
lignes pertinentes (filtre lance, etats, refus, echec) :
D [08/Nov/2026:19:31:56 +0000] [Job 9] /Library/Printers/pilote-hp-m12w/rastertom12w (application/vnd.cups-raster to printer/HP_LaserJet_Pro_M12w_natif, cost 100)
I [08/Nov/2026:19:31:56 +0000] [Job 9] Started filter /usr/libexec/cups/filter/cgpdftoraster (PID 7825)
I [08/Nov/2026:19:31:56 +0000] [Job 9] Started filter /Library/Printers/pilote-hp-m12w/rastertom12w (PID 7826)
I [08/Nov/2026:19:31:56 +0000] [Job 9] Started backend /usr/libexec/cups/backend/socket (PID 7827)
D [08/Nov/2026:19:32:01 +0000] [Job 9] PID 7825 (/usr/libexec/cups/filter/cgpdftoraster) exited with no errors.
D [08/Nov/2026:19:32:02 +0000] [Job 9] PID 7826 (/Library/Printers/pilote-hp-m12w/rastertom12w) exited with no errors.
D [08/Nov/2026:19:32:02 +0000] [Job 9] PID 7827 (/usr/libexec/cups/backend/socket) exited with no errors.
D [08/Nov/2026:19:32:02 +0000] cupsdAddEvent: job-completed (dest=HP_LaserJet_Pro_M12w_natif job=9) Job completed.
I [08/Nov/2026:19:32:02 +0000] [Job 9] Job completed.
nombre de lignes WARN/ERROR (E ou W en premier champ) : 1

==== 6. journal unifie (syspolicyd, amfid, kernel : ce qui parle de rastertom12w)
$ log show --start '2026-11-08 19:31:53' --info --predicate 'process == "syspolicyd"' | grep -c . ; puis lignes avec rastertom12w
rc=0 ; lignes : 248 ; lignes avec rastertom12w : 6
2026-11-08 19:31:54.197 I  syspolicyd[189:8fe7] [com.apple.syspolicy.exec:default] scan finished, waking up any waiters: PST: (path: f66b646c22ea04c5), (team: (null)), (id: rastertom12w), (bundle_id: …
2026-11-08 19:31:54.197 Df syspolicyd[189:920a] [com.apple.syspolicy.exec:default] GK evaluateScanResult: 2, PST: (path: f66b646c22ea04c5), (team: (null)), (id: rastertom12w), (bundle_id: NOT_A_BUNDLE…
2026-11-08 19:31:56.829 I  syspolicyd[189:92fe] [com.apple.syspolicy.exec:default] scan finished, waking up any waiters: PST: (path: e3f9377518802ed6), (team: (null)), (id: rastertom12w), (bundle_id: …
2026-11-08 19:31:56.830 Df syspolicyd[189:8fe7] [com.apple.syspolicy.exec:default] GK evaluateScanResult: 2, PST: (path: e3f9377518802ed6), (team: (null)), (id: rastertom12w), (bundle_id: NOT_A_BUNDLE…
$ log show --start '2026-11-08 19:31:53' --info --predicate 'process == "amfid"' | grep -c . ; puis lignes avec rastertom12w
rc=0 ; lignes : 13 ; lignes avec rastertom12w : 4
2026-11-08 19:31:54.042 I  amfid[103:8550] Entering OSX path for ~/gk/work/pilote-hp-m12w-mesure/build/rastertom12w
2026-11-08 19:31:54.049 Df amfid[103:8550] ~/gk/work/pilote-hp-m12w-mesure/build/rastertom12w not valid: Error Domain=AppleMobileFileIntegrityError Code=-423 "The file is adhoc signed or signed by an …
2026-11-08 19:31:56.767 I  amfid[103:8550] Entering OSX path for /Library/Printers/pilote-hp-m12w/rastertom12w
2026-11-08 19:31:56.771 Df amfid[103:8550] /Library/Printers/pilote-hp-m12w/rastertom12w not valid: Error Domain=AppleMobileFileIntegrityError Code=-423 "The file is adhoc signed or signed by an unkno…
$ log show --start '2026-11-08 19:31:53' --info --predicate 'eventMessage CONTAINS[c] "rastertom12w"' | grep -c . ; puis lignes avec rastertom12w
rc=0 ; lignes : 26 ; lignes avec rastertom12w : 25

==== 7. ce que l'interface afficherait (pas d'ecran dans la VM : --no-graphics ; indices indirects seulement)
  189 /usr/libexec/syspolicyd
screencapture rc=1 (sans affichage : echec attendu) -> interface : NON OBSERVEE

==== 8. (désinstallation de la copie posée : omise ici)
```

### 8.c06 : signature=adhoc quarantaine=oui voie=archive

```text

==== cellule c06 : signature=adhoc quarantaine=oui voie=archive

==== 0. remise a zero (avant la cellule)
error_log : 853811 octets avant ; debut = 2026-11-08 19:42:32
valeur de quarantaine posee : 0083;<horodatage hex>;Safari;<UUID>

==== 1. archive : copie, quarantaine, extraction
$ xattr -l a.tar.gz
com.apple.quarantine: 0083;6af0d0a8;Safari;F929FEE6-9D8A-4D41-9FD9-84479EF32414
rc=0
$ tar xzf a.tar.gz
rc=0
(tar en ligne de commande a-t-il propage la quarantaine ? binaire extrait :)
$ xattr -l pilote-hp-m12w-mesure/build/rastertom12w
com.apple.quarantine: 0083;6af0d0a8;Safari;F929FEE6-9D8A-4D41-9FD9-84479EF32414
rc=0
(simulation d'Archive Utility : quarantaine posee sur tout l'arbre extrait)
AVANT install.sh :
$ xattr -l pilote-hp-m12w-mesure/build/rastertom12w
com.apple.quarantine: 0083;6af0d0a8;Safari;F929FEE6-9D8A-4D41-9FD9-84479EF32414
rc=0
$ xattr -l pilote-hp-m12w-mesure/packaging/install.sh
com.apple.quarantine: 0083;6af0d0a8;Safari;F929FEE6-9D8A-4D41-9FD9-84479EF32414
rc=0

==== 2. installation : sudo packaging/install.sh --uri socket://127.0.0.1:9100
$ packaging/install.sh --uri socket://127.0.0.1:9100   [borne : 90 s]
rc=142

==== 2b. BLOCAGE : l'installation n'a pas fini apres le delai
processus encore vivants (utilisateur pid ppid etat duree commande) :
~/gk/gk-cell.sh: line 21: 10055 Alarm clock: 14         sudo -n perl -e 'alarm shift; exec @ARGV' "$secs" "$@" 2>&1
root             10074     1 S    01:34 /bin/bash packaging/install.sh --uri socket://127.0.0.1:9100
root             10075 10074 S    01:34 ~/gk/work/pilote-hp-m12w-mesure/build/rastertom12w
journal : invite et verdict de Gatekeeper (CoreServicesUIAgent, syspolicyd) :
2026-11-08 19:42:36.521 I  syspolicyd[189:b2b7] [com.apple.syspolicy.exec:default] GK process assessment: <private> <-- (<private>, <private>)
2026-11-08 19:42:36.926 I  syspolicyd[189:b2b7] [com.apple.syspolicy.exec:default] Unsigned code in: PST: (path: aa979f4ffaf267a1), (team: (null)), (id: (null)), (bundle_id: (null))
2026-11-08 19:42:36.928 I  syspolicyd[189:b2b7] [com.apple.syspolicy.exec:default] Checking legacy notarization
2026-11-08 19:42:37.204 I  syspolicyd[189:b43a] [com.apple.syspolicy:default] ticket not available: <private>
2026-11-08 19:42:37.774 Df syspolicyd[189:b2b7] [com.apple.syspolicy.exec:default] GK evaluateScanResult: 2, PST: (path: aa979f4ffaf267a1), (team: (null)), (id: (null)), (bundle_id: NOT_A_BUNDLE), 1, …
2026-11-08 19:42:37.774 I  kernel[0:b42c] (AppleSystemPolicy) evaluation result: 97, script, allowed, cache,  1794166957, 7, 7, a8ab2a0c93837b0f, 0, ~/gk/work/pilote-hp-m12w-mesure/packaging/install.sh
2026-11-08 19:42:37.835 I  syspolicyd[189:b2bd] [com.apple.syspolicy.exec:default] GK eval - was allowed: 0, show prompt: 1
2026-11-08 19:42:39.586 I  syspolicyd[189:b2bd] [com.apple.syspolicy.exec:default] GK process assessment: <private> <-- (<private>, <private>)
2026-11-08 19:42:39.923 I  syspolicyd[189:b43a] [com.apple.syspolicy:default] ticket not available: <private>
2026-11-08 19:42:40.166 I  syspolicyd[189:b48a] [com.apple.syspolicy:default] ticket not available: <private>
2026-11-08 19:42:41.238 Df syspolicyd[189:b2bd] [com.apple.syspolicy.exec:default] GK evaluateScanResult: 1, PST: (path: f66b646c22ea04c5), (team: (null)), (id: rastertom12w), (bundle_id: NOT_A_BUNDLE…
2026-11-08 19:42:41.238 I  syspolicyd[189:b2bd] [com.apple.syspolicy.exec:default] GK eval - was allowed: 0, show prompt: 1
2026-11-08 19:42:43.437 A  CoreServicesUIAgent[10078:b4a8] present code-evaluation prompt
restes tues dans l'invite : 10074 10075 

==== 3-4. binaire installe et travail factice : NON JOUES
(l'installation n'a pas abouti : pas de filtre installe a faire lancer par cupsd)
$ lpstat -v
lpstat: No destinations added.
rc=1
$ ls -la /Library/Printers/pilote-hp-m12w
ls: /Library/Printers/pilote-hp-m12w: No such file or directory
rc=1

==== 5. error_log de cupsd (nouveau depuis le debut de la cellule)
lignes nouvelles : 150
lignes pertinentes (filtre lance, etats, refus, echec) :
D [08/Nov/2026:19:43:52 +0000] cupsdAddEvent: server-stopped Scheduler shutting down normally.
nombre de lignes WARN/ERROR (E ou W en premier champ) : 0

==== 6. journal unifie (syspolicyd, amfid, kernel : ce qui parle de rastertom12w)
$ log show --start '2026-11-08 19:42:32' --info --predicate 'process == "syspolicyd"' | grep -c . ; puis lignes avec rastertom12w
rc=0 ; lignes : 247 ; lignes avec rastertom12w : 4
2026-11-08 19:42:41.238 I  syspolicyd[189:b2bd] [com.apple.syspolicy.exec:default] scan finished, waking up any waiters: PST: (path: f66b646c22ea04c5), (team: (null)), (id: rastertom12w), (bundle_id: …
2026-11-08 19:42:41.238 Df syspolicyd[189:b2bd] [com.apple.syspolicy.exec:default] GK evaluateScanResult: 1, PST: (path: f66b646c22ea04c5), (team: (null)), (id: rastertom12w), (bundle_id: NOT_A_BUNDLE…
2026-11-08 19:42:41.241 Df syspolicyd[189:b2bd] [com.apple.syspolicy.exec:default] Prompt shown (7, 0), waiting for response: PST: (path: f66b646c22ea04c5), (team: (null)), (id: rastertom12w), (bundle…
$ log show --start '2026-11-08 19:42:32' --info --predicate 'process == "amfid"' | grep -c . ; puis lignes avec rastertom12w
rc=0 ; lignes : 7 ; lignes avec rastertom12w : 2
2026-11-08 19:42:39.571 I  amfid[103:acc6] Entering OSX path for ~/gk/work/pilote-hp-m12w-mesure/build/rastertom12w
2026-11-08 19:42:39.584 Df amfid[103:acc6] ~/gk/work/pilote-hp-m12w-mesure/build/rastertom12w not valid: Error Domain=AppleMobileFileIntegrityError Code=-423 "The file is adhoc signed or signed by an …
$ log show --start '2026-11-08 19:42:32' --info --predicate 'eventMessage CONTAINS[c] "rastertom12w"' | grep -c . ; puis lignes avec rastertom12w
rc=0 ; lignes : 10 ; lignes avec rastertom12w : 9
2026-11-08 19:42:39.257 Df kernel[0:b473] (AppleMobileFileIntegrity) AMFI: '~/gk/work/pilote-hp-m12w-mesure/build/rastertom12w' is adhoc signed.
2026-11-08 19:42:39.571 I  amfid[103:acc6] Entering OSX path for ~/gk/work/pilote-hp-m12w-mesure/build/rastertom12w
2026-11-08 19:42:39.584 Df amfid[103:acc6] ~/gk/work/pilote-hp-m12w-mesure/build/rastertom12w not valid: Error Domain=AppleMobileFileIntegrityError Code=-423 "The file is adhoc signed or signed by an …

==== 7. ce que l'interface afficherait (pas d'ecran dans la VM : --no-graphics ; indices indirects seulement)
  189 /usr/libexec/syspolicyd
10078 CoreServicesUIAgent
2026-11-08 19:42:41.667 A  CoreServicesUIAgent[10078:b4a2] (libsystem_info.dylib) Retrieve User by ID
2026-11-08 19:42:41.778 Df CoreServicesUIAgent[10078:b4a2] [com.apple.xpc:connection] [0x102e3a120] activating connection: mach=true listener=false peer=false name=com.apple.cfprefsd.daemon
2026-11-08 19:42:41.778 Df CoreServicesUIAgent[10078:b4a7] [com.apple.xpc:connection] [0x102e3b110] activating connection: mach=true listener=false peer=false name=com.apple.cfprefsd.agent
2026-11-08 19:42:41.807 Df CoreServicesUIAgent[10078:b4a2] [com.apple.xpc:connection] [0x102e3c290] activating connection: mach=true listener=false peer=false name=com.apple.distributed_notifications@…
2026-11-08 19:42:41.810 Df CoreServicesUIAgent[10078:b4a2] [com.apple.xpc:connection] [0x77bf074000] activating connection: mach=true listener=false peer=false name=com.apple.pasteboard.1
2026-11-08 19:42:41.905 A  CoreServicesUIAgent[10078:b4a8] (CoreFoundation) Loading Preferences From User CFPrefsD
2026-11-08 19:42:41.925 Df CoreServicesUIAgent[10078:b4a2] [com.apple.AppKit:AutomaticTermination] void _NSDisableAutomaticTerminationAndLog(NSString *) No windows open yet
2026-11-08 19:42:41.929 A  CoreServicesUIAgent[10078:b4a2] (TCC) TCCAccessRequest() IPC
screencapture rc=1 (sans affichage : echec attendu) -> interface : NON OBSERVEE

==== 8. (désinstallation de la copie posée : omise ici)
```

### 8.c07 : signature=adhoc quarantaine=non voie=pkg

```text

==== cellule c07 : signature=adhoc quarantaine=non voie=pkg

==== 0. remise a zero (avant la cellule)
error_log : 266113 octets avant ; debut = 2026-11-08 19:32:16

==== 1. paquet : copie et quarantaine
$ pkgutil --check-signature p.pkg
Package "p.pkg":
   Status: no signature
rc=1
$ xattr -l p.pkg
rc=0

==== 2. installation : sudo installer -pkg p.pkg -target /
$ /usr/sbin/installer -pkg ./p.pkg -target / -verbose   [borne : 120 s]
installer: Package name is p
installer: Upgrading at base path /
installer: Finishing the Installation….....
installer: The software was successfully installed......
installer: The upgrade was successful.
rc=0
journal du postinstall :
$ sudo cat /var/tmp/m12w-postinstall.log
postinstall 2026-11-08T19:32:21Z uid=0 SUDO_USER=<utilisateur de la console>
file HP            : (aucune : rien à copier ni à protéger)
périphérique       : socket://127.0.0.1:9100… (imposé par --uri)
dossier du filtre  : /Library/Printers/pilote-hp-m12w
file neuve         : HP_LaserJet_Pro_M12w_natif
version            : 0.0.0-mesure-gatekeeper
lpadmin: Printer drivers are deprecated and will stop working in a future version of CUPS.

OK : file « HP_LaserJet_Pro_M12w_natif » prête.
Essai : lp -d HP_LaserJet_Pro_M12w_natif -o PageSize=A4 <fichier.pdf>      Retrait : sudo /Library/Printers/pilote-hp-m12w/uninstall.sh
install.sh rc=0
rc=0
charge utile posee par installer (le binaire de l'arbre, AVANT que install.sh le copie) :
$ xattr -l /usr/local/pilote-hp-m12w-mesure/build/rastertom12w
rc=0
$ xattr -l /usr/local/pilote-hp-m12w-mesure/packaging/install.sh
rc=0
$ ls -la /usr/local/pilote-hp-m12w-mesure/packaging
total 176
drwxr-xr-x@ 8 root  wheel    256 Nov  8 15:21 .
drwxr-xr-x@ 5 root  wheel    160 Nov  8 15:21 ..
-rwxr-xr-x@ 1 root  wheel  17960 Nov  8 15:21 diagnostic.sh
-rwxr-xr-x  1 root  wheel  13506 Nov  8 15:21 install.sh
-rw-r--r--@ 1 root  wheel  20733 Nov  8 15:21 lib-m12w.sh
-rw-r--r--@ 1 root  wheel  14623 Nov  8 15:21 m12w-natif.ppd
drwxr-xr-x@ 5 root  wheel    160 Nov  8 15:21 systeme
-rwxr-xr-x@ 1 root  wheel   9007 Nov  8 15:21 uninstall.sh
rc=0

==== 3. le binaire INSTALLE
($ lpstat -l -p : bloc de configuration omis)
APRES install.sh :
$ xattr -l /Library/Printers/pilote-hp-m12w/rastertom12w
rc=0
$ xattr -l /Library/Printers/pilote-hp-m12w/uninstall.sh
com.apple.provenance: 
rc=0
$ codesign -dvv /Library/Printers/pilote-hp-m12w/rastertom12w
Executable=/Library/Printers/pilote-hp-m12w/rastertom12w
Identifier=rastertom12w
Format=Mach-O thin (arm64)
CodeDirectory v=20400 size=421 flags=0x2(adhoc) hashes=8+2 location=embedded
Signature=adhoc
Info.plist=not bound
TeamIdentifier=not set
Sealed Resources=none
Internal requirements count=0 size=12
Total signatures=1
Chosen signature=1
rc=0
$ codesign --verify --strict --verbose=2 /Library/Printers/pilote-hp-m12w/rastertom12w
/Library/Printers/pilote-hp-m12w/rastertom12w: valid on disk
/Library/Printers/pilote-hp-m12w/rastertom12w: satisfies its Designated Requirement
rc=0
$ shasum -a 256 /Library/Printers/pilote-hp-m12w/rastertom12w
b352e3eb7ef77c73b33da6b8e6b559798c1a91af465adad1208eeb1917d19011  /Library/Printers/pilote-hp-m12w/rastertom12w
rc=0
$ spctl --assess --type execute -vv /Library/Printers/pilote-hp-m12w/rastertom12w
/Library/Printers/pilote-hp-m12w/rastertom12w: rejected
rc=3
$ lpstat -v
device for HP_LaserJet_Pro_M12w_natif: socket://127.0.0.1:9100
rc=0
$ lpstat -p HP_LaserJet_Pro_M12w_natif
printer HP_LaserJet_Pro_M12w_natif is idle.  enabled since Sun Nov  8 19:32:23 2026
rc=0

==== 4. travail factice : lp vers l'ecouteur 127.0.0.1:9100
$ lp -d HP_LaserJet_Pro_M12w_natif -o PageSize=A4 ~/gk/trois-pages-A4.pdf
request id is HP_LaserJet_Pro_M12w_natif-10 (1 file(s))
rc=0
attente : 6 s ; travaux encore en file : 0
processus vus pendant le travail (utilisateur pid ppid etat commande ; ps -axo, echantillonne a 20 ms) :
_lp               8320  6167 S    (rastertom12w)
$ lpstat -W completed -o HP_LaserJet_Pro_M12w_natif
HP_LaserJet_Pro_M12w_natif-10 admin             9216   Sun Nov  8 19:32:32 2026
rc=0
($ lpstat -l -p : bloc de configuration omis)
octets recus par l'ecouteur : 186441
occurrences de '@PJL' : 10 ; de 'JZJZ' (debut du ZjStream, apres '@PJL ENTER LANGUAGE=ZJS') : 1
lignes @PJL lisibles :
@PJL USTATUS JOB=ON
@PJL USTATUS PAGE=ON
@PJL USTATUS DEVICE=ON
@PJL INFO STATUS
@PJL ECHO 2080-1b756448108-0
@PJL JOB NAME=trois-pages-A4.pdf
@PJL SET DENSITY = 3
@PJL SET JAMRECOVERY = OFF
@PJL ENTER LANGUAGE=ZJS
@PJL EOJ
journal de l'ecouteur :
ecouteur: pret sur 127.0.0.1:9100
ecouteur: client 127.0.0.1:49161
ecouteur: echo 2080-1b756448108-0 repondu
ecouteur: fin de travail repondue
ecouteur: 186441 octets recus, connexion fermee

==== 5. error_log de cupsd (nouveau depuis le debut de la cellule)
lignes nouvelles : 1373
lignes pertinentes (filtre lance, etats, refus, echec) :
D [08/Nov/2026:19:32:26 +0000] [Job 10] /Library/Printers/pilote-hp-m12w/rastertom12w (application/vnd.cups-raster to printer/HP_LaserJet_Pro_M12w_natif, cost 100)
I [08/Nov/2026:19:32:26 +0000] [Job 10] Started filter /usr/libexec/cups/filter/cgpdftoraster (PID 8319)
I [08/Nov/2026:19:32:26 +0000] [Job 10] Started filter /Library/Printers/pilote-hp-m12w/rastertom12w (PID 8320)
I [08/Nov/2026:19:32:26 +0000] [Job 10] Started backend /usr/libexec/cups/backend/socket (PID 8321)
D [08/Nov/2026:19:32:32 +0000] [Job 10] PID 8319 (/usr/libexec/cups/filter/cgpdftoraster) exited with no errors.
D [08/Nov/2026:19:32:32 +0000] [Job 10] PID 8320 (/Library/Printers/pilote-hp-m12w/rastertom12w) exited with no errors.
D [08/Nov/2026:19:32:32 +0000] [Job 10] PID 8321 (/usr/libexec/cups/backend/socket) exited with no errors.
D [08/Nov/2026:19:32:32 +0000] cupsdAddEvent: job-completed (dest=HP_LaserJet_Pro_M12w_natif job=10) Job completed.
I [08/Nov/2026:19:32:32 +0000] [Job 10] Job completed.
nombre de lignes WARN/ERROR (E ou W en premier champ) : 1

==== 6. journal unifie (syspolicyd, amfid, kernel : ce qui parle de rastertom12w)
$ log show --start '2026-11-08 19:32:16' --info --predicate 'process == "syspolicyd"' | grep -c . ; puis lignes avec rastertom12w
rc=0 ; lignes : 384 ; lignes avec rastertom12w : 7
2026-11-08 19:32:21.620 I  syspolicyd[189:9649] [com.apple.syspolicy.exec:default] scan finished, waking up any waiters: PST: (path: f47546b31fe78412), (team: (null)), (id: rastertom12w), (bundle_id: …
2026-11-08 19:32:21.621 Df syspolicyd[189:9649] [com.apple.syspolicy.exec:default] GK evaluateScanResult: 2, PST: (path: f47546b31fe78412), (team: (null)), (id: rastertom12w), (bundle_id: NOT_A_BUNDLE…
2026-11-08 19:32:21.623 Df syspolicyd[189:9649] [com.apple.syspolicy.exec:default] Found provenance data on target: TA(af4268c19083b8c6, 2), PST: (path: f47546b31fe78412), (team: (null)), (id: rastert…
2026-11-08 19:32:26.985 I  syspolicyd[189:92fe] [com.apple.syspolicy.exec:default] scan finished, waking up any waiters: PST: (path: e3f9377518802ed6), (team: (null)), (id: rastertom12w), (bundle_id: …
2026-11-08 19:32:26.985 Df syspolicyd[189:9649] [com.apple.syspolicy.exec:default] GK evaluateScanResult: 2, PST: (path: e3f9377518802ed6), (team: (null)), (id: rastertom12w), (bundle_id: NOT_A_BUNDLE…
$ log show --start '2026-11-08 19:32:16' --info --predicate 'process == "amfid"' | grep -c . ; puis lignes avec rastertom12w
rc=0 ; lignes : 13 ; lignes avec rastertom12w : 4
2026-11-08 19:32:21.477 I  amfid[103:92fd] Entering OSX path for /usr/local/pilote-hp-m12w-mesure/build/rastertom12w
2026-11-08 19:32:21.493 Df amfid[103:92fd] /usr/local/pilote-hp-m12w-mesure/build/rastertom12w not valid: Error Domain=AppleMobileFileIntegrityError Code=-423 "The file is adhoc signed or signed by an…
2026-11-08 19:32:26.422 I  amfid[103:9783] Entering OSX path for /Library/Printers/pilote-hp-m12w/rastertom12w
$ log show --start '2026-11-08 19:32:16' --info --predicate 'eventMessage CONTAINS[c] "rastertom12w"' | grep -c . ; puis lignes avec rastertom12w
rc=0 ; lignes : 27 ; lignes avec rastertom12w : 26

==== 7. ce que l'interface afficherait (pas d'ecran dans la VM : --no-graphics ; indices indirects seulement)
  189 /usr/libexec/syspolicyd
screencapture rc=1 (sans affichage : echec attendu) -> interface : NON OBSERVEE

==== 8. (désinstallation de la copie posée : omise ici)
```

### 8.c08r : signature=adhoc quarantaine=oui voie=pkg gatekeeper=on quarantaine-sur-binaire-installe=non

```text

==== cellule c08r : signature=adhoc quarantaine=oui voie=pkg gatekeeper=on quarantaine-sur-binaire-installe=non

==== 0. remise a zero (avant la cellule)
$ sudo -n spctl --global-enable
rc=0
$ spctl --status
assessments enabled
rc=0
error_log vide avant la cellule ; debut = 2026-11-08 20:40:54
valeur de quarantaine posee : 0083;<horodatage hex>;Safari;<UUID>

==== 1. paquet : copie et quarantaine
$ pkgutil --check-signature p.pkg
Package "p.pkg":
   Status: no signature
rc=1
$ xattr -l p.pkg
com.apple.quarantine: 0083;6af0de56;Safari;4008A94D-ED85-4ECB-A4DA-D0DFDACDD8BD
rc=0

==== 2. installation : sudo installer -pkg p.pkg -target /
$ /usr/sbin/installer -pkg ./p.pkg -target / -verbose   [borne : 180 s]
installer: Package name is p
installer: Upgrading at base path /
installer: Finishing the Installation….....
installer: The software was successfully installed......
installer: The upgrade was successful.
rc=0
journal du postinstall :
$ sudo cat /var/tmp/m12w-postinstall.log
postinstall 2026-11-08T20:40:55Z uid=0 SUDO_USER=<utilisateur de la console>
file HP            : (aucune : rien à copier ni à protéger)
périphérique       : socket://127.0.0.1:9100… (imposé par --uri)
dossier du filtre  : /Library/Printers/pilote-hp-m12w
file neuve         : HP_LaserJet_Pro_M12w_natif
version            : 0.0.0-mesure-gatekeeper
lpadmin: Printer drivers are deprecated and will stop working in a future version of CUPS.

OK : file « HP_LaserJet_Pro_M12w_natif » prête.
Essai : lp -d HP_LaserJet_Pro_M12w_natif -o PageSize=A4 <fichier.pdf>      Retrait : sudo /Library/Printers/pilote-hp-m12w/uninstall.sh
install.sh rc=0
rc=0
charge utile posee par installer (le binaire de l'arbre, AVANT que install.sh le copie) :
$ xattr -l /usr/local/pilote-hp-m12w-mesure/build/rastertom12w
rc=0
$ xattr -l /usr/local/pilote-hp-m12w-mesure/packaging/install.sh
rc=0
$ ls -la /usr/local/pilote-hp-m12w-mesure/packaging
total 176
drwxr-xr-x@ 8 root  wheel    256 Nov  8 15:21 .
drwxr-xr-x@ 5 root  wheel    160 Nov  8 15:21 ..
-rwxr-xr-x@ 1 root  wheel  17960 Nov  8 15:21 diagnostic.sh
-rwxr-xr-x  1 root  wheel  13506 Nov  8 15:21 install.sh
-rw-r--r--@ 1 root  wheel  20733 Nov  8 15:21 lib-m12w.sh
-rw-r--r--@ 1 root  wheel  14623 Nov  8 15:21 m12w-natif.ppd
drwxr-xr-x@ 5 root  wheel    160 Nov  8 15:21 systeme
-rwxr-xr-x@ 1 root  wheel   9007 Nov  8 15:21 uninstall.sh
rc=0

==== 3. le binaire INSTALLE
($ lpstat -l -p : bloc de configuration omis)
APRES install.sh :
$ xattr -l /Library/Printers/pilote-hp-m12w/rastertom12w
rc=0
$ xattr -l /Library/Printers/pilote-hp-m12w/uninstall.sh
com.apple.provenance: 
rc=0
$ codesign -dvv /Library/Printers/pilote-hp-m12w/rastertom12w
Executable=/Library/Printers/pilote-hp-m12w/rastertom12w
Identifier=rastertom12w
Format=Mach-O thin (arm64)
CodeDirectory v=20400 size=421 flags=0x2(adhoc) hashes=8+2 location=embedded
Signature=adhoc
Info.plist=not bound
TeamIdentifier=not set
Sealed Resources=none
Internal requirements count=0 size=12
Total signatures=1
Chosen signature=1
rc=0
$ codesign --verify --strict --verbose=2 /Library/Printers/pilote-hp-m12w/rastertom12w
/Library/Printers/pilote-hp-m12w/rastertom12w: valid on disk
/Library/Printers/pilote-hp-m12w/rastertom12w: satisfies its Designated Requirement
rc=0
$ shasum -a 256 /Library/Printers/pilote-hp-m12w/rastertom12w
b352e3eb7ef77c73b33da6b8e6b559798c1a91af465adad1208eeb1917d19011  /Library/Printers/pilote-hp-m12w/rastertom12w
rc=0
$ spctl --assess --type execute -vv /Library/Printers/pilote-hp-m12w/rastertom12w
/Library/Printers/pilote-hp-m12w/rastertom12w: rejected
rc=3
$ lpstat -v
device for HP_LaserJet_Pro_M12w_natif: socket://127.0.0.1:9100
rc=0
$ lpstat -p HP_LaserJet_Pro_M12w_natif
printer HP_LaserJet_Pro_M12w_natif is idle.  enabled since Sun Nov  8 20:40:56 2026
rc=0

==== 4. travail factice : lp vers l'ecouteur 127.0.0.1:9100
$ lp -d HP_LaserJet_Pro_M12w_natif -o PageSize=A4 ~/gk/trois-pages-A4.pdf
request id is HP_LaserJet_Pro_M12w_natif-14 (1 file(s))
rc=0
attente : 6 s ; travaux encore en file : 0
processus vus pendant le travail (utilisateur pid ppid etat commande ; ps -axo, echantillonne a 20 ms) :
_lp               1915   905 S    (rastertom12w)
$ lpstat -W completed -o HP_LaserJet_Pro_M12w_natif
HP_LaserJet_Pro_M12w_natif-14 admin             9216   Sun Nov  8 20:41:03 2026
rc=0
($ lpstat -l -p : bloc de configuration omis)
octets recus par l'ecouteur : 186439
occurrences de '@PJL' : 10 ; de 'JZJZ' (debut du ZjStream, apres '@PJL ENTER LANGUAGE=ZJS') : 1
lignes @PJL lisibles :
@PJL USTATUS JOB=ON
@PJL USTATUS PAGE=ON
@PJL USTATUS DEVICE=ON
@PJL INFO STATUS
@PJL ECHO 77b-2e39186278-0
@PJL JOB NAME=trois-pages-A4.pdf
@PJL SET DENSITY = 3
@PJL SET JAMRECOVERY = OFF
@PJL ENTER LANGUAGE=ZJS
@PJL EOJ
journal de l'ecouteur :
ecouteur: pret sur 127.0.0.1:9100
ecouteur: client 127.0.0.1:49153
ecouteur: echo 77b-2e39186278-0 repondu
ecouteur: fin de travail repondue
ecouteur: 186439 octets recus, connexion fermee

==== 5. error_log de cupsd (nouveau depuis le debut de la cellule)
lignes nouvelles : 1204
lignes pertinentes (filtre lance, etats, refus, echec) :
D [08/Nov/2026:20:40:58 +0000] [Job 14] /Library/Printers/pilote-hp-m12w/rastertom12w (application/vnd.cups-raster to printer/HP_LaserJet_Pro_M12w_natif, cost 100)
I [08/Nov/2026:20:40:58 +0000] [Job 14] Started filter /usr/libexec/cups/filter/cgpdftoraster (PID 1914)
I [08/Nov/2026:20:40:58 +0000] [Job 14] Started filter /Library/Printers/pilote-hp-m12w/rastertom12w (PID 1915)
I [08/Nov/2026:20:40:58 +0000] [Job 14] Started backend /usr/libexec/cups/backend/socket (PID 1916)
D [08/Nov/2026:20:41:02 +0000] [Job 14] PID 1914 (/usr/libexec/cups/filter/cgpdftoraster) exited with no errors.
D [08/Nov/2026:20:41:03 +0000] [Job 14] PID 1915 (/Library/Printers/pilote-hp-m12w/rastertom12w) exited with no errors.
D [08/Nov/2026:20:41:03 +0000] [Job 14] PID 1916 (/usr/libexec/cups/backend/socket) exited with no errors.
D [08/Nov/2026:20:41:03 +0000] cupsdAddEvent: job-completed (dest=HP_LaserJet_Pro_M12w_natif job=14) Job completed.
I [08/Nov/2026:20:41:03 +0000] [Job 14] Job completed.
nombre de lignes WARN/ERROR (E ou W en premier champ) : 1

==== 6. journal unifie (syspolicyd, amfid, kernel : ce qui parle de rastertom12w)
$ log show --start '2026-11-08 20:40:54' --info --predicate 'process == "syspolicyd"' | grep -c . ; puis lignes avec rastertom12w
rc=0 ; lignes : 391 ; lignes avec rastertom12w : 7
2026-11-08 20:40:55.723 I  syspolicyd[235:1784] [com.apple.syspolicy.exec:default] scan finished, waking up any waiters: PST: (path: f47546b31fe78412), (team: (null)), (id: rastertom12w), (bundle_id: …
2026-11-08 20:40:55.723 Df syspolicyd[235:24d6] [com.apple.syspolicy.exec:default] GK evaluateScanResult: 2, PST: (path: f47546b31fe78412), (team: (null)), (id: rastertom12w), (bundle_id: NOT_A_BUNDLE…
2026-11-08 20:40:55.723 Df syspolicyd[235:24d6] [com.apple.syspolicy.exec:default] Found provenance data on target: TA(af4268c19083b8c6, 2), PST: (path: f47546b31fe78412), (team: (null)), (id: rastert…
2026-11-08 20:40:58.668 I  syspolicyd[235:24d5] [com.apple.syspolicy.exec:default] scan finished, waking up any waiters: PST: (path: e3f9377518802ed6), (team: (null)), (id: rastertom12w), (bundle_id: …
2026-11-08 20:40:58.668 Df syspolicyd[235:24d5] [com.apple.syspolicy.exec:default] GK evaluateScanResult: 2, PST: (path: e3f9377518802ed6), (team: (null)), (id: rastertom12w), (bundle_id: NOT_A_BUNDLE…
$ log show --start '2026-11-08 20:40:54' --info --predicate 'process == "amfid"' | grep -c . ; puis lignes avec rastertom12w
rc=0 ; lignes : 13 ; lignes avec rastertom12w : 4
2026-11-08 20:40:55.567 I  amfid[108:35a] Entering OSX path for /usr/local/pilote-hp-m12w-mesure/build/rastertom12w
2026-11-08 20:40:55.568 Df amfid[108:35a] /usr/local/pilote-hp-m12w-mesure/build/rastertom12w not valid: Error Domain=AppleMobileFileIntegrityError Code=-423 "The file is adhoc signed or signed by an …
2026-11-08 20:40:58.624 I  amfid[108:35a] Entering OSX path for /Library/Printers/pilote-hp-m12w/rastertom12w
$ log show --start '2026-11-08 20:40:54' --info --predicate 'eventMessage CONTAINS[c] "rastertom12w"' | grep -c . ; puis lignes avec rastertom12w
rc=0 ; lignes : 27 ; lignes avec rastertom12w : 26

==== 7. ce que l'interface afficherait (pas d'ecran dans la VM : --no-graphics ; indices indirects seulement)
  235 /usr/libexec/syspolicyd
screencapture rc=1 (sans affichage : echec attendu) -> interface : NON OBSERVEE

==== 8. (désinstallation de la copie posée : omise ici)
```

### 8.c09 : signature=devid quarantaine=non voie=archive

```text

==== cellule c09 : signature=devid quarantaine=non voie=archive

==== 0. remise a zero (avant la cellule)
error_log : 421508 octets avant ; debut = 2026-11-08 19:32:59

==== 1. archive : copie, quarantaine, extraction
$ xattr -l a.tar.gz
rc=0
$ tar xzf a.tar.gz
rc=0
(tar en ligne de commande a-t-il propage la quarantaine ? binaire extrait :)
$ xattr -l pilote-hp-m12w-mesure/build/rastertom12w
rc=0
AVANT install.sh :
$ xattr -l pilote-hp-m12w-mesure/build/rastertom12w
rc=0
$ xattr -l pilote-hp-m12w-mesure/packaging/install.sh
rc=0

==== 2. installation : sudo packaging/install.sh --uri socket://127.0.0.1:9100
$ packaging/install.sh --uri socket://127.0.0.1:9100   [borne : 90 s]
file HP            : (aucune : rien à copier ni à protéger)
périphérique       : socket://127.0.0.1:9100… (imposé par --uri)
dossier du filtre  : /Library/Printers/pilote-hp-m12w
file neuve         : HP_LaserJet_Pro_M12w_natif
version            : 0.0.0-mesure-gatekeeper
lpadmin: Printer drivers are deprecated and will stop working in a future version of CUPS.

OK : file « HP_LaserJet_Pro_M12w_natif » prête.
Essai : lp -d HP_LaserJet_Pro_M12w_natif -o PageSize=A4 <fichier.pdf>      Retrait : sudo /Library/Printers/pilote-hp-m12w/uninstall.sh
rc=0

==== 3. le binaire INSTALLE
($ lpstat -l -p : bloc de configuration omis)
APRES install.sh :
$ xattr -l /Library/Printers/pilote-hp-m12w/rastertom12w
rc=0
$ xattr -l /Library/Printers/pilote-hp-m12w/uninstall.sh
rc=0
$ codesign -dvv /Library/Printers/pilote-hp-m12w/rastertom12w
Executable=/Library/Printers/pilote-hp-m12w/rastertom12w
Identifier=rastertom12w
Format=Mach-O thin (arm64)
CodeDirectory v=20500 size=440 flags=0x10000(runtime) hashes=8+2 location=embedded
Signature size=4674
Authority=Developer ID Application: <NOM> (<TEAMID>)
Authority=Developer ID Certification Authority
Authority=Apple Root CA
Signed Time=Nov 8, 2026 at 3:20:57 PM
Info.plist=not bound
TeamIdentifier=<TEAMID>
Runtime Version=27.2.0
Sealed Resources=none
Internal requirements count=1 size=172
Total signatures=1
Chosen signature=1
rc=0
$ codesign --verify --strict --verbose=2 /Library/Printers/pilote-hp-m12w/rastertom12w
/Library/Printers/pilote-hp-m12w/rastertom12w: valid on disk
/Library/Printers/pilote-hp-m12w/rastertom12w: satisfies its Designated Requirement
rc=0
$ shasum -a 256 /Library/Printers/pilote-hp-m12w/rastertom12w
0fc669127c0ceb237279d4cefd9464ac3ac64cd9ed4567d13b5a8d82e9fa6268  /Library/Printers/pilote-hp-m12w/rastertom12w
rc=0
$ spctl --assess --type execute -vv /Library/Printers/pilote-hp-m12w/rastertom12w
/Library/Printers/pilote-hp-m12w/rastertom12w: rejected
source=Unnotarized Developer ID
origin=Developer ID Application: <NOM> (<TEAMID>)
rc=3
$ lpstat -v
device for HP_LaserJet_Pro_M12w_natif: socket://127.0.0.1:9100
rc=0
$ lpstat -p HP_LaserJet_Pro_M12w_natif
printer HP_LaserJet_Pro_M12w_natif is idle.  enabled since Sun Nov  8 19:33:14 2026
rc=0

==== 4. travail factice : lp vers l'ecouteur 127.0.0.1:9100
$ lp -d HP_LaserJet_Pro_M12w_natif -o PageSize=A4 ~/gk/trois-pages-A4.pdf
request id is HP_LaserJet_Pro_M12w_natif-11 (1 file(s))
rc=0
attente : 6 s ; travaux encore en file : 0
processus vus pendant le travail (utilisateur pid ppid etat commande ; ps -axo, echantillonne a 20 ms) :
_lp               8728  6167 S    (cgpdftoraster)
_lp               8729  6167 R    (rastertom12w)
$ lpstat -W completed -o HP_LaserJet_Pro_M12w_natif
HP_LaserJet_Pro_M12w_natif-11 admin             9216   Sun Nov  8 19:33:41 2026
rc=0
($ lpstat -l -p : bloc de configuration omis)
octets recus par l'ecouteur : 186441
occurrences de '@PJL' : 10 ; de 'JZJZ' (debut du ZjStream, apres '@PJL ENTER LANGUAGE=ZJS') : 1
lignes @PJL lisibles :
@PJL USTATUS JOB=ON
@PJL USTATUS PAGE=ON
@PJL USTATUS DEVICE=ON
@PJL INFO STATUS
@PJL ECHO 2219-1c78f9eaae0-0
@PJL JOB NAME=trois-pages-A4.pdf
@PJL SET DENSITY = 3
@PJL SET JAMRECOVERY = OFF
@PJL ENTER LANGUAGE=ZJS
@PJL EOJ
journal de l'ecouteur :
ecouteur: pret sur 127.0.0.1:9100
ecouteur: client 127.0.0.1:49162
ecouteur: echo 2219-1c78f9eaae0-0 repondu
ecouteur: fin de travail repondue
ecouteur: 186441 octets recus, connexion fermee

==== 5. error_log de cupsd (nouveau depuis le debut de la cellule)
lignes nouvelles : 1447
lignes pertinentes (filtre lance, etats, refus, echec) :
D [08/Nov/2026:19:33:33 +0000] [Job 11] /Library/Printers/pilote-hp-m12w/rastertom12w (application/vnd.cups-raster to printer/HP_LaserJet_Pro_M12w_natif, cost 100)
I [08/Nov/2026:19:33:34 +0000] [Job 11] Started filter /usr/libexec/cups/filter/cgpdftoraster (PID 8728)
I [08/Nov/2026:19:33:34 +0000] [Job 11] Started filter /Library/Printers/pilote-hp-m12w/rastertom12w (PID 8729)
I [08/Nov/2026:19:33:34 +0000] [Job 11] Started backend /usr/libexec/cups/backend/socket (PID 8730)
D [08/Nov/2026:19:33:40 +0000] [Job 11] PID 8728 (/usr/libexec/cups/filter/cgpdftoraster) exited with no errors.
D [08/Nov/2026:19:33:41 +0000] [Job 11] PID 8729 (/Library/Printers/pilote-hp-m12w/rastertom12w) exited with no errors.
D [08/Nov/2026:19:33:41 +0000] [Job 11] PID 8730 (/usr/libexec/cups/backend/socket) exited with no errors.
D [08/Nov/2026:19:33:41 +0000] cupsdAddEvent: job-completed (dest=HP_LaserJet_Pro_M12w_natif job=11) Job completed.
I [08/Nov/2026:19:33:41 +0000] [Job 11] Job completed.
nombre de lignes WARN/ERROR (E ou W en premier champ) : 1

==== 6. journal unifie (syspolicyd, amfid, kernel : ce qui parle de rastertom12w)
$ log show --start '2026-11-08 19:32:59' --info --predicate 'process == "syspolicyd"' | grep -c . ; puis lignes avec rastertom12w
rc=0 ; lignes : 313 ; lignes avec rastertom12w : 6
2026-11-08 19:33:03.966 I  syspolicyd[189:9b7d] [com.apple.syspolicy.exec:default] scan finished, waking up any waiters: PST: (path: f66b646c22ea04c5), (team: <TEAMID>), (id: rastertom12w), (bundle_id…
2026-11-08 19:33:03.966 Df syspolicyd[189:9b7d] [com.apple.syspolicy.exec:default] GK evaluateScanResult: 2, PST: (path: f66b646c22ea04c5), (team: <TEAMID>), (id: rastertom12w), (bundle_id: NOT_A_BUND…
2026-11-08 19:33:35.905 I  syspolicyd[189:9d74] [com.apple.syspolicy.exec:default] scan finished, waking up any waiters: PST: (path: e3f9377518802ed6), (team: <TEAMID>), (id: rastertom12w), (bundle_id…
2026-11-08 19:33:35.905 Df syspolicyd[189:9b81] [com.apple.syspolicy.exec:default] GK evaluateScanResult: 2, PST: (path: e3f9377518802ed6), (team: <TEAMID>), (id: rastertom12w), (bundle_id: NOT_A_BUND…
$ log show --start '2026-11-08 19:32:59' --info --predicate 'process == "amfid"' | grep -c . ; puis lignes avec rastertom12w
rc=0 ; lignes : 47 ; lignes avec rastertom12w : 2
2026-11-08 19:33:00.140 I  amfid[103:92fd] Entering OSX path for ~/gk/work/pilote-hp-m12w-mesure/build/rastertom12w
2026-11-08 19:33:35.250 I  amfid[103:92fd] Entering OSX path for /Library/Printers/pilote-hp-m12w/rastertom12w
$ log show --start '2026-11-08 19:32:59' --info --predicate 'eventMessage CONTAINS[c] "rastertom12w"' | grep -c . ; puis lignes avec rastertom12w
rc=0 ; lignes : 23 ; lignes avec rastertom12w : 22
2026-11-08 19:33:00.140 I  amfid[103:92fd] Entering OSX path for ~/gk/work/pilote-hp-m12w-mesure/build/rastertom12w
2026-11-08 19:33:03.966 I  syspolicyd[189:9b7d] [com.apple.syspolicy.exec:default] scan finished, waking up any waiters: PST: (path: f66b646c22ea04c5), (team: <TEAMID>), (id: rastertom12w), (bundle_id…

==== 7. ce que l'interface afficherait (pas d'ecran dans la VM : --no-graphics ; indices indirects seulement)
  189 /usr/libexec/syspolicyd
screencapture rc=1 (sans affichage : echec attendu) -> interface : NON OBSERVEE

==== 8. (désinstallation de la copie posée : omise ici)
```

### 8.c10r : signature=devid quarantaine=oui voie=archive gatekeeper=on quarantaine-sur-binaire-installe=non

```text

==== cellule c10r : signature=devid quarantaine=oui voie=archive gatekeeper=on quarantaine-sur-binaire-installe=non

==== 0. remise a zero (avant la cellule)
$ sudo -n spctl --global-enable
rc=0
$ spctl --status
assessments enabled
rc=0
error_log vide avant la cellule ; debut = 2026-11-08 20:38:29
valeur de quarantaine posee : 0083;<horodatage hex>;Safari;<UUID>

==== 1. archive : copie, quarantaine, extraction
$ xattr -l a.tar.gz
com.apple.quarantine: 0083;6af0ddc5;Safari;B5D5952B-A165-4D43-8621-DF0880775660
rc=0
$ tar xzf a.tar.gz
rc=0
(tar en ligne de commande a-t-il propage la quarantaine ? binaire extrait :)
$ xattr -l pilote-hp-m12w-mesure/build/rastertom12w
com.apple.quarantine: 0083;6af0ddc5;Safari;B5D5952B-A165-4D43-8621-DF0880775660
rc=0
(simulation d'Archive Utility : quarantaine posee sur tout l'arbre extrait)
AVANT install.sh :
$ xattr -l pilote-hp-m12w-mesure/build/rastertom12w
com.apple.quarantine: 0083;6af0ddc5;Safari;B5D5952B-A165-4D43-8621-DF0880775660
rc=0
$ xattr -l pilote-hp-m12w-mesure/packaging/install.sh
com.apple.quarantine: 0083;6af0ddc5;Safari;B5D5952B-A165-4D43-8621-DF0880775660
rc=0

==== 2. installation : sudo packaging/install.sh --uri socket://127.0.0.1:9100
$ packaging/install.sh --uri socket://127.0.0.1:9100   [borne : 120 s]
rc=142

==== 2b. BLOCAGE : l'installation n'a pas fini apres le delai
processus encore vivants (utilisateur pid ppid etat duree commande) :
~/gk/gk-cell.sh: line 23:   778 Alarm clock: 14         sudo -n perl -e 'alarm shift; exec @ARGV' "$secs" "$@" 2>&1
root               797     1 S    02:00 /bin/bash packaging/install.sh --uri socket://127.0.0.1:9100
root               798   797 S    02:00 ~/gk/work/pilote-hp-m12w-mesure/build/rastertom12w
journal : invite et verdict de Gatekeeper (CoreServicesUIAgent, syspolicyd) :
2026-11-08 20:38:30.031 I  syspolicyd[235:97b] [com.apple.syspolicy.exec:default] GK process assessment: <private> <-- (<private>, <private>)
2026-11-08 20:38:30.067 I  syspolicyd[235:1720] [com.apple.syspolicy.exec:default] Unsigned code in: PST: (path: aa979f4ffaf267a1), (team: (null)), (id: (null)), (bundle_id: (null))
2026-11-08 20:38:30.069 I  syspolicyd[235:1720] [com.apple.syspolicy.exec:default] Checking legacy notarization
2026-11-08 20:38:30.282 I  syspolicyd[235:1785] [com.apple.syspolicy:default] ticket not available: <private>
2026-11-08 20:38:30.577 Df syspolicyd[235:97b] [com.apple.syspolicy.exec:default] GK evaluateScanResult: 2, PST: (path: aa979f4ffaf267a1), (team: (null)), (id: (null)), (bundle_id: NOT_A_BUNDLE), 1, 0…
2026-11-08 20:38:30.577 I  kernel[0:1783] (AppleSystemPolicy) evaluation result: 1, script, allowed, cache,  1794170310, 7, 7, a8ab2a0c93837b0f, 0, ~/gk/work/pilote-hp-m12w-mesure/packaging/install.sh
2026-11-08 20:38:30.584 I  syspolicyd[235:1720] [com.apple.syspolicy.exec:default] GK eval - was allowed: 0, show prompt: 1
2026-11-08 20:38:30.654 I  syspolicyd[235:97b] [com.apple.syspolicy.exec:default] GK process assessment: <private> <-- (<private>, <private>)
2026-11-08 20:38:30.796 I  syspolicyd[235:1784] [com.apple.syspolicy:default] ticket not available: <private>
2026-11-08 20:38:30.926 I  syspolicyd[235:17cd] [com.apple.syspolicy:default] ticket not available: <private>
2026-11-08 20:38:31.126 Df syspolicyd[235:1785] [com.apple.syspolicy.exec:default] GK evaluateScanResult: 1, PST: (path: f66b646c22ea04c5), (team: <TEAMID>), (id: rastertom12w), (bundle_id: NOT_A_BUND…
2026-11-08 20:38:31.126 I  syspolicyd[235:1785] [com.apple.syspolicy.exec:default] GK eval - was allowed: 0, show prompt: 1
2026-11-08 20:38:31.366 A  CoreServicesUIAgent[799:17d8] present code-evaluation prompt
restes tues dans l'invite : 797 798 

==== 3-4. binaire installe et travail factice : NON JOUES
(l'installation n'a pas abouti : pas de filtre installe a faire lancer par cupsd)
$ lpstat -v
lpstat: No destinations added.
rc=1
$ ls -la /Library/Printers/pilote-hp-m12w
ls: /Library/Printers/pilote-hp-m12w: No such file or directory
rc=1

==== 5. error_log de cupsd (nouveau depuis le debut de la cellule)
lignes nouvelles : 107
lignes pertinentes (filtre lance, etats, refus, echec) :
D [08/Nov/2026:20:39:30 +0000] cupsdAddEvent: server-stopped Scheduler shutting down normally.
nombre de lignes WARN/ERROR (E ou W en premier champ) : 0

==== 6. journal unifie (syspolicyd, amfid, kernel : ce qui parle de rastertom12w)
$ log show --start '2026-11-08 20:38:29' --info --predicate 'process == "syspolicyd"' | grep -c . ; puis lignes avec rastertom12w
rc=0 ; lignes : 447 ; lignes avec rastertom12w : 4
2026-11-08 20:38:31.126 I  syspolicyd[235:97b] [com.apple.syspolicy.exec:default] scan finished, waking up any waiters: PST: (path: f66b646c22ea04c5), (team: <TEAMID>), (id: rastertom12w), (bundle_id:…
2026-11-08 20:38:31.126 Df syspolicyd[235:1785] [com.apple.syspolicy.exec:default] GK evaluateScanResult: 1, PST: (path: f66b646c22ea04c5), (team: <TEAMID>), (id: rastertom12w), (bundle_id: NOT_A_BUND…
2026-11-08 20:38:31.127 Df syspolicyd[235:1785] [com.apple.syspolicy.exec:default] Prompt shown (7, 0), waiting for response: PST: (path: f66b646c22ea04c5), (team: <TEAMID>), (id: rastertom12w), (bund…
$ log show --start '2026-11-08 20:38:29' --info --predicate 'process == "amfid"' | grep -c . ; puis lignes avec rastertom12w
rc=0 ; lignes : 31 ; lignes avec rastertom12w : 1
2026-11-08 20:38:30.619 I  amfid[108:35a] Entering OSX path for ~/gk/work/pilote-hp-m12w-mesure/build/rastertom12w
$ log show --start '2026-11-08 20:38:29' --info --predicate 'eventMessage CONTAINS[c] "rastertom12w"' | grep -c . ; puis lignes avec rastertom12w
rc=0 ; lignes : 8 ; lignes avec rastertom12w : 7
2026-11-08 20:38:30.619 I  amfid[108:35a] Entering OSX path for ~/gk/work/pilote-hp-m12w-mesure/build/rastertom12w
2026-11-08 20:38:31.126 I  syspolicyd[235:97b] [com.apple.syspolicy.exec:default] scan finished, waking up any waiters: PST: (path: f66b646c22ea04c5), (team: <TEAMID>), (id: rastertom12w), (bundle_id:…
2026-11-08 20:38:31.126 Df syspolicyd[235:1785] [com.apple.syspolicy.exec:default] GK evaluateScanResult: 1, PST: (path: f66b646c22ea04c5), (team: <TEAMID>), (id: rastertom12w), (bundle_id: NOT_A_BUND…
2026-11-08 20:38:31.127 Df syspolicyd[235:1785] [com.apple.syspolicy.exec:default] Prompt shown (7, 0), waiting for response: PST: (path: f66b646c22ea04c5), (team: <TEAMID>), (id: rastertom12w), (bund…

==== 7. ce que l'interface afficherait (pas d'ecran dans la VM : --no-graphics ; indices indirects seulement)
  235 /usr/libexec/syspolicyd
  799 CoreServicesUIAgent
2026-11-08 20:38:31.166 A  CoreServicesUIAgent[799:17d1] (libsystem_info.dylib) Retrieve User by ID
2026-11-08 20:38:31.187 Df CoreServicesUIAgent[799:17d1] [com.apple.xpc:connection] [0x1032b16d0] activating connection: mach=true listener=false peer=false name=com.apple.cfprefsd.daemon
2026-11-08 20:38:31.188 Df CoreServicesUIAgent[799:17d2] [com.apple.xpc:connection] [0x1032b30a0] activating connection: mach=true listener=false peer=false name=com.apple.cfprefsd.agent
2026-11-08 20:38:31.190 A  CoreServicesUIAgent[799:17d2] (CoreFoundation) Loading Preferences From User CFPrefsD
2026-11-08 20:38:31.190 Df CoreServicesUIAgent[799:17d1] [com.apple.xpc:connection] [0x1032b3e10] activating connection: mach=true listener=false peer=false name=com.apple.distributed_notifications@Uv3
2026-11-08 20:38:31.192 Df CoreServicesUIAgent[799:17d1] [com.apple.xpc:connection] [0x7a0ac60000] activating connection: mach=true listener=false peer=false name=com.apple.pasteboard.1
2026-11-08 20:38:31.208 Df CoreServicesUIAgent[799:17d1] [com.apple.AppKit:AutomaticTermination] void _NSDisableAutomaticTerminationAndLog(NSString *) No windows open yet
2026-11-08 20:38:31.208 A  CoreServicesUIAgent[799:17d1] (TCC) TCCAccessRequest() IPC
screencapture rc=1 (sans affichage : echec attendu) -> interface : NON OBSERVEE

==== 8. (désinstallation de la copie posée : omise ici)
```

### 8.c11 : signature=devid quarantaine=non voie=pkg

```text

==== cellule c11 : signature=devid quarantaine=non voie=pkg

==== 0. remise a zero (avant la cellule)
error_log : 581130 octets avant ; debut = 2026-11-08 19:34:01

==== 1. paquet : copie et quarantaine
$ pkgutil --check-signature p.pkg
Package "p.pkg":
   Status: no signature
rc=1
$ xattr -l p.pkg
rc=0

==== 2. installation : sudo installer -pkg p.pkg -target /
$ /usr/sbin/installer -pkg ./p.pkg -target / -verbose   [borne : 120 s]
installer: Package name is p
installer: Upgrading at base path /
installer: Finishing the Installation….....
installer: The software was successfully installed......
installer: The upgrade was successful.
rc=0
journal du postinstall :
$ sudo cat /var/tmp/m12w-postinstall.log
postinstall 2026-11-08T19:34:05Z uid=0 SUDO_USER=<utilisateur de la console>
file HP            : (aucune : rien à copier ni à protéger)
périphérique       : socket://127.0.0.1:9100… (imposé par --uri)
dossier du filtre  : /Library/Printers/pilote-hp-m12w
file neuve         : HP_LaserJet_Pro_M12w_natif
version            : 0.0.0-mesure-gatekeeper
lpadmin: Printer drivers are deprecated and will stop working in a future version of CUPS.

OK : file « HP_LaserJet_Pro_M12w_natif » prête.
Essai : lp -d HP_LaserJet_Pro_M12w_natif -o PageSize=A4 <fichier.pdf>      Retrait : sudo /Library/Printers/pilote-hp-m12w/uninstall.sh
install.sh rc=0
rc=0
charge utile posee par installer (le binaire de l'arbre, AVANT que install.sh le copie) :
$ xattr -l /usr/local/pilote-hp-m12w-mesure/build/rastertom12w
rc=0
$ xattr -l /usr/local/pilote-hp-m12w-mesure/packaging/install.sh
rc=0
$ ls -la /usr/local/pilote-hp-m12w-mesure/packaging
total 176
drwxr-xr-x@ 8 root  wheel    256 Nov  8 15:21 .
drwxr-xr-x@ 5 root  wheel    160 Nov  8 15:21 ..
-rwxr-xr-x@ 1 root  wheel  17960 Nov  8 15:21 diagnostic.sh
-rwxr-xr-x  1 root  wheel  13506 Nov  8 15:21 install.sh
-rw-r--r--@ 1 root  wheel  20733 Nov  8 15:21 lib-m12w.sh
-rw-r--r--@ 1 root  wheel  14623 Nov  8 15:21 m12w-natif.ppd
drwxr-xr-x@ 5 root  wheel    160 Nov  8 15:21 systeme
-rwxr-xr-x@ 1 root  wheel   9007 Nov  8 15:21 uninstall.sh
rc=0

==== 3. le binaire INSTALLE
($ lpstat -l -p : bloc de configuration omis)
APRES install.sh :
$ xattr -l /Library/Printers/pilote-hp-m12w/rastertom12w
rc=0
$ xattr -l /Library/Printers/pilote-hp-m12w/uninstall.sh
com.apple.provenance: 
rc=0
$ codesign -dvv /Library/Printers/pilote-hp-m12w/rastertom12w
Executable=/Library/Printers/pilote-hp-m12w/rastertom12w
Identifier=rastertom12w
Format=Mach-O thin (arm64)
CodeDirectory v=20500 size=440 flags=0x10000(runtime) hashes=8+2 location=embedded
Signature size=4674
Authority=Developer ID Application: <NOM> (<TEAMID>)
Authority=Developer ID Certification Authority
Authority=Apple Root CA
Signed Time=Nov 8, 2026 at 3:20:57 PM
Info.plist=not bound
TeamIdentifier=<TEAMID>
Runtime Version=27.2.0
Sealed Resources=none
Internal requirements count=1 size=172
Total signatures=1
Chosen signature=1
rc=0
$ codesign --verify --strict --verbose=2 /Library/Printers/pilote-hp-m12w/rastertom12w
/Library/Printers/pilote-hp-m12w/rastertom12w: valid on disk
/Library/Printers/pilote-hp-m12w/rastertom12w: satisfies its Designated Requirement
rc=0
$ shasum -a 256 /Library/Printers/pilote-hp-m12w/rastertom12w
0fc669127c0ceb237279d4cefd9464ac3ac64cd9ed4567d13b5a8d82e9fa6268  /Library/Printers/pilote-hp-m12w/rastertom12w
rc=0
$ spctl --assess --type execute -vv /Library/Printers/pilote-hp-m12w/rastertom12w
/Library/Printers/pilote-hp-m12w/rastertom12w: rejected
source=Unnotarized Developer ID
origin=Developer ID Application: <NOM> (<TEAMID>)
rc=3
$ lpstat -v
device for HP_LaserJet_Pro_M12w_natif: socket://127.0.0.1:9100
rc=0
$ lpstat -p HP_LaserJet_Pro_M12w_natif
printer HP_LaserJet_Pro_M12w_natif is idle.  enabled since Sun Nov  8 19:34:06 2026
rc=0

==== 4. travail factice : lp vers l'ecouteur 127.0.0.1:9100
$ lp -d HP_LaserJet_Pro_M12w_natif -o PageSize=A4 ~/gk/trois-pages-A4.pdf
request id is HP_LaserJet_Pro_M12w_natif-12 (1 file(s))
rc=0
attente : 8 s ; travaux encore en file : 0
processus vus pendant le travail (utilisateur pid ppid etat commande ; ps -axo, echantillonne a 20 ms) :
_lp               9169  6167 S    (rastertom12w)
$ lpstat -W completed -o HP_LaserJet_Pro_M12w_natif
HP_LaserJet_Pro_M12w_natif-12 admin             9216   Sun Nov  8 19:34:17 2026
rc=0
($ lpstat -l -p : bloc de configuration omis)
octets recus par l'ecouteur : 186441
occurrences de '@PJL' : 10 ; de 'JZJZ' (debut du ZjStream, apres '@PJL ENTER LANGUAGE=ZJS') : 1
lignes @PJL lisibles :
@PJL USTATUS JOB=ON
@PJL USTATUS PAGE=ON
@PJL USTATUS DEVICE=ON
@PJL INFO STATUS
@PJL ECHO 23d1-1cf7e22ffe8-0
@PJL JOB NAME=trois-pages-A4.pdf
@PJL SET DENSITY = 3
@PJL SET JAMRECOVERY = OFF
@PJL ENTER LANGUAGE=ZJS
@PJL EOJ
journal de l'ecouteur :
ecouteur: pret sur 127.0.0.1:9100
ecouteur: client 127.0.0.1:49163
ecouteur: echo 23d1-1cf7e22ffe8-0 repondu
ecouteur: fin de travail repondue
ecouteur: 186441 octets recus, connexion fermee

==== 5. error_log de cupsd (nouveau depuis le debut de la cellule)
lignes nouvelles : 1416
lignes pertinentes (filtre lance, etats, refus, echec) :
D [08/Nov/2026:19:34:10 +0000] [Job 12] /Library/Printers/pilote-hp-m12w/rastertom12w (application/vnd.cups-raster to printer/HP_LaserJet_Pro_M12w_natif, cost 100)
I [08/Nov/2026:19:34:10 +0000] [Job 12] Started filter /usr/libexec/cups/filter/cgpdftoraster (PID 9168)
I [08/Nov/2026:19:34:10 +0000] [Job 12] Started filter /Library/Printers/pilote-hp-m12w/rastertom12w (PID 9169)
I [08/Nov/2026:19:34:10 +0000] [Job 12] Started backend /usr/libexec/cups/backend/socket (PID 9170)
D [08/Nov/2026:19:34:16 +0000] [Job 12] PID 9168 (/usr/libexec/cups/filter/cgpdftoraster) exited with no errors.
D [08/Nov/2026:19:34:17 +0000] [Job 12] PID 9169 (/Library/Printers/pilote-hp-m12w/rastertom12w) exited with no errors.
D [08/Nov/2026:19:34:17 +0000] [Job 12] PID 9170 (/usr/libexec/cups/backend/socket) exited with no errors.
D [08/Nov/2026:19:34:17 +0000] cupsdAddEvent: job-completed (dest=HP_LaserJet_Pro_M12w_natif job=12) Job completed.
I [08/Nov/2026:19:34:17 +0000] [Job 12] Job completed.
nombre de lignes WARN/ERROR (E ou W en premier champ) : 1

==== 6. journal unifie (syspolicyd, amfid, kernel : ce qui parle de rastertom12w)
$ log show --start '2026-11-08 19:34:01' --info --predicate 'process == "syspolicyd"' | grep -c . ; puis lignes avec rastertom12w
rc=0 ; lignes : 449 ; lignes avec rastertom12w : 7
2026-11-08 19:34:05.400 I  syspolicyd[189:9f8e] [com.apple.syspolicy.exec:default] scan finished, waking up any waiters: PST: (path: f47546b31fe78412), (team: <TEAMID>), (id: rastertom12w), (bundle_id…
2026-11-08 19:34:05.400 Df syspolicyd[189:a093] [com.apple.syspolicy.exec:default] GK evaluateScanResult: 2, PST: (path: f47546b31fe78412), (team: <TEAMID>), (id: rastertom12w), (bundle_id: NOT_A_BUND…
2026-11-08 19:34:05.400 Df syspolicyd[189:a093] [com.apple.syspolicy.exec:default] Found provenance data on target: TA(af4268c19083b8c6, 2), PST: (path: f47546b31fe78412), (team: <TEAMID>), (id: raste…
2026-11-08 19:34:11.264 I  syspolicyd[189:9f8e] [com.apple.syspolicy.exec:default] scan finished, waking up any waiters: PST: (path: e3f9377518802ed6), (team: <TEAMID>), (id: rastertom12w), (bundle_id…
2026-11-08 19:34:11.264 Df syspolicyd[189:9f8e] [com.apple.syspolicy.exec:default] GK evaluateScanResult: 2, PST: (path: e3f9377518802ed6), (team: <TEAMID>), (id: rastertom12w), (bundle_id: NOT_A_BUND…
$ log show --start '2026-11-08 19:34:01' --info --predicate 'process == "amfid"' | grep -c . ; puis lignes avec rastertom12w
rc=0 ; lignes : 47 ; lignes avec rastertom12w : 2
2026-11-08 19:34:05.321 I  amfid[103:9dbc] Entering OSX path for /usr/local/pilote-hp-m12w-mesure/build/rastertom12w
2026-11-08 19:34:10.721 I  amfid[103:9dbc] Entering OSX path for /Library/Printers/pilote-hp-m12w/rastertom12w
$ log show --start '2026-11-08 19:34:01' --info --predicate 'eventMessage CONTAINS[c] "rastertom12w"' | grep -c . ; puis lignes avec rastertom12w
rc=0 ; lignes : 23 ; lignes avec rastertom12w : 22
2026-11-08 19:34:05.321 I  amfid[103:9dbc] Entering OSX path for /usr/local/pilote-hp-m12w-mesure/build/rastertom12w

==== 7. ce que l'interface afficherait (pas d'ecran dans la VM : --no-graphics ; indices indirects seulement)
  189 /usr/libexec/syspolicyd
screencapture rc=1 (sans affichage : echec attendu) -> interface : NON OBSERVEE

==== 8. (désinstallation de la copie posée : omise ici)
```

### 8.c12r : signature=devid quarantaine=oui voie=pkg gatekeeper=on quarantaine-sur-binaire-installe=non

```text

==== cellule c12r : signature=devid quarantaine=oui voie=pkg gatekeeper=on quarantaine-sur-binaire-installe=non

==== 0. remise a zero (avant la cellule)
$ sudo -n spctl --global-enable
rc=0
$ spctl --status
assessments enabled
rc=0
error_log vide avant la cellule ; debut = 2026-11-08 20:41:12
valeur de quarantaine posee : 0083;<horodatage hex>;Safari;<UUID>

==== 1. paquet : copie et quarantaine
$ pkgutil --check-signature p.pkg
Package "p.pkg":
   Status: no signature
rc=1
$ xattr -l p.pkg
com.apple.quarantine: 0083;6af0de68;Safari;4B0B3B7C-47F7-412E-871F-F54C1E2FFF17
rc=0

==== 2. installation : sudo installer -pkg p.pkg -target /
$ /usr/sbin/installer -pkg ./p.pkg -target / -verbose   [borne : 180 s]
installer: Package name is p
installer: Upgrading at base path /
installer: Finishing the Installation….....
installer: The software was successfully installed......
installer: The upgrade was successful.
rc=0
journal du postinstall :
$ sudo cat /var/tmp/m12w-postinstall.log
postinstall 2026-11-08T20:41:12Z uid=0 SUDO_USER=<utilisateur de la console>
file HP            : (aucune : rien à copier ni à protéger)
périphérique       : socket://127.0.0.1:9100… (imposé par --uri)
dossier du filtre  : /Library/Printers/pilote-hp-m12w
file neuve         : HP_LaserJet_Pro_M12w_natif
version            : 0.0.0-mesure-gatekeeper
lpadmin: Printer drivers are deprecated and will stop working in a future version of CUPS.

OK : file « HP_LaserJet_Pro_M12w_natif » prête.
Essai : lp -d HP_LaserJet_Pro_M12w_natif -o PageSize=A4 <fichier.pdf>      Retrait : sudo /Library/Printers/pilote-hp-m12w/uninstall.sh
install.sh rc=0
rc=0
charge utile posee par installer (le binaire de l'arbre, AVANT que install.sh le copie) :
$ xattr -l /usr/local/pilote-hp-m12w-mesure/build/rastertom12w
rc=0
$ xattr -l /usr/local/pilote-hp-m12w-mesure/packaging/install.sh
rc=0
$ ls -la /usr/local/pilote-hp-m12w-mesure/packaging
total 176
drwxr-xr-x@ 8 root  wheel    256 Nov  8 15:21 .
drwxr-xr-x@ 5 root  wheel    160 Nov  8 15:21 ..
-rwxr-xr-x@ 1 root  wheel  17960 Nov  8 15:21 diagnostic.sh
-rwxr-xr-x  1 root  wheel  13506 Nov  8 15:21 install.sh
-rw-r--r--@ 1 root  wheel  20733 Nov  8 15:21 lib-m12w.sh
-rw-r--r--@ 1 root  wheel  14623 Nov  8 15:21 m12w-natif.ppd
drwxr-xr-x@ 5 root  wheel    160 Nov  8 15:21 systeme
-rwxr-xr-x@ 1 root  wheel   9007 Nov  8 15:21 uninstall.sh
rc=0

==== 3. le binaire INSTALLE
($ lpstat -l -p : bloc de configuration omis)
APRES install.sh :
$ xattr -l /Library/Printers/pilote-hp-m12w/rastertom12w
rc=0
$ xattr -l /Library/Printers/pilote-hp-m12w/uninstall.sh
com.apple.provenance: 
rc=0
$ codesign -dvv /Library/Printers/pilote-hp-m12w/rastertom12w
Executable=/Library/Printers/pilote-hp-m12w/rastertom12w
Identifier=rastertom12w
Format=Mach-O thin (arm64)
CodeDirectory v=20500 size=440 flags=0x10000(runtime) hashes=8+2 location=embedded
Signature size=4674
Authority=Developer ID Application: <NOM> (<TEAMID>)
Authority=Developer ID Certification Authority
Authority=Apple Root CA
Signed Time=Nov 8, 2026 at 3:20:57 PM
Info.plist=not bound
TeamIdentifier=<TEAMID>
Runtime Version=27.2.0
Sealed Resources=none
Internal requirements count=1 size=172
Total signatures=1
Chosen signature=1
rc=0
$ codesign --verify --strict --verbose=2 /Library/Printers/pilote-hp-m12w/rastertom12w
/Library/Printers/pilote-hp-m12w/rastertom12w: valid on disk
/Library/Printers/pilote-hp-m12w/rastertom12w: satisfies its Designated Requirement
rc=0
$ shasum -a 256 /Library/Printers/pilote-hp-m12w/rastertom12w
0fc669127c0ceb237279d4cefd9464ac3ac64cd9ed4567d13b5a8d82e9fa6268  /Library/Printers/pilote-hp-m12w/rastertom12w
rc=0
$ spctl --assess --type execute -vv /Library/Printers/pilote-hp-m12w/rastertom12w
/Library/Printers/pilote-hp-m12w/rastertom12w: rejected
source=Unnotarized Developer ID
origin=Developer ID Application: <NOM> (<TEAMID>)
rc=3
$ lpstat -v
device for HP_LaserJet_Pro_M12w_natif: socket://127.0.0.1:9100
rc=0
$ lpstat -p HP_LaserJet_Pro_M12w_natif
printer HP_LaserJet_Pro_M12w_natif is idle.  enabled since Sun Nov  8 20:41:13 2026
rc=0

==== 4. travail factice : lp vers l'ecouteur 127.0.0.1:9100
$ lp -d HP_LaserJet_Pro_M12w_natif -o PageSize=A4 ~/gk/trois-pages-A4.pdf
request id is HP_LaserJet_Pro_M12w_natif-15 (1 file(s))
rc=0
attente : 6 s ; travaux encore en file : 0
processus vus pendant le travail (utilisateur pid ppid etat commande ; ps -axo, echantillonne a 20 ms) :
$ lpstat -W completed -o HP_LaserJet_Pro_M12w_natif
HP_LaserJet_Pro_M12w_natif-15 admin             9216   Sun Nov  8 20:41:20 2026
rc=0
($ lpstat -l -p : bloc de configuration omis)
octets recus par l'ecouteur : 186439
occurrences de '@PJL' : 10 ; de 'JZJZ' (debut du ZjStream, apres '@PJL ENTER LANGUAGE=ZJS') : 1
lignes @PJL lisibles :
@PJL USTATUS JOB=ON
@PJL USTATUS PAGE=ON
@PJL USTATUS DEVICE=ON
@PJL INFO STATUS
@PJL ECHO a32-3246813288-0
@PJL JOB NAME=trois-pages-A4.pdf
@PJL SET DENSITY = 3
@PJL SET JAMRECOVERY = OFF
@PJL ENTER LANGUAGE=ZJS
@PJL EOJ
journal de l'ecouteur :
ecouteur: pret sur 127.0.0.1:9100
ecouteur: client 127.0.0.1:49154
ecouteur: echo a32-3246813288-0 repondu
ecouteur: fin de travail repondue
ecouteur: 186439 octets recus, connexion fermee

==== 5. error_log de cupsd (nouveau depuis le debut de la cellule)
lignes nouvelles : 1111
lignes pertinentes (filtre lance, etats, refus, echec) :
D [08/Nov/2026:20:41:16 +0000] [Job 15] /Library/Printers/pilote-hp-m12w/rastertom12w (application/vnd.cups-raster to printer/HP_LaserJet_Pro_M12w_natif, cost 100)
I [08/Nov/2026:20:41:16 +0000] [Job 15] Started filter /usr/libexec/cups/filter/cgpdftoraster (PID 2609)
I [08/Nov/2026:20:41:16 +0000] [Job 15] Started filter /Library/Printers/pilote-hp-m12w/rastertom12w (PID 2610)
I [08/Nov/2026:20:41:16 +0000] [Job 15] Started backend /usr/libexec/cups/backend/socket (PID 2611)
D [08/Nov/2026:20:41:20 +0000] [Job 15] PID 2609 (/usr/libexec/cups/filter/cgpdftoraster) exited with no errors.
D [08/Nov/2026:20:41:20 +0000] [Job 15] PID 2610 (/Library/Printers/pilote-hp-m12w/rastertom12w) exited with no errors.
D [08/Nov/2026:20:41:20 +0000] [Job 15] PID 2611 (/usr/libexec/cups/backend/socket) exited with no errors.
D [08/Nov/2026:20:41:20 +0000] cupsdAddEvent: job-completed (dest=HP_LaserJet_Pro_M12w_natif job=15) Job completed.
I [08/Nov/2026:20:41:20 +0000] [Job 15] Job completed.
nombre de lignes WARN/ERROR (E ou W en premier champ) : 1

==== 6. journal unifie (syspolicyd, amfid, kernel : ce qui parle de rastertom12w)
$ log show --start '2026-11-08 20:41:12' --info --predicate 'process == "syspolicyd"' | grep -c . ; puis lignes avec rastertom12w
rc=0 ; lignes : 459 ; lignes avec rastertom12w : 7
2026-11-08 20:41:13.086 I  syspolicyd[235:24d4] [com.apple.syspolicy.exec:default] scan finished, waking up any waiters: PST: (path: f47546b31fe78412), (team: <TEAMID>), (id: rastertom12w), (bundle_id…
2026-11-08 20:41:13.086 Df syspolicyd[235:26f5] [com.apple.syspolicy.exec:default] GK evaluateScanResult: 2, PST: (path: f47546b31fe78412), (team: <TEAMID>), (id: rastertom12w), (bundle_id: NOT_A_BUND…
2026-11-08 20:41:13.086 Df syspolicyd[235:26f5] [com.apple.syspolicy.exec:default] Found provenance data on target: TA(af4268c19083b8c6, 2), PST: (path: f47546b31fe78412), (team: <TEAMID>), (id: raste…
2026-11-08 20:41:16.076 I  syspolicyd[235:2ba5] [com.apple.syspolicy.exec:default] scan finished, waking up any waiters: PST: (path: e3f9377518802ed6), (team: <TEAMID>), (id: rastertom12w), (bundle_id…
2026-11-08 20:41:16.076 Df syspolicyd[235:26f5] [com.apple.syspolicy.exec:default] GK evaluateScanResult: 2, PST: (path: e3f9377518802ed6), (team: <TEAMID>), (id: rastertom12w), (bundle_id: NOT_A_BUND…
$ log show --start '2026-11-08 20:41:12' --info --predicate 'process == "amfid"' | grep -c . ; puis lignes avec rastertom12w
rc=0 ; lignes : 47 ; lignes avec rastertom12w : 2
2026-11-08 20:41:13.034 I  amfid[108:35a] Entering OSX path for /usr/local/pilote-hp-m12w-mesure/build/rastertom12w
2026-11-08 20:41:16.033 I  amfid[108:35a] Entering OSX path for /Library/Printers/pilote-hp-m12w/rastertom12w
$ log show --start '2026-11-08 20:41:12' --info --predicate 'eventMessage CONTAINS[c] "rastertom12w"' | grep -c . ; puis lignes avec rastertom12w
rc=0 ; lignes : 23 ; lignes avec rastertom12w : 22
2026-11-08 20:41:13.034 I  amfid[108:35a] Entering OSX path for /usr/local/pilote-hp-m12w-mesure/build/rastertom12w

==== 7. ce que l'interface afficherait (pas d'ecran dans la VM : --no-graphics ; indices indirects seulement)
  235 /usr/libexec/syspolicyd
screencapture rc=1 (sans affichage : echec attendu) -> interface : NON OBSERVEE

==== 8. (désinstallation de la copie posée : omise ici)
```

### 8.e01 : signature=none quarantaine=non voie=pkg gatekeeper=on quarantaine-sur-binaire-installe=oui

```text

==== cellule e01 : signature=none quarantaine=non voie=pkg gatekeeper=on quarantaine-sur-binaire-installe=oui

==== 0. remise a zero (avant la cellule)
$ sudo -n spctl --global-enable
rc=0
$ spctl --status
assessments enabled
rc=0
error_log vide avant la cellule ; debut = 2026-11-08 20:41:46

==== 1. paquet : copie et quarantaine
$ pkgutil --check-signature p.pkg
Package "p.pkg":
   Status: no signature
rc=1
$ xattr -l p.pkg
rc=0

==== 2. installation : sudo installer -pkg p.pkg -target /
$ /usr/sbin/installer -pkg ./p.pkg -target / -verbose   [borne : 180 s]
installer: Package name is p
installer: Upgrading at base path /
installer: Finishing the Installation….....
installer: The software was successfully installed......
installer: The upgrade was successful.
rc=0
journal du postinstall :
$ sudo cat /var/tmp/m12w-postinstall.log
postinstall 2026-11-08T20:41:46Z uid=0 SUDO_USER=<utilisateur de la console>
file HP            : (aucune : rien à copier ni à protéger)
périphérique       : socket://127.0.0.1:9100… (imposé par --uri)
dossier du filtre  : /Library/Printers/pilote-hp-m12w
file neuve         : HP_LaserJet_Pro_M12w_natif
version            : 0.0.0-mesure-gatekeeper
lpadmin: Printer drivers are deprecated and will stop working in a future version of CUPS.

OK : file « HP_LaserJet_Pro_M12w_natif » prête.
Essai : lp -d HP_LaserJet_Pro_M12w_natif -o PageSize=A4 <fichier.pdf>      Retrait : sudo /Library/Printers/pilote-hp-m12w/uninstall.sh
install.sh rc=0
rc=0
charge utile posee par installer (le binaire de l'arbre, AVANT que install.sh le copie) :
$ xattr -l /usr/local/pilote-hp-m12w-mesure/build/rastertom12w
rc=0
$ xattr -l /usr/local/pilote-hp-m12w-mesure/packaging/install.sh
rc=0
$ ls -la /usr/local/pilote-hp-m12w-mesure/packaging
total 176
drwxr-xr-x@ 8 root  wheel    256 Nov  8 15:21 .
drwxr-xr-x@ 5 root  wheel    160 Nov  8 15:21 ..
-rwxr-xr-x@ 1 root  wheel  17960 Nov  8 15:21 diagnostic.sh
-rwxr-xr-x  1 root  wheel  13506 Nov  8 15:21 install.sh
-rw-r--r--@ 1 root  wheel  20733 Nov  8 15:21 lib-m12w.sh
-rw-r--r--@ 1 root  wheel  14623 Nov  8 15:21 m12w-natif.ppd
drwxr-xr-x@ 5 root  wheel    160 Nov  8 15:21 systeme
-rwxr-xr-x@ 1 root  wheel   9007 Nov  8 15:21 uninstall.sh
rc=0

==== 3. le binaire INSTALLE
($ lpstat -l -p : bloc de configuration omis)
APRES install.sh :
$ xattr -l /Library/Printers/pilote-hp-m12w/rastertom12w
rc=0
$ xattr -l /Library/Printers/pilote-hp-m12w/uninstall.sh
com.apple.provenance: 
rc=0
$ codesign -dvv /Library/Printers/pilote-hp-m12w/rastertom12w
Executable=/Library/Printers/pilote-hp-m12w/rastertom12w
Identifier=rastertom12w
Format=Mach-O thin (arm64)
CodeDirectory v=20400 size=1093 flags=0x20002(adhoc,linker-signed) hashes=31+0 location=embedded
Signature=adhoc
Info.plist=not bound
TeamIdentifier=not set
Sealed Resources=none
Internal requirements=none
rc=0
$ codesign --verify --strict --verbose=2 /Library/Printers/pilote-hp-m12w/rastertom12w
/Library/Printers/pilote-hp-m12w/rastertom12w: valid on disk
/Library/Printers/pilote-hp-m12w/rastertom12w: satisfies its Designated Requirement
rc=0
$ shasum -a 256 /Library/Printers/pilote-hp-m12w/rastertom12w
397f2af55bed73642dd09ffcadaefc4b89e9bb19f97af72b351003faac3369dd  /Library/Printers/pilote-hp-m12w/rastertom12w
rc=0
$ spctl --assess --type execute -vv /Library/Printers/pilote-hp-m12w/rastertom12w
/Library/Printers/pilote-hp-m12w/rastertom12w: rejected
rc=3
$ lpstat -v
device for HP_LaserJet_Pro_M12w_natif: socket://127.0.0.1:9100
rc=0
$ lpstat -p HP_LaserJet_Pro_M12w_natif
printer HP_LaserJet_Pro_M12w_natif is idle.  enabled since Sun Nov  8 20:41:47 2026
rc=0

==== 3b. EXTENSION : quarantaine posee A LA MAIN sur le binaire INSTALLE (hypothese, pas ce que fait install.sh)
$ sudo -n xattr -w com.apple.quarantine 0083;6af0de8a;Safari;ABBF2815-DD8E-4A9D-B51A-E21DF047AC04 /Library/Printers/pilote-hp-m12w/rastertom12w
rc=0
$ xattr -l /Library/Printers/pilote-hp-m12w/rastertom12w
com.apple.quarantine: 0083;6af0de8a;Safari;ABBF2815-DD8E-4A9D-B51A-E21DF047AC04
rc=0

==== 4. travail factice : lp vers l'ecouteur 127.0.0.1:9100
$ lp -d HP_LaserJet_Pro_M12w_natif -o PageSize=A4 ~/gk/trois-pages-A4.pdf
request id is HP_LaserJet_Pro_M12w_natif-16 (1 file(s))
rc=0
attente : 120 s ; travaux encore en file : 1

==== 4b. BLOCAGE du travail d'impression (le script intitule ce bloc « installation » : c'est le travail 'lp' qui n'a pas fini)
processus encore vivants (utilisateur pid ppid etat duree commande) :
journal : invite et verdict de Gatekeeper (CoreServicesUIAgent, syspolicyd) :
2026-11-08 20:41:46.608 I  syspolicyd[235:31aa] [com.apple.syspolicy:default] ticket not available: <private>
2026-11-08 20:41:46.608 I  syspolicyd[235:31aa] [com.apple.syspolicy.exec:default] GK evaluateScanResultPackage: PST: (path: 821f82e33a9f095), (team: (null)), (id: (null)), (bundle_id: NOT_A_BUNDLE), …
2026-11-08 20:41:46.622 I  syspolicyd[235:31aa] [com.apple.syspolicy.exec:default] GK evaluateScanResultPackage: PST: (path: 821f82e33a9f095), (team: (null)), (id: (null)), (bundle_id: (null)), ScanRe…
2026-11-08 20:41:46.630 I  syspolicyd[235:31aa] [com.apple.syspolicy.exec:default] GK evaluateScanResultPackage: PST: (path: 821f82e33a9f095), (team: (null)), (id: (null)), (bundle_id: (null)), ScanRe…
2026-11-08 20:41:46.780 I  syspolicyd[235:31aa] [com.apple.syspolicy.exec:default] GK process assessment: <private> <-- (<private>, <private>)
2026-11-08 20:41:46.792 I  syspolicyd[235:3062] [com.apple.syspolicy.exec:default] Unsigned code in: PST: (path: 90ab6d92dfeef04e), (team: (null)), (id: (null)), (bundle_id: (null))
2026-11-08 20:41:46.792 I  syspolicyd[235:3062] [com.apple.syspolicy.exec:default] Checking legacy notarization
2026-11-08 20:41:46.822 I  syspolicyd[235:2aa5] [com.apple.syspolicy:default] ticket not available: <private>
2026-11-08 20:41:46.827 Df syspolicyd[235:2aa5] [com.apple.syspolicy.exec:default] GK evaluateScanResult: 2, PST: (path: 90ab6d92dfeef04e), (team: (null)), (id: (null)), (bundle_id: NOT_A_BUNDLE), 0, …
2026-11-08 20:41:46.827 I  syspolicyd[235:3061] [com.apple.syspolicy.exec:default] GK eval - was allowed: 0, show prompt: 1
2026-11-08 20:41:46.827 I  kernel[0:31ba] (AppleSystemPolicy) evaluation result: 24, script, allowed, cache,  1794170506, 7, 7, a8ab2a0c93837b0f, 0, /tmp/PKInstallSandbox.Uyw71Z/Scripts/fr.atelier-sam…
2026-11-08 20:41:46.838 I  syspolicyd[235:2aa5] [com.apple.syspolicy.exec:default] GK process assessment: <private> <-- (<private>, <private>)
2026-11-08 20:41:46.839 I  syspolicyd[235:31aa] [com.apple.syspolicy.exec:default] Unsigned code in: PST: (path: 19ba8e46b0ed6cee), (team: (null)), (id: (null)), (bundle_id: (null))
2026-11-08 20:41:46.839 I  syspolicyd[235:31aa] [com.apple.syspolicy.exec:default] Checking legacy notarization
2026-11-08 20:41:46.868 I  syspolicyd[235:3061] [com.apple.syspolicy:default] ticket not available: <private>
2026-11-08 20:41:46.870 Df syspolicyd[235:3062] [com.apple.syspolicy.exec:default] GK evaluateScanResult: 2, PST: (path: 19ba8e46b0ed6cee), (team: (null)), (id: (null)), (bundle_id: NOT_A_BUNDLE), 0, …
2026-11-08 20:41:46.870 I  syspolicyd[235:2aa5] [com.apple.syspolicy.exec:default] GK eval - was allowed: 0, show prompt: 1
2026-11-08 20:41:46.870 I  kernel[0:31c5] (AppleSystemPolicy) evaluation result: 25, script, allowed, cache,  1794170506, 7, 7, a8ab2a0c93837b0f, 0, /usr/local/pilote-hp-m12w-mesure/packaging/install.sh
2026-11-08 20:41:46.890 I  syspolicyd[235:3062] [com.apple.syspolicy.exec:default] GK process assessment: <private> <-- (<private>, <private>)
2026-11-08 20:41:46.922 I  syspolicyd[235:2aa5] [com.apple.syspolicy:default] ticket not available: <private>
2026-11-08 20:41:46.933 Df syspolicyd[235:31aa] [com.apple.syspolicy.exec:default] GK evaluateScanResult: 2, PST: (path: f47546b31fe78412), (team: (null)), (id: rastertom12w), (bundle_id: NOT_A_BUNDLE…
2026-11-08 20:41:46.933 I  syspolicyd[235:3061] [com.apple.syspolicy.exec:default] GK eval - was allowed: 0, show prompt: 1
2026-11-08 20:41:46.933 I  kernel[0:31dd] (AppleSystemPolicy) evaluation result: 26, exec, allowed, cache,  1794170506, 0, 0, a8ab2a0c93837b0f, 0, /usr/local/pilote-hp-m12w-mesure/build/rastertom12w
2026-11-08 20:41:48.763 I  syspolicyd[235:32e2] [com.apple.syspolicy:default] ticket not available: <private>
2026-11-08 20:41:49.987 I  syspolicyd[235:2aa5] [com.apple.syspolicy.exec:default] GK process assessment: <private> <-- (<private>, <private>)
2026-11-08 20:41:50.024 I  syspolicyd[235:31aa] [com.apple.syspolicy:default] ticket not available: <private>
2026-11-08 20:41:50.067 I  syspolicyd[235:32e2] [com.apple.syspolicy:default] ticket not available: <private>
2026-11-08 20:41:50.110 Df syspolicyd[235:3061] [com.apple.syspolicy.exec:default] GK evaluateScanResult: 0, PST: (path: e3f9377518802ed6), (team: (null)), (id: rastertom12w), (bundle_id: NOT_A_BUNDLE…
2026-11-08 20:41:50.110 I  syspolicyd[235:3061] [com.apple.syspolicy.exec:default] GK eval - was allowed: 0, show prompt: 1
$ sudo -n cancel -a HP_LaserJet_Pro_M12w_natif
rc=0
processus vus pendant le travail (utilisateur pid ppid etat commande ; ps -axo, echantillonne a 20 ms) :
(l'ecouteur tourne encore : je l'arrete, pid 3278)
$ lpstat -W completed -o HP_LaserJet_Pro_M12w_natif
HP_LaserJet_Pro_M12w_natif-16 admin             9216   Sun Nov  8 20:43:53 2026
rc=0
($ lpstat -l -p : bloc de configuration omis)
octets recus par l'ecouteur : 0
occurrences de '@PJL' : 0 ; de 'JZJZ' (debut du ZjStream, apres '@PJL ENTER LANGUAGE=ZJS') : 0
lignes @PJL lisibles :
journal de l'ecouteur :
ecouteur: pret sur 127.0.0.1:9100

==== 5. error_log de cupsd (nouveau depuis le debut de la cellule)
lignes nouvelles : 3723
lignes pertinentes (filtre lance, etats, refus, echec) :
D [08/Nov/2026:20:41:49 +0000] [Job 16] /Library/Printers/pilote-hp-m12w/rastertom12w (application/vnd.cups-raster to printer/HP_LaserJet_Pro_M12w_natif, cost 100)
I [08/Nov/2026:20:41:49 +0000] [Job 16] Started filter /usr/libexec/cups/filter/cgpdftoraster (PID 3285)
I [08/Nov/2026:20:41:49 +0000] [Job 16] Started filter /Library/Printers/pilote-hp-m12w/rastertom12w (PID 3286)
I [08/Nov/2026:20:41:49 +0000] [Job 16] Started backend /usr/libexec/cups/backend/socket (PID 3287)
D [08/Nov/2026:20:43:53 +0000] [Job 16] PID 3286 (/Library/Printers/pilote-hp-m12w/rastertom12w) was terminated normally with signal 15.
D [08/Nov/2026:20:43:53 +0000] [Job 16] PID 3287 (/usr/libexec/cups/backend/socket) was terminated normally with signal 15.
D [08/Nov/2026:20:43:53 +0000] [Job 16] PID 3285 (/usr/libexec/cups/filter/cgpdftoraster) exited with no errors.
nombre de lignes WARN/ERROR (E ou W en premier champ) : 2

==== 6. journal unifie (syspolicyd, amfid, kernel : ce qui parle de rastertom12w)
$ log show --start '2026-11-08 20:41:46' --info --predicate 'process == "syspolicyd"' | grep -c . ; puis lignes avec rastertom12w
rc=0 ; lignes : 525 ; lignes avec rastertom12w : 8
2026-11-08 20:41:46.932 I  syspolicyd[235:3061] [com.apple.syspolicy.exec:default] scan finished, waking up any waiters: PST: (path: f47546b31fe78412), (team: (null)), (id: rastertom12w), (bundle_id: …
2026-11-08 20:41:46.933 Df syspolicyd[235:31aa] [com.apple.syspolicy.exec:default] GK evaluateScanResult: 2, PST: (path: f47546b31fe78412), (team: (null)), (id: rastertom12w), (bundle_id: NOT_A_BUNDLE…
2026-11-08 20:41:46.933 Df syspolicyd[235:31aa] [com.apple.syspolicy.exec:default] Found provenance data on target: TA(af4268c19083b8c6, 2), PST: (path: f47546b31fe78412), (team: (null)), (id: rastert…
2026-11-08 20:41:50.110 I  syspolicyd[235:3061] [com.apple.syspolicy.exec:default] scan finished, waking up any waiters: PST: (path: e3f9377518802ed6), (team: (null)), (id: rastertom12w), (bundle_id: …
2026-11-08 20:41:50.110 Df syspolicyd[235:3061] [com.apple.syspolicy.exec:default] GK evaluateScanResult: 0, PST: (path: e3f9377518802ed6), (team: (null)), (id: rastertom12w), (bundle_id: NOT_A_BUNDLE…
2026-11-08 20:41:50.111 Df syspolicyd[235:3061] [com.apple.syspolicy.exec:default] Prompt shown (7, 0), waiting for response: PST: (path: e3f9377518802ed6), (team: (null)), (id: rastertom12w), (bundle…
$ log show --start '2026-11-08 20:41:46' --info --predicate 'process == "amfid"' | grep -c . ; puis lignes avec rastertom12w
rc=0 ; lignes : 1 ; lignes avec rastertom12w : 0
$ log show --start '2026-11-08 20:41:46' --info --predicate 'eventMessage CONTAINS[c] "rastertom12w"' | grep -c . ; puis lignes avec rastertom12w
rc=0 ; lignes : 17 ; lignes avec rastertom12w : 16
2026-11-08 20:41:46.889 Df kernel[0:31dc] (AppleMobileFileIntegrity) AMFI: '/usr/local/pilote-hp-m12w-mesure/build/rastertom12w' has no CMS blob?
2026-11-08 20:41:46.889 Df kernel[0:31dc] (AppleMobileFileIntegrity) AMFI: '/usr/local/pilote-hp-m12w-mesure/build/rastertom12w': Unrecoverable CT signature issue, bailing out.

==== 7. ce que l'interface afficherait (pas d'ecran dans la VM : --no-graphics ; indices indirects seulement)
  235 /usr/libexec/syspolicyd
 3299 CoreServicesUIAgent
2026-11-08 20:41:50.126 A  CoreServicesUIAgent[3299:3334] (libsystem_info.dylib) Retrieve User by ID
2026-11-08 20:41:50.128 Df CoreServicesUIAgent[3299:3334] [com.apple.xpc:connection] [0x10542d6d0] activating connection: mach=true listener=false peer=false name=com.apple.cfprefsd.daemon
2026-11-08 20:41:50.128 Df CoreServicesUIAgent[3299:3335] [com.apple.xpc:connection] [0x10542f0a0] activating connection: mach=true listener=false peer=false name=com.apple.cfprefsd.agent
2026-11-08 20:41:50.130 A  CoreServicesUIAgent[3299:3335] (CoreFoundation) Loading Preferences From User CFPrefsD
2026-11-08 20:41:50.130 Df CoreServicesUIAgent[3299:3334] [com.apple.xpc:connection] [0x105430130] activating connection: mach=true listener=false peer=false name=com.apple.distributed_notifications@Uv3
2026-11-08 20:41:50.130 Df CoreServicesUIAgent[3299:3334] [com.apple.xpc:connection] [0x7b3cc60000] activating connection: mach=true listener=false peer=false name=com.apple.pasteboard.1
2026-11-08 20:41:50.134 Df CoreServicesUIAgent[3299:3334] [com.apple.AppKit:AutomaticTermination] void _NSDisableAutomaticTerminationAndLog(NSString *) No windows open yet
2026-11-08 20:41:50.135 A  CoreServicesUIAgent[3299:3334] (TCC) TCCAccessRequest() IPC
screencapture rc=1 (sans affichage : echec attendu) -> interface : NON OBSERVEE

==== 8. (désinstallation de la copie posée : omise ici)
```

### 8.e02 : signature=devid quarantaine=non voie=pkg gatekeeper=on quarantaine-sur-binaire-installe=oui

```text

==== cellule e02 : signature=devid quarantaine=non voie=pkg gatekeeper=on quarantaine-sur-binaire-installe=oui

==== 0. remise a zero (avant la cellule)
$ sudo -n spctl --global-enable
rc=0
$ spctl --status
assessments enabled
rc=0
error_log vide avant la cellule ; debut = 2026-11-08 20:44:05

==== 1. paquet : copie et quarantaine
$ pkgutil --check-signature p.pkg
Package "p.pkg":
   Status: no signature
rc=1
$ xattr -l p.pkg
rc=0

==== 2. installation : sudo installer -pkg p.pkg -target /
$ /usr/sbin/installer -pkg ./p.pkg -target / -verbose   [borne : 180 s]
installer: Package name is p
installer: Upgrading at base path /
installer: Finishing the Installation….....
installer: The software was successfully installed......
installer: The upgrade was successful.
rc=0
journal du postinstall :
$ sudo cat /var/tmp/m12w-postinstall.log
postinstall 2026-11-08T20:44:07Z uid=0 SUDO_USER=<utilisateur de la console>
file HP            : (aucune : rien à copier ni à protéger)
périphérique       : socket://127.0.0.1:9100… (imposé par --uri)
dossier du filtre  : /Library/Printers/pilote-hp-m12w
file neuve         : HP_LaserJet_Pro_M12w_natif
version            : 0.0.0-mesure-gatekeeper
lpadmin: Printer drivers are deprecated and will stop working in a future version of CUPS.

OK : file « HP_LaserJet_Pro_M12w_natif » prête.
Essai : lp -d HP_LaserJet_Pro_M12w_natif -o PageSize=A4 <fichier.pdf>      Retrait : sudo /Library/Printers/pilote-hp-m12w/uninstall.sh
install.sh rc=0
rc=0
charge utile posee par installer (le binaire de l'arbre, AVANT que install.sh le copie) :
$ xattr -l /usr/local/pilote-hp-m12w-mesure/build/rastertom12w
rc=0
$ xattr -l /usr/local/pilote-hp-m12w-mesure/packaging/install.sh
rc=0
$ ls -la /usr/local/pilote-hp-m12w-mesure/packaging
total 176
drwxr-xr-x@ 8 root  wheel    256 Nov  8 15:21 .
drwxr-xr-x@ 5 root  wheel    160 Nov  8 15:21 ..
-rwxr-xr-x@ 1 root  wheel  17960 Nov  8 15:21 diagnostic.sh
-rwxr-xr-x  1 root  wheel  13506 Nov  8 15:21 install.sh
-rw-r--r--@ 1 root  wheel  20733 Nov  8 15:21 lib-m12w.sh
-rw-r--r--@ 1 root  wheel  14623 Nov  8 15:21 m12w-natif.ppd
drwxr-xr-x@ 5 root  wheel    160 Nov  8 15:21 systeme
-rwxr-xr-x@ 1 root  wheel   9007 Nov  8 15:21 uninstall.sh
rc=0

==== 3. le binaire INSTALLE
($ lpstat -l -p : bloc de configuration omis)
APRES install.sh :
$ xattr -l /Library/Printers/pilote-hp-m12w/rastertom12w
rc=0
$ xattr -l /Library/Printers/pilote-hp-m12w/uninstall.sh
com.apple.provenance: 
rc=0
$ codesign -dvv /Library/Printers/pilote-hp-m12w/rastertom12w
Executable=/Library/Printers/pilote-hp-m12w/rastertom12w
Identifier=rastertom12w
Format=Mach-O thin (arm64)
CodeDirectory v=20500 size=440 flags=0x10000(runtime) hashes=8+2 location=embedded
Signature size=4674
Authority=Developer ID Application: <NOM> (<TEAMID>)
Authority=Developer ID Certification Authority
Authority=Apple Root CA
Signed Time=Nov 8, 2026 at 3:20:57 PM
Info.plist=not bound
TeamIdentifier=<TEAMID>
Runtime Version=27.2.0
Sealed Resources=none
Internal requirements count=1 size=172
Total signatures=1
Chosen signature=1
rc=0
$ codesign --verify --strict --verbose=2 /Library/Printers/pilote-hp-m12w/rastertom12w
/Library/Printers/pilote-hp-m12w/rastertom12w: valid on disk
/Library/Printers/pilote-hp-m12w/rastertom12w: satisfies its Designated Requirement
rc=0
$ shasum -a 256 /Library/Printers/pilote-hp-m12w/rastertom12w
0fc669127c0ceb237279d4cefd9464ac3ac64cd9ed4567d13b5a8d82e9fa6268  /Library/Printers/pilote-hp-m12w/rastertom12w
rc=0
$ spctl --assess --type execute -vv /Library/Printers/pilote-hp-m12w/rastertom12w
/Library/Printers/pilote-hp-m12w/rastertom12w: rejected
source=Unnotarized Developer ID
origin=Developer ID Application: <NOM> (<TEAMID>)
rc=3
$ lpstat -v
device for HP_LaserJet_Pro_M12w_natif: socket://127.0.0.1:9100
rc=0
$ lpstat -p HP_LaserJet_Pro_M12w_natif
printer HP_LaserJet_Pro_M12w_natif is idle.  enabled since Sun Nov  8 20:44:07 2026
rc=0

==== 3b. EXTENSION : quarantaine posee A LA MAIN sur le binaire INSTALLE (hypothese, pas ce que fait install.sh)
$ sudo -n xattr -w com.apple.quarantine 0083;6af0df15;Safari;FB4C6CA1-B625-4ECE-80E8-8A250CBE71C6 /Library/Printers/pilote-hp-m12w/rastertom12w
rc=0
$ xattr -l /Library/Printers/pilote-hp-m12w/rastertom12w
com.apple.quarantine: 0083;6af0df15;Safari;FB4C6CA1-B625-4ECE-80E8-8A250CBE71C6
rc=0

==== 4. travail factice : lp vers l'ecouteur 127.0.0.1:9100
$ lp -d HP_LaserJet_Pro_M12w_natif -o PageSize=A4 ~/gk/trois-pages-A4.pdf
request id is HP_LaserJet_Pro_M12w_natif-17 (1 file(s))
rc=0
attente : 120 s ; travaux encore en file : 1

==== 4b. BLOCAGE du travail d'impression (le script intitule ce bloc « installation » : c'est le travail 'lp' qui n'a pas fini)
processus encore vivants (utilisateur pid ppid etat duree commande) :
journal : invite et verdict de Gatekeeper (CoreServicesUIAgent, syspolicyd) :
2026-11-08 20:44:06.739 I  syspolicyd[235:4dfb] [com.apple.syspolicy:default] ticket not available: <private>
2026-11-08 20:44:06.739 I  syspolicyd[235:4df8] [com.apple.syspolicy.exec:default] GK evaluateScanResultPackage: PST: (path: 821f82e33a9f095), (team: (null)), (id: (null)), (bundle_id: NOT_A_BUNDLE), …
2026-11-08 20:44:06.772 I  syspolicyd[235:4dfb] [com.apple.syspolicy.exec:default] GK evaluateScanResultPackage: PST: (path: 821f82e33a9f095), (team: (null)), (id: (null)), (bundle_id: (null)), ScanRe…
2026-11-08 20:44:06.792 I  syspolicyd[235:4df8] [com.apple.syspolicy.exec:default] GK evaluateScanResultPackage: PST: (path: 821f82e33a9f095), (team: (null)), (id: (null)), (bundle_id: (null)), ScanRe…
2026-11-08 20:44:06.962 I  syspolicyd[235:4df8] [com.apple.syspolicy.exec:default] GK process assessment: <private> <-- (<private>, <private>)
2026-11-08 20:44:06.973 I  syspolicyd[235:4dfb] [com.apple.syspolicy.exec:default] Unsigned code in: PST: (path: 6f3c551e4285e5de), (team: (null)), (id: (null)), (bundle_id: (null))
2026-11-08 20:44:06.973 I  syspolicyd[235:4dfb] [com.apple.syspolicy.exec:default] Checking legacy notarization
2026-11-08 20:44:07.003 I  syspolicyd[235:3061] [com.apple.syspolicy:default] ticket not available: <private>
2026-11-08 20:44:07.007 Df syspolicyd[235:4dfb] [com.apple.syspolicy.exec:default] GK evaluateScanResult: 2, PST: (path: 6f3c551e4285e5de), (team: (null)), (id: (null)), (bundle_id: NOT_A_BUNDLE), 0, …
2026-11-08 20:44:07.007 I  syspolicyd[235:4df8] [com.apple.syspolicy.exec:default] GK eval - was allowed: 0, show prompt: 1
2026-11-08 20:44:07.007 I  kernel[0:4f22] (AppleSystemPolicy) evaluation result: 29, script, allowed, cache,  1794170647, 7, 7, a8ab2a0c93837b0f, 0, /tmp/PKInstallSandbox.SXbERD/Scripts/fr.atelier-sam…
2026-11-08 20:44:07.023 I  syspolicyd[235:4df8] [com.apple.syspolicy.exec:default] GK process assessment: <private> <-- (<private>, <private>)
2026-11-08 20:44:07.025 I  syspolicyd[235:4df8] [com.apple.syspolicy.exec:default] Unsigned code in: PST: (path: 19ba8e46b0ed6cee), (team: (null)), (id: (null)), (bundle_id: (null))
2026-11-08 20:44:07.025 I  syspolicyd[235:4df8] [com.apple.syspolicy.exec:default] Checking legacy notarization
2026-11-08 20:44:07.163 I  syspolicyd[235:4cd0] [com.apple.syspolicy:default] ticket not available: <private>
2026-11-08 20:44:07.166 Df syspolicyd[235:4df8] [com.apple.syspolicy.exec:default] GK evaluateScanResult: 2, PST: (path: 19ba8e46b0ed6cee), (team: (null)), (id: (null)), (bundle_id: NOT_A_BUNDLE), 0, …
2026-11-08 20:44:07.166 I  kernel[0:4f2a] (AppleSystemPolicy) evaluation result: 30, script, allowed, cache,  1794170647, 7, 7, a8ab2a0c93837b0f, 0, /usr/local/pilote-hp-m12w-mesure/packaging/install.sh
2026-11-08 20:44:07.166 I  syspolicyd[235:4cd0] [com.apple.syspolicy.exec:default] GK eval - was allowed: 0, show prompt: 1
2026-11-08 20:44:07.205 I  syspolicyd[235:4cd0] [com.apple.syspolicy.exec:default] GK process assessment: <private> <-- (<private>, <private>)
2026-11-08 20:44:07.344 I  syspolicyd[235:4dfb] [com.apple.syspolicy:default] ticket not available: <private>
2026-11-08 20:44:07.359 Df syspolicyd[235:4cd0] [com.apple.syspolicy.exec:default] GK evaluateScanResult: 2, PST: (path: f47546b31fe78412), (team: <TEAMID>), (id: rastertom12w), (bundle_id: NOT_A_BUND…
2026-11-08 20:44:07.360 I  syspolicyd[235:4df8] [com.apple.syspolicy.exec:default] GK eval - was allowed: 0, show prompt: 1
2026-11-08 20:44:07.360 I  kernel[0:4f43] (AppleSystemPolicy) evaluation result: 31, exec, allowed, cache,  1794170647, 0, 0, a8ab2a0c93837b0f, 0, /usr/local/pilote-hp-m12w-mesure/build/rastertom12w
2026-11-08 20:44:09.193 I  syspolicyd[235:4dfb] [com.apple.syspolicy:default] ticket not available: <private>
2026-11-08 20:44:10.530 I  syspolicyd[235:4df8] [com.apple.syspolicy.exec:default] GK process assessment: <private> <-- (<private>, <private>)
2026-11-08 20:44:10.566 I  syspolicyd[235:4df8] [com.apple.syspolicy:default] ticket not available: <private>
2026-11-08 20:44:10.605 I  syspolicyd[235:4df8] [com.apple.syspolicy:default] ticket not available: <private>
2026-11-08 20:44:10.720 Df syspolicyd[235:4df7] [com.apple.syspolicy.exec:default] GK evaluateScanResult: 0, PST: (path: e3f9377518802ed6), (team: <TEAMID>), (id: rastertom12w), (bundle_id: NOT_A_BUND…
2026-11-08 20:44:10.720 I  syspolicyd[235:4df7] [com.apple.syspolicy.exec:default] GK eval - was allowed: 0, show prompt: 1
$ sudo -n cancel -a HP_LaserJet_Pro_M12w_natif
rc=0
processus vus pendant le travail (utilisateur pid ppid etat commande ; ps -axo, echantillonne a 20 ms) :
(l'ecouteur tourne encore : je l'arrete, pid 6354)
$ lpstat -W completed -o HP_LaserJet_Pro_M12w_natif
HP_LaserJet_Pro_M12w_natif-17 admin             9216   Sun Nov  8 20:46:16 2026
rc=0
($ lpstat -l -p : bloc de configuration omis)
octets recus par l'ecouteur : 0
occurrences de '@PJL' : 0 ; de 'JZJZ' (debut du ZjStream, apres '@PJL ENTER LANGUAGE=ZJS') : 0
lignes @PJL lisibles :
journal de l'ecouteur :
ecouteur: pret sur 127.0.0.1:9100

==== 5. error_log de cupsd (nouveau depuis le debut de la cellule)
lignes nouvelles : 1329
lignes pertinentes (filtre lance, etats, refus, echec) :
D [08/Nov/2026:20:46:16 +0000] [Job 17] PID 6362 (/Library/Printers/pilote-hp-m12w/rastertom12w) was terminated normally with signal 15.
D [08/Nov/2026:20:46:16 +0000] [Job 17] PID 6363 (/usr/libexec/cups/backend/socket) was terminated normally with signal 15.
D [08/Nov/2026:20:46:16 +0000] [Job 17] PID 6361 (/usr/libexec/cups/filter/cgpdftoraster) exited with no errors.
nombre de lignes WARN/ERROR (E ou W en premier champ) : 1

==== 6. journal unifie (syspolicyd, amfid, kernel : ce qui parle de rastertom12w)
$ log show --start '2026-11-08 20:44:05' --info --predicate 'process == "syspolicyd"' | grep -c . ; puis lignes avec rastertom12w
rc=0 ; lignes : 590 ; lignes avec rastertom12w : 8
2026-11-08 20:44:07.359 I  syspolicyd[235:4cd0] [com.apple.syspolicy.exec:default] scan finished, waking up any waiters: PST: (path: f47546b31fe78412), (team: <TEAMID>), (id: rastertom12w), (bundle_id…
2026-11-08 20:44:07.359 Df syspolicyd[235:4cd0] [com.apple.syspolicy.exec:default] GK evaluateScanResult: 2, PST: (path: f47546b31fe78412), (team: <TEAMID>), (id: rastertom12w), (bundle_id: NOT_A_BUND…
2026-11-08 20:44:07.359 Df syspolicyd[235:4cd0] [com.apple.syspolicy.exec:default] Found provenance data on target: TA(af4268c19083b8c6, 2), PST: (path: f47546b31fe78412), (team: <TEAMID>), (id: raste…
2026-11-08 20:44:10.720 I  syspolicyd[235:4dfb] [com.apple.syspolicy.exec:default] scan finished, waking up any waiters: PST: (path: e3f9377518802ed6), (team: <TEAMID>), (id: rastertom12w), (bundle_id…
2026-11-08 20:44:10.720 Df syspolicyd[235:4df7] [com.apple.syspolicy.exec:default] GK evaluateScanResult: 0, PST: (path: e3f9377518802ed6), (team: <TEAMID>), (id: rastertom12w), (bundle_id: NOT_A_BUND…
2026-11-08 20:44:10.721 Df syspolicyd[235:4df7] [com.apple.syspolicy.exec:default] Prompt shown (7, 0), waiting for response: PST: (path: e3f9377518802ed6), (team: <TEAMID>), (id: rastertom12w), (bund…
$ log show --start '2026-11-08 20:44:05' --info --predicate 'process == "amfid"' | grep -c . ; puis lignes avec rastertom12w
rc=0 ; lignes : 47 ; lignes avec rastertom12w : 2
2026-11-08 20:44:07.197 I  amfid[108:4c33] Entering OSX path for /usr/local/pilote-hp-m12w-mesure/build/rastertom12w
2026-11-08 20:44:10.526 I  amfid[108:4c33] Entering OSX path for /Library/Printers/pilote-hp-m12w/rastertom12w
$ log show --start '2026-11-08 20:44:05' --info --predicate 'eventMessage CONTAINS[c] "rastertom12w"' | grep -c . ; puis lignes avec rastertom12w
rc=0 ; lignes : 16 ; lignes avec rastertom12w : 15

==== 7. ce que l'interface afficherait (pas d'ecran dans la VM : --no-graphics ; indices indirects seulement)
  235 /usr/libexec/syspolicyd
 6377 CoreServicesUIAgent
2026-11-08 20:44:10.725 A  CoreServicesUIAgent[6377:50e1] (libsystem_info.dylib) Retrieve User by ID
2026-11-08 20:44:10.726 A  CoreServicesUIAgent[6377:50e1] (libsystem_info.dylib) Resolve user group list
2026-11-08 20:44:10.726 A  CoreServicesUIAgent[6377:50e1] (libsystem_info.dylib) Membership API: translate identifier
2026-11-08 20:44:10.756 A  CoreServicesUIAgent[6377:50e3] (libsystem_info.dylib) Retrieve User by ID
2026-11-08 20:44:10.761 Df CoreServicesUIAgent[6377:50e3] [com.apple.xpc:connection] [0x1028e16d0] activating connection: mach=true listener=false peer=false name=com.apple.cfprefsd.daemon
2026-11-08 20:44:10.761 Df CoreServicesUIAgent[6377:50e6] [com.apple.xpc:connection] [0x1028e30a0] activating connection: mach=true listener=false peer=false name=com.apple.cfprefsd.agent
2026-11-08 20:44:10.763 Df CoreServicesUIAgent[6377:50e3] [com.apple.xpc:connection] [0x1028e53a0] activating connection: mach=true listener=false peer=false name=com.apple.distributed_notifications@Uv3
2026-11-08 20:44:10.763 A  CoreServicesUIAgent[6377:50e6] (CoreFoundation) Loading Preferences From User CFPrefsD
screencapture rc=1 (sans affichage : echec attendu) -> interface : NON OBSERVEE

==== 8. (désinstallation de la copie posée : omise ici)
```

### 8.d02 : signature=none quarantaine=oui voie=archive gatekeeper=off quarantaine-sur-binaire-installe=non

```text

==== cellule d02 : signature=none quarantaine=oui voie=archive gatekeeper=off quarantaine-sur-binaire-installe=non

==== 0. remise a zero (avant la cellule)
$ sudo -n spctl --global-disable
Globally disabling the assessment system needs to be confirmed in System Settings.
rc=1
$ spctl --status
assessments enabled
rc=0
error_log vide avant la cellule ; debut = 2026-11-08 20:46:26
valeur de quarantaine posee : 0083;<horodatage hex>;Safari;<UUID>

==== 1. archive : copie, quarantaine, extraction
$ xattr -l a.tar.gz
com.apple.quarantine: 0083;6af0dfa2;Safari;EA32FFE0-0C8A-4F7A-AE8E-F014487BFF24
rc=0
$ tar xzf a.tar.gz
rc=0
(tar en ligne de commande a-t-il propage la quarantaine ? binaire extrait :)
$ xattr -l pilote-hp-m12w-mesure/build/rastertom12w
com.apple.quarantine: 0083;6af0dfa2;Safari;EA32FFE0-0C8A-4F7A-AE8E-F014487BFF24
rc=0
(simulation d'Archive Utility : quarantaine posee sur tout l'arbre extrait)
AVANT install.sh :
$ xattr -l pilote-hp-m12w-mesure/build/rastertom12w
com.apple.quarantine: 0083;6af0dfa2;Safari;EA32FFE0-0C8A-4F7A-AE8E-F014487BFF24
rc=0
$ xattr -l pilote-hp-m12w-mesure/packaging/install.sh
com.apple.quarantine: 0083;6af0dfa2;Safari;EA32FFE0-0C8A-4F7A-AE8E-F014487BFF24
rc=0

==== 2. installation : sudo packaging/install.sh --uri socket://127.0.0.1:9100
$ packaging/install.sh --uri socket://127.0.0.1:9100   [borne : 120 s]
rc=142

==== 2b. BLOCAGE : l'installation n'a pas fini apres le delai
processus encore vivants (utilisateur pid ppid etat duree commande) :
~/gk/gk-cell.sh: line 23:  9248 Alarm clock: 14         sudo -n perl -e 'alarm shift; exec @ARGV' "$secs" "$@" 2>&1
root              9264     1 S    02:00 /bin/bash packaging/install.sh --uri socket://127.0.0.1:9100
root              9265  9264 S    02:00 ~/gk/work/pilote-hp-m12w-mesure/build/rastertom12w
journal : invite et verdict de Gatekeeper (CoreServicesUIAgent, syspolicyd) :
2026-11-08 20:46:26.988 I  syspolicyd[235:69a9] [com.apple.syspolicy.exec:default] GK process assessment: <private> <-- (<private>, <private>)
2026-11-08 20:46:26.999 I  syspolicyd[235:69a9] [com.apple.syspolicy.exec:default] Unsigned code in: PST: (path: aa979f4ffaf267a1), (team: (null)), (id: (null)), (bundle_id: (null))
2026-11-08 20:46:26.999 I  syspolicyd[235:69a9] [com.apple.syspolicy.exec:default] Checking legacy notarization
2026-11-08 20:46:27.030 I  syspolicyd[235:69ab] [com.apple.syspolicy:default] ticket not available: <private>
2026-11-08 20:46:27.047 Df syspolicyd[235:68a6] [com.apple.syspolicy.exec:default] GK evaluateScanResult: 2, PST: (path: aa979f4ffaf267a1), (team: (null)), (id: (null)), (bundle_id: NOT_A_BUNDLE), 1, …
2026-11-08 20:46:27.049 I  kernel[0:6ad4] (AppleSystemPolicy) evaluation result: 34, script, allowed, cache,  1794170787, 7, 7, a8ab2a0c93837b0f, 0, ~/gk/work/pilote-hp-m12w-mesure/packaging/install.sh
2026-11-08 20:46:27.050 I  syspolicyd[235:69ab] [com.apple.syspolicy.exec:default] GK eval - was allowed: 0, show prompt: 1
2026-11-08 20:46:27.085 I  syspolicyd[235:68a6] [com.apple.syspolicy.exec:default] GK process assessment: <private> <-- (<private>, <private>)
2026-11-08 20:46:27.223 I  syspolicyd[235:69ab] [com.apple.syspolicy:default] ticket not available: <private>
2026-11-08 20:46:27.259 I  syspolicyd[235:69ab] [com.apple.syspolicy:default] ticket not available: <private>
2026-11-08 20:46:27.314 Df syspolicyd[235:68a6] [com.apple.syspolicy.exec:default] GK evaluateScanResult: 1, PST: (path: f66b646c22ea04c5), (team: (null)), (id: rastertom12w), (bundle_id: NOT_A_BUNDLE…
2026-11-08 20:46:27.314 I  syspolicyd[235:68a6] [com.apple.syspolicy.exec:default] GK eval - was allowed: 0, show prompt: 1
2026-11-08 20:46:27.451 A  CoreServicesUIAgent[9266:6aef] present code-evaluation prompt
restes tues dans l'invite : 9264 9265 

==== 3-4. binaire installe et travail factice : NON JOUES
(l'installation n'a pas abouti : pas de filtre installe a faire lancer par cupsd)
$ lpstat -v
lpstat: No destinations added.
rc=1
$ ls -la /Library/Printers/pilote-hp-m12w
ls: /Library/Printers/pilote-hp-m12w: No such file or directory
rc=1

==== 5. error_log de cupsd (nouveau depuis le debut de la cellule)
lignes nouvelles : 118
lignes pertinentes (filtre lance, etats, refus, echec) :
D [08/Nov/2026:20:47:47 +0000] cupsdAddEvent: server-stopped Scheduler shutting down normally.
nombre de lignes WARN/ERROR (E ou W en premier champ) : 0

==== 6. journal unifie (syspolicyd, amfid, kernel : ce qui parle de rastertom12w)
$ log show --start '2026-11-08 20:46:26' --info --predicate 'process == "syspolicyd"' | grep -c . ; puis lignes avec rastertom12w
rc=0 ; lignes : 248 ; lignes avec rastertom12w : 4
2026-11-08 20:46:27.314 I  syspolicyd[235:68a6] [com.apple.syspolicy.exec:default] scan finished, waking up any waiters: PST: (path: f66b646c22ea04c5), (team: (null)), (id: rastertom12w), (bundle_id: …
2026-11-08 20:46:27.314 Df syspolicyd[235:68a6] [com.apple.syspolicy.exec:default] GK evaluateScanResult: 1, PST: (path: f66b646c22ea04c5), (team: (null)), (id: rastertom12w), (bundle_id: NOT_A_BUNDLE…
2026-11-08 20:46:27.315 Df syspolicyd[235:68a6] [com.apple.syspolicy.exec:default] Prompt shown (7, 0), waiting for response: PST: (path: f66b646c22ea04c5), (team: (null)), (id: rastertom12w), (bundle…
$ log show --start '2026-11-08 20:46:26' --info --predicate 'process == "amfid"' | grep -c . ; puis lignes avec rastertom12w
rc=0 ; lignes : 1 ; lignes avec rastertom12w : 0
$ log show --start '2026-11-08 20:46:26' --info --predicate 'eventMessage CONTAINS[c] "rastertom12w"' | grep -c . ; puis lignes avec rastertom12w
rc=0 ; lignes : 9 ; lignes avec rastertom12w : 8
2026-11-08 20:46:27.084 Df kernel[0:6aea] (AppleMobileFileIntegrity) AMFI: '~/gk/work/pilote-hp-m12w-mesure/build/rastertom12w' has no CMS blob?
2026-11-08 20:46:27.084 Df kernel[0:6aea] (AppleMobileFileIntegrity) AMFI: '~/gk/work/pilote-hp-m12w-mesure/build/rastertom12w': Unrecoverable CT signature issue, bailing out.
2026-11-08 20:46:27.314 I  syspolicyd[235:68a6] [com.apple.syspolicy.exec:default] scan finished, waking up any waiters: PST: (path: f66b646c22ea04c5), (team: (null)), (id: rastertom12w), (bundle_id: …
2026-11-08 20:46:27.314 Df syspolicyd[235:68a6] [com.apple.syspolicy.exec:default] GK evaluateScanResult: 1, PST: (path: f66b646c22ea04c5), (team: (null)), (id: rastertom12w), (bundle_id: NOT_A_BUNDLE…
2026-11-08 20:46:27.315 Df syspolicyd[235:68a6] [com.apple.syspolicy.exec:default] Prompt shown (7, 0), waiting for response: PST: (path: f66b646c22ea04c5), (team: (null)), (id: rastertom12w), (bundle…

==== 7. ce que l'interface afficherait (pas d'ecran dans la VM : --no-graphics ; indices indirects seulement)
  235 /usr/libexec/syspolicyd
 9266 CoreServicesUIAgent
2026-11-08 20:46:27.335 A  CoreServicesUIAgent[9266:6aed] (libsystem_info.dylib) Retrieve User by ID
2026-11-08 20:46:27.340 Df CoreServicesUIAgent[9266:6aed] [com.apple.xpc:connection] [0x102e516d0] activating connection: mach=true listener=false peer=false name=com.apple.cfprefsd.daemon
2026-11-08 20:46:27.340 Df CoreServicesUIAgent[9266:6aee] [com.apple.xpc:connection] [0x102e530a0] activating connection: mach=true listener=false peer=false name=com.apple.cfprefsd.agent
2026-11-08 20:46:27.343 A  CoreServicesUIAgent[9266:6aee] (CoreFoundation) Loading Preferences From User CFPrefsD
2026-11-08 20:46:27.343 Df CoreServicesUIAgent[9266:6aed] [com.apple.xpc:connection] [0x102e54ea0] activating connection: mach=true listener=false peer=false name=com.apple.distributed_notifications@Uv3
2026-11-08 20:46:27.344 Df CoreServicesUIAgent[9266:6aed] [com.apple.xpc:connection] [0x79b6c60000] activating connection: mach=true listener=false peer=false name=com.apple.pasteboard.1
2026-11-08 20:46:27.350 Df CoreServicesUIAgent[9266:6aed] [com.apple.AppKit:AutomaticTermination] void _NSDisableAutomaticTerminationAndLog(NSString *) No windows open yet
2026-11-08 20:46:27.350 A  CoreServicesUIAgent[9266:6aed] (TCC) TCCAccessRequest() IPC
screencapture rc=1 (sans affichage : echec attendu) -> interface : NON OBSERVEE

==== 8. (désinstallation de la copie posée : omise ici)
```

### 8.t01 : `install(1)` recopie-t-il la quarantaine ?

```text
$ xattr -w com.apple.quarantine 0083;6af0ced0;Safari;00000000-0000-0000-0000-000000000000 f
rc=0
$ sudo install -o root -g wheel -m 0755 f g   (la commande de poser() dans lib-m12w.sh:279)
rc=0
$ xattr -l f
com.apple.quarantine: 0083;6af0ced0;Safari;00000000-0000-0000-0000-000000000000
$ xattr -l g
com.apple.quarantine: 0083;6af0ced0;Safari;00000000-0000-0000-0000-000000000000
rc=0
$ sudo mv -f g h ; xattr -l h
com.apple.quarantine: 0083;6af0ced0;Safari;00000000-0000-0000-0000-000000000000
```

### 8.t02 : politique `spctl --type install` sur le paquet non signé

```text
=== paquet non signe, SANS quarantaine
$ xattr -l p.pkg
rc=0
$ pkgutil --check-signature p.pkg
Package "p.pkg":
   Status: no signature
rc=1
$ spctl --assess --type install -vv p.pkg
p.pkg: rejected
source=no usable signature
rc=3
=== paquet non signe, AVEC quarantaine simulee
$ xattr -l p.pkg
com.apple.quarantine: 0083;6af0ced0;Safari;00000000-0000-0000-0000-000000000000
rc=0
$ spctl --assess --type install -vv p.pkg
p.pkg: rejected
source=no usable signature
rc=3
```

## 9. Rejouer

Le banc (scripts `gk-cell.sh`, `ecouteur.pl`, pilote d'invité, paquets d'essai) est dans un répertoire de travail éphémère, **hors du
dépôt** : seul ce document est livré. Pour rejouer, dans une VM `tart` cloner l'image tierce citée au §1, `sudo spctl --global-enable`,
poser `ecouteur.pl` sur `127.0.0.1:9100`, construire une archive et un paquet `pkgbuild` non signé à partir de `b4524de`
(binaire signé selon §3), et, pour la quarantaine : `xattr -w com.apple.quarantine "0083;$(printf %x "$(date +%s)");Safari;$(uuidgen)" <archive-ou-pkg>`.
