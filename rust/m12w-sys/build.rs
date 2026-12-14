//! Compile JBIG-KIT (`third_party/jbig/jbig.c`, `jbig_ar.c`) pour `m12w-sys` (ratification D13 de `docs/dev/RUST-ARCHITECTURE.md`).
//!
//! POURQUOI à la main, sans la crate `cc`. Le dépôt n'a AUCUNE dépendance tierce (D5) : `Cargo.lock` ne liste que nos paquets et
//! la porte tourne sans réseau. Ce script n'a besoin que de la bibliothèque standard : il lance le compilateur C de la machine,
//! une fois par TRANCHE (arm64, x86_64), sur deux fichiers dont il ne change pas une ligne. Écarté : la crate `cc` (une
//! dépendance de plus, et un autre auteur à relire pour deux appels de compilateur).
//!
//! LE PLANCHER DE DÉPLOIEMENT. La valeur (27.0, ratification D7) est écrite UNE fois, dans `rust/.cargo/config.toml` (`[env]
//! MACOSX_DEPLOYMENT_TARGET`, `force = true`) ; cargo la passe à ce script, qui la LIT et ne la réécrit jamais. Elle est donnée au
//! compilateur C DEUX fois, par `-mmacosx-version-min=` et par l'environnement, pour qu'aucune des deux ne puisse retomber sur la
//! valeur par défaut du SDK. Une variable absente est une ERREUR (un script lancé hors de la configuration du dépôt fabriquerait
//! des objets au plancher du SDK sans le dire). `cargo xtask plancher` lit ensuite `LC_BUILD_VERSION` des objets produits ici.
//!
//! Réglages C : ceux du `Makefile` pour le code tiers (`-std=c11 -O2 -w`, sans `-DNDEBUG`) : les `assert` de JBIG-KIT restent
//! actifs, comme dans le filtre C qui sert d'oracle. Rien n'est écrit hors de `OUT_DIR`, rien n'est téléchargé, `third_party/`
//! n'est que lu (`make check-vendor` reste la garde de son contenu).

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Les deux fichiers de JBIG-KIT que le filtre emploie (le codeur et le codeur arithmétique).
const SOURCES: [&str; 2] = ["jbig.c", "jbig_ar.c"];
/// Leurs en-têtes : une retouche d'un en-tête doit reconstruire.
const ENTETES: [&str; 2] = ["jbig.h", "jbig_ar.h"];
/// Le nom de la bibliothèque statique fabriquée (`libjbig.a`).
const BIBLIOTHEQUE: &str = "jbig";

/// La tranche demandée à Apple clang (`-arch`) d'après le triplet cible de cargo.
fn arch_de(cible: &str) -> Result<&'static str, String> {
    match cible {
        "aarch64-apple-darwin" => Ok("arm64"),
        "x86_64-apple-darwin" => Ok("x86_64"),
        autre => Err(format!(
            "cible {autre} : seules aarch64-apple-darwin et x86_64-apple-darwin sont prises en charge"
        )),
    }
}

/// Le plancher de `config.toml`, tel que cargo l'a passé : « 27.0 », « 11.0 »… jamais vide ni autre chose que des nombres.
fn plancher() -> Result<String, String> {
    let v = env::var("MACOSX_DEPLOYMENT_TARGET").map_err(|_| {
        "MACOSX_DEPLOYMENT_TARGET absente : elle vient de rust/.cargo/config.toml ([env], ratification D7) ; \
         lancer cargo depuis rust/ sans retirer cette configuration"
            .to_string()
    })?;
    let valide = !v.is_empty()
        && v.split('.').count() <= 3
        && v.split('.')
            .all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()));
    if valide {
        Ok(v)
    } else {
        Err(format!(
            "MACOSX_DEPLOYMENT_TARGET={v:?} n'est pas un numéro de version (attendu : 27.0)"
        ))
    }
}

