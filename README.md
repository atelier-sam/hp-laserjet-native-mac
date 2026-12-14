# pilote-hp-m12w

Filtre CUPS **natif arm64** (`rastertom12w`) pour la HP LaserJet Pro M12w en USB, pour que l'imprimante survive à la
fin de Rosetta (macOS 28, ~sept. 2027). Le filtre d'origine de HP (`rastertozjs`, `usbink`) n'existe qu'en
x86_64/i386 ; macOS 27 a retiré Rosetta par défaut.

Ce projet remplace UNIQUEMENT le filtre `raster → ZjStream`. PDF → raster (`cgpdftoraster`) et l'envoi USB restent
ceux d'Apple.

## Statut

Le filtre produit le même flux que HP à l'octet (recto-verso manuel compris, sauf le nombre impair de pages, où HP plante et
où la page blanche finale est notre choix), à une ligne près : sous cupsd, quand le backend ouvre un canal retour, il ajoute
`@PJL ECHO <jeton>` pour s'assurer que l'imprimante répond (`docs/FORMAT-ZJS-M12W.md`). Il résiste aux entrées hostiles et
s'installe à côté de la file HP sans la toucher (`docs/INSTALL.md`). Le filtre lit aussi le canal retour de l'imprimante et en
fait des états CUPS (papier absent, porte ouverte, bourrage…).

Ce qui est vérifié, et ce qui ne l'est pas :

- **Vérifié** : identité à l'octet avec le filtre HP sur le jeu d'or (309 cas) et sur des bancs différentiels ; filtre éprouvé
  sur un vrai `cupsd`, sans imprimante (`packaging/systeme/verifier.sh`) ; un vrai document d'une page, recto simple, est sorti
  par la file native sur une M12w réelle ; états de l'imprimante mesurés sur la machine réelle.
- **Pas encore vérifié sur papier : le recto-verso manuel** (nombre impair de pages compris, où HP plante et où la page blanche finale
  est un choix de ce projet, sans oracle HP). Les tests le couvrent sans imprimante ; aucune feuille réelle n'a été retournée.
- **Pas encore essayé sur papier non plus** : la version **Rust** du filtre, que l'installeur pose par défaut (`make livre`). Le C
  reste la référence des bancs et le repli (`install.sh --binaire build/rastertom12w`).
- **Linux** (`tools/build-linux.sh`, Debian 12, gcc 12) : les cibles du filtre Rust (`test-rust`, `e2e-rust`, `golden-rust`) sont vertes
  (144 tests de bout en bout, 309 cas du jeu d'or identiques). Pour le filtre C de référence, `make test` y est vert à UNE vérification près,
  connue et non corrigée : `tests/unit/test_emit.c` ligne 1244 (`m12w_emit_channel_alive` ne lâche pas le canal retour sur un `POLLHUP`
  seul, ce que Linux rend et pas macOS). Le corriger change aussi le filtre Rust livré : le correctif attend l'essai sur papier.
- Pas de paquet signé ni notarisé : l'installation se fait par script (`docs/INSTALL.md`).

## Comment ça a été fait (interopérabilité, boîte noire)

Le flux ZjStream que produit le filtre HP a été déduit **par différences** : un même raster est présenté au filtre
HP avec un seul champ modifié à la fois, et on lit ce qui change dans la sortie. Seule la table des codes d'état de
l'imprimante (code PJL vers raison CUPS) a été lue par une analyse statique du binaire HP (désassemblage et lecture de ses
tables de données, rien d'exécuté), à des fins d'interopérabilité ; aucun code de HP n'est repris ni copié, seuls des faits le
sont. Le tramage (tuile 12×12, 3 seuils, 2 bits/pixel) et l'enveloppe sont reproduits à l'octet (`captures/`, `tests/golden/`).
Projet indépendant, non affilié à HP. Usage éprouvé sur l'imprimante de l'auteur seulement.

## Dossiers

| Dossier | Rôle |
|---|---|
| `docs/FORMAT-ZJS-M12W.md` | règles du flux, mesurées, avec leur preuve |
| `captures/` | sorties du filtre HP (l'oracle), par famille d'essais |
| `tests/golden/` | jeu d'or : raster d'entrée gelé + sortie HP attendue |
| `tests/entrees/` | PDF/PS d'entrée des essais |
| `tools/` | outils d'analyse et de gel (`capture-hp.sh`, `geler-golden.sh`, `zjsdump.py`…), construction et suite sous Linux (`build-linux.sh`) |
| `data/` | tables de seuils du tramage (extraites du filtre HP vivant) |
| `third_party/jbig/` | JBIG-KIT 2.1, un appel neutralisé (`PATCH.md`, vérifié par `make check-vendor`) |
| `packaging/` | installation sûre (`install.sh`, `uninstall.sh`), dérivation du PPD, épreuve système (`systeme/verifier.sh`) |
| `docs/INSTALL.md` | installer, désinstaller, vérifier, dépanner |

## Licence

GPL-2.0-ou-plus (`LICENSE`) : le dépôt embarque JBIG-KIT (Markus Kuhn, GPL-2.0-ou-plus).
