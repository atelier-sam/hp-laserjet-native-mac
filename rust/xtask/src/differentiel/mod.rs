//! `cargo xtask differentiel <module|tous>` : le DIFFÉRENTIEL C / Rust (docs/dev/RUST-ARCHITECTURE.md, « Méthode du différentiel »).
//!
//! Le filtre C de `src/` est l'ORACLE : le Rust doit rendre les mêmes octets. Pour chaque module (`erreurs`, `journal`, `options`,
//! `ppd`, `page`, `raster`, `tramage`, `zjs`, `jbig`, `encode`, `pjl`, `job`, `duplex`, `spool`, `flux`, `ustatus`, `states`, `printer`, `printer_trame`), une aide C en mode lot
//! (`tests/diff/diff_<module>`, construite par `make diff-aides`) joue des centaines de milliers de
//! cas dans UN processus et écrit, pour chacun, l'enregistrement d'entrée puis la sortie du C. Ce programme rejoue chaque entrée
//! dans le Rust et compare les octets. Trois sources de cas :
//! - le TIRAGE : l'aide génère les cas (graine fixe, cadre de `tests/fuzz/fuzz.h`) ; ses premiers cas sont un corpus écrit à la main ;
//! - le CORPUS RÉEL : des entrées prises dans le dépôt (chaînes d'options du jeu d'or, PPD du dépôt, messages réels de `src/`),
//!   envoyées à l'aide en mode `serie` ;
//! - le CONTRÔLE POSITIF (`--controle`) : on altère exprès la sortie du Rust (un octet retourné, un octet retiré, un octet
//!   ajouté) et on EXIGE que le différentiel rougisse, au bon cas, avec le bon message. Un banc qui ne sait pas rougir n'est
//!   pas un banc (R16).
//!
//! Une aide absente ou plus ancienne que le C qu'elle lie est un ÉCHEC avec la commande à lancer, jamais un saut silencieux (R8).
//!
//! Hors de `tous` : le DIFFÉRENTIEL TRIPLE du jeu d'or (`triple.rs`, `cargo xtask jeu-d-or`), qui ajoute le filtre de HP comme troisième
//! témoin sur les pages ENTIÈRES des cas gelés, et le module `travail` (`travail.rs`, D18), qui n'est pas une aide en mode lot mais le
//! TRAVAIL ENTIER joué sur le vrai binaire `build/rastertom12w` (jeu d'or avec HP, travaux du banc aléatoire, recto-verso impairs).
//! `hp_zjs.rs` lit les flux ZjStream de HP (corpus réel de `zjs`, triple). `reel.rs` lit les entrées réelles que plusieurs modules se
//! partagent (cas du jeu d'or, PPD).

mod c_litteraux;
pub mod campagne;
mod duplex;
mod encode;
pub mod enreg;
mod erreurs;
mod flux;
mod hostiles;
mod hp_zjs;
mod jbig;
mod jeu_d_or;
mod job;
mod journal;
mod options;
mod page;
pub mod perf;
mod pjl;
mod ppd;
mod printer;
mod raster;
mod reel;
mod repro;
mod retour_reel;
mod spool;
mod states;
mod tramage;
mod travail;
pub mod triple;
mod ustatus;
mod zjs;

use std::fmt::Write as _;
use std::io::{BufReader, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Instant, SystemTime};

/// Version du protocole parlé avec les aides (`DIFF_PROTOCOLE` de `tests/diff/diff.h`).
const PROTOCOLE: u32 = 1;
/// Écarts décrits en entier avant de ne plus que les compter.
const ECARTS_DECRITS: usize = 5;

/// Ce qu'il faut pour brancher un module : sa sortie Rust, et de quoi décrire un cas qui échoue.
pub struct Module {
    pub nom: &'static str,
    /// La sortie du Rust pour une entrée, au format de l'aide C. `Err` = entrée mal formée ou hors du domaine du C (une faute du
    /// flux, pas un écart).
    pub rust: fn(&[u8]) -> Result<Vec<u8>, String>,
    pub decrire_entree: fn(&[u8]) -> String,
    pub decrire_sortie: fn(&[u8]) -> String,
    /// Les entrées réelles du dépôt, avec une étiquette chacune.
    pub corpus_reel: fn(&Path) -> Result<CorpusReel, String>,
}

/// Un corpus réel : une étiquette (d'où vient l'entrée) et l'entrée, au format de l'aide C.
pub type CorpusReel = Vec<(String, Vec<u8>)>;

/// Tous les modules à aide C en mode lot, dans l'ordre où `tous` les joue.
fn modules() -> [Module; 19] {
    [
        erreurs::MODULE,
        journal::MODULE,
        options::MODULE,
        ppd::MODULE,
        page::MODULE,
        raster::MODULE,
        tramage::MODULE,
        zjs::MODULE,
        jbig::MODULE,
        encode::MODULE,
        pjl::MODULE,
        job::MODULE,
        duplex::MODULE,
        spool::MODULE,
        flux::MODULE,
        ustatus::MODULE,
        states::MODULE,
        printer::MODULE,
        printer::MODULE_TRAME,
    ]
}

/// Le module `travail` : pas d'aide en mode lot mais le binaire C entier (voir `travail.rs`). Il n'est PAS dans `tous` (sa durée et sa
/// limite de temps lui sont propres), il se nomme.
pub const MODULE_TRAVAIL: &str = "travail";

