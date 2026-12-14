//! `cargo xtask plancher` : ratification D7 de `docs/dev/RUST-ARCHITECTURE.md`, le plancher de déploiement macOS 27.0 des DEUX tranches.
//!
//! Sans consigne, rustc fabrique du Mach-O avec un plancher de 11.0 (arm64) ou 10.12 (x86_64) : un binaire qui prétend tourner
//! sur des macOS que personne n'a jamais essayés. La valeur est écrite UNE fois, dans `rust/.cargo/config.toml`
//! (`[env] MACOSX_DEPLOYMENT_TARGET`), et ce programme la VÉRIFIE sur ce qui est vraiment fabriqué : pour chaque tranche, il
//! construit les exécutables de test de `m12w-core`, de `m12w-sys` et de `rastertom12w` (ses tests de processus, donc le binaire livré lui-même), lit leur commande `LC_BUILD_VERSION` (`otool -l`) et refuse
//! tout `minos` autre que 27.0. Il rejoue ensuite, tranche par tranche, le test de disposition mémoire de `m12w-sys` (la tranche
//! x86_64 se joue sous Rosetta : « testé sous Rosetta, pas sur Intel réel »).
//!
//! La variable est RETIRÉE de l'environnement des `cargo` lancés ici : seule la configuration du dépôt peut la fournir, sinon un
//! shell qui l'aurait déjà posée masquerait un `config.toml` cassé.
//!
//! LES OBJETS C (D13). `m12w-sys/build.rs` compile JBIG-KIT avec le compilateur C de la machine, une fois par tranche. Les deux
//! objets (`jbig.o`, `jbig_ar.o`) sont lus de la même façon : cargo annonce le dossier de sortie du script dans son message JSON
//! `build-script-executed` (`out_dir`), et `otool -l` sur chaque `.o` doit donner 27.0. Un objet fabriqué plus bas que le filtre
//! serait lié sans un mot dans un exécutable qui annonce 27.0 : le contrôle des seuls exécutables ne le verrait pas.
//!
//! DOSSIER DE CONSTRUCTION À PART, nommé d'après l'empreinte de la configuration. Mesuré : cargo ne reconstruit PAS un crate dont
//! on change seulement `[env]` (la variable n'est pas dans son empreinte de fraîcheur, `rustc` la lit sans que cargo le sache).
//! Dans le `target/` ordinaire, un `config.toml` cassé ou réparé relirait donc des exécutables fabriqués avec l'ANCIENNE valeur, et
//! le contrôle mentirait dans les deux sens. Avec un dossier propre à chaque version de `.cargo/config.toml` et de
//! `rust-toolchain.toml`, toute modification de la configuration reconstruit pour de bon ; sans modification, le cache sert.

use std::collections::hash_map::DefaultHasher;
use std::fs;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// Le plancher voulu, tel que `otool` l'écrit.
pub const PLANCHER: &str = "27.0";
/// Les deux tranches du binaire universel (R14).
pub const CIBLES: [&str; 2] = ["aarch64-apple-darwin", "x86_64-apple-darwin"];

/// Le `minos` d'un Mach-O d'après la sortie de `otool -l`. Accepte `LC_BUILD_VERSION` (champ `minos`) et l'ancienne commande
/// `LC_VERSION_MIN_MACOSX` (champ `version`). Refuse une sortie sans commande de version, ou qui en porte plusieurs de valeurs
/// différentes (une tranche ambiguë ne prouve rien).
pub fn lire_minos(sortie_otool: &str) -> Result<String, String> {
    let mut trouves: Vec<String> = Vec::new();
    let mut dans: Option<&str> = None;
    for ligne in sortie_otool.lines() {
        let mots: Vec<&str> = ligne.split_whitespace().collect();
        match mots.as_slice() {
            ["Load", "command", ..] => dans = None,
            ["cmd", commande] => dans = Some(*commande),
            ["minos", v] if dans == Some("LC_BUILD_VERSION") => trouves.push((*v).to_string()),
            ["version", v] if dans == Some("LC_VERSION_MIN_MACOSX") => {
                trouves.push((*v).to_string());
            }
            _ => {}
        }
    }
    trouves.dedup();
    match trouves.as_slice() {
        [] => Err(
            "aucune commande LC_BUILD_VERSION ni LC_VERSION_MIN_MACOSX dans la sortie d'otool"
                .into(),
        ),
        [seul] => Ok(seul.clone()),
        plusieurs => Err(format!(
            "plusieurs planchers dans un même fichier : {plusieurs:?}"
        )),
    }
}

