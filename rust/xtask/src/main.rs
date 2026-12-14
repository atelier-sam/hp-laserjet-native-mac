//! xtask : outillage du dépôt `pilote-hp-m12w`. Bibliothèque standard seule (voir `rust/Cargo.toml`).
//!
//! Commandes :
//! - `cargo xtask ppd` : génère les PPD commités (un par modèle : `packaging/m12w-natif.ppd`, `packaging/m11w-natif.ppd`... six en tout) et le tableau
//!   des modèles de `packaging/lib-m12w.sh`, depuis `data/options-m12w.txt` (les fichiers sont COMMITÉS) ;
//! - `cargo xtask tuiles` : génère `rust/m12w-core/src/tuiles.rs` (les deux tuiles de tramage) depuis `src/halftone_tables.c`
//!   (le fichier est COMMITÉ, ratification D11) ;
//! - `cargo xtask verifier` : refuse (code 1) toute divergence entre le PPD commité, le fichier de données et le C, entre les
//!   constantes de `m12w-core` et celles du C, entre les tuiles commitées et leur régénération, et tout mot-clé `unsafe` dans le
//!   code de `m12w-core` et de `xtask` (voir `verifier.rs`, `unsafe_interdit.rs`). C'est la branche Rust de `make portes` ;
//! - `cargo xtask comparer <ppd-hp> --rapport F` : compare notre PPD à celui de HP (lecture seule), rapport hors dépôt ;
//! - `cargo xtask differentiel <module|tous>` : rejoue les cas d'une aide C de `tests/diff/` dans le Rust de `m12w-core` et
//!   exige l'octet près (voir `differentiel/mod.rs`) ; `--controle` exige au contraire que le banc rougisse sur une altération ;
//! - `cargo xtask campagne deja|bilan` : lit les rapports de campagne de `build/campagne/` (D27, `differentiel/campagne.rs`) : un rapport
//!   dispense-t-il de rejouer une famille, et le dossier entier prouve-t-il ≥ N cas COMPARÉS par famille ;
//! - `cargo xtask jeu-d-or` : le différentiel TRIPLE du jeu d'or : les pages entières des cas gelés, encodées par le C et par le Rust,
//!   comparées entre elles et à la sortie gelée du filtre de HP (voir `differentiel/triple.rs`) ;
//! - `cargo xtask plancher` : exige le plancher macOS 27.0 sur les deux tranches du Rust (voir `plancher.rs`) ;
//! - `cargo xtask perf` : la table T10 (D28) : durée chaude et froide, pic de mémoire, filtre C contre filtre Rust entrelacés
//!   (voir `differentiel/perf.rs`).
//!
//! Codes de sortie : 0 conforme, 1 divergence ou échec, 64 appel mal formé.
#![forbid(unsafe_code)]

mod c_source;
mod comparer;
mod differentiel;
mod donnees;
mod lints;
mod modeles;
mod plancher;
mod ppd;
mod ppd_lecture;
mod tuiles;
mod unsafe_interdit;
mod verifier;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