/// Le module `hostiles` : des travaux ENTIERS à flux raster, options et titre MUTÉS (le tirage des aides `raster` et `job`), joués sur les
/// DEUX binaires (le C `build/rastertom12w` et le Rust `rust/target/release/rastertom12w`) : stdout, lignes de stderr dans l'ordre, code de sortie
/// (`hostiles.rs`, D27). Pas dans `tous`, comme `travail`.
pub const MODULE_HOSTILES: &str = "hostiles";

/// Les modules que ce programme connaît, pour l'aide et les messages d'erreur.
pub fn noms() -> Vec<&'static str> {
    let mut v: Vec<&'static str> = modules().iter().map(|m| m.nom).collect();
    v.push(MODULE_TRAVAIL);
    v.push(MODULE_HOSTILES);
    v
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Cible {
    Un(String),
    Tous,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Parametres {
    pub cible: Cible,
    pub cas: u64,
    pub graine: u64,
    pub controle: bool,
    /// Le contrôle de reproductibilité (`repro.rs`) au lieu du différentiel : l'aide C est jouée deux fois sur le même tirage et
    /// les deux passes doivent être identiques, entrée comme sortie. Avec `controle`, on éprouve ce contrôle lui-même.
    pub reproductibilite: bool,
    /// `travail` seulement : combien de travaux du banc aléatoire jouer (le jeu d'or est toujours joué en entier).
    pub travaux: u64,
    /// `travail` seulement : borne de durée, en secondes, du banc aléatoire (le nombre réel de travaux joués est annoncé).
    pub duree_max: Option<u64>,
    /// Le dossier de la campagne (`build/campagne`) : le rapport de chaque famille jouée y est écrit (D27, `campagne.rs`).
    pub campagne: Option<PathBuf>,
}

/// Une altération volontaire de la sortie du Rust, pour le contrôle positif.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Defaut {
    /// Un bit retourné au milieu de la sortie.
    Octet,
    /// Le dernier octet retiré.
    Retrait,
    /// Un octet ajouté à la fin.
    Ajout,
}

impl Defaut {
    fn appliquer(self, sortie: &mut Vec<u8>) {
        match self {
            Self::Octet if !sortie.is_empty() => {
                let milieu = sortie.len() / 2;
                if let Some(b) = sortie.get_mut(milieu) {
                    *b ^= 1;
                }
            }
            Self::Retrait if !sortie.is_empty() => {
                sortie.pop();
            }
            // Ajout, ou une sortie vide qu'on ne peut ni retourner ni raccourcir.
            _ => sortie.push(0x5A),
        }
    }

    /// Le décalage du premier octet différent que le rapport DOIT annoncer, pour une sortie de référence de `n` octets.
    fn decalage_attendu(self, n: usize) -> usize {
        match self {
            Self::Octet if n > 0 => n / 2,
            Self::Retrait if n > 0 => n.saturating_sub(1),
            _ => n,
        }
    }
}

/// D'où vient un cas : du tirage de l'aide, ou du corpus réel envoyé en mode `serie`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Tirage,
    Reel,
}

#[derive(Debug, Clone, Copy)]
struct Injection {
    source: Source,
    cas: u64,
    defaut: Defaut,
}

/// Un cas où le Rust et le C n'ont pas rendu les mêmes octets.
#[derive(Debug)]
pub struct Ecart {
    pub source: Source,
    pub cas: u64,
    /// La sortie du C, pour calculer le décalage que le rapport doit annoncer (contrôle positif).
    pub c: Vec<u8>,
    pub decalage: usize,
    pub rapport: String,
}

#[derive(Debug, Default)]
struct Bilan {
    cas_tirage: u64,
    cas_reel: u64,
    ecarts_tirage: u64,
    ecarts_reel: u64,
    /// Parmi les écarts, ceux où le Rust a PANIQUÉ au lieu de rendre une sortie (D27 : doit rester zéro).
    panics: u64,
    /// Cas à comparer : le tirage demandé plus le corpus réel du module (D27 : `demandes = comparés + refus voulus`).
    demandes: u64,
    premiers: Vec<Ecart>,
}

impl Bilan {
    const fn ecarts(&self) -> u64 {
        self.ecarts_tirage.saturating_add(self.ecarts_reel)
    }

    /// Cas dont les deux sorties ont été confrontées (D27). Un cas qui panique ou que l'aide n'a pas rendu n'y est pas.
    const fn compares(&self) -> u64 {
        self.cas_tirage.saturating_add(self.cas_reel)
    }

    /// Les écarts qui ne sont pas des paniques sont des cas confrontés ; une panique est un cas NON confronté (le Rust n'a rien rendu).
    const fn compares_utiles(&self) -> u64 {
        self.compares().saturating_sub(self.panics)
    }
}

/// Le message d'une panique attrapée par `catch_unwind`.
fn message_de_panique(charge: &(dyn std::any::Any + Send)) -> String {
    charge
        .downcast_ref::<&str>()
        .map(|s| (*s).to_string())
        .or_else(|| charge.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "panique sans message".to_string())
}

/// Premier décalage où `a` et `b` diffèrent (ou la longueur du plus court si l'un est le préfixe de l'autre).
pub fn premier_ecart(a: &[u8], b: &[u8]) -> Option<usize> {
    if a == b {
        return None;
    }
    Some(a.iter().zip(b).take_while(|(x, y)| x == y).count())
}

