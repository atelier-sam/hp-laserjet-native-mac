# Pré-vol Rust (T6) : ce que la machine mesure avant tout code du filtre

Document de mesure de la PR-B (mission 3 ; plan §T6 et risques R3, R14, R19b). **Aucun code du filtre Rust n'est écrit ici** :
`src/`, `tests/`, `rust/`, `packaging/` et `third_party/` ne bougent pas d'un octet (preuve : §7, `git diff --stat` vide), donc
`make check-vendor` reste vert. Ce document remplace la note de `third_party/jbig/PATCH.md` que le plan prévoyait (choix écrit
au §8, decision-record).

Il répond à quatre questions et en relève une cinquième :

1. combien de crates tierces le plan oblige-t-il à auditer pour `libc` + `cc` (règle A3 : plus de 3 transitives de `cc`, et le
   `build.rs` s'écrit à la main) ;
2. la cible `x86_64-apple-darwin` s'installe-t-elle, tourne-t-elle sous Rosetta, et `otool -L` des deux tranches ne liste-t-il
   que `libSystem` (R14) ;
3. l'exposition du binaire C à JBIG-KIT est-elle l'ENCODEUR seul (R19b) ;
4. que dit le `CHANGES` de JBIG-KIT 2.2, côté encodeur et côté décodeur (R19b, position « adoption seulement sous différentiel
   identique ») ;
5. le `CARGO ?=` du Makefile trouve-t-il `cargo`, `fmt` et `clippy` sans `cargo` dans le `PATH`.

## Comment lire ce document

- Mesuré le 2026-11-06 sur un Apple M4, macOS 27.2 (arm64), chaîne `rustc 1.99.1` / `cargo 1.99.1` (épinglée par
  `rust/rust-toolchain.toml`), branche `chantier/rust-core` posée sur `b4524de` (tête de la PR-A, PR #3).
- Chaque mesure porte sa commande ET sa sortie. Dans les blocs, une ligne `$ …` est la commande jouée (la parenthèse qui la suit
  est ma note) ; une ligne `->` est un comptage ajouté par le script de mesure ; tout le reste est la sortie telle quelle. Ce qui
  n'a pas pu être mesuré est dit « non mesuré » avec sa raison (§9).
- Chemins masqués dans les sorties, et seulement eux : `<jetable>` = le dossier hors dépôt où les crates jetables ont été
  compilés, `<depot>` = ce dépôt, `~` = le dossier personnel, `<utilisateur>` = le nom de compte. Rien d'autre n'est retouché.
- Toute compilation s'est faite dans des crates JETABLES hors du dépôt (`<jetable>/crates/{deps,hello,hello-cc,hello-libc,hello-hand}`).
  Le dépôt n'a reçu aucune dépendance : `rust/Cargo.lock` et `rust/Cargo.toml` sont intacts (§7).
- Réseau : `cargo` a pu télécharger (`Updating crates.io index`, `Downloaded cc v1.11.1`, §1) ; aucune mesure n'est remplacée par une supposition faute de réseau.

## 0. Résumé : mesure / attendu / mesuré

| # | Mesure | Attendu (plan) | Mesuré | Où |
|---|---|---|---|---|
| 1 | crates transitives de `cc` | au plus 3, sinon `build.rs` à la main (A3) | **2** : `find-msvc-tools 0.1.15`, `shlex 2.0.1` ; **4 crates tierces** en tout avec `libc 0.2.191` et `cc 1.11.1` | §1.2 |
| 2 | `cargo` télécharge | à vérifier | oui, sans erreur | §1.1, §1.2 |
| 3 | `.rs` à auditer derrière ces 4 crates | « chaque crate de plus est du code à auditer » | `libc` 133 106 lignes, `cc` 12 981, `find-msvc-tools` 2 761, `shlex` 840 : **149 688 lignes** (dont 16 582 pour `cc` et ses deux transitives) | §1.3 |
| 4 | `build.rs` écrit à la main (sans `cc`) | à chiffrer | **35 lignes**, 0 crate tierce, mêmes 2 fichiers C et mêmes drapeaux que le Makefile, 2 tranches, Rosetta ok, libSystem seule | §1.4 |
| 5 | Rosetta | présent | `arch -x86_64 /usr/bin/true` rc=0 ; un `hello` x86_64 tourne (rc=0) | §2.1, §2.3 |
| 6 | cible `x86_64-apple-darwin` | installable sans `sudo` | installée par `rustup`, +150 408 Ko dans la chaîne 1.99.1 seule | §2.2 |
| 7 | `otool -L` d'un `hello` (std seule), 2 tranches | libSystem seule | **1 bibliothèque par tranche** : `libSystem.B.dylib` | §2.3 |
| 8 | `otool -L` dès que le crate `libc` est lié | libSystem seule | **DÉMENTI** : **2 bibliothèques par tranche**, `libiconv.2.dylib` en plus (vient de `libc`, pas de `cc`) | §2.4 |
| 9 | idem avec `-Wl,-dead_strip_dylibs` | libSystem seule | **1 bibliothèque par tranche**, tourne sous Rosetta | §2.5 |
| 10 | `build/rastertom12w` : symboles `jbg_*` | encodeur seul | **26 définis, dont 10 `jbg_dec_*`** (code mort : aucun appel) ; **4 appelés, tous `jbg_enc_*`** ; relié avec `-Wl,-dead_strip` : 6 définis, **0 `jbg_dec_*`** | §3 |
| 11 | exécutable relié par `rustc`, un seul appel JBIG | encodeur seul | **1 symbole `jbg_*`** lié sur 26 dans l'objet C | §3.4 |
| 12 | `CHANGES` de JBIG-KIT 2.2 | à lire | 15 puces : **1 encodeur** (bibliothèque), **3 décodeur/BIE** (bibliothèques), **7 convertisseurs** en ligne de commande, **4** build/dépôt/doc | §4 |
| 13 | `CARGO ?=` sans `cargo` dans le `PATH` | trouvé | `command -v cargo` rc=1 ; `make portes-rust` (fmt, clippy, test, `xtask verifier`) rc=0 | §5 |
| 14 | `src/ third_party/ tests/ rust/ packaging/` | inchangés | `git diff --stat b4524de -- …` vide ; `make check-vendor` ok ; shellcheck rc=0 | §7 |

Trouvailles hors liste :

- (§2.4, §2.7) le critère R14 « `otool -L` ne liste que `libSystem` » est **faux dès qu'on lie le crate `libc`**, et le binaire C actuel lie en plus **`libcups`**
  (3 fonctions) : le filtre Rust devra s'en passer ;
- (§1.4, §2.6) le crate `cc` ajoute ses propres drapeaux (`-fPIC`, `-ffunction-sections`, `-fdata-sections`, `-mmacosx-version-min=27.2`), et les objets C sont en
  `minos 27.2` alors que l'exécutable Rust annonce 11.0 (arm64) et 10.12 (x86_64) : aucun plancher de déploiement n'est posé nulle part.

## 1. Dépendances (R3, règle A3)

### 1.1 Le crate jetable `deps`

Hors dépôt, un crate qui ne fait que déclarer `libc` en dépendance et `cc` en dépendance de build, pour que `cargo` résolve
le graphe exact que le plan envisage. La résolution a nécessité le réseau (index crates.io) : elle a abouti.

```text
$ cargo +1.99.1-aarch64-apple-darwin --version ; rustc +1.99.1-aarch64-apple-darwin --version
cargo 1.99.1 (5f94df478 2026-08-27)
rustc 1.99.1 (58cf8f9c3 2026-10-13)

$ cat Cargo.toml   (crate JETABLE, hors dépôt)
[package]
name = "prevol-deps"
version = "0.0.0"
edition = "2024"
publish = false

[dependencies]
libc = "0.2"

[build-dependencies]
cc = "1"

$ nice -n 10 cargo +1.99.1-aarch64-apple-darwin generate-lockfile
    Updating crates.io index
     Locking 4 packages to highest Rust 1.99.1 compatible versions
rc=0

$ cat Cargo.lock
# This file is automatically @generated by Cargo.
# It is not intended for manual editing.
version = 4

[[package]]
name = "cc"
version = "1.11.1"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "4ff2a8126fff0f8c839080d619675a585e61720bb12d2baceae45769fd66f155"
dependencies = [
 "find-msvc-tools",
 "shlex",
]

[[package]]
name = "find-msvc-tools"
version = "0.1.15"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "1c66915cc5391097de7a2b0b972e8505aa33c0df401fd3a6811dbdb32881ba48"

[[package]]
name = "libc"
version = "0.2.191"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "65cd87c9a6d60536580b316ad985726104730a5151c99845f2490428ef91240a"

[[package]]
name = "prevol-deps"
version = "0.0.0"
dependencies = [
 "cc",
 "libc",
]

[[package]]
name = "shlex"
version = "2.0.1"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "f8fadd59c855ef2080decdef8ff161eb6661b86933c9d82e5ba29dc602a55aba"
```

### 1.2 `cargo tree` : le compte

```text
$ cargo tree
 Downloading crates ...
  Downloaded cc v1.11.1
prevol-deps v0.0.0 (<jetable>/crates/deps)
└── libc v0.2.191
[build-dependencies]
└── cc v1.11.1
    ├── find-msvc-tools v0.1.15
    └── shlex v2.0.1
rc=0

$ cargo tree --target all   (toutes plateformes, pas seulement l hôte)
prevol-deps v0.0.0 (<jetable>/crates/deps)
└── libc v0.2.191
[build-dependencies]
└── cc v1.11.1
    ├── find-msvc-tools v0.1.15
    └── shlex v2.0.1

$ cargo tree -p cc   (ce que cc tire à lui seul)
cc v1.11.1
├── find-msvc-tools v0.1.15
└── shlex v2.0.1

$ cargo tree --target all --prefix none --format "{p}" | sort -u
cc v1.11.1
find-msvc-tools v0.1.15
libc v0.2.191
prevol-deps v0.0.0 (<jetable>/crates/deps)
shlex v2.0.1

$ cargo tree --target all --prefix none --format "{p}" | sort -u | grep -vc prevol-deps   (crates tierces au total)
4

$ cargo tree -p cc --target all --prefix none --format "{p}" | sort -u | grep -v "^cc "   (transitives de cc seules)
find-msvc-tools v0.1.15
shlex v2.0.1

$ ... | wc -l
       2

$ cargo tree -p cc -e features
cc v1.11.1
├── find-msvc-tools feature "default"
│   └── find-msvc-tools v0.1.15
└── shlex feature "default"
    ├── shlex v2.0.1
    └── shlex feature "std"
        └── shlex v2.0.1
```

Lecture : **2 crates transitives de `cc`** (`find-msvc-tools`, `shlex`), donc la règle A3 (plus de 3, `build.rs` à la main) n'est
**pas** déclenchée. Avec `libc` et `cc` eux-mêmes, le graphe tiers compte **4 crates** (`--target all` donne le même résultat que
l'hôte : aucune dépendance propre à une autre plate-forme).

### 1.3 Ce que ça coûte à auditer

Critère du plan : chaque crate de plus est du code à lire. Les chiffres sont des comptes de lignes et de mots, pas un jugement
de risque (« unsafe » = nombre d'occurrences du mot dans les `.rs` de `src/`).

```text
$ ls -d ~/.cargo/registry/src/*/{cc-1.11.1,find-msvc-tools-0.1.15,shlex-2.0.1,libc-0.2.191}
~/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/cc-1.11.1
~/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/find-msvc-tools-0.1.15
~/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/libc-0.2.191
~/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/shlex-2.0.1

$ lignes de .rs sous src/ (wc -l), par crate
cc-1.11.1                fichiers=23 lignes=12981  "unsafe"=37
find-msvc-tools-0.1.15   fichiers=11 lignes=2761  "unsafe"=55
shlex-2.0.1              fichiers=2 lignes=840  "unsafe"=7
libc-0.2.191             fichiers=442 lignes=133106  "unsafe"=829

$ champ license de chaque Cargo.toml
cc-1.11.1                license = "MIT OR Apache-2.0"
find-msvc-tools-0.1.15   license = "MIT OR Apache-2.0"
shlex-2.0.1              license = "MIT OR Apache-2.0"
libc-0.2.191             license = "MIT OR Apache-2.0"

$ build.rs dans chaque crate ?
cc-1.11.1                pas de build.rs
find-msvc-tools-0.1.15   pas de build.rs
shlex-2.0.1              pas de build.rs
libc-0.2.191             build.rs présent (630 lignes)
```

### 1.4 Le coût d'un `build.rs` écrit à la main (alternative à `cc`)

La règle ne l'exige pas (2 ≤ 3), mais le brief demande de chiffrer le `build.rs` à la main : voici un crate jetable, **zéro
dépendance tierce**, qui compile les deux seuls fichiers C que le Makefile compile de JBIG-KIT (`jbig.c`, `jbig_ar.c`) avec les
drapeaux de `CFLAGS_V` (`-std=c11`, `-O2`, `-w`, `-Ithird_party/jbig`), une fois par architecture de la cible.

Fichiers et drapeaux, lus dans le Makefile (lecture seule) : `VENDOR` = `jbig.o` + `jbig_ar.o`, compilés avec `CFLAGS_V` = `-std=c11 -O2 -w -Ithird_party/jbig`.

```text
$ grep -n "^OPT\|^CFLAGS_V\|jbig" Makefile   (lecture seule)
8:# sans avertissements : le correctif de JBIG-KIT laisse une fonction statique inutilisée (voir third_party/jbig/PATCH.md).
12:OPT      ?= -O2
20:CFLAGS_N := -std=c11 $(POSIX) $(WARN) $(HARDEN) $(OPT) -MMD -MP -Isrc -Ithird_party/jbig
21:CFLAGS_V := -std=c11 $(OPT) -w -Ithird_party/jbig
28:VENDOR   := $(B)/jbig.o $(B)/jbig_ar.o
48:$(B)/jbig.o: third_party/jbig/jbig.c | $(B)
50:$(B)/jbig_ar.o: third_party/jbig/jbig_ar.c | $(B)
```

Ce que le crate `cc` lance réellement pour ces deux fichiers (variable `CC_ENABLE_DEBUG_OUTPUT=1`, `-vv`, seules les lignes `running:` sont gardées ; le `build.rs` a
été « touché » pour le forcer à rejouer) :

```text
$ touch build.rs ; CC_ENABLE_DEBUG_OUTPUT=1 cargo +1.99.1-aarch64-apple-darwin build --release --offline --target aarch64-apple-darwin -vv 2>&1 | grep "running:"   (les commandes C que le crate cc lance vraiment)
[hello-cc 0.0.0] running: "cc" "-E" "<jetable>/crates/hello-cc/target/aarch64-apple-darwin/release/build/hello-cc-a689fcc64fb48206/out/17588833768058622730detect_compiler_family.c"
[hello-cc 0.0.0] running: "cc" "-?"
[hello-cc 0.0.0] running: "cc" "--version"
[hello-cc 0.0.0] running: "xcrun" "--show-sdk-version" "--sdk" "macosx"
[hello-cc 0.0.0] running: "cc" "-O2" "-ffunction-sections" "-fdata-sections" "-fPIC" "--target=arm64-apple-macosx" "-mmacosx-version-min=27.2" "-I" "<depot>/third_party/jbig" "-w" "-std=c11" "-o" "<jetable>/crates/hello-cc/target/aarch64-apple-darwin/release/build/hello-cc-a689fcc64fb48206/out/d971415abf8499d0-jbig.o" "-c" "<depot>/third_party/jbig/jbig.c"
[hello-cc 0.0.0] running: "cc" "-O2" "-ffunction-sections" "-fdata-sections" "-fPIC" "--target=arm64-apple-macosx" "-mmacosx-version-min=27.2" "-I" "<depot>/third_party/jbig" "-w" "-std=c11" "-o" "<jetable>/crates/hello-cc/target/aarch64-apple-darwin/release/build/hello-cc-a689fcc64fb48206/out/d971415abf8499d0-jbig_ar.o" "-c" "<depot>/third_party/jbig/jbig_ar.c"
[hello-cc 0.0.0] running: "ar" "cqD" "<jetable>/crates/hello-cc/target/aarch64-apple-darwin/release/build/hello-cc-a689fcc64fb48206/out/libjbig.a" "<jetable>/crates/hello-cc/target/aarch64-apple-darwin/release/build/hello-cc-a689fcc64fb48206/out/d971415abf8499d0-jbig.o" "<jetable>/crates/hello-cc/target/aarch64-apple-darwin/release/build/hello-cc-a689fcc64fb48206/out/d971415abf8499d0-jbig_ar.o"
[hello-cc 0.0.0] running: "ar" "cq" "<jetable>/crates/hello-cc/target/aarch64-apple-darwin/release/build/hello-cc-a689fcc64fb48206/out/libjbig.a" "<jetable>/crates/hello-cc/target/aarch64-apple-darwin/release/build/hello-cc-a689fcc64fb48206/out/d971415abf8499d0-jbig.o" "<jetable>/crates/hello-cc/target/aarch64-apple-darwin/release/build/hello-cc-a689fcc64fb48206/out/d971415abf8499d0-jbig_ar.o"
[hello-cc 0.0.0] running: "ar" "s" "<jetable>/crates/hello-cc/target/aarch64-apple-darwin/release/build/hello-cc-a689fcc64fb48206/out/libjbig.a"
rc=0
```

Lecture : au-delà des drapeaux du Makefile (`-std=c11`, `-O2`, `-w`, `-I…/third_party/jbig`), le crate `cc` ajoute **de lui-même** `-ffunction-sections`,
`-fdata-sections`, `-fPIC`, `--target=arm64-apple-macosx` et **`-mmacosx-version-min=27.2`** (la version du SDK de la machine, lue par `xcrun`). Ces ajouts ne sont
pas ceux du Makefile ; le différentiel d'octet de PR-B dira s'ils changent quoi que ce soit au flux JBIG (non mesuré, §9). Le `build.rs` à la main ci-dessous passe
exactement les drapeaux du Makefile plus `-arch`, et rien d'autre.

Le `build.rs` à la main (35 lignes) :

```rust
// Crate JETABLE (hors dépôt) : le build.rs ÉCRIT À LA MAIN, zéro dépendance, qui remplace `cc`.
// Mêmes fichiers C et mêmes drapeaux que CFLAGS_V du Makefile (-std=c11 -O2 -w -Ithird_party/jbig).
use std::path::PathBuf;
use std::process::Command;

fn main() {
    let jbig = "<depot>/third_party/jbig";
    let out = PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR"));
    // Cargo donne l'architecture de la CIBLE (pas celle de l'hôte) : c'est ce qui rend le binaire universel possible.
    let arch = match std::env::var("CARGO_CFG_TARGET_ARCH").expect("arch").as_str() {
        "aarch64" => "arm64".to_owned(),
        autre => autre.to_owned(),
    };
    let mut objets = Vec::new();
    for nom in ["jbig", "jbig_ar"] {
        let objet = out.join(format!("{nom}.o"));
        let ok = Command::new("/usr/bin/cc")
            .args(["-c", "-arch", &arch, "-std=c11", "-O2", "-w", &format!("-I{jbig}")])
            .arg(format!("{jbig}/{nom}.c"))
            .arg("-o")
            .arg(&objet)
            .status()
            .expect("cc")
            .success();
        assert!(ok, "cc a échoué sur {nom}.c");
        objets.push(objet);
    }
    let lib = out.join("libjbig.a");
    let ok = Command::new("/usr/bin/ar").arg("crs").arg(&lib).args(&objets).status().expect("ar").success();
    assert!(ok, "ar a échoué");
    println!("cargo:rustc-link-search=native={}", out.display());
    println!("cargo:rustc-link-lib=static=jbig");
    println!("cargo:rerun-if-changed={jbig}/jbig.c");
    println!("cargo:rerun-if-changed={jbig}/jbig_ar.c");
}
```

Pour comparaison, la version `cc` du même travail (13 lignes) :

```rust
// Crate JETABLE (hors dépôt) : compile les deux fichiers C de JBIG-KIT avec les drapeaux de CFLAGS_V du Makefile
// (-std=c11 -O2 -w -Ithird_party/jbig). Le dépôt n'est lu que, jamais écrit.
fn main() {
    let jbig = "<depot>/third_party/jbig";
    cc::Build::new()
        .file(format!("{jbig}/jbig.c"))
        .file(format!("{jbig}/jbig_ar.c"))
        .include(jbig)
        .flag("-std=c11")
        .opt_level(2)
        .warnings(false)
        .compile("jbig");
}
```

Mesure du `build.rs` à la main sur les deux cibles :

```text
$ wc -l build.rs   (le build.rs écrit à la main, zéro dépendance tierce)
      35 build.rs

$ cargo +1.99.1-aarch64-apple-darwin build --release --offline --target aarch64-apple-darwin
   Compiling hello-hand v0.0.0 (<jetable>/crates/hello-hand)
    Finished `release` profile [optimized] target(s) in 3.19s
rc=0

$ cargo +1.99.1-aarch64-apple-darwin build --release --offline --target x86_64-apple-darwin
   Compiling hello-hand v0.0.0 (<jetable>/crates/hello-hand)
    Finished `release` profile [optimized] target(s) in 1.16s
rc=0

$ grep -c "^\[\[package\]\]" Cargo.lock   (paquets du graphe : 1 = le crate lui-même)
1

$ lipo -create -output hello-hand-universal <arm64> <x86_64> ; lipo -info
Architectures in the fat file: <jetable>/hello-hand-universal are: x86_64 arm64 
$ otool -arch arm64 -L hello-hand-universal
<jetable>/hello-hand-universal:
	/usr/lib/libSystem.B.dylib (compatibility version 1.0.0, current version 1359.40.3)
$ otool -arch x86_64 -L hello-hand-universal
<jetable>/hello-hand-universal:
	/usr/lib/libSystem.B.dylib (compatibility version 1.0.0, current version 1359.40.3)

$ ./hello-hand-universal ; arch -x86_64 ./hello-hand-universal   (Rosetta)
jbg_strerror(0) = "All OK"
rc=0
jbg_strerror(0) = "All OK"
rc=0

$ file des objets produits par le build.rs à la main
target/aarch64-apple-darwin/release/build/hello-hand-66cb404a697b0d3c/out/jbig.o:    Mach-O 64-bit object arm64
target/aarch64-apple-darwin/release/build/hello-hand-66cb404a697b0d3c/out/jbig_ar.o: Mach-O 64-bit object arm64
target/x86_64-apple-darwin/release/build/hello-hand-752c41a98731b5dd/out/jbig.o:     Mach-O 64-bit object x86_64
target/x86_64-apple-darwin/release/build/hello-hand-752c41a98731b5dd/out/jbig_ar.o:  Mach-O 64-bit object x86_64
```

Lecture : le `build.rs` à la main marche sur les deux cibles, ne tire **aucune** crate (1 seul paquet dans `Cargo.lock` : le
crate lui-même), et son exécutable ne lie que `libSystem` (ce crate n'utilise pas `libc`, donc pas de `libiconv`). Limites
(§9) : c'est un jetable qui utilise `expect` et `assert!`, ce que les lints du workspace (`unwrap_used`, `expect_used`) refuseraient
dans un vrai `build.rs` ; la version livrée devra propager les erreurs, donc elle fera quelques lignes de plus.

## 2. Cible x86_64 et dylibs liées (R14)

### 2.1 État avant, et Rosetta

La chaîne du dépôt est la 1.99.1 (épinglée), pas la `stable` par défaut ; elle n'avait que la cible `aarch64-apple-darwin`.

```text
$ rustup show   (dans rust/, donc avec rust-toolchain.toml)
Default host: aarch64-apple-darwin
rustup home:  ~/.rustup

installed toolchains
--------------------
stable-aarch64-apple-darwin (default)
1.99.1-aarch64-apple-darwin (active)

active toolchain
----------------
name: 1.99.1-aarch64-apple-darwin
active because: overridden by '<depot>/rust/rust-toolchain.toml'
installed targets:
  aarch64-apple-darwin

$ rustup toolchain list
stable-aarch64-apple-darwin (default)
1.99.1-aarch64-apple-darwin (active)

$ rustup target list --installed   (toolchain du dépôt)
aarch64-apple-darwin
```

```text
$ du -sk ~/.rustup/toolchains/1.99.1-aarch64-apple-darwin   (avant)
474244	~/.rustup/toolchains/1.99.1-aarch64-apple-darwin

$ ls ~/.rustup/toolchains/1.99.1-aarch64-apple-darwin/lib/rustlib   (avant)
aarch64-apple-darwin
components
etc
manifest-cargo-aarch64-apple-darwin
manifest-clippy-preview-aarch64-apple-darwin
manifest-rust-std-aarch64-apple-darwin
manifest-rustc-aarch64-apple-darwin
manifest-rustfmt-preview-aarch64-apple-darwin
multirust-channel-manifest.toml
multirust-config.toml
rust-installer-version

$ arch -x86_64 /usr/bin/true ; echo "rc=$?"
rc=0

$ arch -x86_64 /usr/bin/uname -m
x86_64

$ uname -m ; sysctl -n machdep.cpu.brand_string ; sw_vers -productVersion
arm64
Apple M4
27.2

$ file /usr/bin/true
/usr/bin/true: Mach-O universal binary with 3 architectures: [x86_64:Mach-O 64-bit executable x86_64] [arm64e:Mach-O 64-bit executable arm64e] [arm64e.x1:Mach-O 64-bit executable arm64e.x1]
/usr/bin/true (for architecture x86_64):	Mach-O 64-bit executable x86_64
/usr/bin/true (for architecture arm64e):	Mach-O 64-bit executable arm64e
/usr/bin/true (for architecture arm64e.x1):	Mach-O 64-bit executable arm64e.x1

$ ls /Library/Apple/usr/libexec/oah
RosettaLinux
debugserver
libRosettaRuntime
runtime
translate_tool
```

Lecture : Rosetta est présent (`arch -x86_64 /usr/bin/true` rc=0, `uname -m` donne `x86_64` sous `arch -x86_64`). Le dépôt ne déclare
pour l'instant qu'une cible (`rust/rust-toolchain.toml`, lu ci-dessous) : le jour où le binaire universel se construit, ce fichier devra lister
`x86_64-apple-darwin` (changement de `rust/`, hors de cette mission).

```text
$ cat rust/rust-toolchain.toml  (dépôt)
# Chaîne épinglée à la version EXACTE (pas « stable ») : un clippy plus récent ajoute des lints et fait rougir la porte sans
# qu'une ligne ait changé. Monter de version = un commit qui le dit, avec la porte rejouée.
# Une seule cible pour l'instant (le Mac de développement) ; les cibles de la publication s'ajoutent avec le cœur Rust (PR-B).
[toolchain]
channel = "1.99.1"
profile = "minimal"
components = ["rustfmt", "clippy"]
```

### 2.2 Installation de la cible (ce qui a été posé sur la machine)

Commande d'outil de Rust, sans `sudo`, lancée hors du dépôt, sur la chaîne 1.99.1 seulement :

```text
$ rustup target add x86_64-apple-darwin --toolchain 1.99.1-aarch64-apple-darwin   (lancé hors dépôt)
info: downloading component rust-std
rc=0

$ du -sk ~/.rustup/toolchains/1.99.1-aarch64-apple-darwin   (après)
624660	~/.rustup/toolchains/1.99.1-aarch64-apple-darwin

$ du -sk ~/.rustup/toolchains/1.99.1-aarch64-apple-darwin/lib/rustlib/x86_64-apple-darwin
150408	~/.rustup/toolchains/1.99.1-aarch64-apple-darwin/lib/rustlib/x86_64-apple-darwin

$ ls ~/.rustup/toolchains/1.99.1-aarch64-apple-darwin/lib/rustlib   (après)
aarch64-apple-darwin
components
etc
manifest-cargo-aarch64-apple-darwin
manifest-clippy-preview-aarch64-apple-darwin
manifest-rust-std-aarch64-apple-darwin
manifest-rust-std-x86_64-apple-darwin
manifest-rustc-aarch64-apple-darwin
manifest-rustfmt-preview-aarch64-apple-darwin
multirust-channel-manifest.toml
multirust-config.toml
rust-installer-version
x86_64-apple-darwin

$ rustup target list --installed --toolchain 1.99.1-aarch64-apple-darwin
aarch64-apple-darwin
x86_64-apple-darwin
```

Détail dans §10.

### 2.3 `hello` pour les deux cibles, `lipo`, `otool -L` des deux tranches

Crate jetable `hello` (`fn main() { println!("hello"); }`, aucune dépendance), compilé en `--release` pour chaque cible, puis fusionné.

```text
$ cargo build --release --target aarch64-apple-darwin
   Compiling hello v0.0.0 (<jetable>/crates/hello)
    Finished `release` profile [optimized] target(s) in 1.97s
rc=0

$ cargo build --release --target x86_64-apple-darwin
   Compiling hello v0.0.0 (<jetable>/crates/hello)
    Finished `release` profile [optimized] target(s) in 0.36s
rc=0

$ ls -l target/*/release/hello
-rwxr-xr-x@ 1 <utilisateur>  wheel  434976 Nov  6 18:57 target/aarch64-apple-darwin/release/hello
-rwxr-xr-x@ 1 <utilisateur>  wheel  414984 Nov  6 18:57 target/x86_64-apple-darwin/release/hello

$ file target/*/release/hello
target/aarch64-apple-darwin/release/hello: Mach-O 64-bit executable arm64
target/x86_64-apple-darwin/release/hello:  Mach-O 64-bit executable x86_64
```

```text
$ lipo -create -output hello-universal <arm64> <x86_64>
rc=0

$ lipo -info hello-universal
Architectures in the fat file: hello-universal are: x86_64 arm64 

$ file hello-universal
hello-universal: Mach-O universal binary with 2 architectures: [x86_64:Mach-O 64-bit executable x86_64] [arm64:Mach-O 64-bit executable arm64]
hello-universal (for architecture x86_64):	Mach-O 64-bit executable x86_64
hello-universal (for architecture arm64):	Mach-O 64-bit executable arm64

$ otool -arch arm64 -L hello-universal
hello-universal:
	/usr/lib/libSystem.B.dylib (compatibility version 1.0.0, current version 1359.40.3)
-> lignes: 2 (dont 1 d en-tête, 1 bibliothèque(s))

$ otool -arch x86_64 -L hello-universal
hello-universal:
	/usr/lib/libSystem.B.dylib (compatibility version 1.0.0, current version 1359.40.3)
-> lignes: 2 (dont 1 d en-tête, 1 bibliothèque(s))

$ otool -L (tranche seule, sans lipo) arm64 puis x86_64
target/aarch64-apple-darwin/release/hello:
	/usr/lib/libSystem.B.dylib (compatibility version 1.0.0, current version 1359.40.3)
target/x86_64-apple-darwin/release/hello:
	/usr/lib/libSystem.B.dylib (compatibility version 1.0.0, current version 1359.40.3)

$ ./hello-universal  (arm64 natif)
hello
rc=0
$ arch -arm64 ./hello-universal
hello
rc=0
$ arch -x86_64 ./hello-universal  (sous Rosetta)
hello
rc=0

$ ls -l hello-universal
-rwxr-xr-x@ 1 <utilisateur>  wheel  860960 Nov  6 18:57 hello-universal
```

Lecture : chaque tranche liste **une seule** bibliothèque, `libSystem.B.dylib` (l'en-tête du nom de fichier n'est pas une
bibliothèque ; le script a compté 1 bibliothèque par tranche). Le binaire universel de 860 960 octets tourne en arm64 natif, avec
`arch -arm64`, et sous Rosetta avec `arch -x86_64` (trois fois `hello`, rc=0). Cela vaut pour une exécutable qui n'utilise que `std`.

### 2.4 Dès qu'on lie le crate `libc`, `libiconv` apparaît (R14 pris au mot : faux)

Même mesure sur `hello-cc` : un crate qui dépend de `libc`, compile les deux fichiers C de JBIG-KIT avec `cc` et en appelle une
fonction (`jbg_strerror`) plus `libc::getpid`. Puis un crate `hello-libc` qui ne dépend que de `libc` (aucun `cc`, aucun C), pour
trouver qui apporte `libiconv`.

```text
$ cargo build --release --target aarch64-apple-darwin
   Compiling find-msvc-tools v0.1.15
   Compiling shlex v2.0.1
   Compiling libc v0.2.191
   Compiling cc v1.11.1
   Compiling hello-cc v0.0.0 (<jetable>/crates/hello-cc)
    Finished `release` profile [optimized] target(s) in 3.65s
rc=0

$ cargo build --release --target x86_64-apple-darwin
   Compiling libc v0.2.191
   Compiling hello-cc v0.0.0 (<jetable>/crates/hello-cc)
    Finished `release` profile [optimized] target(s) in 0.96s
rc=0
```

```text
$ lipo -create -output hello-cc-universal <arm64> <x86_64> ; lipo -info
Architectures in the fat file: hello-cc-universal are: x86_64 arm64 

$ otool -arch arm64 -L hello-cc-universal
hello-cc-universal:
	/usr/lib/libiconv.2.dylib (compatibility version 7.0.0, current version 7.0.0)
	/usr/lib/libSystem.B.dylib (compatibility version 1.0.0, current version 1359.40.3)
-> bibliothèque(s) listée(s): 2

$ otool -arch x86_64 -L hello-cc-universal
hello-cc-universal:
	/usr/lib/libiconv.2.dylib (compatibility version 7.0.0, current version 7.0.0)
	/usr/lib/libSystem.B.dylib (compatibility version 1.0.0, current version 1359.40.3)
-> bibliothèque(s) listée(s): 2

$ ./hello-cc-universal
jbg_strerror(0) = "All OK" ; getpid() > 0 : true
rc=0
$ arch -x86_64 ./hello-cc-universal  (sous Rosetta)
jbg_strerror(0) = "All OK" ; getpid() > 0 : true
rc=0

$ nm -arch arm64 hello-cc-universal | grep -c ' [Tt] _jbg_'   (symboles JBIG définis dans la tranche)
1
$ nm -arch x86_64 hello-cc-universal | grep -c ' [Tt] _jbg_'   (symboles JBIG définis dans la tranche)
1
```

```text
$ (crate JETABLE avec libc seul, sans cc ni C) cargo build --release --target aarch64-apple-darwin
   Compiling hello-libc v0.0.0 (<jetable>/crates/hello-libc)
    Finished `release` profile [optimized] target(s) in 3.26s

$ otool -L target/aarch64-apple-darwin/release/hello-libc
target/aarch64-apple-darwin/release/hello-libc:
	/usr/lib/libiconv.2.dylib (compatibility version 7.0.0, current version 7.0.0)
	/usr/lib/libSystem.B.dylib (compatibility version 1.0.0, current version 1359.40.3)

$ grep -rn "link(name = \"iconv\"" ~/.cargo/registry/src/*/libc-0.2.191/src | head
~/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/libc-0.2.191/src/unix/bsd/apple/mod.rs:5545:#[cfg_attr(not(feature = "rustc-dep-of-std"), link(name = "iconv"))]
~/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/libc-0.2.191/src/unix/aix/mod.rs:2829:#[link(name = "iconv")]

$ grep -rn "iconv" ~/.rustup/toolchains/1.99.1-aarch64-apple-darwin/lib/rustlib/src 2>&1 | head -2   (sources de std, si présentes)
ls: ~/.rustup/toolchains/1.99.1-aarch64-apple-darwin/lib/rustlib/src: No such file or directory
```

Lecture : `libiconv.2.dylib` est listée sur les **deux** tranches du binaire qui lie `libc`, et sur `hello-libc` qui n'a ni `cc` ni
code C : elle vient donc de **`libc`**, par l'attribut `#[link(name = "iconv")]` de
`libc-0.2.191/src/unix/bsd/apple/mod.rs:5545`. Ce n'est pas `cc`. Conséquence pour R14, mesurée : « `otool -L` ne liste que
`libSystem` » est **faux** avec le crate `libc` tel quel (2 bibliothèques par tranche). Les sources de `std` ne sont pas installées
(`rustlib/src` n'existe pas, dernière ligne du bloc), donc rien n'a été lu de ce côté : seul le `hello` std seule (§2.3) fait foi.

### 2.5 Le contournement mesuré : `-Wl,-dead_strip_dylibs`

Même `hello-cc`, reconstruit avec `RUSTFLAGS="-C link-arg=-Wl,-dead_strip_dylibs"` (le lieur écarte une dylib dont aucun symbole n'est utilisé).

```text
$ file des objets C produits par le crate cc (un par cible)
target/aarch64-apple-darwin/release/build/hello-cc-a689fcc64fb48206/out/d971415abf8499d0-jbig.o: Mach-O 64-bit object arm64
target/aarch64-apple-darwin/release/build/hello-cc-a689fcc64fb48206/out/d971415abf8499d0-jbig_ar.o: Mach-O 64-bit object arm64
target/x86_64-apple-darwin/release/build/hello-cc-76b24463afe3ed82/out/d971415abf8499d0-jbig.o: Mach-O 64-bit object x86_64
target/x86_64-apple-darwin/release/build/hello-cc-76b24463afe3ed82/out/d971415abf8499d0-jbig_ar.o: Mach-O 64-bit object x86_64

$ RUSTFLAGS="-C link-arg=-Wl,-dead_strip_dylibs" cargo build --release --target X --target-dir target-ds   (variante : le lieur écarte les dylibs inutilisées)
    Finished `release` profile [optimized] target(s) in 3.13s
    Finished `release` profile [optimized] target(s) in 1.26s
$ otool -arch arm64 -L hello-cc-ds-universal
hello-cc-ds-universal:
	/usr/lib/libSystem.B.dylib (compatibility version 1.0.0, current version 1359.40.3)
-> bibliothèque(s) listée(s): 1
$ otool -arch x86_64 -L hello-cc-ds-universal
hello-cc-ds-universal:
	/usr/lib/libSystem.B.dylib (compatibility version 1.0.0, current version 1359.40.3)
-> bibliothèque(s) listée(s): 1
$ arch -x86_64 ./hello-cc-ds-universal
jbg_strerror(0) = "All OK" ; getpid() > 0 : true
rc=0
$ ./hello-cc-ds-universal
jbg_strerror(0) = "All OK" ; getpid() > 0 : true
rc=0
```

Lecture : une seule bibliothèque par tranche (`libSystem`), et l'exécutable tourne en natif et sous Rosetta. Le drapeau est mesuré
ici par `RUSTFLAGS` ; sa pose durable par un `build.rs` (`cargo:rustc-link-arg`) ou un `.cargo/config.toml` n'est **pas** mesurée (§9).
L'autre voie, plus nette, est de ne pas lier le crate `libc` (le `build.rs` à la main du §1.4 n'a que `libSystem`) et de déclarer les
quelques fonctions système à la main dans le crate qui porte l'`unsafe`.

### 2.6 Plancher de déploiement (`minos`) des binaires et des objets C

Non demandé, relevé parce que R14 parle d'Intel et que les objets C ont, on vient de le voir, un `-mmacosx-version-min` qui n'est pas celui de `rustc`. Version
minimale lue dans chaque tranche des trois exécutables jetables (`hello`, `hello-cc`, `hello-hand`), puis dans le binaire C actuel et dans les objets C des deux approches.

```text
$ vtool -arch arm64 -show-build hello-universal | grep -E 'architecture|cmd |minos|  version 1'
hello/hello-universal (architecture arm64):
      cmd LC_BUILD_VERSION
    minos 11.0
$ vtool -arch x86_64 -show-build hello-universal | grep -E 'architecture|cmd |minos|  version 1'
hello/hello-universal (architecture x86_64):
      cmd LC_VERSION_MIN_MACOSX
  version 10.12
$ vtool -arch arm64 -show-build hello-cc-universal | grep -E 'architecture|cmd |minos|  version 1'
hello-cc/hello-cc-universal (architecture arm64):
      cmd LC_BUILD_VERSION
    minos 11.0
$ vtool -arch x86_64 -show-build hello-cc-universal | grep -E 'architecture|cmd |minos|  version 1'
hello-cc/hello-cc-universal (architecture x86_64):
      cmd LC_VERSION_MIN_MACOSX
  version 10.12
$ vtool -arch arm64 -show-build hello-hand-universal | grep -E 'architecture|cmd |minos|  version 1'
../hello-hand-universal (architecture arm64):
      cmd LC_BUILD_VERSION
    minos 11.0
$ vtool -arch x86_64 -show-build hello-hand-universal | grep -E 'architecture|cmd |minos|  version 1'
../hello-hand-universal (architecture x86_64):
      cmd LC_VERSION_MIN_MACOSX
  version 10.12
$ vtool -show-build <depot>/build/rastertom12w | grep -E "architecture|cmd |minos|  version 1"   (le binaire C actuel, construit par le Makefile)
<depot>/build/rastertom12w:
      cmd LC_BUILD_VERSION
    minos 27.2

$ vtool -show-build <objet jbig.o du crate cc, arm64> | grep -E "cmd |minos"
      cmd LC_BUILD_VERSION
    minos 27.2

$ vtool -show-build <objet jbig.o du crate cc, x86_64> | grep -E "cmd |minos|  version 1"
      cmd LC_BUILD_VERSION
    minos 27.2

$ vtool -show-build <objet jbig.o du build.rs à la main, arm64> | grep -E "cmd |minos"
      cmd LC_BUILD_VERSION
    minos 27.2

$ vtool -show-build <objet jbig.o du build.rs à la main, x86_64> | grep -E "cmd |minos|  version 1"
      cmd LC_BUILD_VERSION
    minos 27.2
```

Lecture : les trois exécutables Rust disent **arm64 `minos 11.0`** et **x86_64 `LC_VERSION_MIN_MACOSX` 10.12** (valeurs de `rustc`). Les objets C, eux, portent
**`minos 27.2` dans les deux approches et les deux architectures** (aucune des deux ne fixe de plancher : `MACOSX_DEPLOYMENT_TARGET` n'est pas posé), comme le binaire C
actuel construit par le Makefile (`minos 27.2`). L'exécutable Rust qui embarque ces objets annonce donc 11.0 alors que son code C a été compilé pour 27.2. `cargo` n'a affiché aucun
avertissement dans les builds ci-dessus ; la sortie du lieur lui-même n'a pas été relue (non mesuré, §9). Ce que cet écart change sur une machine plus ancienne n'est **pas mesuré** (§9) ; la décision (quel plancher
la publication promet) est à prendre en PR-B, et `MACOSX_DEPLOYMENT_TARGET` (lu par `cc`) ou `-mmacosx-version-min` (à la main) la matérialise.

### 2.7 Le binaire C actuel lie `libcups` : le critère « libSystem seule » ne sera tenu que sans elle

```text
$ otool -L build/rastertom12w   (le binaire C actuel : référence pour le critère R14)
build/rastertom12w:
	/usr/lib/libcups.2.dylib (compatibility version 2.0.0, current version 2.14.0)
	/usr/lib/libSystem.B.dylib (compatibility version 1.0.0, current version 1359.40.3)

$ grep -rn "include <cups" src/ | head
src/job.c:3:#include <cups/cups.h>

$ nm -u build/rastertom12w | grep -c .   (symboles importés)
46

$ nm -u build/rastertom12w | grep -i cups
_cupsFreeOptions
_cupsGetOption
_cupsParseOptions
```

Lecture : `build/rastertom12w` liste `libcups.2.dylib` + `libSystem.B.dylib`. Le C n'importe que trois fonctions de CUPS
(`cupsParseOptions`, `cupsGetOption`, `cupsFreeOptions`) ; l'unique `#include <cups/…>` du filtre est dans `src/job.c`. Un filtre Rust qui doit satisfaire R14 devra
donc **réécrire ces trois fonctions** (ou accepter `libcups`, ce que R14 exclut). C'est un fait relevé, pas une décision.

## 3. Symboles `jbg_*` du binaire C (R19b)

### 3.1 Le binaire est-il à jour, et ce qu'il définit

```text
$ ls -l build/rastertom12w ; file build/rastertom12w
-rwxr-xr-x@ 1 <utilisateur>  staff  127312 Nov  5 23:06 build/rastertom12w
build/rastertom12w: Mach-O 64-bit executable arm64

$ make -n   (le binaire est-il à jour ? rien à faire attendu)
make: Nothing to be done for `all'.
rc=0

$ nm build/rastertom12w | grep -c " [Tt] _jbg_"   (symboles jbg_* DÉFINIS dans le binaire)
26

$ nm build/rastertom12w | grep " [Tt] _jbg_"
000000010000e9e8 t _jbg_buf_write
0000000100008864 T _jbg_ceil_half
000000010000bedc T _jbg_dec_free
000000010000bd48 T _jbg_dec_getheight
000000010000bd9c T _jbg_dec_getimage
000000010000bde0 T _jbg_dec_getsize
000000010000be5c T _jbg_dec_getsize_merged
000000010000bcf4 T _jbg_dec_getwidth
000000010000a184 T _jbg_dec_in
000000010000a140 T _jbg_dec_init
000000010000a170 T _jbg_dec_maxsize
000000010000c1ec T _jbg_dec_merge_planes
000000010000924c T _jbg_dppriv2int
0000000100009fb4 T _jbg_enc_free
00000001000088a4 T _jbg_enc_init
0000000100008bd8 T _jbg_enc_layers
0000000100008c44 T _jbg_enc_lrange
0000000100008a74 T _jbg_enc_lrlmax
0000000100008c74 T _jbg_enc_options
00000001000097a4 T _jbg_enc_out
0000000100008cb0 T _jbg_int2dppriv
000000010000c6e4 T _jbg_newlen
000000010000c5cc T _jbg_next_pscdms
000000010000bfdc T _jbg_split_planes
000000010000a118 T _jbg_strerror
000000010000887c T _jbg_stripes

$ nm build/rastertom12w | grep _jbg_ | grep -vc " [Tt] "   (jbg_* non définis ou autres)
3
```

### 3.2 Ce que NOTRE code appelle

```text
$ nm build/rastertom12w | grep _jbg_ | grep -v " [Tt] "   (les 3 autres lignes)
0000000100018000 d _jbg_dptable
0000000100019b00 d _jbg_resred
000000010000fb48 S _jbg_version

$ grep -rn "jbg_" src/ | grep -v "^src/.*://"   (appels et références dans NOTRE code)
src/jbigw.c:41:    struct jbg_enc_state enc;
src/jbigw.c:43:    jbg_enc_init(&enc, xd, yd, 1, plans, recueillir, &s);
src/jbigw.c:44:    jbg_enc_options(&enc, HP_JBIG_ORDER, HP_JBIG_OPTIONS, M12W_JBIG_BAND, 0, 0);
src/jbigw.c:45:    jbg_enc_out(&enc);
src/jbigw.c:46:    jbg_enc_free(&enc);

$ nm -u de chaque objet de notre code (build/*.o hors jbig*.o) : symboles jbg_* référencés
build/jbigw.o : _jbg_enc_free _jbg_enc_init _jbg_enc_options _jbg_enc_out 
(fin ; un objet absent de la liste ne référence aucun jbg_*)

$ ls build/*.o | wc -l
      21
```

Lecture du §3.1 et §3.2 : sur les 26 symboles `jbg_*` définis (minuscule `t` = interne), **10 sont des `jbg_dec_*`** (`free`, `getheight`,
`getimage`, `getsize`, `getsize_merged`, `getwidth`, `in`, `init`, `maxsize`, `merge_planes`) ; 7 sont des `jbg_enc_*` ; 9 portent un
autre nom (`jbg_buf_write`, `jbg_ceil_half`, `jbg_dppriv2int`, `jbg_int2dppriv`, `jbg_newlen`, `jbg_next_pscdms`, `jbg_split_planes`,
`jbg_strerror`, `jbg_stripes`) ; 3 autres lignes sont des données (`jbg_dptable`, `jbg_resred`, `jbg_version`). Le classement est fait **par
le nom**, sans avoir lu le code de chaque fonction. Les appels de NOTRE code (`src/jbigw.c:43-46`) sont **quatre, tous de l'encodeur** :
`jbg_enc_init`, `jbg_enc_options`, `jbg_enc_out`, `jbg_enc_free`. `nm -u` de chaque objet du filtre n'en trouve pas d'autres.

### 3.3 Le décodeur est du code mort, pas du code absent

Le Makefile ne passe pas `-dead_strip` à l'édition de liens : les deux fichiers `jbig.o` et `jbig_ar.o` entrent en entier. Preuve : le même
lien, rejoué à blanc hors dépôt avec `-Wl,-dead_strip` :

```text
$ make -n -B | grep -- "-o build/rastertom12w"   (la ligne d edition de liens du Makefile, jouee a blanc)
cc -std=c11 -D_POSIX_C_SOURCE=200809L -D_DARWIN_C_SOURCE -D_DEFAULT_SOURCE -Wall -Wextra -Werror -Wconversion -Wshadow -Wformat=2 -fstack-protector-strong -O2 -MMD -MP -Isrc -Ithird_party/jbig -o build/rastertom12w build/buf.o build/duplex.o build/emit.o build/encode.o build/halftone.o build/halftone_tables.o build/jbigw.o build/job.o build/log.o build/main.o build/page.o build/pjl.o build/ppdmin.o build/printer.o build/raster_in.o build/spool.o build/states.o build/ustatus.o build/zjs.o build/jbig.o build/jbig_ar.o -lcups

$ cc -o <tmp>/rastertom12w-dead-strip <memes 21 objets> -lcups -Wl,-dead_strip   (variante HORS depot)
rc=0

$ nm <variante> | grep -c " [Tt] _jbg_"
6

$ nm <variante> | grep " [Tt] _jbg_"
000000010000b430 t _jbg_buf_write
00000001000090e8 T _jbg_enc_free
0000000100008130 T _jbg_enc_init
0000000100008300 T _jbg_enc_options
00000001000088d8 T _jbg_enc_out
000000010000833c T _jbg_int2dppriv

$ nm <variante> | grep -c _jbg_dec_
0

$ ls -l build/rastertom12w <variante>
-rwxr-xr-x@ 1 <utilisateur>  wheel  108680 Nov  6 18:59 <tmp>/rastertom12w-dead-strip
-rwxr-xr-x@ 1 <utilisateur>  staff  127312 Nov  5 23:06 build/rastertom12w
```

### 3.4 Côté Rust : ce que `rustc` relie

Dans l'exécutable de `hello-cc` (§2.4), l'objet C `jbig.o` définit 26 symboles `jbg_*` dont 10 `jbg_dec_*`, mais l'exécutable relié n'en garde
**qu'un**, celui qui est appelé :

```text
$ nm target/aarch64-apple-darwin/release/build/hello-cc-*/out/*-jbig.o | grep -c " [Tt] _jbg_"   (symboles jbg_* DÉFINIS dans l objet C avant édition de liens)
26

$ nm target/aarch64-apple-darwin/release/build/hello-cc-*/out/*-jbig.o | grep -c " [Tt] _jbg_dec_"
10

$ nm -arch arm64 hello-cc-universal | grep " [Tt] _jbg_"   (après édition de liens par rustc, un seul appel : jbg_strerror)
00000001000009e8 T _jbg_strerror
```

Lecture : le lien fait par `rustc` n'a gardé que la fonction appelée (la cause exacte, un drapeau de `rustc` ou la table de l'archive, n'est pas relevée ici) ; un filtre Rust qui n'appelle que l'encodeur (via un bloc `extern "C"` qui ne
déclare que les `jbg_enc_*`) ne lie donc **aucun** `jbg_dec_*`. Conclusion R19b mesurée : **l'exposition par les appels est l'encodeur seul**
(4 fonctions) ; la formule du plan « symboles JBIG liés = encodeur seul » est vraie pour le build Rust et pour le binaire C relié avec
`-dead_strip`, **fausse pour le binaire C livré aujourd'hui** (26 `jbg_*` liés, dont 10 de décodage, jamais appelés).

## 4. JBIG-KIT 2.2 : lecture de la page amont et du `CHANGES` (R19b)

### 4.1 Sources lues (lecture seule, rien dans le dépôt)

- Page amont : https://www.cl.cam.ac.uk/~mgk25/jbigkit/ lue le **2026-11-06 à 18:03:23 UTC** (en-tête `Last-Modified` : dimanche 11 octobre 2026).
- `CHANGES` : https://www.cl.cam.ac.uk/~mgk25/jbigkit/CHANGES lu le **2026-11-06 à 18:00:34 UTC** (`Last-Modified` : vendredi 9 octobre 2026 ;
  306 lignes ; SHA-256 ci-dessous). Les deux fichiers sont dans le dossier jetable ; l'archive `jbigkit-2.2.tar.gz` **n'est pas téléchargée**.

```text
$ date -u +%Y-%m-%dT%H:%M:%SZ
2026-11-06T18:00:34Z

$ curl -sS --max-time 40 -D - -o jbigkit-CHANGES.txt https://www.cl.cam.ac.uk/~mgk25/jbigkit/CHANGES   (lecture seule, dans un dossier temporaire, pas dans le dépôt)
HTTP/1.1 200 OK
Last-Modified: Fri, 09 Oct 2026 22:28:59 GMT
Content-Length: 11294

$ wc -l jbigkit-CHANGES.txt ; shasum -a 256 jbigkit-CHANGES.txt
     306 jbigkit-CHANGES.txt
84662ecc89d5d34b0b478b7e314354b696ff033addb7254b60c4055ca1941a4e  jbigkit-CHANGES.txt

$ grep -n "^Changes in version" jbigkit-CHANGES.txt | head -4
5:Changes in version 2.2 (2026-10-09)
60:Changes in version 2.1 (2014-04-08)
84:Changes in version 2.0 (2008-08-30)
161:Changes in version 1.6 (2004-06-11)
```

La page amont (extraits pertinents, balises ôtées) :

```text
$ date -u +%Y-%m-%dT%H:%M:%SZ
2026-11-06T18:03:23Z

$ curl -sS --max-time 40 -D - -o jbigkit-index.html https://www.cl.cam.ac.uk/~mgk25/jbigkit/   (lecture seule, dossier temporaire)
HTTP/1.1 200 OK
Last-Modified: Sun, 11 Oct 2026 13:34:40 GMT
Content-Length: 13109

$ wc -c jbigkit-index.html ; shasum -a 256 jbigkit-index.html
   13109 jbigkit-index.html
648a1da014ec8c33c1567501116e4b1a11e8d2f7241f3baff4478efd66ccf48c  jbigkit-index.html

$ sed -e "s/<[^>]*>//g" jbigkit-index.html | grep -n -iE "2\.2|2\.1|version|release|security|CVE|download" | head -40
33:Download
35:The latest release of JBIG-KIT is
37:  https://www.cl.cam.ac.uk/~mgk25/jbigkit/download/jbigkit-2.2.tar.gz (2026-10-09)
43:You can also download the latest source code and full revision
49:(Releases appear in the git repository as tags on the “master”
50:branch, so to go to the current release 2.2 in git, do “git checkout
51:v2.2”.)
57:notifications of new releases.
62:Release announcement: Version 2.2 fixes a number of
67:Compatibility with version 2.1:
81:recompiled, as version 2.2 corrects a typo inside its definition.
145:    75 dpi low-resolution version of an image already, while the data
146:    necessary to reconstruct the full 300 dpi version for laser
155:    algorithm to generate high-quality low-resolution versions that
183:    order to allow earliest display of low-resolution versions.
204:    profile starting from version 1.5
211:Included Gray code conversion routines for efficient encoding
$ sed -e "s/<[^>]*>//g" jbigkit-index.html | sed -n 30,90p
image in memory, able to stream images of initially unknown
height.

Download

The latest release of JBIG-KIT is

  https://www.cl.cam.ac.uk/~mgk25/jbigkit/download/jbigkit-2.2.tar.gz (2026-10-09)


See the revision history for a summary of
recent changes.

You can also download the latest source code and full revision
history using git:

  git clone https://www.cl.cam.ac.uk/~mgk25/git/jbigkit


(Releases appear in the git repository as tags on the “master”
branch, so to go to the current release 2.2 in git, do “git checkout
v2.2”.)

<!--
Please subscribe to JBIG-KIT’s <a href=
"http://freecode.com/projects/jbigkit">freecode.com
entry if you are interested in receiving automatic
notifications of new releases.
-->



Release announcement: Version 2.2 fixes a number of
robustness problems in both libraries and in the command-line
converters. Users who process BIE or PBM/PGM data from untrusted
sources should upgrade.

Compatibility with version 2.1:



The full library jbig.c is only source compatible: struct
jbg_dec_state has gained a final maxmem field, which jbg_dec_init()
writes into the structure that the application itself provides.
Applications that use jbig.c therefore have to be recompiled against
the new jbig.h; merely replacing a shared libjbig at run time would
make jbg_dec_init() write past the end of their jbg_dec_state.

The T.85 library jbig85.c is both source and binary (ABI)
compatible, as none of its data structures changed. Applications that
use the jbg85_dec_finalheight() macro should nevertheless be
recompiled, as version 2.2 corrects a typo inside its definition.





Description

JBIG-KIT provides a portable library of compression and
decompression functions with a documented interface that you can

$ sed -e "s/<[^>]*>//g" jbigkit-index.html | grep -c "enc_state"   (la page cite-t-elle struct jbg_enc_state ?)
0

$ sed -e "s/<[^>]*>//g" jbigkit-index.html | grep -n "dec_state"
72:jbg_dec_state has gained a final maxmem field, which jbg_dec_init()
76:make jbg_dec_init() write past the end of their jbg_dec_state.

$ grep -c "enc_state" jbigkit-CHANGES.txt   (et le CHANGES ?)
0
```

### 4.2 Le texte du `CHANGES` de la 2.2 (puces 1 à 15, tel quel) et le début de la 2.1

```text
$ sed -n 1,59p jbigkit-CHANGES.txt

JBIG-KIT revision history
-------------------------

Changes in version 2.2 (2026-10-09)

This release fixes a number of robustness problems in both the library
and the command-line converters. Users who process BIE or PBM/PGM data
from untrusted sources should upgrade.

  - pbmtojbg and pbmtojbg85 now bound the width, height and maxval
    read from a PBM/PGM header, and check the size calculations that
    follow for integer overflow. Previously a crafted header could
    make them allocate a truncated buffer and then write past its end.

  - The jbig.c decoder will now, by default, return JBG_ENOMEM if the
    final image layer would occupy more than two gigabytes. Users can
    adjust this limit by changing sd->maxmem right after having called
    jbg_dec_init(&sd). This is to reduce the risk of denial-of-service
    attacks through excessive image dimensions (e.g., CVE-2017-9937).

  - jbg_newlen() now checks for the end of the data before reading a
    marker code and within a NEWLEN marker segment

  - fixed a typo in the jbg85_dec_finalheight() macro, which tested a
    misspelled JBG_VLENGHT instead of JBG_VLENGTH

  - jbg_enc_options() now tests the mx argument rather than my against
    the permitted range

  - jbgtopbm no longer divides by zero when option -d is applied to a
    BIE with an invalid BIH

  - pbmtojbg and jbgtopbm now open the output file only after the input
    file has been read completely, so that converting a file onto
    itself no longer destroys it

  - jbgtopbm85 now writes its progress messages to stderr, so that
    option -y no longer corrupts a PBM image written to standard output

  - pbmtojbg now aborts with an error message if the chosen combination
    of layer and stripe options encoded nothing, rather than silently
    leaving an empty output file behind

  - pbmtojbg and pbmtojbg85 now accept an ASCII PBM/PGM file whose
    final value is not followed by white space

  - "jbgtopbm -d" now also calculates the uncompressed image size

  - the Makefile uses $(MAKE) and $(LDFLAGS) in more places

  - the contrib directory, which held Atari ST project files
    contributed in 1996, has been removed

  - Polish translation PO file contributed by Jakub Bogusz

  - numerous corrections to comments and documentation



$ sed -n 60,70p jbigkit-CHANGES.txt   (début de la 2.1, pour contexte)
Changes in version 2.1 (2014-04-08)

This is a security-critical bug-fix release that remains API and ABI
backwards compatible to version 2.0. Users who process BIE data from
untrusted sources should upgrade.

  - fixed a buffer-overflow vulnerability in the jbig.c decoder,
    reported by Florian Weimer (Red Hat): CVE-2013-6369

  - fixed ability of corrupted input data to force jbig85.c decoder
    into an end-less loop
```

### 4.3 Qui touche quoi (classement de chaque puce)

Les quatre fichiers de JBIG-KIT repris dans `third_party/jbig/` sont `jbig.c`, `jbig.h`, `jbig_ar.c`, `jbig_ar.h` (+ `COPYING`) ; `jbig85.c`,
`pbmtojbg`, `jbgtopbm` et les autres convertisseurs **ne sont pas** dans le dépôt (§4.5, `PATCH.md`).

| # | Puce du `CHANGES` 2.2 (résumée) | Touche | Dans nos fichiers repris ? |
|---|---|---|---|
| 1 | `pbmtojbg`, `pbmtojbg85` bornent largeur, hauteur, maxval d'un en-tête PBM/PGM | convertisseurs | non |
| 2 | décodeur `jbig.c` : `JBG_ENOMEM` au-delà de 2 Go de dernière couche (CVE-2017-9937 cité) | décodeur (bibliothèque) | oui (`jbig.c`), code non appelé (§3) |
| 3 | `jbg_newlen()` teste la fin des données avant de lire un marqueur | BIE en entrée (bibliothèque) | oui (`jbig.c:3251`), code non appelé (§3) |
| 4 | faute de frappe `JBG_VLENGHT` dans la macro `jbg85_dec_finalheight()` | décodeur T.85 | non (`jbig85` absent) |
| 5 | **`jbg_enc_options()` teste `mx` et non plus `my`** | **ENCODEUR (bibliothèque)** | **oui (`jbig.c:886`), code appelé** |
| 6 | `jbgtopbm` : division par zéro évitée avec `-d` sur un BIH invalide | convertisseur | non |
| 7 | `pbmtojbg`, `jbgtopbm` ouvrent la sortie après avoir lu l'entrée | convertisseurs | non |
| 8 | `jbgtopbm85` écrit ses messages sur stderr | convertisseur | non |
| 9 | `pbmtojbg` échoue s'il n'a rien encodé | convertisseur | non |
| 10 | `pbmtojbg`, `pbmtojbg85` acceptent un PBM ASCII sans espace final | convertisseurs | non |
| 11 | `jbgtopbm -d` calcule aussi la taille décompressée | convertisseur | non |
| 12 | le Makefile amont utilise `$(MAKE)` et `$(LDFLAGS)` | build amont | non |
| 13 | le dossier `contrib` (projets Atari ST de 1996) est retiré | dépôt amont | non |
| 14 | traduction polonaise | doc/traduction | non |
| 15 | « numerous corrections to comments and documentation » | commentaires, doc | peut-être (commentaires de `jbig.c` ou `jbig.h`), non mesuré |

Total : **1 puce encodeur**, **3 décodeur/BIE** (2, 3, 4), **7 convertisseurs** (1, 6, 7, 8, 9, 10, 11), **4** build/dépôt/doc (12, 13, 14, 15).
La page amont ajoute un point de compatibilité : `struct jbg_dec_state` a gagné un champ final `maxmem` (donc `jbig.c` n'est que « source
compatible » avec la 2.1), et `jbig85.c` reste compatible binaire. `struct jbg_enc_state`, la seule structure que NOTRE code instancie
(`src/jbigw.c:41`), n'apparaît ni dans la page ni dans le `CHANGES` (0 occurrence de `enc_state`, dernières lignes du bloc du §4.1).

### 4.4 L'unique correctif d'encodeur : sa portée sur nos arguments

Le code de la 2.1 embarquée (lecture seule ; la sortie du `sed` est coupée à la fin de la fonction, la suite est le début de `encode_sde`, sans rapport), et l'appel de `src/jbigw.c` :

```text
$ sed -n 880,925p third_party/jbig/jbig.c   (jbg_enc_options de la 2.1 embarquée)

/*
 * The following function allows to specify the bits describing the
 * options of the format as well as the maximum AT movement window and
 * the number of layer 0 lines per stripes.
 */
void jbg_enc_options(struct jbg_enc_state *s, int order, int options,
		     unsigned long l0, int mx, int my)
{
  if (order >= 0 && order <= 0x0f) s->order = order;
  if (options >= 0) s->options = options;
  if (l0 > 0) s->l0 = l0;
  if (mx >= 0 && my < 128) s->mx = mx;
  if (my >= 0 && my < 256) s->my = my;

  return;
}
```

```text
$ grep -n "HP_JBIG_ORDER\|HP_JBIG_OPTIONS\|M12W_JBIG_BAND" src/*.h | head
src/page.h:17:#define M12W_JBIG_BAND 128u                     /* lignes par bande JBIG (L0 du BIH) : XD est un multiple de 128 */

$ sed -n 36,50p src/jbigw.c
    const size_t taille_bitmap = (size_t)(xd / 8u) * yd;
    sink s;
    s.echec = 0;
    m12w_buf_init(&s.flux, taille_bitmap + ((size_t)1 << 20));

    struct jbg_enc_state enc;
    unsigned char *plans[1] = {(unsigned char *)bitmap}; /* JBIG-KIT ne modifie pas le bitmap d'entrée */
    jbg_enc_init(&enc, xd, yd, 1, plans, recueillir, &s);
    jbg_enc_options(&enc, HP_JBIG_ORDER, HP_JBIG_OPTIONS, M12W_JBIG_BAND, 0, 0);
    jbg_enc_out(&enc);
    jbg_enc_free(&enc);

    if (s.echec || s.flux.len < M12W_JBIG_BIH_LEN) {
        m12w_buf_free(&s.flux);
        return M12W_E_JBIG;

$ grep -n "jbg_newlen" third_party/jbig/jbig.c
2615:     * preprocess BIE with jbg_newlen() before passing it to the decoder,
3251:int jbg_newlen(unsigned char *bie, size_t len)
```

Lecture, la partie déduite étant dite : en 2.1, `if (mx >= 0 && my < 128) s->mx = mx;` teste `my` là où le sens voudrait `mx`. Notre appel passe
`mx = 0` et `my = 0` : le test vaut `0 >= 0 && 0 < 128`, donc `s->mx = 0` ; le second vaut `0 >= 0 && 0 < 256`, donc `s->my = 0`. Selon le
`CHANGES` 2.2, le premier test porte désormais sur `mx` (`mx >= 0 && mx < 128` par construction de la phrase) : avec `mx = 0` le résultat est
le même, `s->mx = 0`. **Le correctif d'encodeur de la 2.2 ne change donc pas l'état de l'encodeur pour les arguments que le filtre passe.**
Réserve : le code de la 2.2 n'a pas été lu (l'archive n'est pas téléchargée), cette égalité est déduite de la phrase du `CHANGES` et du code 2.1.
Les trois autres appels de NOTRE code (`jbg_enc_init`, `jbg_enc_out`, `jbg_enc_free`) ne sont nommés par aucune puce de la 2.2 :

```text
$ sed -n 5,59p jbigkit-CHANGES.txt | grep -n "jbg_enc_\|jbg_dec_\|jbg_newlen\|jbg85_"   (fonctions nommées par la 2.2)
15:    jbg_dec_init(&sd). This is to reduce the risk of denial-of-service
18:  - jbg_newlen() now checks for the end of the data before reading a
21:  - fixed a typo in the jbg85_dec_finalheight() macro, which tested a
24:  - jbg_enc_options() now tests the mx argument rather than my against

$ sed -n 5,59p jbigkit-CHANGES.txt | grep -c "jbg_enc_init\|jbg_enc_out\|jbg_enc_free"   (nos trois autres appels)
0
```

### 4.5 Ce que contient l'embarqué, et ce que dit déjà `PATCH.md`

```text

$ ls third_party/jbig
COPYING
PATCH.md
UPSTREAM.sha256
jbig.c
jbig.h
jbig.patch
jbig_ar.c
jbig_ar.h

$ ls third_party/jbig | grep -ci "85\|pbm"   (jbig85, pbmtojbg, jbgtopbm repris ?)
0
```

```text
$ cat third_party/jbig/PATCH.md   (lecture seule)
# JBIG-KIT 2.1 embarqué : origine et correctif

## Origine

- Archive : `jbigkit-2.1.tar.gz` (27/03/2014), https://www.cl.cam.ac.uk/~mgk25/jbigkit/download/jbigkit-2.1.tar.gz
- SHA-256 de l'archive : `de7106b6bfaf495d6865c7dd7ac6ca1381bd12e0d81405ea81e7f2167263d932`
- Licence : GPL-2.0-ou-plus (`COPYING`), auteur Markus Kuhn. Seuls `libjbig/jbig.c`, `jbig.h`, `jbig_ar.c`,
  `jbig_ar.h` et `COPYING` sont repris.
- Empreintes des fichiers d'origine : `UPSTREAM.sha256` (avant correctif).

## Le correctif (un seul appel neutralisé)

`jbig.patch`, ligne 1465 de `jbig.c` : l'appel `jbg_buf_remove_zeros()` à la fin de l'encodage d'un PSCD est retiré.
Cette fonction supprime les octets `00` de fin de chaque flux ; le filtre HP (`rastertozjs`) les **conserve**.
Sans le correctif, les chunks BID de la M12w diffèrent d'un ou plusieurs octets (mesuré sur les captures de
`captures/`). Aucune autre ligne de JBIG-KIT n'est modifiée.

Conséquence assumée : `jbg_buf_remove_zeros` devient une fonction statique inutilisée ; les fichiers de
`third_party/` se compilent donc SANS `-Werror` (voir le `Makefile`).

## Vérification hors ligne

`tools/check-vendor.sh` ré-applique le correctif à l'envers sur une copie temporaire de `jbig.c` et compare les
cinq empreintes à `UPSTREAM.sha256` : toute dérive (fichier modifié à la main, correctif déplacé) échoue.

## Pourquoi pas JBIG-KIT 2.2 ou un autre codeur

Le codage arithmétique est sensible au moindre détail : seul le code d'origine garantit l'octet exact. Toutes les
mesures d'octet exact ont été faites sur la version 2.1 (la 2.2 n'a pas été éprouvée) ; un codeur T.82 réécrit
coûterait cher pour un risque d'écart d'octet (décision : PLAN.md §1, « JBIG-KIT embarqué corrigé »).

$ cat third_party/jbig/UPSTREAM.sha256
0d37723baf6e2884509c842033eb92f6baa4f110b8427701dc867aa3cac08a85  jbig.c
4c55c6dcd8beab3c330a7c2334d9352b7951154c7ebd90037d120fce1dde1e73  jbig.h
ae9fa2575d73a0cd50c6a32621ab2b6c4ca5f1115d27d636f461275c1d1e62f3  jbig_ar.c
c5dcac0af444f6b5b4470775a3b1f020243970692e8d776767e717154f3de7fa  jbig_ar.h
91df39d1816bfb17a4dda2d3d2c83b1f6f2d38d53e53e41e8f97ad5ac46a0cad  COPYING

$ grep -n "JBG85\|jbig85\|define JBG_VERSION\|jbg_version\|JBG_ENOMEM" third_party/jbig/jbig.h | head
17:#define JBG_VERSION    "2.1"
18:#define JBG_VERSION_MAJOR 2
19:#define JBG_VERSION_MINOR 1
```

### 4.6 Position : confirmée, avec ses faits

Position proposée par le plan (R19b A) : **rester sur la 2.1 corrigée ; n'adopter la 2.2 que sous un différentiel identique à l'octet.** Les faits
la confirment, sur quatre points qui sont chacun lus ou mesurés plus haut :

1. Le seul correctif d'encodeur de la 2.2 est la puce 5 (`mx` / `my`), sans effet sur `mx = my = 0` (§4.4, avec la réserve du code 2.2 non lu).
2. Tous les autres correctifs de bibliothèque sont dans le décodeur ou le traitement d'un BIE existant (`jbg_dec_*`, `jbg_newlen`, `jbig85`),
   code que le filtre n'appelle pas (§3.2) et que le build Rust ne lie pas (§3.4) ; les convertisseurs ne sont pas dans le dépôt.
3. Le `CHANGES` adresse sa recommandation à « Users who process BIE or PBM/PGM data from untrusted sources » ; le filtre produit un BIE à
   partir de son propre bitmap et ne lit ni BIE ni PBM (§3.2). C'est une lecture de NOTRE code, pas une affirmation du `CHANGES` sur la sécurité de la 2.1.
4. L'octet exact n'a été mesuré que sur la 2.1 (`PATCH.md`, §4.5) ; la 2.2 imposerait de ré-appliquer la modification d'une ligne
   (`jbg_buf_remove_zeros()`, `jbig.c:1465`), de recalculer les cinq empreintes de `UPSTREAM.sha256`, et de rejouer le différentiel. Aucun de ces
   trois travaux n'est fait ici.

Ce qui ne change pas la conclusion mais la nuance : le code de décodage reste dans le source embarqué (`jbig.c` entier est compilé et audité),
et le `CHANGES` de la 2.1 qualifie cette version de « security-critical bug-fix release » pour le décodeur (CVE-2013-6369 et une boucle sans fin de
`jbig85.c`, puces citées au §4.2) : la 2.1 embarquée en bénéficie déjà. Je ne conteste donc pas la position. Je ne tire aucune autre conclusion de sécurité sur la 2.1 ou la 2.2 que ce que le `CHANGES` dit (cité au §4.2) ; le critère de
sortie, si on veut un jour la 2.2, reste le différentiel identique à l'octet.

## 5. `CARGO` du Makefile

Une ligne à retenir : sans `cargo` dans le `PATH`, `CARGO ?= …` du Makefile retombe sur `/opt/homebrew/opt/rustup/bin/cargo`, ajoute ce dossier au `PATH`
(la ligne `make -n` montre `PATH="/opt/homebrew/opt/rustup/bin/:$PATH"` devant chaque commande), et les quatre commandes de `portes-rust` (`fmt --check`,
`clippy`, `test`, `xtask verifier`) s'exécutent d'affilée et rendent rc=0 ; `rustfmt` et `clippy` répondent à `--version` dans les mêmes conditions.

```text
$ command -v cargo ; echo rc=$?   (le shell de la mesure : PAS de cargo dans le PATH)
rc=1

$ make -pn portes-rust 2>/dev/null | grep -E "^(CARGO|RUST_PATH|RUST_FLAGS) "
RUST_FLAGS := --frozen --offline
CARGO = $(or $(shell command -v cargo 2>/dev/null),/opt/homebrew/opt/rustup/bin/cargo)
RUST_PATH = $(if $(findstring /,$(CARGO)),PATH="$(dir $(CARGO)):$$PATH" )

$ make -n portes-rust
cd rust && PATH="/opt/homebrew/opt/rustup/bin/:$PATH" /opt/homebrew/opt/rustup/bin/cargo fmt --check
cd rust && PATH="/opt/homebrew/opt/rustup/bin/:$PATH" /opt/homebrew/opt/rustup/bin/cargo clippy --frozen --offline --all-targets -- -D warnings
cd rust && PATH="/opt/homebrew/opt/rustup/bin/:$PATH" /opt/homebrew/opt/rustup/bin/cargo test --frozen --offline
cd rust && PATH="/opt/homebrew/opt/rustup/bin/:$PATH" /opt/homebrew/opt/rustup/bin/cargo --frozen --offline xtask verifier

$ nice -n 10 make portes-rust 2>&1 | tail -25   (les quatre commandes jouées pour de vrai)
test ppd::tests::le_ppd_ne_contient_que_de_l_ascii_hors_traductions ... ok
test ppd_lecture::tests::un_defaut_hors_des_choix_est_refuse ... ok
test ppd::tests::les_seize_contraintes_sont_ecrites_dans_les_deux_sens ... ok
test ppd::tests::le_ppd_porte_la_marque_le_filtre_et_le_bac_auto_par_defaut ... ok
test ppd_lecture::tests::un_nom_de_choix_hors_du_jeu_de_caracteres_est_refuse ... ok
test ppd::tests::le_ppd_n_a_ni_usbink_ni_commandes ... ok
test ppd_lecture::tests::un_ppd_correct_se_lit_comme_le_filtre ... ok
test tests::l_aide_nomme_l_outil_et_les_trois_commandes ... ok
test tests::les_appels_mal_formes_sont_refuses ... ok
test ppd_lecture::tests::un_gabarit_qui_ne_commence_pas_par_pjl_set_est_refuse ... ok
test tests::les_commandes_se_lisent ... ok
test verifier::tests::l_ecart_de_longueur_est_signale ... ok
test ppd::tests::la_generation_est_deterministe ... ok
test verifier::tests::un_code_dmpaper_qui_change_dans_le_c_est_refuse ... ok
test verifier::tests::un_octet_change_dans_le_ppd_est_nomme ... ok
test verifier::tests::un_nom_de_choix_hors_du_jeu_du_filtre_est_refuse ... ok
test verifier::tests::une_regle_token_ok_modifiee_dans_le_c_est_signalee ... ok
test verifier::tests::une_taille_de_papiers_dans_le_c_qui_bouge_est_refusee ... ok
test verifier::tests::le_depot_tel_quel_ne_diverge_pas ... ok
test verifier::tests::une_valeur_de_donnees_changee_sans_regeneration_est_refusee ... ok

test result: ok. 46 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.01s

cd rust && PATH="/opt/homebrew/opt/rustup/bin/:$PATH" /opt/homebrew/opt/rustup/bin/cargo --frozen --offline xtask verifier
verifier : conforme (packaging/m12w-natif.ppd identique à sa régénération, PAPIERS[] et lecteur du filtre concordent)
rc=0

$ cd rust && PATH="/opt/homebrew/opt/rustup/bin:$PATH" cargo fmt --version ; ... cargo clippy --version
rustfmt 1.10.0-stable (58cf8f9c35 2026-10-13)
clippy 0.1.99 (58cf8f9c35 2026-10-13)
```

## 6. Liste blanche de dépendances : ce que la mesure permet

Critère du plan : chaque crate de plus est du code à auditer. Trois listes sont possibles ; les chiffres sont ceux du §1 et du §2.

| Liste | Crates tierces | `.rs` tiers à lire | `otool -L` sans drapeau | Coût dans le dépôt | Mesuré |
|---|---|---|---|---|---|
| A. `libc` + `cc` (règle A3 prise au mot) | 4 | 149 688 lignes | libSystem + **libiconv** | `build.rs` de 13 lignes + drapeau de lien | §1.2, §1.3, §2.4, §2.5 |
| B. `libc` seule + `build.rs` à la main | 1 | 133 106 lignes | libSystem + **libiconv** | `build.rs` de 35 lignes + drapeau de lien | §1.4, §2.4 |
| C. aucune crate tierce, `build.rs` à la main, fonctions système déclarées à la main | 0 | 0 | libSystem seule | `build.rs` de 35 lignes + déclarations `extern` du crate `unsafe` | §1.4 ; les déclarations ne sont pas mesurables sans le code du filtre (§9) |

Au sens du critère (code à auditer), l'ordre est **C < B < A**. La règle A3 permet A (2 transitives de `cc`, pas plus de 3). Le critère discriminant
entre B et C est la surface réelle de `libc` que le filtre utilisera (nombre de fonctions et de structures, dont la disposition mémoire doit
alors être écrite à la main dans C) : elle dépend du code du filtre et n'est donc **pas mesurée ici**. Toute liste qui garde le crate `libc` doit
régler `libiconv` (drapeau de lien, §2.5) pour tenir R14 tel qu'écrit. Les portes du Makefile tournent en `--frozen --offline` : toute crate tierce
devra être dans le cache de chaque machine qui fait `make portes`, ou vendorisée dans le dépôt, ce qui n'est pas mesuré ici (§9). C'est à
trancher en tête de PR-B, avec la surface `libc` réelle sur la table.

## 7. Garde-fous joués avant le commit

```text
$ git rev-parse --abbrev-ref HEAD ; git rev-parse --short HEAD
chantier/rust-core
b4524de

$ make check-vendor
tools/check-vendor.sh
check-vendor: ok (JBIG-KIT 2.1 + jbig.patch)
rc=0

$ shellcheck $(git ls-files "*.sh") ; echo rc=$?   (avec -x)
rc=0

$ git ls-files "*.sh" | wc -l
      12

$ git diff --stat b4524de -- src third_party tests rust packaging ; echo "(fin)"
(fin : sortie vide)

$ git status --short ; echo "(fin)"
(fin : sortie vide)
```

`make portes-rust` (§5) a joué `cargo fmt --check`, `clippy -D warnings`, `cargo test` (46 tests de `xtask` passés) et `cargo xtask verifier`
(« conforme »), l'ensemble rend rc=0.

## 8. Decision-record

**D1. Ce document plutôt que `third_party/jbig/PATCH.md`.** Le plan prévoyait une note dans `PATCH.md`. Choix : un document neuf,
`docs/dev/PREVOL-RUST.md`, parce que `third_party/` est du code tiers « jamais modifié à la main » (règle du dépôt) et que `make check-vendor` doit
rester vert sans que la mission y touche. `PATCH.md` reste exact : sa phrase « la 2.2 n'a pas été éprouvée » est confirmée au §4.5 et complétée
par le `CHANGES` (§4.3). Alternative écartée : ajouter la note dans `PATCH.md` (la mission l'interdit). Critère : `git diff --stat b4524de -- third_party` vide (§7).

**D2. JBIG-KIT : 2.1 corrigée conservée ; 2.2 seulement sous différentiel identique** (R19b A confirmée, §4.6). Alternative : adopter la 2.2 tout de
suite pour ses correctifs de décodeur : écartée, ces correctifs portent sur du code que le filtre n'appelle pas ni ne lie (§3). Critère : le
différentiel octet pour octet sur le corpus, à rejouer avec la 2.2 et le correctif d'une ligne ré-appliqué.

**D3. Exposition JBIG-KIT = encodeur seul, par les appels** (4 fonctions) et, côté Rust, par l'édition de liens (§3.4) ; le binaire C livré garde
le décodeur en code mort (§3.3). Aucun changement de code demandé ici ; le gain si on le voulait est `-Wl,-dead_strip` au Makefile (108 680 octets
contre 127 312, 6 `jbg_*` contre 26), proposé et non appliqué (hors périmètre).

**D4. `libc` et R14.** Le critère « `otool -L` ne liste que `libSystem` » est faux avec le crate `libc` (§2.4). Deux voies, à choisir en tête de PR-B :
(a) garder `libc` et poser `-Wl,-dead_strip_dylibs` (mesuré par `RUSTFLAGS`, §2.5) ; (b) ne pas lier `libc` (liste C, §6). Recommandation :
(b) si la surface système du filtre est petite, (a) sinon ; critère discriminant : le nombre de fonctions/structures `libc` que le filtre utilise.

**D5. Liste blanche : à ratifier en tête de PR-B** parmi A/B/C du §6. La règle A3 autorise A ; le critère « code à auditer » classe C < B < A.
Recommandation provisoire : C si la surface système tient en quelques fonctions sans structure complexe, sinon B ; A ne se justifie que par 22 lignes de
`build.rs` économisées (13 au lieu de 35), ce qui ne paie pas 16 582 lignes de `cc`, `find-msvc-tools` et `shlex` à lire.

**D6. `libcups`.** Le C lie `libcups` pour 3 fonctions (§2.7). Un filtre Rust conforme à R14 les réécrit ; à inscrire au plan de PR-B.

**D7. Plancher de déploiement.** Aucun `MACOSX_DEPLOYMENT_TARGET` n'est posé (C actuel en `minos 27.2`, objets C des deux approches en 27.2, exécutable Rust en 11.0 / 10.12, §2.6). À décider en tête de PR-B : le plancher que la publication promet, posé explicitement dans le `build.rs` ou l'environnement des portes. Critère : la plus ancienne version de macOS qu'on s'engage à servir.

## 9. Ce qui n'a PAS pu être mesuré

- **La surface `libc` réelle du filtre** : aucun code du filtre n'existe (mission sans code). Elle décide entre les listes B et C (§6).
- **La pose durable de `-Wl,-dead_strip_dylibs`** (par `build.rs` ou `.cargo/config.toml`) : mesuré seulement par `RUSTFLAGS` en ligne de commande (§2.5).
- **Un `build.rs` conforme aux lints du workspace** : le jetable du §1.4 utilise `expect` et `assert!`, que `rust/Cargo.toml` refuse ; le coût exact d'une
  version conforme n'est pas chiffré.
- **La sortie du lieur** (`ld`) lors des builds jetables : `cargo` n'a affiché aucun avertissement, mais la sortie du lieur n'a pas été relue.
- **L'effet de l'écart `minos`** (objets C en 27.2, exécutable Rust déclaré en 11.0 / 10.12, §2.6) sur une machine plus ancienne : seul l'écart est lu, aucune machine plus ancienne n'a été essayée.
- **L'effet des drapeaux ajoutés par `cc`** (`-fPIC`, `-ffunction-sections`, `-fdata-sections`, §1.4) sur le flux JBIG produit : le différentiel d'octet de PR-B le dira.
- **Une machine Intel réelle** : seul Rosetta est mesuré (`arch -x86_64`) ; le plan R14 prévoit de l'écrire dans la doc (« testé sous Rosetta, pas sur Intel réel »).
- **Le comportement du code source de JBIG-KIT 2.2** : l'archive n'est pas téléchargée (consigne du brief). Le § 4.4 déduit l'effet de la puce 5 du texte du
  `CHANGES` et du code 2.1. Le différentiel d'octet sur la 2.2 n'est pas mesuré.
- **Les commentaires et la doc corrigés par la puce 15** : peuvent toucher `jbig.c`/`jbig.h` ; non lu.
- **Les portes `--frozen --offline` avec des dépendances tierces** : cache ou vendoring de `cargo` non mesurés (§6).
- **Les temps de compilation** : la machine était chargée, les durées de `cargo build` affichées ne sont pas comparables.
- **Hors mission, donc non mesuré** : Gatekeeper (T5), publication, bornes de durée, l'assistant de comparaison `tests/diff/`, les 317 cas sous Rosetta.

## 10. Ce que la cible x86_64 a installé sur le Mac

| Quoi | Où | Taille |
|---|---|---|
| composant `rust-std` de `x86_64-apple-darwin` | `~/.rustup/toolchains/1.99.1-aarch64-apple-darwin/lib/rustlib/x86_64-apple-darwin` (+ `manifest-rust-std-x86_64-apple-darwin`) | 150 408 Ko |
| la chaîne 1.99.1 entière | `~/.rustup/toolchains/1.99.1-aarch64-apple-darwin` | 474 244 Ko avant, 624 660 Ko après |
| crates téléchargées par `cargo` (cache) | `~/.cargo/registry` : `cc 1.11.1` au moins (ligne `Downloaded`) ; `find-msvc-tools`, `shlex`, `libc` sont dans le cache (§1.3), sans savoir lesquelles y étaient déjà | non mesuré |

Rien d'autre : pas de `sudo`, pas de Homebrew, pas de changement dans le dépôt. La commande n'a visé que `--toolchain 1.99.1-aarch64-apple-darwin` (§2.2) : la chaîne `stable-aarch64-apple-darwin`, celle par défaut, n'a pas été touchée. Pour défaire : `rustup target remove x86_64-apple-darwin --toolchain
1.99.1-aarch64-apple-darwin` (non jouée). Les crates jetables et leurs dossiers `target/` sont dans le dossier de travail de la session, hors dépôt.