/// Texte d'aide, une ligne par commande.
const USAGE: &str = "usage : cargo xtask <commande> [--racine DOSSIER]\n\
  ppd                                  génère les PPD (un par famille) et le tableau des modèles de lib-m12w.sh depuis data/options-m12w.txt\n\
  tuiles                               génère rust/m12w-core/src/tuiles.rs depuis src/halftone_tables.c\n\
  verifier                             refuse toute divergence PPD / tuiles / données / C / constantes de m12w-core, et tout `unsafe` hors m12w-sys\n\
  comparer <ppd-hp> --rapport FICHIER  compare notre PPD à celui de HP (rapport à écrire HORS du dépôt)\n\
  differentiel <module|tous> [--cas N] [--graine S] [--controle] [--reproductibilite] [--campagne DOSSIER]\n\
                                       rejoue les cas des aides C (tests/diff/) dans le Rust, exige l'octet près ;\n\
                                       --controle : altère exprès le Rust et exige que le banc rougisse\n\
                                       --reproductibilite : joue l'aide C DEUX fois sur le même tirage, exige des enregistrements identiques\n\
                                       --campagne : écrit le rapport de la famille (cas demandés / comparés / écarts / paniques) dans DOSSIER (D27)\n\
  campagne deja DOSSIER MODULE MODE --cas N --graine S\n\
                                       code 0 si le rapport de DOSSIER dispense de rejouer (même commit, arbre propre, mêmes paramètres, conforme)\n\
  campagne bilan DOSSIER --minimum N MODULE:MODE...\n\
                                       table des rapports ; code 1 si l'un manque, est non conforme ou compte moins de N cas comparés\n\
  jeu-d-or [--pas K] [--controle]      différentiel TRIPLE : les pages entières des cas gelés, encodées par le C, le Rust et comparées à HP\n\
  plancher                             exige le plancher macOS 27.0 (LC_BUILD_VERSION) sur les deux tranches du Rust\n\
  perf [--c F] [--rust F] [--genras F] [--travail D] [--repetitions N] [--froid N] [--memoire N] [--ballast-mo N] [--seulement CAS] [--rapport F]\n\
                                       table T10 : durée (médiane / p95, chaud et froid) et pic de mémoire, C contre Rust entrelacés (D28)\n";

#[derive(Debug, PartialEq, Eq)]
enum Commande {
    Ppd,
    Tuiles,
    Verifier,
    Comparer { ppd_hp: PathBuf, rapport: PathBuf },
    Differentiel(differentiel::Parametres),
    Campagne(Campagne),
    JeuDOr(differentiel::triple::Parametres),
    Plancher,
    Perf(differentiel::perf::Parametres),
}

/// Ce que `cargo xtask campagne` demande au dossier des rapports.
#[derive(Debug, PartialEq, Eq)]
enum Campagne {
    Deja {
        dossier: PathBuf,
        module: String,
        mode: String,
        cas: u64,
        graine: u64,
    },
    Bilan {
        dossier: PathBuf,
        attendus: Vec<(String, String)>,
        minimum: u64,
    },
}

/// Cas par module quand `--cas` n'est pas donné : le tirage borné de `make portes`.
const CAS_PAR_DEFAUT: u64 = 20_000;
/// Travaux du banc aléatoire joués par `differentiel travail` quand `--travaux` n'est pas donné (le minimum du brief : 500).
const TRAVAUX_PAR_DEFAUT: u64 = 500;
/// Graine par défaut : la même partout, pour que deux lancements rejouent les mêmes cas.
const GRAINE_PAR_DEFAUT: u64 = 1;

#[derive(Debug, PartialEq, Eq)]
struct Appel {
    commande: Commande,
    racine: Option<PathBuf>,
}

