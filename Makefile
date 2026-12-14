# pilote-hp-m12w : filtre CUPS natif rastertom12w pour la HP LaserJet Pro M12w.
#
# Cibles : livre (le filtre LIVRÉ à l'installation : le Rust, build/livre/rastertom12w) · all (le filtre C, build/rastertom12w :
# la RÉFÉRENCE des bancs et le repli) · portes (LA porte de livraison) · test · sanitize (tests sous ASan+UBSan) · golden ·
# check-generated · check-vendor · diff-aides · differentiel (tirage complet C/Rust) · clean
#
# POURQUOI ces drapeaux : -Werror -Wconversion -Wshadow -Wformat=2 -fstack-protector-strong sont la barre de
# durcissement du projet (critère : aucun avertissement) ; ils valent pour NOTRE code. Le code tiers (third_party/) se compile
# sans avertissements : le correctif de JBIG-KIT laisse une fonction statique inutilisée (voir third_party/jbig/PATCH.md).

CC       ?= cc
PYTHON   ?= python3 -I
OPT      ?= -O2
# _DARWIN_C_SOURCE / _DEFAULT_SOURCE : <cups/cups.h> tire <netinet/ip.h>, qui veut les types BSD (u_int, u_char) que
# _POSIX_C_SOURCE seul cache. Chacun n'a d'effet que sur sa plateforme (macOS, glibc).
POSIX    := -D_POSIX_C_SOURCE=200809L -D_DARWIN_C_SOURCE -D_DEFAULT_SOURCE
WARN     := -Wall -Wextra -Werror -Wconversion -Wshadow -Wformat=2
HARDEN   := -fstack-protector-strong
# -MMD -MP : un .d par objet, pour qu'une modification d'un en-tête reconstruise ce qui en dépend (sans quoi un test
# vert pourrait tourner sur un objet périmé).
CFLAGS_N := -std=c11 $(POSIX) $(WARN) $(HARDEN) $(OPT) -MMD -MP -Isrc -Ithird_party/jbig
CFLAGS_V := -std=c11 $(OPT) -w -Ithird_party/jbig
LDLIBS   := -lcups