/// Un texte lisible d'octets : l'ASCII imprimable tel quel, le reste en `\xNN`, tronqué.
pub fn echapper(b: &[u8]) -> String {
    const MAX: usize = 240;
    let mut s = String::from("\"");
    for &o in b.iter().take(MAX) {
        match o {
            b'"' => s.push_str("\\\""),
            b'\\' => s.push_str("\\\\"),
            b'\n' => s.push_str("\\n"),
            b'\r' => s.push_str("\\r"),
            b'\t' => s.push_str("\\t"),
            0x20..=0x7E => s.push(char::from(o)),
            _ => {
                let _ = write!(s, "\\x{o:02x}");
            }
        }
    }
    s.push('"');
    if b.len() > MAX {
        let _ = write!(s, "… ({} octets)", b.len());
    }
    s
}

pub(super) fn hexa(b: &[u8]) -> String {
    const MAX: usize = 48;
    let mut s = String::new();
    for (i, o) in b.iter().take(MAX).enumerate() {
        if i > 0 {
            s.push(' ');
        }
        let _ = write!(s, "{o:02x}");
    }
    if b.len() > MAX {
        let _ = write!(s, " … ({} octets)", b.len());
    }
    s
}

/// Pour les modules dont la sortie est une SUITE d'états (une conversation de `printer`) : QUEL appel et QUEL champ diffèrent, là où le
/// premier octet différent ne dit pas grand-chose. Les autres modules n'en ont pas besoin (leur sortie se lit d'un coup d'oeil).
fn explication(nom: &str, entree: &[u8], c: &[u8], rust: &[u8]) -> Option<String> {
    match nom {
        "printer" | "printer_trame" => printer::expliquer(entree, c, rust),
        _ => None,
    }
}

/// Le texte d'un écart : tout ce qu'il faut pour le comprendre et le rejouer.
#[allow(clippy::too_many_arguments)]
fn rapport_ecart(
    m: &Module,
    graine: u64,
    source: Source,
    cas: u64,
    etiquette: &str,
    entree: &[u8],
    c: &[u8],
    rust: &[u8],
    decalage: usize,
) -> String {
    let mut t = String::new();
    let origine = match source {
        Source::Tirage => format!("tirage, graine {graine}"),
        Source::Reel => format!("corpus réel : {etiquette}"),
    };
    let _ = writeln!(t, "ÉCART {} : cas {cas} ({origine})", m.nom);
    if source == Source::Tirage {
        let _ = writeln!(
            t,
            "  rejouer seul : build/diff_{} paires 1 {graine} {cas}",
            m.nom
        );
    }
    let _ = writeln!(t, "  entrée  : {}", (m.decrire_entree)(entree));
    let _ = writeln!(t, "            [{}]", hexa(entree));
    let _ = writeln!(t, "  C       : {}", (m.decrire_sortie)(c));
    let _ = writeln!(t, "  Rust    : {}", (m.decrire_sortie)(rust));
    if let Some(x) = explication(m.nom, entree, c, rust) {
        let _ = writeln!(t, "  QUOI    : {x}");
    }
    let _ = write!(
        t,
        "  premier octet différent : décalage {decalage} (C {}, Rust {}) ; longueurs C {}, Rust {}",
        c.get(decalage)
            .map_or_else(|| "fin".to_string(), |o| format!("{o:#04x}")),
        rust.get(decalage)
            .map_or_else(|| "fin".to_string(), |o| format!("{o:#04x}")),
        c.len(),
        rust.len()
    );
    t
}