fn lancer(commande: &mut Command, ce_que_c_est: &str) -> Result<(), String> {
    let sortie = commande
        .output()
        .map_err(|e| format!("{ce_que_c_est} : le programme ne se lance pas ({e})"))?;
    if sortie.status.success() {
        return Ok(());
    }
    Err(format!(
        "{ce_que_c_est} a échoué ({}) :\n{}{}",
        sortie.status,
        String::from_utf8_lossy(&sortie.stdout),
        String::from_utf8_lossy(&sortie.stderr)
    ))
}

fn compiler(
    cc: &str,
    arch: Option<&str>,
    plancher: Option<&str>,
    jbig: &Path,
    source: &str,
    objet: &Path,
) -> Result<(), String> {
    let mut c = Command::new(cc);
    c.args(["-std=c11", "-O2", "-w", "-c"]).arg("-I").arg(jbig);
    if let Some(a) = arch {
        c.args(["-arch", a]);
    }
    if let Some(p) = plancher {
        c.arg(format!("-mmacosx-version-min={p}"))
            .env("MACOSX_DEPLOYMENT_TARGET", p);
    }
    c.arg("-o").arg(objet).arg(jbig.join(source));
    lancer(&mut c, &format!("{cc} sur {source}"))
}

fn construire() -> Result<(), String> {
    let cible = env::var("TARGET").map_err(|_| "TARGET absente (script lancé hors de cargo ?)")?;
    let sortie = PathBuf::from(env::var_os("OUT_DIR").ok_or("OUT_DIR absente")?);
    let manifeste =
        PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").ok_or("CARGO_MANIFEST_DIR absente")?);
    let jbig = manifeste.join("../../third_party/jbig");
    let cc = env::var("CC").unwrap_or_else(|_| "cc".to_string());
    let ar = env::var("AR").unwrap_or_else(|_| "ar".to_string());

    // Sur Apple : la tranche et le plancher sont EXIGÉS. Ailleurs (Linux, banc de CI) le compilateur de la machine fait ce qu'il fait.
    let apple = cible.ends_with("-apple-darwin");
    let (arch, plancher) = if apple {
        (Some(arch_de(&cible)?), Some(plancher()?))
    } else {
        (None, None)
    };

    let mut objets: Vec<PathBuf> = Vec::new();
    for source in SOURCES {
        let objet = sortie.join(source.replace(".c", ".o"));
        compiler(&cc, arch, plancher.as_deref(), &jbig, source, &objet)?;
        objets.push(objet);
    }

    // Une bibliothèque neuve à chaque fois : `ar` ajoute et remplace, il n'enlève pas un membre qui ne serait plus produit.
    let archive = sortie.join(format!("lib{BIBLIOTHEQUE}.a"));
    if archive.exists() {
        fs::remove_file(&archive).map_err(|e| format!("{} : {e}", archive.display()))?;
    }
    // ZERO_AR_DATE : l'archive ne porte pas la date de sa fabrication (même entrée, mêmes octets).
    lancer(
        Command::new(&ar)
            .arg("crs")
            .arg(&archive)
            .args(&objets)
            .env("ZERO_AR_DATE", "1"),
        &format!("{ar} crs lib{BIBLIOTHEQUE}.a"),
    )?;

    println!("cargo::rustc-link-search=native={}", sortie.display());
    println!("cargo::rustc-link-lib=static={BIBLIOTHEQUE}");
    println!("cargo::rerun-if-changed=build.rs");
    for f in SOURCES.iter().chain(ENTETES.iter()) {
        println!("cargo::rerun-if-changed={}", jbig.join(f).display());
    }
    for variable in ["MACOSX_DEPLOYMENT_TARGET", "CC", "AR"] {
        println!("cargo::rerun-if-env-changed={variable}");
    }
    Ok(())
}

fn main() {
    if let Err(e) = construire() {
        eprintln!("m12w-sys/build.rs : {e}");
        std::process::exit(1);
    }
}