fn analyser<I: IntoIterator<Item = String>>(args: I) -> Result<Appel, String> {
    let mut it = args.into_iter();
    let nom = it.next().ok_or("commande manquante")?;
    // `perf` a ses propres options (chemins des binaires, nombre de lancements) : elle les lit elle-même.
    if nom == "perf" {
        let reste: Vec<String> = it.collect();
        let (p, racine) = differentiel::perf::analyser(&reste)?;
        return Ok(Appel {
            commande: Commande::Perf(p),
            racine,
        });
    }
    let mut racine = None;
    let mut rapport = None;
    let mut cas = None;
    let mut graine = None;
    let mut controle = false;
    let mut reproductibilite = false;
    let mut pas = None;
    let mut travaux = None;
    let mut duree_max = None;
    let mut campagne = None;
    let mut minimum = None;
    let mut positionnels = Vec::new();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--racine" => {
                racine = Some(PathBuf::from(
                    it.next().ok_or("--racine demande un dossier")?,
                ))
            }
            "--rapport" => {
                rapport = Some(PathBuf::from(
                    it.next().ok_or("--rapport demande un fichier")?,
                ))
            }
            "--cas" => cas = Some(nombre("--cas", it.next())?),
            "--graine" => graine = Some(nombre("--graine", it.next())?),
            "--controle" => controle = true,
            "--reproductibilite" => reproductibilite = true,
            "--pas" => pas = Some(nombre("--pas", it.next())?),
            "--travaux" => travaux = Some(nombre("--travaux", it.next())?),
            "--duree-max" => duree_max = Some(nombre("--duree-max", it.next())?),
            "--campagne" => {
                campagne = Some(PathBuf::from(
                    it.next().ok_or("--campagne demande un dossier")?,
                ))
            }
            "--minimum" => minimum = Some(nombre("--minimum", it.next())?),
            s if s.starts_with("--") => return Err(format!("option inconnue : {s}")),
            _ => positionnels.push(a),
        }
    }
    if (cas.is_some() || graine.is_some()) && nom != "differentiel" && nom != "campagne" {
        return Err("--cas et --graine ne vont qu'avec differentiel et campagne".into());
    }
    if campagne.is_some() && nom != "differentiel" {
        return Err("--campagne ne va qu'avec differentiel".into());
    }
    if minimum.is_some() && nom != "campagne" {
        return Err("--minimum ne va qu'avec campagne".into());
    }
    if controle && nom != "differentiel" && nom != "jeu-d-or" {
        return Err("--controle ne va qu'avec differentiel et jeu-d-or".into());
    }
    if reproductibilite && nom != "differentiel" {
        return Err("--reproductibilite ne va qu'avec differentiel".into());
    }
    if pas.is_some() && nom != "jeu-d-or" {
        return Err("--pas ne va qu'avec jeu-d-or".into());
    }
    let pour_travail = nom == "differentiel" && positionnels == [differentiel::MODULE_TRAVAIL];
    if (travaux.is_some() || duree_max.is_some()) && !pour_travail {
        return Err("--travaux et --duree-max ne vont qu'avec differentiel travail".into());
    }
    if duree_max == Some(0) {
        return Err("--duree-max doit être au moins 1 (secondes)".into());
    }
    let commande = match (nom.as_str(), positionnels.as_slice(), rapport) {
        ("ppd", [], None) => Commande::Ppd,
        ("tuiles", [], None) => Commande::Tuiles,
        ("verifier", [], None) => Commande::Verifier,
        ("plancher", [], None) => Commande::Plancher,
        ("differentiel", [cible], None) => {
            let cible = if cible == "tous" {
                differentiel::Cible::Tous
            } else {
                differentiel::Cible::Un(cible.clone())
            };
            let cas = cas.unwrap_or(CAS_PAR_DEFAUT);
            if cas == 0 {
                return Err("--cas doit être au moins 1".into());
            }
            Commande::Differentiel(differentiel::Parametres {
                cible,
                cas,
                graine: graine.unwrap_or(GRAINE_PAR_DEFAUT),
                controle,
                reproductibilite,
                travaux: travaux.unwrap_or(TRAVAUX_PAR_DEFAUT),
                duree_max,
                campagne,
            })
        }
        ("campagne", [action, dossier, module, mode], None) if action == "deja" => {
            Commande::Campagne(Campagne::Deja {
                dossier: PathBuf::from(dossier),
                module: module.clone(),
                mode: mode.clone(),
                cas: cas.ok_or("campagne deja demande --cas")?,
                graine: graine.unwrap_or(GRAINE_PAR_DEFAUT),
            })
        }
        ("campagne", [action, dossier, attendus @ ..], None) if action == "bilan" => {
            let mut v = Vec::new();
            for a in attendus {
                let (module, mode) = a
                    .split_once(':')
                    .filter(|(m, d)| !m.is_empty() && !d.is_empty())
                    .ok_or_else(|| format!("« {a} » n'est pas MODULE:MODE"))?;
                v.push((module.to_string(), mode.to_string()));
            }
            if v.is_empty() {
                return Err("campagne bilan demande au moins un MODULE:MODE".into());
            }
            Commande::Campagne(Campagne::Bilan {
                dossier: PathBuf::from(dossier),
                attendus: v,
                minimum: minimum.unwrap_or(0),
            })
        }
        ("campagne", _, _) => {
            return Err(
                "campagne deja DOSSIER MODULE MODE --cas N, ou campagne bilan DOSSIER [--minimum N] MODULE:MODE...".into(),
            );
        }
        ("jeu-d-or", [], None) => {
            let pas = pas.unwrap_or(1);
            if pas == 0 {
                return Err("--pas doit être au moins 1".into());
            }
            Commande::JeuDOr(differentiel::triple::Parametres {
                pas: usize::try_from(pas).map_err(|_| "--pas hors limites")?,
                controle,
            })
        }
        ("differentiel", _, _) => {
            return Err(format!(
                "differentiel demande exactement un module ({}, ou tous)",
                differentiel::noms().join(", ")
            ));
        }
        ("comparer", [ppd_hp], Some(rapport)) => Commande::Comparer {
            ppd_hp: PathBuf::from(ppd_hp),
            rapport,
        },
        ("comparer", _, _) => {
            return Err("comparer demande exactement un PPD de HP et --rapport FICHIER".into());
        }
        ("ppd" | "tuiles" | "verifier" | "plancher" | "jeu-d-or", _, _) => {
            return Err(format!("{nom} ne prend aucun argument (hors --racine)"));
        }
        (autre, _, _) => return Err(format!("commande inconnue : {autre}")),
    };
    Ok(Appel { commande, racine })
}