/// Les exécutables que `cargo … --message-format=json` dit avoir fabriqués (`"executable":"…"` des messages `compiler-artifact`).
pub fn executables_du_json(json: &str) -> Vec<String> {
    const CLE: &str = "\"executable\":\"";
    let mut v = Vec::new();
    for ligne in json.lines() {
        if let Some(debut) = ligne.find(CLE) {
            let reste = ligne
                .get(debut.saturating_add(CLE.len())..)
                .unwrap_or_default();
            if let Some(fin) = reste.find('"') {
                let chemin = reste.get(..fin).unwrap_or_default();
                if !chemin.is_empty() && !chemin.contains('\\') {
                    v.push(chemin.to_string());
                }
            }
        }
    }
    v
}

/// Le crate dont le script de construction compile du C.
const CRATE_C: &str = "m12w-sys";
/// Les objets C que `build.rs` doit avoir laissés dans son `out_dir`.
pub const OBJETS_C: [&str; 2] = ["jbig.o", "jbig_ar.o"];

/// Les dossiers `out_dir` des scripts de construction de `crate_nom` d'après le JSON de cargo (messages `build-script-executed`,
/// dont l'identifiant de paquet se termine par `#<crate>@<version>` ou contient `/<crate>#`).
pub fn out_dirs_du_json(json: &str, crate_nom: &str) -> Vec<String> {
    const CLE: &str = "\"out_dir\":\"";
    let mut v = Vec::new();
    for ligne in json.lines() {
        if !ligne.contains("\"reason\":\"build-script-executed\"") {
            continue;
        }
        let du_crate =
            ligne.contains(&format!("#{crate_nom}@")) || ligne.contains(&format!("/{crate_nom}#"));
        if !du_crate {
            continue;
        }
        if let Some(debut) = ligne.find(CLE) {
            let reste = ligne
                .get(debut.saturating_add(CLE.len())..)
                .unwrap_or_default();
            if let Some(fin) = reste.find('"') {
                let chemin = reste.get(..fin).unwrap_or_default();
                if !chemin.is_empty() && !chemin.contains('\\') {
                    v.push(chemin.to_string());
                }
            }
        }
    }
    v
}

/// Le `minos` d'un fichier Mach-O, lu par `otool -l`.
fn minos_de(chemin: &str) -> Result<String, String> {
    let sortie = Command::new("otool")
        .args(["-l", chemin])
        .output()
        .map_err(|e| format!("otool ne se lance pas : {e}"))?;
    if !sortie.status.success() {
        return Err(format!("`otool -l {chemin}` a échoué ({})", sortie.status));
    }
    lire_minos(&String::from_utf8_lossy(&sortie.stdout)).map_err(|e| format!("{chemin} : {e}"))
}

/// L'empreinte d'un texte, en hexadécimal : seul sert qu'un texte différent donne (presque sûrement) un nom différent.
fn empreinte(texte: &[u8]) -> String {
    let mut h = DefaultHasher::new();
    texte.hash(&mut h);
    format!("{:016x}", h.finish())
}

/// Le dossier de construction du contrôle : `rust/target/plancher-<empreinte de la configuration>`. Les dossiers d'anciennes
/// configurations (les `plancher-*` voisins) sont retirés : ce sont nos propres caches, sous `rust/target/` qui est ignoré de git.
fn dossier_de_construction(rust: &Path) -> Result<PathBuf, String> {
    let mut matiere = Vec::new();
    for fichier in [".cargo/config.toml", "rust-toolchain.toml"] {
        let chemin = rust.join(fichier);
        let octets = fs::read(&chemin).map_err(|e| format!("{} : {e}", chemin.display()))?;
        matiere.extend_from_slice(fichier.as_bytes());
        matiere.push(0);
        matiere.extend_from_slice(&octets);
        matiere.push(0);
    }
    let cibles = rust.join("target");
    let nom = format!("plancher-{}", empreinte(&matiere));
    if let Ok(entrees) = fs::read_dir(&cibles) {
        for e in entrees.flatten() {
            let n = e.file_name();
            let n = n.to_string_lossy();
            if n.starts_with("plancher-") && n != nom {
                let _ = fs::remove_dir_all(e.path());
            }
        }
    }
    Ok(cibles.join(nom))
}

fn cargo() -> String {
    std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_string())
}

fn commande_cargo(dossier_rust: &Path, args: &[&str]) -> Command {
    let mut c = Command::new(cargo());
    c.args(args)
        .args(["--frozen", "--offline"])
        .current_dir(dossier_rust)
        .env_remove("MACOSX_DEPLOYMENT_TARGET");
    c
}