/// Compare la sortie du Rust à celle du C pour un cas ; enregistre l'écart s'il y en a un.
#[allow(clippy::too_many_arguments)]
fn comparer(
    m: &Module,
    graine: u64,
    source: Source,
    cas: u64,
    etiquette: &str,
    entree: &[u8],
    c: &[u8],
    injections: &[Injection],
    bilan: &mut Bilan,
) -> Result<(), String> {
    // D27 : une panique du Rust sur un cas est un RÉSULTAT (comptée, décrite, la campagne rougit), pas la mort de l'outil au cas 312 004
    // sur 500 000. Les cas suivants sont rejoués : un défaut n'en cache pas un autre.
    let sortie = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| (m.rust)(entree)));
    let mut rust = match sortie {
        Ok(r) => r.map_err(|e| {
            format!(
                "{} : le cas {cas} ({etiquette}) est mal formé pour le Rust : {e}",
                m.nom
            )
        })?,
        Err(charge) => {
            bilan.panics = bilan.panics.saturating_add(1);
            match source {
                Source::Tirage => bilan.ecarts_tirage = bilan.ecarts_tirage.saturating_add(1),
                Source::Reel => bilan.ecarts_reel = bilan.ecarts_reel.saturating_add(1),
            }
            if bilan.premiers.len() < ECARTS_DECRITS {
                let mut t = rapport_ecart(m, graine, source, cas, etiquette, entree, c, &[], 0);
                t = t.replacen("ÉCART", "PANIQUE du Rust,", 1);
                let _ = writeln!(t, "  panique : {}", message_de_panique(&*charge));
                bilan.premiers.push(Ecart {
                    source,
                    cas,
                    c: c.to_vec(),
                    decalage: 0,
                    rapport: t,
                });
            }
            return Ok(());
        }
    };
    for i in injections {
        if i.source == source && i.cas == cas {
            i.defaut.appliquer(&mut rust);
        }
    }
    let Some(decalage) = premier_ecart(c, &rust) else {
        return Ok(());
    };
    match source {
        Source::Tirage => bilan.ecarts_tirage = bilan.ecarts_tirage.saturating_add(1),
        Source::Reel => bilan.ecarts_reel = bilan.ecarts_reel.saturating_add(1),
    }
    if bilan.premiers.len() < ECARTS_DECRITS {
        let rapport = rapport_ecart(
            m, graine, source, cas, etiquette, entree, c, &rust, decalage,
        );
        bilan.premiers.push(Ecart {
            source,
            cas,
            c: c.to_vec(),
            decalage,
            rapport,
        });
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------------------------------
// L'aide C : où elle est, si elle est à jour, si elle parle le bon protocole
// ---------------------------------------------------------------------------------------------------------------------

fn dossier_build(racine: &Path) -> PathBuf {
    std::env::var_os("M12W_BUILD").map_or_else(|| racine.join("build"), PathBuf::from)
}

fn date(p: &Path) -> Option<SystemTime> {
    std::fs::metadata(p).and_then(|m| m.modified()).ok()
}

/// Les fichiers dont l'aide dépend : le C de `src/`, son cadre, son propre source.
fn sources_de_l_aide(racine: &Path, module: &str) -> Vec<PathBuf> {
    // `printer_trame` est le MÊME source que `printer`, construit autrement (Makefile) ; son aide porte son propre nom.
    let source = if module == "printer_trame" {
        "printer"
    } else {
        module
    };
    let mut v = vec![
        racine.join(format!("tests/diff/diff_{source}.c")),
        racine.join("tests/diff/diff.h"),
        racine.join("tests/fuzz/fuzz.h"),
        racine.join("tests/unit/hp_ppd.h"),
        racine.join("tests/unit/rasgen.h"),
    ];
    // `src/` (notre C) et `third_party/jbig/` (JBIG-KIT, lié par les aides `jbig`, `encode` et `zjs`).
    for dossier in ["src", "third_party/jbig"] {
        if let Ok(rd) = std::fs::read_dir(racine.join(dossier)) {
            v.extend(
                rd.filter_map(Result::ok)
                    .map(|e| e.path())
                    .filter(|p| p.extension().is_some_and(|x| x == "c" || x == "h")),
            );
        }
    }
    v
}

/// Chemin de l'aide, après avoir exigé qu'elle existe, qu'elle soit plus récente que ses sources et qu'elle parle le protocole.
fn localiser_aide(racine: &Path, m: &Module) -> Result<PathBuf, String> {
    let aide = dossier_build(racine).join(format!("diff_{}", m.nom));
    let commande = "make diff-aides";
    let Some(date_aide) = date(&aide) else {
        return Err(format!(
            "aide absente : {} ; la construire : {commande}",
            aide.display()
        ));
    };
    for source in sources_de_l_aide(racine, m.nom) {
        if let Some(d) = date(&source)
            && d > date_aide
        {
            return Err(format!(
                "aide périmée : {} est plus récent que {} ; la reconstruire : {commande}",
                source.display(),
                aide.display()
            ));
        }
    }
    let sortie = Command::new(&aide)
        .arg("protocole")
        .current_dir(racine)
        .output()
        .map_err(|e| format!("{} ne se lance pas : {e}", aide.display()))?;
    let attendu = format!("m12w-diff {PROTOCOLE} {}\n", m.nom);
    if sortie.stdout != attendu.as_bytes() {
        return Err(format!(
            "{} ne parle pas le protocole attendu : reçu {:?}, attendu {:?} ; la reconstruire : {commande}",
            aide.display(),
            String::from_utf8_lossy(&sortie.stdout),
            attendu
        ));
    }
    Ok(aide)
}

/// Termine proprement l'aide (la tue si on abandonne en cours de route) et vérifie sa sortie.
fn terminer(mut enfant: Child, abandon: bool, nom: &str) -> Result<(), String> {
    if abandon {
        let _ = enfant.kill();
    }
    let statut = enfant
        .wait()
        .map_err(|e| format!("attente de l'aide {nom} : {e}"))?;
    if abandon || statut.success() {
        Ok(())
    } else {
        Err(format!("l'aide diff_{nom} a fini en échec ({statut})"))
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// Jouer un module
// ---------------------------------------------------------------------------------------------------------------------

fn jouer_tirage(
    racine: &Path,
    aide: &Path,
    m: &Module,
    cas: u64,
    graine: u64,
    injections: &[Injection],
    bilan: &mut Bilan,
) -> Result<(), String> {
    let mut enfant = Command::new(aide)
        .args(["paires", &cas.to_string(), &graine.to_string(), "0"])
        .current_dir(racine)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .map_err(|e| format!("{} ne se lance pas : {e}", aide.display()))?;
    let Some(flux) = enfant.stdout.take() else {
        return Err("sortie de l'aide introuvable".into());
    };
    let mut flux = BufReader::with_capacity(1 << 20, flux);
    let resultat = (|| {
        for k in 0..cas {
            let manque = || {
                format!(
                    "{} : le flux de l'aide s'arrête au cas {k} sur {cas}",
                    m.nom
                )
            };
            let entree = enreg::lire(&mut flux)?.ok_or_else(manque)?;
            let c = enreg::lire(&mut flux)?.ok_or_else(manque)?;
            comparer(
                m,
                graine,
                Source::Tirage,
                k,
                "",
                &entree,
                &c,
                injections,
                bilan,
            )?;
            bilan.cas_tirage = bilan.cas_tirage.saturating_add(1);
        }
        if enreg::lire(&mut flux)?.is_some() {
            return Err(format!("{} : l'aide a écrit plus de {cas} cas", m.nom));
        }
        Ok(())
    })();
    terminer(enfant, resultat.is_err(), m.nom)?;
    resultat
}

fn jouer_reel(
    racine: &Path,
    aide: &Path,
    m: &Module,
    graine: u64,
    corpus: &[(String, Vec<u8>)],
    injections: &[Injection],
    bilan: &mut Bilan,
) -> Result<(), String> {
    if corpus.is_empty() {
        return Ok(());
    }
    let mut enfant = Command::new(aide)
        .arg("serie")
        .current_dir(racine)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .map_err(|e| format!("{} ne se lance pas : {e}", aide.display()))?;
    let (Some(entree_aide), Some(sortie_aide)) = (enfant.stdin.take(), enfant.stdout.take()) else {
        return Err("tubes de l'aide introuvables".into());
    };
    let mut flux = BufReader::with_capacity(1 << 20, sortie_aide);
    // Un fil écrit pendant que celui-ci lit : sans cela, un corpus plus gros que les tubes bloquerait les deux côtés.
    let resultat = std::thread::scope(|s| {
        let ecrivain = s.spawn(move || -> Result<(), String> {
            let mut w = BufWriter::with_capacity(1 << 20, entree_aide);
            for (_, enregistrement) in corpus {
                enreg::ecrire(&mut w, enregistrement)?;
            }
            w.flush().map_err(|e| format!("envoi du corpus : {e}"))
            // `w` est lâché ici : l'aide voit la fin de son entrée.
        });
        let lecture = (|| {
            for (k, (etiquette, entree)) in corpus.iter().enumerate() {
                let cas = u64::try_from(k).map_err(|_| "indice hors limites".to_string())?;
                let c = enreg::lire(&mut flux)?.ok_or_else(|| {
                    format!("{} : l'aide s'arrête au cas réel {k} ({etiquette})", m.nom)
                })?;
                comparer(
                    m,
                    graine,
                    Source::Reel,
                    cas,
                    etiquette,
                    entree,
                    &c,
                    injections,
                    bilan,
                )?;
                bilan.cas_reel = bilan.cas_reel.saturating_add(1);
            }
            Ok::<(), String>(())
        })();
        let envoi = ecrivain
            .join()
            .map_err(|_| "le fil d'envoi a paniqué".to_string())
            .and_then(|r| r);
        lecture.and(envoi)
    });
    terminer(enfant, resultat.is_err(), m.nom)?;
    resultat
}

fn jouer_module(
    racine: &Path,
    m: &Module,
    cas: u64,
    graine: u64,
    injections: &[Injection],
) -> Result<Bilan, String> {
    let aide = localiser_aide(racine, m)?;
    let corpus = (m.corpus_reel)(racine)?;
    let mut bilan = Bilan {
        demandes: cas.saturating_add(u64::try_from(corpus.len()).map_err(|_| "corpus trop gros")?),
        ..Bilan::default()
    };
    jouer_tirage(racine, &aide, m, cas, graine, injections, &mut bilan)?;
    jouer_reel(racine, &aide, m, graine, &corpus, injections, &mut bilan)?;
    Ok(bilan)
}

// ---------------------------------------------------------------------------------------------------------------------
// Le contrôle positif
// ---------------------------------------------------------------------------------------------------------------------

/// Joue `m` en altérant exprès la sortie du Rust à trois cas du tirage (un bit retourné, un octet retiré, un octet ajouté) et à un
/// cas du corpus réel, puis EXIGE que chaque altération soit vue : même nombre d'écarts, au bon cas, au bon décalage, avec le bon
/// message. Rend le bilan (dont les rapports rouges, montrés tels quels) et les constats qui manquent (vide = le banc sait rougir).
fn controler(
    racine: &Path,
    m: &Module,
    cas: u64,
    graine: u64,
) -> Result<(Bilan, Vec<String>, usize), String> {
    let cas = cas.max(8);
    let mut injections = vec![
        Injection {
            source: Source::Tirage,
            cas: cas / 4,
            defaut: Defaut::Octet,
        },
        Injection {
            source: Source::Tirage,
            cas: cas / 2,
            defaut: Defaut::Retrait,
        },
        Injection {
            source: Source::Tirage,
            cas: (cas / 4).saturating_mul(3),
            defaut: Defaut::Ajout,
        },
    ];
    let corpus = (m.corpus_reel)(racine)?;
    if !corpus.is_empty() {
        let milieu = u64::try_from(corpus.len() / 2).map_err(|_| "corpus trop gros")?;
        injections.push(Injection {
            source: Source::Reel,
            cas: milieu,
            defaut: Defaut::Octet,
        });
    }
    let bilan = jouer_module(racine, m, cas, graine, &injections)?;
    let manques = verifier_controle(m.nom, &injections, &bilan);
    Ok((bilan, manques, injections.len()))
}

/// Les constats qui manquent pour que `bilan` soit exactement la trace des `injections`.
fn verifier_controle(nom: &str, injections: &[Injection], bilan: &Bilan) -> Vec<String> {
    let mut manques = Vec::new();
    let attendus = u64::try_from(injections.len()).unwrap_or(u64::MAX);
    if bilan.ecarts() != attendus {
        manques.push(format!(
            "{} : {attendus} altération(s) injectée(s), {} écart(s) vu(s)",
            nom,
            bilan.ecarts()
        ));
    }
    for i in injections {
        let source = i.source;
        let Some(e) = bilan
            .premiers
            .iter()
            .find(|e| e.source == source && e.cas == i.cas)
        else {
            manques.push(format!(
                "{} : l'altération {:?} au cas {} ({source:?}) n'a PAS été vue",
                nom, i.defaut, i.cas
            ));
            continue;
        };
        let attendu = i.defaut.decalage_attendu(e.c.len());
        if e.decalage != attendu {
            manques.push(format!(
                "{} : cas {} : écart annoncé au décalage {}, attendu {attendu}",
                nom, i.cas, e.decalage
            ));
        }
        for morceau in [
            "ÉCART",
            nom,
            &format!("cas {}", i.cas),
            &format!("décalage {attendu}"),
            "C       :",
            "Rust    :",
            "entrée  :",
        ] {
            if !e.rapport.contains(morceau) {
                manques.push(format!(
                    "{} : cas {} : le rapport ne contient pas {morceau:?}",
                    nom, i.cas
                ));
            }
        }
    }
    manques
}

// ---------------------------------------------------------------------------------------------------------------------
// La commande
// ---------------------------------------------------------------------------------------------------------------------

/// Le contrôle de reproductibilité d'UN module (`--reproductibilite`), ou l'épreuve de ce contrôle (`--reproductibilite --controle`).
/// Rend `true` si tout est conforme (aucun cas instable, ou le contrôle a bien rougi).
fn lancer_reproductibilite(
    racine: &Path,
    m: &Module,
    p: &Parametres,
    debut: Instant,
) -> Result<bool, String> {
    if p.controle {
        let cas = p.cas.max(8);
        let cible = cas / 2;
        let bilan = repro::jouer(racine, m, cas, p.graine, Some((cible, Defaut::Octet)))?;
        let duree = debut.elapsed().as_secs_f64();
        for i in &bilan.premiers {
            println!("  | {}", i.rapport(m.nom, p.graine));
        }
        let manques = repro::verifier_controle(m, cible, Defaut::Octet, &bilan);
        if manques.is_empty() {
            println!(
                "reproductibilite {} --controle : rouge comme attendu (1 octet de l'entrée de la seconde passe retourné au cas {cible}, {} cas instable(s) vu(s), au bon cas, sur l'entrée, au bon décalage) en {duree:.1} s",
                m.nom, bilan.instables
            );
            return Ok(true);
        }
        for x in &manques {
            eprintln!("CONTRÔLE POSITIF ÉCHOUÉ : {x}");
        }
        return Ok(false);
    }
    let bilan = repro::jouer(racine, m, p.cas, p.graine, None)?;
    let duree = debut.elapsed().as_secs_f64();
    println!(
        "reproductibilite {:<8} {} cas du tirage (graine {}, dont le corpus à la main), deux passes : {} cas instable(s) en {duree:.1} s",
        m.nom, bilan.cas_tirage, p.graine, bilan.instables
    );
    if let Some(dossier) = &p.campagne {
        // D27 : ici « comparer » = confronter les deux passes de l'aide ; un cas instable est un écart.
        let (arbre, propre) = campagne::arbre_git(racine);
        let chemin = campagne::ecrire(
            dossier,
            &campagne::Rapport {
                module: m.nom.to_string(),
                mode: "reproductibilite".into(),
                cas: p.cas,
                graine: p.graine,
                demandes: p.cas,
                compares: bilan.cas_tirage,
                refus_voulus: 0,
                ecarts: bilan.instables,
                panics: 0,
                incidents: 0,
                arbre,
                propre,
                duree_s: duree,
                complet: true,
            },
        )?;
        println!("rapport de campagne : {}", chemin.display());
    }
    for i in &bilan.premiers {
        eprintln!("{}", i.rapport(m.nom, p.graine));
    }
    let decrits = u64::try_from(bilan.premiers.len()).unwrap_or(0);
    if bilan.instables > decrits {
        eprintln!(
            "  … {} autre(s) cas instable(s) non décrit(s)",
            bilan.instables.saturating_sub(decrits)
        );
    }
    Ok(bilan.instables == 0)
}

/// Lance la commande ; rend `true` si tout est conforme (aucun écart, ou le contrôle positif a bien rougi).
pub fn lancer(racine: &Path, p: &Parametres) -> Result<bool, String> {
    if p.cible == Cible::Un(MODULE_HOSTILES.to_string()) {
        std::env::set_current_dir(racine)
            .map_err(|e| format!("impossible de se placer dans {} : {e}", racine.display()))?;
        return hostiles::lancer(racine, p);
    }
    if p.cible == Cible::Un(MODULE_TRAVAIL.to_string()) {
        if p.reproductibilite {
            return Err(
                "travail n'a pas de tirage d'aide C à rejouer deux fois : --reproductibilite n'a pas de sens ici".into(),
            );
        }
        std::env::set_current_dir(racine)
            .map_err(|e| format!("impossible de se placer dans {} : {e}", racine.display()))?;
        return travail::lancer(racine, p);
    }
    let tous = modules();
    let choisis: Vec<&Module> =
        match &p.cible {
            Cible::Tous => tous.iter().collect(),
            Cible::Un(nom) => vec![tous.iter().find(|m| m.nom == nom).ok_or_else(|| {
                format!("module inconnu : {nom} (connus : {})", noms().join(", "))
            })?],
        };
    // L'aide et ce programme se placent tous deux à la racine : un chemin relatif du corpus (`LOAD`) y désigne le même fichier.
    std::env::set_current_dir(racine)
        .map_err(|e| format!("impossible de se placer dans {} : {e}", racine.display()))?;
    let mut tout_va_bien = true;
    for m in choisis {
        let debut = Instant::now();
        if p.reproductibilite {
            tout_va_bien &= lancer_reproductibilite(racine, m, p, debut)?;
            continue;
        }
        if p.controle {
            let (bilan, manques, injectees) = controler(racine, m, p.cas, p.graine)?;
            let duree = debut.elapsed().as_secs_f64();
            for e in &bilan.premiers {
                for ligne in e.rapport.lines() {
                    println!("  | {ligne}");
                }
            }
            if manques.is_empty() {
                println!(
                    "differentiel {} --controle : rouge comme attendu ({injectees} altération(s) injectée(s), {} écart(s) vu(s), chacun au bon cas, au bon décalage, avec le bon message) en {duree:.1} s",
                    m.nom,
                    bilan.ecarts()
                );
            } else {
                tout_va_bien = false;
                for x in &manques {
                    eprintln!("CONTRÔLE POSITIF ÉCHOUÉ : {x}");
                }
            }
            continue;
        }
        let bilan = jouer_module(racine, m, p.cas, p.graine, &[])?;
        let duree = debut.elapsed().as_secs_f64();
        println!(
            "differentiel {:<8} {} cas du tirage (graine {}, dont le corpus à la main) + {} du corpus réel : {} écart(s) en {duree:.1} s ; comparés {} sur {} demandés, {} panique(s)",
            m.nom,
            bilan.cas_tirage,
            p.graine,
            bilan.cas_reel,
            bilan.ecarts(),
            bilan.compares_utiles(),
            bilan.demandes,
            bilan.panics
        );
        // D27 : `demandés = comparés + refus voulus` (ici aucun refus : chaque cas de l'aide est confronté). Un compte qui ne tombe pas
        // juste (une aide qui s'arrête tôt, un cas perdu) est un échec, jamais un « presque ».
        let compte_juste = bilan.compares_utiles() == bilan.demandes;
        if !compte_juste {
            tout_va_bien = false;
            eprintln!(
                "D27 : {} : {} cas demandés mais {} comparés (refus voulus : 0)",
                m.nom,
                bilan.demandes,
                bilan.compares_utiles()
            );
        }
        if let Some(dossier) = &p.campagne {
            let (arbre, propre) = campagne::arbre_git(racine);
            let chemin = campagne::ecrire(
                dossier,
                &campagne::Rapport {
                    module: m.nom.to_string(),
                    mode: "differentiel".into(),
                    cas: p.cas,
                    graine: p.graine,
                    demandes: bilan.demandes,
                    compares: bilan.compares_utiles(),
                    refus_voulus: 0,
                    ecarts: bilan.ecarts(),
                    panics: bilan.panics,
                    incidents: 0,
                    arbre,
                    propre,
                    duree_s: duree,
                    complet: true,
                },
            )?;
            println!("rapport de campagne : {}", chemin.display());
        }
        if bilan.ecarts() != 0 {
            tout_va_bien = false;
            for e in &bilan.premiers {
                eprintln!("{}", e.rapport);
            }
            if bilan.ecarts() > u64::try_from(bilan.premiers.len()).unwrap_or(0) {
                eprintln!(
                    "  … {} autre(s) écart(s) non décrit(s)",
                    bilan
                        .ecarts()
                        .saturating_sub(u64::try_from(bilan.premiers.len()).unwrap_or(0))
                );
            }
        }
    }
    Ok(tout_va_bien)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn module_de_test() -> Module {
        Module {
            nom: "essai",
            rust: |e| Ok(e.to_vec()),
            decrire_entree: |e| echapper(e),
            decrire_sortie: |e| echapper(e),
            corpus_reel: |_| Ok(Vec::new()),
        }
    }

    #[test]
    fn premier_ecart_trouve_le_bon_decalage() {
        assert_eq!(premier_ecart(b"abc", b"abc"), None);
        assert_eq!(premier_ecart(b"abc", b"abd"), Some(2));
        assert_eq!(premier_ecart(b"abc", b"ab"), Some(2));
        assert_eq!(premier_ecart(b"ab", b"abc"), Some(2));
        assert_eq!(premier_ecart(b"", b"x"), Some(0));
    }

    #[test]
    fn echapper_rend_les_octets_lisibles() {
        assert_eq!(
            echapper(b"a\"b\\c\n\x00\xff"),
            "\"a\\\"b\\\\c\\n\\x00\\xff\""
        );
        assert!(echapper(&[b'x'; 500]).ends_with("(500 octets)"));
    }

    #[test]
    fn chaque_altération_change_les_octets_au_decalage_annonce() {
        for defaut in [Defaut::Octet, Defaut::Retrait, Defaut::Ajout] {
            for reference in [&b"abcdef"[..], b"x", b""] {
                let mut r = reference.to_vec();
                defaut.appliquer(&mut r);
                assert_eq!(
                    premier_ecart(reference, &r),
                    Some(defaut.decalage_attendu(reference.len())),
                    "{defaut:?} sur {reference:?}"
                );
            }
        }
    }

    #[test]
    fn un_ecart_est_compte_et_decrit_avec_son_decalage() -> Result<(), String> {
        let m = module_de_test();
        let mut bilan = Bilan::default();
        let inj = [Injection {
            source: Source::Tirage,
            cas: 3,
            defaut: Defaut::Octet,
        }];
        for cas in 0..5 {
            comparer(
                &m,
                7,
                Source::Tirage,
                cas,
                "",
                b"abcdef",
                b"abcdef",
                &inj,
                &mut bilan,
            )?;
        }
        assert_eq!(bilan.ecarts(), 1);
        let e = bilan.premiers.first().ok_or("aucun écart décrit")?;
        assert_eq!((e.cas, e.decalage), (3, 3));
        assert!(
            e.rapport.contains("ÉCART essai : cas 3 (tirage, graine 7)"),
            "{}",
            e.rapport
        );
        assert!(
            e.rapport
                .contains("rejouer seul : build/diff_essai paires 1 7 3"),
            "{}",
            e.rapport
        );
        assert!(
            e.rapport.contains("décalage 3 (C 0x64, Rust 0x65)"),
            "{}",
            e.rapport
        );
        assert!(verifier_controle(m.nom, &inj, &bilan).is_empty());
        Ok(())
    }

    #[test]
    fn le_controle_echoue_si_une_alteration_passe_inaperçue() {
        let m = module_de_test();
        let inj = [Injection {
            source: Source::Tirage,
            cas: 3,
            defaut: Defaut::Octet,
        }];
        // Un banc aveugle : aucune altération n'a produit d'écart.
        let manques = verifier_controle(m.nom, &inj, &Bilan::default());
        assert!(
            manques.iter().any(|x| x.contains("PAS été vue")),
            "{manques:?}"
        );
        assert!(
            manques.iter().any(|x| x.contains("0 écart(s) vu(s)")),
            "{manques:?}"
        );
    }

    #[test]
    fn le_controle_echoue_si_le_rapport_ou_le_decalage_sont_faux() -> Result<(), String> {
        let m = module_de_test();
        let inj = [Injection {
            source: Source::Tirage,
            cas: 2,
            defaut: Defaut::Retrait,
        }];
        let mut bilan = Bilan::default();
        comparer(
            &m,
            1,
            Source::Tirage,
            2,
            "",
            b"abcd",
            b"abcd",
            &inj,
            &mut bilan,
        )?;
        assert!(verifier_controle(m.nom, &inj, &bilan).is_empty());
        // Mutants : un rapport amputé de son contenu, un décalage faux.
        if let Some(e) = bilan.premiers.first_mut() {
            e.rapport = e.rapport.replace("Rust    :", "R :");
        }
        assert!(
            verifier_controle(m.nom, &inj, &bilan)
                .iter()
                .any(|x| x.contains("Rust    :")),
            "un rapport sans la ligne Rust doit faire échouer le contrôle"
        );
        if let Some(e) = bilan.premiers.first_mut() {
            e.decalage = 0;
        }
        assert!(
            verifier_controle(m.nom, &inj, &bilan)
                .iter()
                .any(|x| x.contains("décalage")),
            "un décalage faux doit faire échouer le contrôle"
        );
        Ok(())
    }

    #[test]
    fn une_entree_mal_formee_pour_le_rust_est_une_faute_pas_un_ecart() {
        let m = Module {
            rust: |_| Err("mal formé".into()),
            ..module_de_test()
        };
        let mut bilan = Bilan::default();
        let r = comparer(&m, 1, Source::Tirage, 0, "", b"x", b"x", &[], &mut bilan);
        assert!(r.is_err());
        assert_eq!(bilan.ecarts(), 0);
    }

    #[test]
    fn les_modules_sont_branches() {
        assert_eq!(
            noms(),
            [
                "erreurs",
                "journal",
                "options",
                "ppd",
                "page",
                "raster",
                "tramage",
                "zjs",
                "jbig",
                "encode",
                "pjl",
                "job",
                "duplex",
                "spool",
                "flux",
                "ustatus",
                "states",
                "printer",
                "printer_trame",
                "travail",
                "hostiles"
            ]
        );
    }

    #[test]
    fn une_panique_du_rust_est_un_resultat_compte_pas_la_mort_du_banc() -> Result<(), String> {
        let m = Module {
            rust: |e| {
                if e == b"boom" {
                    panic!("indice hors limites");
                }
                Ok(e.to_vec())
            },
            ..module_de_test()
        };
        let mut bilan = Bilan::default();
        for (k, entree) in [&b"a"[..], b"boom", b"c"].into_iter().enumerate() {
            let cas = u64::try_from(k).map_err(|e| e.to_string())?;
            comparer(
                &m,
                1,
                Source::Tirage,
                cas,
                "",
                entree,
                entree,
                &[],
                &mut bilan,
            )?;
            bilan.cas_tirage += 1;
        }
        // Les cas suivants la panique sont rejoués ; elle est comptée comme panique ET comme écart, et n'est pas un cas comparé (D27).
        assert_eq!((bilan.panics, bilan.ecarts(), bilan.compares()), (1, 1, 3));
        assert_eq!(bilan.compares_utiles(), 2);
        let premier = bilan.premiers.first().ok_or("aucun rapport")?;
        assert!(
            premier.rapport.starts_with("PANIQUE du Rust"),
            "{}",
            premier.rapport
        );
        assert!(
            premier.rapport.contains("indice hors limites"),
            "{}",
            premier.rapport
        );
        Ok(())
    }

    #[test]
    fn le_compte_demandes_comparés_se_tient_sur_un_module_complet() -> Result<(), String> {
        // Un module sans aide C ne peut pas être joué ici ; on vérifie la règle D27 sur le bilan lui-même : un cas lu de moins que demandé
        // fait un compte qui ne tombe pas juste.
        let mut bilan = Bilan {
            demandes: 5,
            ..Bilan::default()
        };
        bilan.cas_tirage = 4;
        assert_ne!(bilan.compares_utiles(), bilan.demandes);
        bilan.cas_tirage = 5;
        assert_eq!(bilan.compares_utiles(), bilan.demandes);
        bilan.panics = 1;
        assert_ne!(bilan.compares_utiles(), bilan.demandes);
        Ok(())
    }
}