/// Un entier de la ligne de commande (`--cas 200000`, `--graine 7`).
fn nombre(option: &str, valeur: Option<String>) -> Result<u64, String> {
    let v = valeur.ok_or_else(|| format!("{option} demande un nombre"))?;
    v.replace('_', "")
        .parse::<u64>()
        .map_err(|_| format!("{option} : « {v} » n'est pas un entier positif"))
}

/// Racine du dépôt : `--racine`, sinon le premier dossier, en remontant depuis le dossier courant, qui contient
/// `rust/Cargo.toml` et le fichier de données (le dépôt peut être une copie jetable : rien n'est figé à la compilation).
fn trouver_racine(demandee: Option<PathBuf>) -> Result<PathBuf, String> {
    if let Some(r) = demandee {
        return Ok(r);
    }
    let courant =
        std::env::current_dir().map_err(|e| format!("dossier courant illisible : {e}"))?;
    courant
        .ancestors()
        .find(|d| {
            d.join("rust/Cargo.toml").is_file() && d.join(verifier::FICHIER_DONNEES).is_file()
        })
        .map(Path::to_path_buf)
        .ok_or_else(|| {
            format!(
                "racine du dépôt introuvable depuis {} (utiliser --racine)",
                courant.display()
            )
        })
}

/// Écriture atomique : fichier voisin puis renommage, pour qu'une interruption ne laisse jamais un PPD à moitié écrit.
fn ecrire_atomiquement(chemin: &Path, contenu: &[u8]) -> Result<(), String> {
    let mut temporaire = chemin.as_os_str().to_owned();
    temporaire.push(".tmp");
    let temporaire = PathBuf::from(temporaire);
    fs::write(&temporaire, contenu)
        .map_err(|e| format!("écriture de {} impossible : {e}", temporaire.display()))?;
    fs::rename(&temporaire, chemin)
        .map_err(|e| format!("renommage vers {} impossible : {e}", chemin.display()))
}

fn commande_ppd(racine: &Path) -> Result<(), String> {
    let source = fs::read_to_string(racine.join(verifier::FICHIER_DONNEES))
        .map_err(|e| format!("{} illisible : {e}", verifier::FICHIER_DONNEES))?;
    let donnees =
        donnees::lire(&source).map_err(|e| format!("{} : {e}", verifier::FICHIER_DONNEES))?;
    for (fichier, texte) in ppd::generer_tous(&donnees)? {
        ecrire_atomiquement(&racine.join(&fichier), texte.as_bytes())?;
        println!(
            "ppd : {fichier} écrit ({} octets, {} lignes)",
            texte.len(),
            texte.lines().count()
        );
    }
    let lib = fs::read_to_string(racine.join(modeles::FICHIER))
        .map_err(|e| format!("{} illisible : {e}", modeles::FICHIER))?;
    let neuf = modeles::remplacer_bloc(&lib, &modeles::bloc_shell(&donnees)?)?;
    ecrire_atomiquement(&racine.join(modeles::FICHIER), neuf.as_bytes())?;
    println!(
        "ppd : tableau des {} modèles écrit dans {}",
        donnees.modeles.len(),
        modeles::FICHIER
    );
    Ok(())
}