/// Vérifie les deux tranches ; `true` si les deux sont au plancher et si le test de disposition passe sur chacune.
pub fn verifier(racine: &Path) -> Result<bool, String> {
    let rust = racine.join("rust");
    let dossier = dossier_de_construction(&rust)?;
    let dossier_arg = dossier.to_string_lossy().into_owned();
    let mut ok = true;
    for cible in CIBLES {
        let construit = commande_cargo(
            &rust,
            &[
                "test",
                "--no-run",
                "--target-dir",
                &dossier_arg,
                "--target",
                cible,
                "-p",
                "m12w-core",
                "-p",
                "m12w-sys",
                "-p",
                "rastertom12w",
                "--message-format=json",
            ],
        )
        .stderr(Stdio::inherit())
        .output()
        .map_err(|e| format!("cargo ne se lance pas : {e}"))?;
        if !construit.status.success() {
            return Err(format!(
                "la construction des tests pour {cible} a échoué ({}) : `cd rust && cargo test --no-run --target {cible}` pour le détail",
                construit.status
            ));
        }
        let executables = executables_du_json(&String::from_utf8_lossy(&construit.stdout));
        if executables.is_empty() {
            return Err(format!(
                "{cible} : aucun exécutable de test construit : le contrôle ne prouve rien"
            ));
        }
        let mut mesures: Vec<String> = Vec::new();
        for exe in &executables {
            let sortie = Command::new("otool")
                .args(["-l", exe])
                .output()
                .map_err(|e| format!("otool ne se lance pas : {e}"))?;
            if !sortie.status.success() {
                return Err(format!("`otool -l {exe}` a échoué ({})", sortie.status));
            }
            let minos = lire_minos(&String::from_utf8_lossy(&sortie.stdout))
                .map_err(|e| format!("{exe} : {e}"))?;
            if minos != PLANCHER {
                ok = false;
                eprintln!("PLANCHER : {exe} ({cible}) : minos {minos}, attendu {PLANCHER}");
            }
            mesures.push(minos);
        }
        // Les objets C de `m12w-sys/build.rs` (D13) : chacun doit être au plancher, et il doit y en avoir.
        let json = String::from_utf8_lossy(&construit.stdout).into_owned();
        let sorties = out_dirs_du_json(&json, CRATE_C);
        if sorties.is_empty() {
            return Err(format!(
                "{cible} : aucun message build-script-executed de {CRATE_C} : les objets C ne sont pas contrôlés"
            ));
        }
        let mut objets_c = 0_usize;
        for dossier_sortie in &sorties {
            for nom in OBJETS_C {
                let objet = Path::new(dossier_sortie).join(nom);
                let objet = objet.to_string_lossy().into_owned();
                if !Path::new(&objet).is_file() {
                    return Err(format!("{cible} : l'objet C attendu {objet} n'existe pas"));
                }
                let minos = minos_de(&objet)?;
                if minos != PLANCHER {
                    ok = false;
                    eprintln!("PLANCHER : {objet} ({cible}) : minos {minos}, attendu {PLANCHER}");
                }
                mesures.push(minos);
                objets_c = objets_c.saturating_add(1);
            }
        }
        mesures.sort();
        mesures.dedup();
        let disposition = commande_cargo(
            &rust,
            &[
                "test",
                "--target-dir",
                &dossier_arg,
                "--target",
                cible,
                "-p",
                "m12w-sys",
                "--test",
                "disposition",
            ],
        )
        .stdout(Stdio::null())
        .stderr(Stdio::inherit())
        .status()
        .map_err(|e| format!("cargo ne se lance pas : {e}"))?;
        if !disposition.success() {
            ok = false;
            eprintln!("PLANCHER : le test de disposition de m12w-sys échoue sur {cible}");
        }
        println!(
            "plancher : {cible} : {} exécutable(s) de test et {objets_c} objet(s) C, minos mesuré {} (exigé {PLANCHER}), disposition de m12w-sys {}",
            executables.len(),
            mesures.join(" "),
            if disposition.success() {
                "conforme"
            } else {
                "EN ÉCART"
            }
        );
    }
    Ok(ok)
}

#[cfg(test)]
mod tests {
    use super::*;

    const BUILD_VERSION: &str = "Load command 9\n      cmd LC_BUILD_VERSION\n  cmdsize 32\n platform 1\n    minos 27.0\n      sdk 27.0\n   ntools 1\n";

    #[test]
    fn minos_se_lit_dans_lc_build_version() -> Result<(), String> {
        assert_eq!(lire_minos(BUILD_VERSION)?, "27.0");
        let ancien = "Load command 8\n      cmd LC_VERSION_MIN_MACOSX\n  cmdsize 16\n  version 10.12\n      sdk 27.0\n";
        assert_eq!(lire_minos(ancien)?, "10.12");
        Ok(())
    }

