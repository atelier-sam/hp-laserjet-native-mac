//! La disposition mémoire des structures de `m12w-sys` contre celle du compilateur C du système (`tests/diff/probe_sys.c`).
//!
//! La sonde est COMPILÉE PAR CE TEST, pour la tranche qui le joue (`-arch arm64` ou `-arch x86_64`), dans `CARGO_TARGET_TMPDIR`
//! (sous `target/`, ignoré de git) : elle n'a donc besoin d'aucune étape préalable et le test ne rougit plus dans un export vierge
//! du dépôt (`git archive`), où `make diff-aides` n'a jamais tourné. C'était l'ancien défaut : la sonde venait de `build/`, et son
//! absence était un échec avec la commande à lancer.
//!
//! CE QUI RESTE : il faut un compilateur C (`CC`, sinon `cc` : la valeur par défaut du `Makefile`), et son absence est un ÉCHEC avec
//! cette phrase, jamais un saut silencieux : un test vert qui n'a rien comparé ne prouve rien (R8). Le texte de la sonde est ensuite
//! comparé, ligne pour ligne, à ce que les déclarations Rust donnent.
//!
//! La tranche x86_64 se joue sous Rosetta : `cargo test --target x86_64-apple-darwin -p m12w-sys` (la porte `plancher` de
//! `cargo xtask` le fait). Sur Intel réel elle n'a pas été jouée (voir docs/dev/RUST-ARCHITECTURE.md).
//!
//! SOUS LINUX (x86_64, glibc) le même test compile la même sonde avec le `cc` de la machine, sans `-arch` (gcc n'en a pas : il
//! compile pour la machine qui le porte). Les constantes et les structures que le Rust déclare pour Linux sont donc comparées à
//! `gcc` + glibc, jamais à un chiffre écrit de mémoire. Lancé par `tools/build-linux.sh` (cible `test-rust`).
#![cfg(any(target_os = "macos", target_os = "linux"))]

use m12w_sys::jbig::{ETAT_ALIGNEMENT, ETAT_TAILLE};
use m12w_sys::{CONSTANTES, ClockId, NfdsT, PollFd, SigAction, SigsetT, SsizeT, Timespec};
use std::ffi::{c_int, c_short};
use std::mem::{align_of, offset_of, size_of};
use std::path::PathBuf;
use std::process::Command;

/// Le texte que la sonde du C doit imprimer, construit depuis les déclarations Rust.
fn attendu() -> String {
    let mut t = String::new();
    let mut structure =
        |nom: &str, taille: usize, alignement: usize, decalages: &[(&str, usize)]| {
            t.push_str(&format!(
                "taille {nom} {taille}\nalignement {nom} {alignement}\n"
            ));
            for (champ, d) in decalages {
                t.push_str(&format!("decalage {nom}.{champ} {d}\n"));
            }
        };
    structure(
        "pollfd",
        size_of::<PollFd>(),
        align_of::<PollFd>(),
        &[
            ("fd", offset_of!(PollFd, fd)),
            ("events", offset_of!(PollFd, events)),
            ("revents", offset_of!(PollFd, revents)),
        ],
    );
    structure(
        "timespec",
        size_of::<Timespec>(),
        align_of::<Timespec>(),
        &[
            ("tv_sec", offset_of!(Timespec, tv_sec)),
            ("tv_nsec", offset_of!(Timespec, tv_nsec)),
        ],
    );
    structure(
        "sigaction",
        size_of::<SigAction>(),
        align_of::<SigAction>(),
        &[
            ("sa_handler", offset_of!(SigAction, sa_handler)),
            ("sa_mask", offset_of!(SigAction, sa_mask)),
            ("sa_flags", offset_of!(SigAction, sa_flags)),
        ],
    );
    // Le stockage de `struct jbg_enc_state` : la taille et l'alignement seulement, aucun champ n'est déclaré côté Rust.
    structure("jbg_enc_state", ETAT_TAILLE, ETAT_ALIGNEMENT, &[]);
    // Les types scalaires des signatures des six fonctions déclarées à la main (`liaison_descripteurs`, `liaison_signaux`,
    // `liaison_horloge`) : une signature écrite avec un type d'une autre largeur compilerait, et lirait ou écrirait à côté.
    for (nom, taille) in [
        ("nfds_t", size_of::<NfdsT>()),
        ("clockid_t", size_of::<ClockId>()),
        ("ssize_t", size_of::<SsizeT>()),
        ("size_t", size_of::<usize>()),
        ("sigset_t", size_of::<SigsetT>()),
        ("int", size_of::<c_int>()),
        ("short", size_of::<c_short>()),
    ] {
        t.push_str(&format!("taille_type {nom} {taille}\n"));
    }
    for (nom, valeur) in CONSTANTES {
        t.push_str(&format!("constante {nom} {valeur}\n"));
    }
    t
}