fn commande_tuiles(racine: &Path) -> Result<(), String> {
    let lire = |relatif: &str| {
        fs::read_to_string(racine.join(relatif)).map_err(|e| format!("{relatif} illisible : {e}"))
    };
    let lues = c_source::lire_tuiles(
        &lire("src/halftone_tables.c")?,
        &lire("src/halftone_tables.h")?,
    )?;
    let texte = tuiles::generer(&lues)?;
    ecrire_atomiquement(&racine.join(tuiles::FICHIER_TUILES), texte.as_bytes())?;
    println!(
        "tuiles : {} écrit ({} octets, {} lignes)",
        tuiles::FICHIER_TUILES,
        texte.len(),
        texte.lines().count()
    );
    Ok(())
}

fn commande_verifier(racine: &Path) -> bool {
    let constats = verifier::controler(racine);
    if constats.is_empty() {
        println!(
            "verifier : conforme (les PPD de chaque famille, le tableau des modèles de {} et {} identiques à leur régénération, PAPIERS[], plafonds et lecteur du filtre concordent, `unsafe` seulement dans la liaison de m12w-sys, tables de lints sans dérive)",
            modeles::FICHIER,
            tuiles::FICHIER_TUILES
        );
        return true;
    }
    for c in &constats {
        eprintln!("DIVERGENCE : {c}");
    }
    eprintln!("verifier : {} divergence(s)", constats.len());
    false
}

fn commande_comparer(racine: &Path, ppd_hp: &Path, rapport: &Path) -> Result<(), String> {
    // Le rapport porte des textes de HP : il ne doit jamais atterrir dans le dépôt.
    let racine_abs = racine
        .canonicalize()
        .map_err(|e| format!("racine illisible : {e}"))?;
    let dossier = match rapport.parent() {
        Some(p) if !p.as_os_str().is_empty() => p.to_path_buf(),
        _ => PathBuf::from("."),
    };
    let dossier_abs = dossier
        .canonicalize()
        .map_err(|e| format!("dossier du rapport {} illisible : {e}", dossier.display()))?;
    if dossier_abs.starts_with(&racine_abs) {
        return Err(format!(
            "le rapport {} est dans le dépôt : il porte des textes de HP, à écrire ailleurs",
            rapport.display()
        ));
    }
    let nos_donnees = fs::read_to_string(racine.join(verifier::FICHIER_DONNEES))
        .map_err(|e| format!("{} illisible : {e}", verifier::FICHIER_DONNEES))?;
    let donnees =
        donnees::lire(&nos_donnees).map_err(|e| format!("{} : {e}", verifier::FICHIER_DONNEES))?;
    let octets_hp =
        fs::read(ppd_hp).map_err(|e| format!("{} illisible : {e}", ppd_hp.display()))?;
    let texte_hp = String::from_utf8_lossy(&octets_hp);
    // La famille de notre PPD qui répond à celui de HP : celle dont un modèle figure dans ses `*Product` (hpm11 : M12a, hpm11w : M12w).
    let famille = donnees
        .familles
        .iter()
        .find(|f| {
            donnees
                .modeles
                .iter()
                .filter(|m| m.famille == f.cle)
                .any(|m| texte_hp.contains(&format!("*Product: \"({})\"", m.nom)))
        })
        .ok_or_else(|| {
            format!(
                "{} : aucun `*Product` d'une de nos familles (hpm11.ppd, hpm11w.ppd attendus)",
                ppd_hp.display()
            )
        })?;
    let notre_ppd = ppd::generer(&donnees, famille)?;
    let resultat = comparer::comparer(
        &ppd_lecture::lire_structure(&notre_ppd),
        &ppd_lecture::lire_structure(&texte_hp),
        &ppd_hp.display().to_string(),
    );
    ecrire_atomiquement(rapport, resultat.rapport.as_bytes())?;
    let c = resultat.comptes;
    println!(
        "options : identiques {}, ajoutées {}, retirées {}",
        c.options.identiques, c.options.ajoutes, c.options.retires
    );
    println!(
        "choix   : identiques {}, ajoutés {}, retirés {}",
        c.choix.identiques, c.choix.ajoutes, c.choix.retires
    );
    println!(
        "formats : identiques {}, ajoutés {}, retirés {}",
        c.formats.identiques, c.formats.ajoutes, c.formats.retires
    );
    let l = c.libelles;
    println!(
        "libellés : {} chez nous, identiques à HP {} (nom du choix {}, langage naturel {})",
        l.total, l.identiques, l.noms_de_choix, l.langage_naturel
    );
    println!("rapport complet : {}", rapport.display());
    Ok(())
}