B        := build
SRC      := $(wildcard src/*.c)
OBJ      := $(patsubst src/%.c,$(B)/%.o,$(SRC))
OBJ_LIB  := $(filter-out $(B)/main.o,$(OBJ))
VENDOR   := $(B)/jbig.o $(B)/jbig_ar.o
BIN      := $(B)/rastertom12w
UNIT     := $(wildcard tests/unit/test_*.c)
UNIT_BIN := $(patsubst tests/unit/%.c,$(B)/%,$(UNIT))

.PHONY: all livre pkg portes portes-rust portes-rust-corps garde-temoin test e2e sanitize fuzz fuzz-smoke golden bench check-generated check-vendor clean diff-aides differentiel differentiel-bilan build-rust test-rust golden-rust triple triple-temoin triple-dossiers build-rust-x86 test-rust-x86 universel perf dossier-rust e2e-rust
.DEFAULT_GOAL := all

ifneq ($(wildcard src/main.c),)
all: $(BIN)
$(BIN): $(OBJ) $(VENDOR)
	$(CC) $(CFLAGS_N) -o $@ $^ $(LDLIBS)
else
all: $(OBJ) $(VENDOR)
	@echo "make: pas encore de src/main.c (P2) : objets compilés, binaire à venir"
endif

$(B)/%.o: src/%.c | $(B)
	$(CC) $(CFLAGS_N) -c -o $@ $<

$(B)/jbig.o: third_party/jbig/jbig.c | $(B)
	$(CC) $(CFLAGS_V) -c -o $@ $<
$(B)/jbig_ar.o: third_party/jbig/jbig_ar.c | $(B)
	$(CC) $(CFLAGS_V) -c -o $@ $<

$(B):
	mkdir -p $(B)

-include $(wildcard $(B)/*.d)

# LA porte : la seule commande qui dit « on peut livrer ». POURQUOI un nom unique : avec deux façons de lancer les tests
# (`make test` pour le C, `cargo` pour le Rust), l'une des deux finit par être oubliée et une livraison part sur du vert
# partiel. Toute vérification obligatoire s'ajoute DONC ici, jamais dans une consigne à part.
# Ordre : le C d'abord (`test`), puis le Rust. La branche Rust est lancée par une recette (pas un prérequis) : sous `make -j`,
# deux prérequis tourneraient EN MÊME TEMPS et deux suites lourdes l'une sur l'autre font rougir les tests chronométrés.
portes: test
	$(MAKE) --no-print-directory portes-rust

# Branche Rust (rust/) : mise en forme, lints refusés (-D warnings), tests, SANS réseau (--frozen --offline : aucune dépendance
# à télécharger, Cargo.lock ne bouge pas), puis `xtask verifier` : le PPD commité est celui que data/options-m12w.txt régénère,
# et ses formats sont ceux de PAPIERS[] dans src/page.c (docs/PPD.md). Un PPD retouché à la main ou une table qui a bougé d'un
# seul côté fait donc rougir la porte. Le même `xtask verifier` recoupe les plafonds de page et de ligne raster ainsi que la table
# DMPAPER de m12w-core avec le C (R7), et cherche le mot-clé `unsafe` dans le CODE de m12w-core et de xtask, et dans m12w-sys hors de ses fichiers de liaison
# listés (D10, D14 : le lint forbid/deny(unsafe_code) reste la défense, ce contrôle lit les sources et ne dépend d'aucun réglage). `xtask plancher` (D7) lit dans les exécutables de test des DEUX tranches le plancher de
# déploiement que l'éditeur de liens a écrit et exige 27.0.
# cargo n'est pas dans le PATH de cette machine (rustup de Homebrew, mesuré) : on prend celui du PATH, sinon ce chemin ;
# `CARGO=/autre/cargo make portes` remplace le tout. `cargo fmt` et `cargo clippy` sont des programmes voisins de `cargo` :
# s'ils ne sont pas dans le PATH, `cargo` ne les trouve pas (« no such command: fmt », mesuré) ; RUST_PATH y ajoute le dossier de
# `cargo` quand CARGO est un chemin.
CARGO      ?= $(or $(shell command -v cargo 2>/dev/null),/opt/homebrew/opt/rustup/bin/cargo)
RUST_PATH  = $(if $(findstring /,$(CARGO)),PATH="$(dir $(CARGO)):$$PATH" )
RUST_FLAGS := --frozen --offline

# LE GARDE MÉMOIRE (D26, docs/dev/RUST-ARCHITECTURE.md) : TOUT lancement lourd de ce périmètre passe par `$(GARDE) LIMITE_MO DELAI_S -- cmd`.
# POURQUOI dans le Makefile et pas dans une consigne : un test de chantier sans plafond a fait paniquer le Mac (51 puis 84 Go résidents,
# 10/11/2026), et un plafond « qu'on pense à poser » finit oublié ; ici la porte ne peut pas l'oublier, et
# tests/diff/test_garde_memoire.py lit `make -n` pour rougir le jour où une ligne cargo/xtask/unittest n'a plus le sien.
# POURQUOI un script à nous et pas un `runner` de `.cargo/config.toml` (alternative écartée) : un runner n'entoure que les binaires de test
# lancés par cargo, ni cargo lui-même, ni xtask, ni les bancs Python, et il change ce que cargo fait ; le garde enveloppe la COMMANDE, cargo
# reste cargo. Le garde somme la mémoire de l'ARBRE de la commande (groupe + descendants) toutes les 0,25 s et tue au-delà (SIGKILL au
# groupe) : voir l'en-tête de tools/garde-memoire.py pour les codes de sortie (97 mémoire, 98 délai, 99 garde).
# Les plafonds sont MESURÉS, pic observé x 2 au moins (le 10/11/2026, `make portes-rust` sous garde : pic de l'ARBRE entier 1,45 Go, pic d'une
# ligne `xtask` au plus 1,47 Go, d'un `cargo test` au plus 0,72 Go, des tests Python 0,12 Go) ; on ne les relève jamais pour faire
# passer une porte : un garde qui tue est un résultat à lire, pas un obstacle. Chaque plafond a un délai : un lancement sans fin est un lancement fou.
GARDE          = $(PYTHON) $(CURDIR)/tools/garde-memoire.py
GARDE_MO_CARGO ?= 2048
GARDE_S_CARGO  ?= 1800
GARDE_MO_PY    ?= 1024
GARDE_S_PY     ?= 900
GARDE_MO_E2E   ?= 2048
GARDE_S_E2E    ?= 1800
GARDE_MO_PORTE ?= 3072
GARDE_S_PORTE  ?= 3600
GARDE_MO_DIFF  ?= 3072
GARDE_S_DIFF   ?= 14400
GARDE_S_MODULE ?= 3600
# Travaux hostiles : l'arbre est xtask, deux aides C et DEUX filtres à la fois (pic mesuré 64 Mo sur 5 000 travaux) ; le délai porte sur 500 000 travaux.
GARDE_MO_HOSTILES ?= 1024
GARDE_MO_TEMOIN ?= 64

# Le DIFFÉRENTIEL C/Rust est dans cette porte, BORNÉ (DIFF_BORNE_N cas par module, graine fixe) : une faute d'octet du Rust ne
# passe pas la porte. Le tirage COMPLET (DIFF_N cas, >= 200 000 par module) est `make differentiel`, joué à la main avant une
# livraison. Les aides C (build/diff_*) sont construites AVANT : un test qui compare au C sans le C est un
# échec, jamais un saut silencieux (R8). `differentiel tous --controle` rejoue chaque module avec UN octet retourné côté Rust et
# exige que le différentiel le voie (contrôle positif, R16). `xtask jeu-d-or` est le différentiel TRIPLE : les pages ENTIÈRES des
# 375 cas gelés de tests/golden/ (309 M11-M13 + 66 P1100 et M1130/M1210, hors les 8 refus voulus) encodées par le C et par le Rust, comparées entre elles ET à la sortie gelée du filtre de HP
# (captures/) ; il tourne en entier dans la porte (quelques secondes) et son propre contrôle positif avec lui.
# `--reproductibilite` joue chaque aide DEUX fois sur le même tirage (la seconde avec la mémoire grattée) et exige des
# enregistrements identiques, entrée comme sortie : un générateur qui lit du tas non écrit fait jouer des cas différents à chaque
# lancement sans qu'aucun écart ne le dise (docs/dev/RUST-ARCHITECTURE.md, D15). La porte le joue sur les modules RAPIDES ; `jbig`
# (son corpus à la main seul coûte ~15 s, joué deux fois) ne le subit que dans `make differentiel`.
portes-rust: diff-aides build-rust livre
	$(GARDE) $(GARDE_MO_PORTE) $(GARDE_S_PORTE) -- $(MAKE) --no-print-directory portes-rust-corps

# Le corps de `portes-rust` : chaque ligne lourde porte SON garde (le global ci-dessus les enveloppe toutes). Interne : on lance `make portes-rust`.
portes-rust-corps:
	cd rust && $(RUST_PATH)$(GARDE) $(GARDE_MO_CARGO) $(GARDE_S_CARGO) -- $(CARGO) fmt --check
	$(GARDE) $(GARDE_MO_PY) $(GARDE_S_PY) -- $(PYTHON) -m unittest discover -s tests/diff -p 'test_*.py'
	cd rust && $(RUST_PATH)$(GARDE) $(GARDE_MO_CARGO) $(GARDE_S_CARGO) -- $(CARGO) clippy $(RUST_FLAGS) --all-targets -- -D warnings
	cd rust && $(RUST_PATH)$(GARDE) $(GARDE_MO_CARGO) $(GARDE_S_CARGO) -- $(CARGO) test $(RUST_FLAGS)
	cd rust && $(RUST_PATH)$(GARDE) $(GARDE_MO_CARGO) $(GARDE_S_CARGO) -- $(CARGO) test --release $(RUST_FLAGS)
	cd rust && $(RUST_PATH)$(GARDE) $(GARDE_MO_CARGO) $(GARDE_S_CARGO) -- $(CARGO) $(RUST_FLAGS) xtask verifier
	cd rust && $(RUST_PATH)$(GARDE) $(GARDE_MO_CARGO) $(GARDE_S_CARGO) -- $(CARGO) $(RUST_FLAGS) xtask plancher
	@test -x $(LIVRE)/rastertom12w || { echo "portes : $(LIVRE)/rastertom12w manque (make livre) : le banc du vérificateur serait sauté"; exit 1; }
	$(GARDE) $(GARDE_MO_PY) $(GARDE_S_PY) -- $(PYTHON) -m unittest discover -s tests/packaging -p 'test_verifier.py'
	cd rust && $(RUST_PATH)$(GARDE) $(GARDE_MO_DIFF) $(GARDE_S_CARGO) -- $(CARGO) $(RUST_FLAGS) xtask differentiel tous --cas $(DIFF_BORNE_N) --graine $(DIFF_GRAINE)
	cd rust && $(RUST_PATH)$(GARDE) $(GARDE_MO_DIFF) $(GARDE_S_CARGO) -- $(CARGO) $(RUST_FLAGS) xtask differentiel tous --controle
	cd rust && set -e; for m in $(DIFF_REPRO_PORTE); do $(RUST_PATH)$(GARDE) $(GARDE_MO_DIFF) $(GARDE_S_CARGO) -- $(CARGO) $(RUST_FLAGS) xtask differentiel $$m --cas $(DIFF_BORNE_N) --graine $(DIFF_GRAINE) --reproductibilite; done
	cd rust && set -e; for m in $(DIFF_REPRO_PORTE); do $(RUST_PATH)$(GARDE) $(GARDE_MO_DIFF) $(GARDE_S_CARGO) -- $(CARGO) $(RUST_FLAGS) xtask differentiel $$m --cas 1000 --graine $(DIFF_GRAINE) --reproductibilite --controle; done
	cd rust && $(RUST_PATH)$(GARDE) $(GARDE_MO_DIFF) $(GARDE_S_CARGO) -- $(CARGO) $(RUST_FLAGS) xtask jeu-d-or
	cd rust && $(RUST_PATH)$(GARDE) $(GARDE_MO_DIFF) $(GARDE_S_CARGO) -- $(CARGO) $(RUST_FLAGS) xtask jeu-d-or --controle
	cd rust && $(RUST_PATH)$(GARDE) $(GARDE_MO_DIFF) $(GARDE_S_CARGO) -- $(CARGO) $(RUST_FLAGS) xtask differentiel travail --travaux $(DIFF_TRAVAUX) --graine $(DIFF_GRAINE)
	cd rust && $(RUST_PATH)$(GARDE) $(GARDE_MO_DIFF) $(GARDE_S_CARGO) -- $(CARGO) $(RUST_FLAGS) xtask differentiel travail --controle
	cd rust && $(RUST_PATH)$(GARDE) $(GARDE_MO_HOSTILES) $(GARDE_S_CARGO) -- $(CARGO) $(RUST_FLAGS) xtask differentiel hostiles --cas $(DIFF_HOSTILES_BORNE) --graine $(DIFF_GRAINE)
	cd rust && $(RUST_PATH)$(GARDE) $(GARDE_MO_HOSTILES) $(GARDE_S_CARGO) -- $(CARGO) $(RUST_FLAGS) xtask differentiel hostiles --cas $(DIFF_HOSTILES_BORNE) --graine $(DIFF_GRAINE) --controle
	cd rust && $(RUST_PATH)$(GARDE) $(GARDE_MO_HOSTILES) $(GARDE_S_CARGO) -- $(CARGO) $(RUST_FLAGS) xtask differentiel hostiles --cas $(DIFF_HOSTILES_BORNE) --graine $(DIFF_GRAINE) --reproductibilite --controle

# Aides du différentiel (tests/diff/) : des exécutables EN MODE LOT liés au vrai C de src/ (et à la vraie libcups pour les
# options), dans build/. Elles n'entrent ni dans `all`, ni dans `test`, ni dans le chemin d'installation.
DIFF_MODULES := erreurs journal options ppd page raster tramage encode jbig zjs pjl job duplex spool flux ustatus states printer printer_trame
DIFF_BIN     := $(patsubst %,$(B)/diff_%,$(DIFF_MODULES))
# La sonde de disposition (D5, tests/diff/probe_sys.c) n'est PLUS construite ici : le test rust/m12w-sys/tests/disposition.rs la
# compile lui-même pour sa tranche, donc il passe aussi dans un export vierge où `make diff-aides` n'a jamais tourné.
DIFF_BORNE_N ?= 20000
# P3.6a : >= 500 000 cas COMPARÉS par famille dans `make differentiel` (la porte garde DIFF_BORNE_N : elle reste courte).
DIFF_N       ?= 500000
# Les TRAVAUX ENTIERS HOSTILES (`xtask differentiel hostiles`) lancent deux processus par travail (~150 travaux/s mesurés, deux ouvriers) :
# 500 000 travaux = ~55 minutes. Le nombre réellement COMPARÉ est celui du rapport.
DIFF_HOSTILES_N     ?= 500000
DIFF_HOSTILES_BORNE ?= 300
# La REPRODUCTIBILITÉ des travaux hostiles joue DEUX passes sur les deux binaires et ne garde que les `min(cas, REPRO_MAX)` premiers travaux
# (`REPRO_MAX` de rust/xtask/src/differentiel/hostiles.rs : 2 000, ~50 s) : demander plus ne joue pas plus, et le bilan exigerait alors un
# minimum que la campagne ne peut jamais atteindre. Cette valeur DOIT donc rester égale à `REPRO_MAX` (tests/diff/test_minimums_campagne.py
# le vérifie) ; le générateur et les deux filtres sont déterministes ou ne le sont pas, ce que 2 000 travaux entiers montrent aussi bien.
DIFF_HOSTILES_REPRO_N ?= 2000
# Où `make differentiel` écrit (et relit, pour reprendre) les rapports de campagne : un JSON par famille et par mode, plus celui du garde.
DIFF_CAMPAGNE ?= $(CURDIR)/build/campagne
DIFF_GRAINE  ?= 1
DIFF_REPRO_PORTE := erreurs journal options ppd page raster tramage zjs encode pjl job duplex spool flux ustatus states printer printer_trame
# `xtask differentiel travail` (P3.4, D18) rejoue le VRAI binaire build/rastertom12w : des travaux entiers du jeu d'or (triple avec HP) puis
# DIFF_TRAVAUX travaux ALÉATOIRES du banc. Dans la porte : la tranche entière (quelques dizaines de secondes) ; dans `make differentiel` :
# bornée par le TEMPS (DIFF_TRAVAIL_DUREE secondes, le nombre de travaux réellement joués est annoncé).
DIFF_TRAVAUX      ?= 500
DIFF_TRAVAIL_DUREE ?= 1800

$(B)/diff_%: tests/diff/diff_%.c tests/diff/diff.h tests/fuzz/fuzz.h tests/unit/hp_ppd.h tests/unit/rasgen.h $(OBJ_LIB) $(VENDOR) | $(B)
	$(CC) $(CFLAGS_N) -Itests/diff -Itests/fuzz -Itests/unit -o $@ $< $(OBJ_LIB) $(VENDOR) $(LDLIBS)

# `printer` est joué en DEUX variantes (D20, docs/dev/RUST-ARCHITECTURE.md) : la preuve de vie par l'ÉCHO (le défaut du C,
# M12W_PROBE_BY_ECHO = 1) et par la TRAME (-DM12W_PROBE_BY_ECHO=0). Le même diff_printer.c, construit deux fois : la seconde fois avec un
# printer.o compilé AUTREMENT (printer_trame.o, qui remplace printer.o à l'édition de liens) et un autre nom de protocole. L'aide refuse
# de répondre sous un nom qui n'est pas celui que le Rust lui demande (localiser_aide), donc l'une ne passe jamais pour l'autre.
$(B)/printer_trame.o: src/printer.c | $(B)
	$(CC) $(CFLAGS_N) -DM12W_PROBE_BY_ECHO=0 -c -o $@ $<

$(B)/diff_printer_trame: tests/diff/diff_printer.c tests/diff/diff.h tests/fuzz/fuzz.h $(B)/printer_trame.o $(filter-out $(B)/printer.o,$(OBJ_LIB)) $(VENDOR) | $(B)
	$(CC) $(CFLAGS_N) -DM12W_DIFF_NOM='"printer_trame"' -Itests/diff -Itests/fuzz -o $@ $< $(B)/printer_trame.o $(filter-out $(B)/printer.o,$(OBJ_LIB)) $(VENDOR) $(LDLIBS)

# genras fabrique les rasters des travaux du banc (tests/diff/banc-travaux.py, `xtask differentiel travail`) : il fait partie des aides.
diff-aides: $(DIFF_BIN) $(B)/genras $(BIN)

# Le tirage complet : DIFF_N cas par module (>= 500 000, P3.6a), graine DIFF_GRAINE, le corpus à la main et le corpus réel en plus, DEUX passes
# (reproductibilité), les travaux ENTIERS hostiles sur les deux binaires, puis le triple du jeu d'or et le banc `travail`.
# REPRENABLE (D27) : chaque famille écrit son rapport dans DIFF_CAMPAGNE ; une famille dont le rapport est conforme, au MÊME commit, arbre propre
# et mêmes paramètres, n'est pas rejouée (`xtask campagne deja`, qui lit le rapport). Un arrêt (un garde qui tue, un redémarrage) coûte donc
# la famille en cours, pas les précédentes. Chaque famille a SON garde et son rapport de garde (pic mesuré, durée, raison d'arrêt) ; le test de
# lignes lourdes veut le garde SUR la même ligne que `xtask`, d'où ces longues lignes.
# Hors `make portes` (durée) ; à rejouer avant toute livraison qui touche un module porté. `make differentiel-bilan` lit les rapports.
differentiel: diff-aides build-rust
	mkdir -p $(DIFF_CAMPAGNE)
	cd rust && set -e; for m in $(DIFF_MODULES); do if $(RUST_PATH)$(GARDE) $(GARDE_MO_PY) $(GARDE_S_PY) -- $(CARGO) $(RUST_FLAGS) xtask campagne deja $(DIFF_CAMPAGNE) $$m differentiel --cas $(DIFF_N) --graine $(DIFF_GRAINE); then :; else $(RUST_PATH)$(GARDE) $(GARDE_MO_DIFF) $(GARDE_S_MODULE) --rapport $(DIFF_CAMPAGNE)/$$m.garde.json -- $(CARGO) $(RUST_FLAGS) xtask differentiel $$m --cas $(DIFF_N) --graine $(DIFF_GRAINE) --campagne $(DIFF_CAMPAGNE); fi; done
	cd rust && set -e; for m in $(DIFF_MODULES); do if $(RUST_PATH)$(GARDE) $(GARDE_MO_PY) $(GARDE_S_PY) -- $(CARGO) $(RUST_FLAGS) xtask campagne deja $(DIFF_CAMPAGNE) $$m reproductibilite --cas $(DIFF_N) --graine $(DIFF_GRAINE); then :; else $(RUST_PATH)$(GARDE) $(GARDE_MO_DIFF) $(GARDE_S_MODULE) --rapport $(DIFF_CAMPAGNE)/$$m.repro.garde.json -- $(CARGO) $(RUST_FLAGS) xtask differentiel $$m --cas $(DIFF_N) --graine $(DIFF_GRAINE) --reproductibilite --campagne $(DIFF_CAMPAGNE); fi; done
	cd rust && if $(RUST_PATH)$(GARDE) $(GARDE_MO_PY) $(GARDE_S_PY) -- $(CARGO) $(RUST_FLAGS) xtask campagne deja $(DIFF_CAMPAGNE) hostiles differentiel --cas $(DIFF_HOSTILES_N) --graine $(DIFF_GRAINE); then :; else $(RUST_PATH)$(GARDE) $(GARDE_MO_HOSTILES) $(GARDE_S_DIFF) --rapport $(DIFF_CAMPAGNE)/hostiles.garde.json -- $(CARGO) $(RUST_FLAGS) xtask differentiel hostiles --cas $(DIFF_HOSTILES_N) --graine $(DIFF_GRAINE) --campagne $(DIFF_CAMPAGNE); fi
	cd rust && if $(RUST_PATH)$(GARDE) $(GARDE_MO_PY) $(GARDE_S_PY) -- $(CARGO) $(RUST_FLAGS) xtask campagne deja $(DIFF_CAMPAGNE) hostiles reproductibilite --cas $(DIFF_HOSTILES_REPRO_N) --graine $(DIFF_GRAINE); then :; else $(RUST_PATH)$(GARDE) $(GARDE_MO_HOSTILES) $(GARDE_S_DIFF) --rapport $(DIFF_CAMPAGNE)/hostiles.repro.garde.json -- $(CARGO) $(RUST_FLAGS) xtask differentiel hostiles --cas $(DIFF_HOSTILES_REPRO_N) --graine $(DIFF_GRAINE) --reproductibilite --campagne $(DIFF_CAMPAGNE); fi
	cd rust && $(RUST_PATH)$(GARDE) $(GARDE_MO_DIFF) $(GARDE_S_DIFF) -- $(CARGO) $(RUST_FLAGS) xtask jeu-d-or
	cd rust && $(RUST_PATH)$(GARDE) $(GARDE_MO_DIFF) $(GARDE_S_DIFF) -- $(CARGO) $(RUST_FLAGS) xtask differentiel travail --travaux 1000000 --duree-max $(DIFF_TRAVAIL_DUREE) --graine $(DIFF_GRAINE)
	$(MAKE) --no-print-directory differentiel-bilan

# Le BILAN de la campagne : une ligne par famille (demandés / comparés / écarts / paniques / durée / pic de mémoire du garde) et code 1 si un
# rapport manque, n'est pas conforme (D27 : demandés = comparés + refus voulus, zéro écart, zéro panique, zéro incident) ou compte moins que le minimum.
differentiel-bilan:
	cd rust && $(RUST_PATH)$(GARDE) $(GARDE_MO_PY) $(GARDE_S_PY) -- $(CARGO) $(RUST_FLAGS) xtask campagne bilan $(DIFF_CAMPAGNE) --minimum $(DIFF_N) $(foreach m,$(DIFF_MODULES),$(m):differentiel $(m):reproductibilite)
	cd rust && $(RUST_PATH)$(GARDE) $(GARDE_MO_PY) $(GARDE_S_PY) -- $(CARGO) $(RUST_FLAGS) xtask campagne bilan $(DIFF_CAMPAGNE) --minimum $(DIFF_HOSTILES_N) hostiles:differentiel
	cd rust && $(RUST_PATH)$(GARDE) $(GARDE_MO_PY) $(GARDE_S_PY) -- $(CARGO) $(RUST_FLAGS) xtask campagne bilan $(DIFF_CAMPAGNE) --minimum $(DIFF_HOSTILES_REPRO_N) hostiles:reproductibilite

# Le binaire Rust LIVRÉ (profil release, D25 : `overflow-checks`, `panic = unwind`), tel que cupsd le lancera : c'est lui que les bancs
# `hostiles`, le triple de HP et la mesure de performance exécutent, jamais une version de développement.
RUST_FILTRE := rust/target/release/rastertom12w
build-rust:
	cd rust && $(RUST_PATH)$(GARDE) $(GARDE_MO_CARGO) $(GARDE_S_CARGO) -- $(CARGO) build --release $(RUST_FLAGS) --package rastertom12w

# Le filtre LIVRÉ (« Remplacement », C1) : ce que `packaging/install.sh` et `packaging/systeme/verifier.sh` prennent par défaut. C'est le
# binaire Rust de `build-rust`, copié tel quel (l'éditeur de liens de macOS le signe ad hoc, la copie garde la signature). Dossier à part
# de `build/rastertom12w` (le C, `all`) : les deux coexistent, les bancs gardent le C comme RÉFÉRENCE, et revenir au C à l'installation
# coûte une ligne (`--binaire build/rastertom12w`). Ni garde ni test ici : la porte est `make portes`, l'installeur rejoue son auto-test.
LIVRE := $(B)/livre
livre: build-rust
	mkdir -p $(LIVRE)
	cp -f $(RUST_FILTRE) $(LIVRE)/rastertom12w

# Le paquet .pkg signé (Developer ID Application pour le filtre, Developer ID Installer pour le paquet) et notarisé : `make pkg PKG_VERSION=0.1.0`.
# Les identifiants de la clé API App Store Connect (ASC_KEY_PATH, ASC_KEY_ID, ASC_ISSUER_ID) viennent de l'ENVIRONNEMENT, jamais de la ligne de
# commande. Sans eux : `make pkg PKG_VERSION=0.1.0 PKG_ARGS=--sans-notarisation` s'arrête après la signature (paquet NON distribuable).
# Voir packaging/pkg/build-pkg.sh ; build/pkg/ est recréé à chaque fois.
PKG_VERSION ?=
PKG_ARGS ?=
pkg: livre
	@test -n "$(PKG_VERSION)" || { echo "pkg : PKG_VERSION=x.y.z manque"; exit 64; }
	packaging/pkg/build-pkg.sh "$(PKG_VERSION)" $(PKG_ARGS)

# Le TÉMOIN du garde (contrôle positif, R16) : un faux processus grossit sous le garde EXACT des cibles lourdes, plafond GARDE_MO_TEMOIN.
# Cette cible DOIT échouer (code 97, « Error 97 ») ; tests/diff/test_garde_memoire.py l'exige. Le faux a son propre plafond dur (256 Mo).
garde-temoin:
	$(GARDE) $(GARDE_MO_TEMOIN) 60 -- $(PYTHON) tests/diff/gourmand_temoin.py 256

# Tests d'unité : chaque tests/unit/test_*.c est un programme à part, lié à tout src/ sauf main.c.
$(B)/test_%: tests/unit/test_%.c $(OBJ_LIB) $(VENDOR) | $(B)
	$(CC) $(CFLAGS_N) -Itests/unit -o $@ $< $(OBJ_LIB) $(VENDOR) $(LDLIBS)

test: $(UNIT_BIN) e2e
	@set -e; for t in $(UNIT_BIN); do echo "== $$t"; $$t; done
	$(PYTHON) -m unittest discover -s tests/packaging -p 'test_*.py'
	@$(MAKE) --no-print-directory fuzz-smoke check-vendor check-generated

# Bout en bout : le vrai binaire, lancé comme cupsd, sur des rasters fabriqués par genras (même API libcups, côté écriture).
$(B)/genras: tests/tools/genras.c tests/unit/rasgen.h | $(B)
	$(CC) $(CFLAGS_N) -Itests/unit -o $@ $< $(LDLIBS)

# `3>&- 4>&-` : sous `make -j`, GNU make laisse ses descripteurs de jobserver (3 et 4) ouverts dans les recettes ; les tests e2e
# ont besoin du descripteur 3 libre (le canal retour du filtre y est branché) et SAUTENT sans bruit quand il est pris : mesuré,
# `make -j2 portes` rendait « OK (skipped=129) » sur 143 tests e2e. La recette ne lance aucun make fils : fermer ces deux
# descripteurs ne prive personne du jobserver.
e2e: $(BIN) $(B)/genras
	M12W_BUILD=$(B) $(GARDE) $(GARDE_MO_E2E) $(GARDE_S_E2E) -- $(PYTHON) -m unittest discover -s tests/e2e -p 'test_*.py' 3>&- 4>&-

# Les MÊMES tests de bout en bout contre le filtre Rust LIVRÉ : tests/e2e/ lit le filtre et `genras` dans M12W_BUILD, donc build/rust/ les porte
# tous les deux (la même copie de genras que pour le C : les entrées sont les mêmes octets). Mêmes comptes attendus que `make e2e`.
dossier-rust: build-rust $(B)/genras
	mkdir -p $(B)/rust
	cp -f $(RUST_FILTRE) $(B)/rust/rastertom12w
	cp -f $(B)/genras $(B)/rust/genras

e2e-rust: dossier-rust
	M12W_BUILD=$(B)/rust $(GARDE) $(GARDE_MO_E2E) $(GARDE_S_E2E) -- $(PYTHON) -m unittest discover -s tests/e2e -p 'test_*.py' 3>&- 4>&-

# Les tests des crates Rust, debug puis release : `portes-rust-corps` les joue aussi, au milieu d'autres lignes (xtask, Rosetta, bancs
# contre les aides C). Cette cible les isole pour une machine qui n'a QUE cargo et un compilateur C : le conteneur Linux de
# tools/build-linux.sh (cible `test-rust`). Même garde, mêmes plafonds que la porte.
test-rust:
	cd rust && $(RUST_PATH)$(GARDE) $(GARDE_MO_CARGO) $(GARDE_S_CARGO) -- $(CARGO) test $(RUST_FLAGS)
	cd rust && $(RUST_PATH)$(GARDE) $(GARDE_MO_CARGO) $(GARDE_S_CARGO) -- $(CARGO) test --release $(RUST_FLAGS)

# Fuzz par mutation à graine fixe (tests/fuzz/fuzz.h) : lecteur de raster, options et titre, lecteur de PPD, analyseur du
# canal retour (fuzz_ustatus) et automate d'états du filtre (fuzz_printer). Chacun se lie à tout src/ sauf main.c, comme un
# test d'unité.
FUZZ     := $(patsubst tests/fuzz/%.c,$(B)/%,$(wildcard tests/fuzz/fuzz_*.c))
$(B)/fuzz_%: tests/fuzz/fuzz_%.c tests/fuzz/fuzz.h tests/unit/rasgen.h tests/unit/zjswalk.h $(OBJ_LIB) $(VENDOR) | $(B)
	$(CC) $(CFLAGS_N) -Itests/unit -Itests/fuzz -o $@ $< $(OBJ_LIB) $(VENDOR) $(LDLIBS)

# Quelques milliers de cas dans `make test` : le harnais ne doit pas pourrir entre deux vraies campagnes.
fuzz-smoke: $(FUZZ)
	@set -e; for f in $(FUZZ); do $$f 3000 1; done

# La campagne : 500 000 cas par fuzzer, sous ASan + UBSan SANS récupération (une erreur d'exécution arrête le programme).
# POURQUOI un dossier d'objets par jeu d'options : make ne suit pas OPT, il ne voit que les dates. Deux jeux d'options sur un
# même dossier laisseraient des objets compilés avec l'autre jeu, en silence ; ici chaque jeu a le sien (build, build-san,
# build-fuzz).
SAN_FATAL := -O1 -g -fsanitize=address,undefined -fno-sanitize-recover=undefined -fno-omit-frame-pointer
FUZZ_N ?= 500000
FUZZ_GRAINE ?= 1
fuzz:
	$(MAKE) B=build-fuzz OPT="$(SAN_FATAL)" fuzz-run
fuzz-run: $(FUZZ)
	@set -e; for f in $(FUZZ); do echo "== $$f"; $$f $(FUZZ_N) $(FUZZ_GRAINE); done

# Même suite sous AddressSanitizer + UBSan, dans un dossier à part. UBSan est FATAL ici aussi (-fno-sanitize-recover=undefined) :
# récupérable, il écrit « runtime error: » sur stderr et le programme continue, donc un test vert pouvait cacher un
# dépassement d'entier signé (constaté : une mutation qui retirait le plafond de lecture des M12W_T_* dans src/printer.c restait
# vivante).
sanitize:
	$(MAKE) B=build-san OPT="$(SAN_FATAL)" test

# Familles du jeu d'or que le filtre sait rejouer (« duplex » = recto-verso manuel ; p1100, p1100w, m1130, m1210 = les familles P1100 et
# M1130/M1210 de la v0.3.0, captées avec le PPD et le filtre HP de leur paquet : tools/geler-golden.sh).
GOLDEN_FAMILIES := matrice a4-defaut variantes modes sondes banc duplex p1100 p1100w m1130 m1210

golden: $(BIN)
	tests/golden/run-golden.sh $(BIN) $(GOLDEN_FAMILIES)

# Le même jeu d'or contre le filtre Rust LIVRÉ (profil release) : mêmes familles, mêmes octets gelés du filtre de HP.
golden-rust: build-rust
	tests/golden/run-golden.sh $(RUST_FILTRE) $(GOLDEN_FAMILIES)

# Banc différentiel contre le filtre HP VIVANT (x86_64 sous Rosetta) : hors `make test`, car il en dépend. Il tire des cas
# aléatoires reproductibles (graine) et compare à l'octet ; BENCH_N cas, BENCH_GRAINE pour une autre série.
BENCH_N ?= 500
BENCH_GRAINE ?= 1
bench: $(BIN) $(B)/genras
	M12W_BUILD=$(B) $(GARDE) $(GARDE_MO_TRIPLE) $(GARDE_S_TRIPLE) -- $(PYTHON) tools/banc-differentiel.py --n $(BENCH_N) --graine $(BENCH_GRAINE)
	M12W_BUILD=$(B) $(GARDE) $(GARDE_MO_TRIPLE) $(GARDE_S_TRIPLE) -- $(PYTHON) tools/banc-differentiel.py --chrono

# P3.6b : le TRIPLE HP = C = Rust. Le même banc (tools/banc-differentiel.py, SANS modification) est joué DEUX fois sur la MÊME graine contre le
# vrai filtre HP x86_64 sous Rosetta : avec le C (M12W_BUILD=build) puis avec le binaire Rust LIVRÉ (M12W_BUILD=build/rust, qui porte aussi
# `genras`, la même copie : les entrées sont les mêmes octets). Deux passes identiques à HP sur les mêmes cas = trois flux identiques
# (transitivité), que tests/diff/triple_bilan.py relit et refuse de déclarer vert s'il manque un cas ou une graine. Le banc ne lance que le
# FILTRE sur des fichiers (jamais lp, jamais le backend USB, jamais une file CUPS réelle). --jobs 2 au plus (le filtre HP sous Rosetta est
# lent, la machine n'est pas à lui seul). Un écart est gardé avec son entrée dans build/triple/ecarts-*.
# `triple-temoin` est le CONTRÔLE POSITIF : le même banc contre un Rust dont UN octet est retourné (tests/diff/octet-retourne.sh) doit être
# rouge sur chaque cas ; le `-` devant la ligne ignore le code 1 ATTENDU du banc, c'est triple_bilan.py qui exige ensuite 40 ECART sur 40
# (un garde qui tuerait le banc ne laisserait aucun rapport, donc rougirait aussi).
TRIPLE_N        ?= 600
TRIPLE_JOBS     ?= 2
TRIPLE_TEMOIN_N ?= 40
GARDE_MO_TRIPLE ?= 1024
GARDE_S_TRIPLE  ?= 3600
triple-dossiers: all dossier-rust
	mkdir -p $(B)/triple-temoin $(B)/triple
	cp -f $(RUST_FILTRE) $(B)/triple-temoin/rastertom12w.reel
	cp -f tests/diff/octet-retourne.sh $(B)/triple-temoin/rastertom12w
	cp -f $(B)/genras $(B)/triple-temoin/genras

triple: triple-dossiers
	rm -f $(B)/triple/c.json $(B)/triple/rust.json
	$(GARDE) $(GARDE_MO_TRIPLE) $(GARDE_S_TRIPLE) --rapport $(B)/triple/c.garde.json -- env M12W_BUILD=$(B) $(PYTHON) tools/banc-differentiel.py --n $(TRIPLE_N) --graine $(DIFF_GRAINE) --jobs $(TRIPLE_JOBS) --garder $(B)/triple/ecarts-c --rapport $(B)/triple/c.json
	$(GARDE) $(GARDE_MO_TRIPLE) $(GARDE_S_TRIPLE) --rapport $(B)/triple/rust.garde.json -- env M12W_BUILD=$(B)/rust $(PYTHON) tools/banc-differentiel.py --n $(TRIPLE_N) --graine $(DIFF_GRAINE) --jobs $(TRIPLE_JOBS) --garder $(B)/triple/ecarts-rust --rapport $(B)/triple/rust.json
	$(PYTHON) tests/diff/triple_bilan.py bilan $(B)/triple/c.json $(B)/triple/rust.json --minimum $(TRIPLE_N)

triple-temoin: triple-dossiers
	rm -f $(B)/triple/temoin.json
	-$(GARDE) $(GARDE_MO_TRIPLE) $(GARDE_S_TRIPLE) --rapport $(B)/triple/temoin.garde.json -- env M12W_BUILD=$(B)/triple-temoin $(PYTHON) tools/banc-differentiel.py --n $(TRIPLE_TEMOIN_N) --graine $(DIFF_GRAINE) --jobs $(TRIPLE_JOBS) --rapport $(B)/triple/temoin.json
	$(PYTHON) tests/diff/triple_bilan.py temoin $(B)/triple/temoin.json

# P3.6c : la TRANCHE x86_64 et le binaire UNIVERSEL. `rustup target add` est interdit (il télécharge) : la cible x86_64-apple-darwin est
# celle qui est déjà installée (`rustup target list --installed`). La tranche se construit (`--target`), se teste (`cargo test --target` :
# les exécutables de test x86_64 tournent sous Rosetta) et se REJOUE sur les 383 cas gelés du jeu d'or (375 flux identiques à HP + 8 refus
# voulus), via `arch -x86_64`, puis la tranche arm64 via `arch -arm64` : même script, mêmes octets attendus (captures/hp-*, la sortie du
# filtre HP d'origine). `lipo -create` assemble le binaire universel, `codesign -s -` le signe AD HOC (aucune identité, aucun secret : la
# signature Developer ID et la notarisation sont PR-C et un geste de Sam), tests/diff/verifier_universel.py relit le FICHIER (lipo -info,
# otool -L, LC_BUILD_VERSION de chaque tranche, signature). Ce que cela prouve : le code x86_64 donne les mêmes octets sous Rosetta ; ce que
# cela ne prouve PAS : un Intel réel (« testé sous Rosetta, pas sur Intel réel », R14).
RUST_X86  := rust/target/x86_64-apple-darwin/release/rastertom12w
UNIVERSEL := $(B)/universel
build-rust-x86:
	cd rust && $(RUST_PATH)$(GARDE) $(GARDE_MO_CARGO) $(GARDE_S_CARGO) -- $(CARGO) build --release $(RUST_FLAGS) --target x86_64-apple-darwin --package rastertom12w

test-rust-x86:
	cd rust && $(RUST_PATH)$(GARDE) $(GARDE_MO_CARGO) $(GARDE_S_CARGO) -- $(CARGO) test $(RUST_FLAGS) --target x86_64-apple-darwin

universel: build-rust build-rust-x86
	mkdir -p $(UNIVERSEL)
	rm -f $(UNIVERSEL)/rastertom12w
	lipo -create $(RUST_FILTRE) $(RUST_X86) -output $(UNIVERSEL)/rastertom12w
	codesign -s - --force $(UNIVERSEL)/rastertom12w
	cp -f tests/diff/par-tranche.sh $(UNIVERSEL)/rastertom12w-arm64
	cp -f tests/diff/par-tranche.sh $(UNIVERSEL)/rastertom12w-x86_64
	$(PYTHON) tests/diff/verifier_universel.py $(UNIVERSEL)/rastertom12w --rapport $(UNIVERSEL)/verification.txt
	$(GARDE) $(GARDE_MO_E2E) $(GARDE_S_E2E) -- tests/golden/run-golden.sh $(UNIVERSEL)/rastertom12w-arm64 $(GOLDEN_FAMILIES)
	$(GARDE) $(GARDE_MO_E2E) $(GARDE_S_E2E) -- tests/golden/run-golden.sh $(UNIVERSEL)/rastertom12w-x86_64 $(GOLDEN_FAMILIES)

# T10 (D28) : la PERFORMANCE du filtre C contre le filtre Rust LIVRÉ (release, D25), mesurée par `cargo xtask perf` (differentiel/perf.rs) :
# six cas, lancements ENTRELACÉS C/Rust/C/Rust, N >= 30, médiane et p95, premier lancement d'un exécutable neuf (« froid », cache NON purgé :
# `purge` est interdit), pic de mémoire par /usr/bin/time -l. La table est écrite dans $(B)/perf-T10.md ; docs/PERFORMANCE.md la recopie avec
# sa machine, sa date et sa commande. Les seuils du plan sont RAPPORTÉS avec leur ratio, jamais fatals : un Rust à 1,3 x le C est un résultat
# à lire (et à optimiser dans un commit à part), pas une porte fermée. À jouer sur une machine calme (rien d'autre de lourd en même temps).
# Plafond posé AVANT la première mesure, puis lu contre le pic réel (docs/PERFORMANCE.md) : 1 561 Mo, qui sont `genras` fabriquant l'entrée du
# recto-verso de 50 pages (1,6 Go d'empreinte mesurés seul) ; les filtres, eux, pèsent ~90 Mo. 3 072 Mo en font 1,97 fois : il ne se relève pas.
GARDE_MO_PERF ?= 3072
GARDE_S_PERF  ?= 5400
perf: all $(B)/genras build-rust
	cd rust && $(RUST_PATH)$(GARDE) $(GARDE_MO_PERF) $(GARDE_S_PERF) --rapport $(CURDIR)/$(B)/perf.garde.json -- $(CARGO) $(RUST_FLAGS) xtask perf --rapport $(CURDIR)/$(B)/perf-T10.md

check-generated:
	@if [ -f src/halftone_tables.c ]; then $(PYTHON) tools/gen-tables.py --verifier src/halftone_tables.c; \
	else echo "check-generated: aucune table générée avant P1"; fi

check-vendor:
	tools/check-vendor.sh

clean:
	rm -rf $(B) build-san build-fuzz