fn racine_du_depot() -> PathBuf {
    // rust/m12w-sys -> rust -> racine
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// Compile `tests/diff/probe_sys.c` pour `tranche` (nom d'architecture d'Apple clang) avec les drapeaux de durcissement du
/// `Makefile` (`-Wall -Wextra -Werror -Wconversion -Wshadow -Wformat=2`) : la sonde est du code du dépôt, elle passe la même barre.
///
/// `etiquette` nomme l'APPELANT et entre dans le nom du fichier produit : cargo joue les tests d'un même binaire en parallèle, et sur
/// la tranche x86_64 les deux tests demandent la MÊME tranche. Sans étiquette ils écrivaient tous deux `probe_sys-x86_64`, et l'édition
/// de liens de l'un échouait (`ld: open() failed, errno=17`) pendant que l'autre produisait le fichier, ce que seule la première
/// exécution de `cargo test --target x86_64-apple-darwin` (P3.6c) a montré : sur arm64 les deux tranches diffèrent, donc le défaut
/// restait caché.
fn compiler_la_sonde(tranche: &str, etiquette: &str) -> Result<PathBuf, String> {
    let racine = racine_du_depot();
    let cc = std::env::var("CC").unwrap_or_else(|_| "cc".to_string());
    let sortie =
        PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("probe_sys-{tranche}-{etiquette}"));
    let mut commande = Command::new(&cc);
    commande.args([
        "-std=c11",
        "-D_POSIX_C_SOURCE=200809L",
        "-D_DARWIN_C_SOURCE",
        "-D_DEFAULT_SOURCE",
        "-Wall",
        "-Wextra",
        "-Werror",
        "-Wconversion",
        "-Wshadow",
        "-Wformat=2",
    ]);
    // `-arch` est une option d'Apple clang : sous Linux, gcc compile pour la machine qui le porte, et la refuserait.
    if cfg!(target_os = "macos") {
        commande.args(["-arch", tranche]);
    }
    let resultat = commande
        .arg("-I")
        .arg(racine.join("third_party/jbig"))
        .arg("-o")
        .arg(&sortie)
        .arg(racine.join("tests/diff/probe_sys.c"))
        .output()
        .map_err(|e| {
            format!(
                "le compilateur C `{cc}` ne se lance pas ({e}) : ce test compile tests/diff/probe_sys.c avec CC, sinon cc"
            )
        })?;
    if !resultat.status.success() {
        return Err(format!(
            "{cc} n'a pas compilé tests/diff/probe_sys.c pour {tranche} ({}) :\n{}",
            resultat.status,
            String::from_utf8_lossy(&resultat.stderr)
        ));
    }
    Ok(sortie)
}

#[test]
fn la_disposition_rust_est_celle_du_compilateur_c() -> Result<(), String> {
    let tranche = if cfg!(target_arch = "aarch64") {
        "arm64"
    } else if cfg!(target_arch = "x86_64") {
        "x86_64"
    } else {
        return Err("tranche inconnue : ni arm64 ni x86_64".into());
    };
    let sonde = compiler_la_sonde(tranche, "disposition")?;
    let sortie = Command::new(&sonde)
        .output()
        .map_err(|e| format!("{} ne se lance pas : {e}", sonde.display()))?;
    if !sortie.status.success() {
        return Err(format!("{} : sortie {}", sonde.display(), sortie.status));
    }
    comparer(&String::from_utf8_lossy(&sortie.stdout), &attendu())
        .map_err(|e| format!("tranche {tranche} : {e}"))
}

/// La tranche x86_64 est COMPILÉE seulement (`-arch x86_64`) : la sonde, avec `-Werror`, ne doit pas échouer sur les déclarations
/// de l'autre architecture (un `static_assert` ou un type qui n'existe pas là). L'EXÉCUTION de cette tranche (sous Rosetta, ou sur
/// Intel) est de P3.6 : sur un Mac arm64 sans Rosetta, l'exécutable ne se lance pas, et ce test ne prétend donc pas le comparer.
#[test]
fn la_sonde_se_compile_aussi_pour_x86_64() -> Result<(), String> {
    compiler_la_sonde("x86_64", "compilation-seule").map(|_| ())
}

/// Compare le texte de la sonde (`obtenu`) à celui des déclarations Rust (`attendu`) ; l'erreur nomme la première ligne qui
/// diffère.
fn comparer(obtenu: &str, attendu: &str) -> Result<(), String> {
    if obtenu == attendu {
        return Ok(());
    }
    let ecart = obtenu
        .lines()
        .zip(attendu.lines())
        .find(|(c, r)| c != r)
        .map_or_else(
            || "nombre de lignes différent".to_string(),
            |(c, r)| format!("C « {c} », Rust « {r} »"),
        );
    Err(format!(
        "la disposition diverge du C : {ecart}\n--- C ---\n{obtenu}--- Rust ---\n{attendu}"
    ))
}

/// Contrôle positif : la comparaison voit un décalage faux, une ligne en moins et une constante changée. Sans lui, un test
/// qui compare deux textes sans rien y trouver passerait pour vert.
#[test]
fn un_ecart_serait_vu() -> Result<(), String> {
    let bon = attendu();
    assert_eq!(comparer(&bon, &bon), Ok(()));
    let decalage = bon.replace("decalage pollfd.revents 6", "decalage pollfd.revents 4");
    let Err(message) = comparer(&decalage, &bon) else {
        return Err("un décalage faux n'a pas été vu".into());
    };
    assert!(message.contains("pollfd.revents"), "{message}");
    let constante = bon.replace("constante SIGTERM 15", "constante SIGTERM 14");
    assert!(comparer(&constante, &bon).is_err());
    // Une signature écrite avec un type d'une autre largeur (`nfds_t` pris pour 64 bits) doit être vue aussi.
    // (`nfds_t` fait 32 bits sous macOS et 64 sous Linux : on le fait passer pour l'AUTRE largeur, jamais pour la sienne.)
    let vraie = size_of::<NfdsT>();
    let fausse = if vraie == 4 { 8 } else { 4 };
    let type_large = bon.replace(
        &format!("taille_type nfds_t {vraie}"),
        &format!("taille_type nfds_t {fausse}"),
    );
    assert_ne!(type_large, bon, "la ligne nfds_t n'a pas été trouvée");
    let Err(message) = comparer(&type_large, &bon) else {
        return Err("un type d'une autre largeur n'a pas été vu".into());
    };
    assert!(message.contains("nfds_t"), "{message}");
    let court: String = bon.lines().take(5).map(|l| format!("{l}\n")).collect();
    assert!(comparer(&court, &bon).is_err());
    Ok(())
}