/// `Ok(true)` = 0, `Ok(false)` = 1 (les écarts sont déjà écrits), `Err` = 1 avec le message.
fn sortie_booleenne(resultat: Result<bool, String>) -> ExitCode {
    match resultat {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::from(1),
        Err(e) => {
            eprintln!("xtask : {e}");
            ExitCode::from(1)
        }
    }
}

/// `cargo xtask campagne` : lit les rapports de `build/campagne/`.
fn commande_campagne(racine: &Path, c: &Campagne) -> bool {
    use differentiel::campagne as camp;
    match c {
        Campagne::Deja {
            dossier,
            module,
            mode,
            cas,
            graine,
        } => match camp::deja(dossier, racine, module, mode, *cas, *graine) {
            Ok(message) => {
                println!("{message}");
                true
            }
            Err(raison) => {
                println!("{module} ({mode}) : à jouer ({raison})");
                false
            }
        },
        Campagne::Bilan {
            dossier,
            attendus,
            minimum,
        } => {
            let (lignes, ok) = camp::bilan(dossier, attendus, *minimum);
            for l in &lignes {
                println!("{l}");
            }
            if ok {
                println!(
                    "campagne : conforme ({} famille(s), minimum {minimum} cas comparés chacune, D27)",
                    attendus.len()
                );
            } else {
                eprintln!("campagne : NON conforme");
            }
            ok
        }
    }
}

/// Une campagne de 500 000 cas où le Rust paniquerait sur des milliers d'entre eux noierait le journal du garde : le crochet par défaut
/// n'écrit que les premiers messages. Le compte, lui, est exact (`catch_unwind`, `Bilan.panics`).
fn limiter_les_messages_de_panique() {
    use std::sync::atomic::{AtomicU64, Ordering};
    const MAX: u64 = 5;
    static VUES: AtomicU64 = AtomicU64::new(0);
    let defaut = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let n = VUES.fetch_add(1, Ordering::Relaxed);
        if n < MAX {
            defaut(info);
        } else if n == MAX {
            eprintln!("(les messages de panique suivants sont tus ; le total est dans le bilan)");
        }
    }));
}