    #[test]
    fn l_empreinte_suit_le_texte() {
        assert_eq!(empreinte(b"a"), empreinte(b"a"));
        assert_ne!(empreinte(b"a"), empreinte(b"b"));
        assert_eq!(empreinte(b"").len(), 16);
    }

    #[test]
    fn un_plancher_trop_bas_est_lu_tel_quel_pour_que_la_porte_le_refuse() -> Result<(), String> {
        let mutant = BUILD_VERSION.replace("minos 27.0", "minos 11.0");
        assert_ne!(lire_minos(&mutant)?, PLANCHER);
        Ok(())
    }

    #[test]
    fn une_sortie_sans_version_ou_ambigue_est_une_erreur() {
        assert!(lire_minos("Load command 1\n      cmd LC_SEGMENT_64\n minos 27.0\n").is_err());
        assert!(lire_minos("").is_err());
        let deux = format!("{BUILD_VERSION}{}", BUILD_VERSION.replace("27.0", "11.0"));
        assert!(lire_minos(&deux).is_err());
        // un même plancher répété (binaire universel lu d'un coup) reste une valeur unique
        assert_eq!(
            lire_minos(&format!("{BUILD_VERSION}{BUILD_VERSION}")).as_deref(),
            Ok("27.0")
        );
    }

    #[test]
    fn les_out_dirs_du_script_de_construction_se_lisent_dans_le_json() {
        let json = concat!(
            "{\"reason\":\"build-script-executed\",\"package_id\":\"path+file:///d/rust/m12w-sys#0.1.0\",\"linked_libs\":[\"static=jbig\"],\"out_dir\":\"/x/build/m12w-sys-abc/out\"}\n",
            "{\"reason\":\"build-script-executed\",\"package_id\":\"path+file:///d/rust/autre#autre@0.1.0\",\"out_dir\":\"/x/build/autre/out\"}\n",
            "{\"reason\":\"compiler-artifact\",\"package_id\":\"path+file:///d/rust/m12w-sys#m12w-sys@0.1.0\",\"out_dir\":\"/pas/ce/message\"}\n",
            "{\"reason\":\"build-script-executed\",\"package_id\":\"path+file:///d/rust/m12w-sys#m12w-sys@0.1.0\",\"out_dir\":\"/x/build/m12w-sys-def/out\"}\n",
        );
        assert_eq!(
            out_dirs_du_json(json, "m12w-sys"),
            ["/x/build/m12w-sys-abc/out", "/x/build/m12w-sys-def/out"]
        );
        assert!(out_dirs_du_json(json, "absent").is_empty());
    }

    /// CONTRÔLE POSITIF sur un vrai objet : un `.o` compilé exprès à un plancher trop bas est lu tel quel (11.0), donc refusé.
    #[cfg(target_os = "macos")]
    #[test]
    fn un_objet_c_fabrique_trop_bas_est_lu_trop_bas() -> Result<(), String> {
        let d = std::env::temp_dir().join(format!("xtask-plancher-{}", std::process::id()));
        fs::create_dir_all(&d).map_err(|e| e.to_string())?;
        let source = d.join("x.c");
        fs::write(&source, "int x(void) { return 1; }\n").map_err(|e| e.to_string())?;
        let mut lus = Vec::new();
        for plancher in ["11.0", PLANCHER] {
            let objet = d.join(format!("x-{plancher}.o"));
            let etat = Command::new("cc")
                .args(["-c", "-arch", "arm64"])
                .arg(format!("-mmacosx-version-min={plancher}"))
                .arg("-o")
                .arg(&objet)
                .arg(&source)
                .status()
                .map_err(|e| e.to_string())?;
            if !etat.success() {
                let _ = fs::remove_dir_all(&d);
                return Err(format!("cc a échoué pour {plancher}"));
            }
            lus.push(minos_de(&objet.to_string_lossy())?);
        }
        let _ = fs::remove_dir_all(&d);
        assert_eq!(lus, ["11.0", PLANCHER]);
        assert_ne!(lus.first().map(String::as_str), Some(PLANCHER));
        Ok(())
    }

    #[test]
    fn les_executables_se_lisent_dans_le_json_de_cargo() {
        let json = "{\"reason\":\"compiler-artifact\",\"executable\":null}\n{\"reason\":\"compiler-artifact\",\"target\":{},\"executable\":\"/x/y/deps/m12w_core-abc\",\"fresh\":true}\n{\"reason\":\"build-finished\"}\n";
        assert_eq!(executables_du_json(json), ["/x/y/deps/m12w_core-abc"]);
        assert!(executables_du_json("{\"executable\":\"\"}").is_empty());
    }
}