fn executer(appel: Appel) -> ExitCode {
    let racine = match trouver_racine(appel.racine) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("xtask : {e}");
            return ExitCode::from(1);
        }
    };
    let resultat = match &appel.commande {
        Commande::Ppd => commande_ppd(&racine),
        Commande::Tuiles => commande_tuiles(&racine),
        Commande::Verifier => {
            return if commande_verifier(&racine) {
                ExitCode::SUCCESS
            } else {
                ExitCode::from(1)
            };
        }
        Commande::Comparer { ppd_hp, rapport } => commande_comparer(&racine, ppd_hp, rapport),
        Commande::Differentiel(p) => {
            limiter_les_messages_de_panique();
            // Le différentiel se place à la racine du dépôt avant de jouer : un dossier de campagne relatif y changerait de sens.
            let mut p = p.clone();
            if let Some(d) = &p.campagne {
                match std::path::absolute(d) {
                    Ok(a) => p.campagne = Some(a),
                    Err(e) => {
                        eprintln!("xtask : --campagne {} : {e}", d.display());
                        return ExitCode::from(1);
                    }
                }
            }
            return sortie_booleenne(differentiel::lancer(&racine, &p));
        }
        Commande::Campagne(c) => {
            return if commande_campagne(&racine, c) {
                ExitCode::SUCCESS
            } else {
                ExitCode::from(1)
            };
        }
        Commande::JeuDOr(p) => {
            return sortie_booleenne(differentiel::triple::lancer(&racine, p));
        }
        Commande::Plancher => return sortie_booleenne(plancher::verifier(&racine)),
        Commande::Perf(p) => return sortie_booleenne(differentiel::perf::lancer_perf(&racine, p)),
    };
    match resultat {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("xtask : {e}");
            ExitCode::from(1)
        }
    }
}

fn main() -> ExitCode {
    match analyser(std::env::args().skip(1)) {
        Ok(appel) => executer(appel),
        Err(e) => {
            eprintln!("xtask : {e}");
            eprint!("{USAGE}");
            ExitCode::from(64)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| (*s).to_string()).collect()
    }

    #[test]
    fn l_aide_nomme_l_outil_et_les_six_commandes() {
        assert!(USAGE.contains("cargo xtask"));
        for c in [
            "ppd",
            "tuiles",
            "verifier",
            "comparer",
            "differentiel",
            "plancher",
            "perf",
        ] {
            assert!(USAGE.contains(c), "{c}");
        }
    }

    #[test]
    fn les_commandes_se_lisent() {
        assert_eq!(
            analyser(args(&["ppd"])).map(|a| a.commande),
            Ok(Commande::Ppd)
        );
        assert_eq!(
            analyser(args(&["tuiles"])).map(|a| a.commande),
            Ok(Commande::Tuiles)
        );
        assert_eq!(
            analyser(args(&["verifier", "--racine", "/x"])).map(|a| a.racine),
            Ok(Some(PathBuf::from("/x")))
        );
        assert_eq!(
            analyser(args(&["comparer", "hp.ppd", "--rapport", "r.md"])).map(|a| a.commande),
            Ok(Commande::Comparer {
                ppd_hp: PathBuf::from("hp.ppd"),
                rapport: PathBuf::from("r.md")
            })
        );
    }

    #[test]
    fn le_differentiel_se_lit_avec_ses_reglages() {
        use differentiel::{Cible, Parametres};
        assert_eq!(
            analyser(args(&["differentiel", "tous"])).map(|a| a.commande),
            Ok(Commande::Differentiel(Parametres {
                cible: Cible::Tous,
                cas: CAS_PAR_DEFAUT,
                graine: GRAINE_PAR_DEFAUT,
                controle: false,
                reproductibilite: false,
                travaux: TRAVAUX_PAR_DEFAUT,
                duree_max: None,
                campagne: None
            }))
        );
        assert_eq!(
            analyser(args(&[
                "differentiel",
                "ppd",
                "--cas",
                "200_000",
                "--graine",
                "9",
                "--controle"
            ]))
            .map(|a| a.commande),
            Ok(Commande::Differentiel(Parametres {
                cible: Cible::Un("ppd".into()),
                cas: 200_000,
                graine: 9,
                controle: true,
                reproductibilite: false,
                travaux: TRAVAUX_PAR_DEFAUT,
                duree_max: None,
                campagne: None
            }))
        );
        assert_eq!(
            analyser(args(&["differentiel", "raster", "--reproductibilite"])).map(|a| a.commande),
            Ok(Commande::Differentiel(Parametres {
                cible: Cible::Un("raster".into()),
                cas: CAS_PAR_DEFAUT,
                graine: GRAINE_PAR_DEFAUT,
                controle: false,
                reproductibilite: true,
                travaux: TRAVAUX_PAR_DEFAUT,
                duree_max: None,
                campagne: None
            }))
        );
        assert_eq!(
            analyser(args(&[
                "differentiel",
                "travail",
                "--travaux",
                "2_000",
                "--duree-max",
                "600"
            ]))
            .map(|a| a.commande),
            Ok(Commande::Differentiel(Parametres {
                cible: Cible::Un("travail".into()),
                cas: CAS_PAR_DEFAUT,
                graine: GRAINE_PAR_DEFAUT,
                controle: false,
                reproductibilite: false,
                travaux: 2_000,
                duree_max: Some(600),
                campagne: None
            }))
        );
        assert_eq!(
            analyser(args(&["plancher"])).map(|a| a.commande),
            Ok(Commande::Plancher)
        );
    }

    #[test]
    fn la_campagne_se_lit() {
        assert_eq!(
            analyser(args(&[
                "differentiel",
                "jbig",
                "--cas",
                "500_000",
                "--campagne",
                "build/campagne"
            ]))
            .map(|a| a.commande),
            Ok(Commande::Differentiel(differentiel::Parametres {
                cible: differentiel::Cible::Un("jbig".into()),
                cas: 500_000,
                graine: GRAINE_PAR_DEFAUT,
                controle: false,
                reproductibilite: false,
                travaux: TRAVAUX_PAR_DEFAUT,
                duree_max: None,
                campagne: Some(PathBuf::from("build/campagne"))
            }))
        );
        assert_eq!(
            analyser(args(&[
                "campagne",
                "deja",
                "d",
                "jbig",
                "differentiel",
                "--cas",
                "500000",
                "--graine",
                "3"
            ]))
            .map(|a| a.commande),
            Ok(Commande::Campagne(Campagne::Deja {
                dossier: PathBuf::from("d"),
                module: "jbig".into(),
                mode: "differentiel".into(),
                cas: 500_000,
                graine: 3
            }))
        );
        assert_eq!(
            analyser(args(&[
                "campagne",
                "bilan",
                "d",
                "--minimum",
                "500000",
                "jbig:differentiel",
                "jbig:reproductibilite"
            ]))
            .map(|a| a.commande),
            Ok(Commande::Campagne(Campagne::Bilan {
                dossier: PathBuf::from("d"),
                attendus: vec![
                    ("jbig".into(), "differentiel".into()),
                    ("jbig".into(), "reproductibilite".into())
                ],
                minimum: 500_000
            }))
        );
    }

    #[test]
    fn les_appels_mal_formes_sont_refuses() {
        for mauvais in [
            args(&[]),
            args(&["inconnue"]),
            args(&["ppd", "extra"]),
            args(&["tuiles", "extra"]),
            args(&["tuiles", "--cas", "5"]),
            args(&["verifier", "--rapport", "r"]),
            args(&["comparer", "hp.ppd"]),
            args(&["comparer", "--rapport", "r"]),
            args(&["ppd", "--zorg"]),
            args(&["ppd", "--racine"]),
            args(&["differentiel"]),
            args(&["differentiel", "ppd", "options"]),
            args(&["differentiel", "ppd", "--cas"]),
            args(&["differentiel", "ppd", "--cas", "abc"]),
            args(&["differentiel", "ppd", "--cas", "0"]),
            args(&["ppd", "--cas", "5"]),
            args(&["plancher", "extra"]),
            args(&["verifier", "--controle"]),
            args(&["jeu-d-or", "--reproductibilite"]),
            args(&["differentiel", "ppd", "--travaux", "5"]),
            args(&["differentiel", "tous", "--duree-max", "5"]),
            args(&["differentiel", "travail", "--duree-max", "0"]),
            args(&["campagne"]),
            args(&["campagne", "deja", "d", "ppd", "differentiel"]),
            args(&["campagne", "bilan", "d"]),
            args(&["campagne", "bilan", "d", "ppd"]),
            args(&["campagne", "bilan", "d", ":differentiel"]),
            args(&["ppd", "--campagne", "d"]),
            args(&["differentiel", "ppd", "--minimum", "5"]),
        ] {
            assert!(analyser(mauvais.clone()).is_err(), "{mauvais:?}");
        }
    }
}
