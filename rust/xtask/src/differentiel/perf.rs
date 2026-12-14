//! `perf` (T10, D28) : la table de performance du filtre C contre le filtre Rust, mesurée sur les binaires LIVRÉS.
//!
//! POURQUOI un banc dans `xtask` : le banc Python (`tools/banc-differentiel.py --chrono`) compare HP au C, jamais le C au Rust ; et un
//! chiffre de performance revendiqué sans que l'outil qui l'a produit soit rejouable n'est pas un chiffre (« reproduced on main »).
//!
//! CE QUI SE MESURE (D28) :
//! - le profil RELEASE de D25 (`overflow-checks = true`, `panic = unwind`) : le binaire que cupsd lancera, pas une version de
//!   développement ;
//! - C et Rust ENTRELACÉS (A, B, A, B…) : une dérive de la machine pèse pareil sur les deux ; le C est REMESURÉ à chaque lancement ;
//! - la durée par l'horloge MONOTONE du banc (`Instant`), du lancement du processus à sa terminaison, entrée alimentée par un tube comme
//!   cupsd le fait ; N ≥ 30 lancements par cas ; médiane ET p95 ;
//! - le pic de mémoire par `/usr/bin/time -l` (`maximum resident set size` et `peak memory footprint`), dans des lancements À PART
//!   (le chrono d'un lancement de 30 ms ne porte pas le coût d'un `time` supplémentaire) ;
//! - le « froid » : le PREMIER lancement d'un exécutable NEUF (copié sous un autre nom, jamais lancé), après que le banc a lu un fichier
//!   plus gros que le cache raisonnable des fichiers. `purge` demande root et est INTERDIT ici : si ce premier lancement n'est pas
//!   vraiment froid (le cache disque n'est pas purgé), la doc le dit : « premier lancement, cache non purgé ».
//!
//! SIX CAS : page blanche, texte (deux pages du jeu d'or gelé), bruit dense (une page A4 à 600 dpi dont le flux JBIG dépasse 65 536
//! octets, donc plusieurs BID), photo tramée (dégradé continu pleine page : tous les gris de la tuile 12x12), travail de trois pages, et
//! recto-verso manuel de cinquante pages (le pic de mémoire du spool, plafond du plan : 256 Mo).
//!
//! GARDE-FOUS. Chaque lancement a un délai ferme (`DELAI`) et son processus est tué au dépassement ; la sortie du filtre n'est jamais
//! gardée (comptée et empreinte au fil de l'eau : la mémoire du banc ne dépend pas de la taille du travail). Les deux filtres doivent
//! rendre les MÊMES octets sur chaque cas, sinon la mesure est sans objet et le banc s'arrête. Un seuil dépassé n'est PAS un échec :
//! c'est un résultat, rapporté avec ses ratios.

use super::reel;
use super::travail::environnement;
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

/// Délai ferme d'un lancement. Le plus long (cinquante pages A4 à 600 dpi, 1,6 Go d'entrée) tient en quelques secondes.
const DELAI: Duration = Duration::from_secs(300);
/// Lancements entrelacés par cas et par binaire (le brief : N ≥ 30).
pub const REPETITIONS_DEFAUT: usize = 30;
/// Premiers lancements d'exécutables neufs par cas et par binaire.
pub const FROID_DEFAUT: usize = 5;
/// Lancements sous `/usr/bin/time -l` par cas et par binaire (le pic retenu est le plus grand).
pub const MEMOIRE_DEFAUT: usize = 5;
/// Taille du fichier lu avant chaque lancement froid (Mio). Plus gros que ce que le cache garde raisonnablement d'un autre fichier.
pub const BALLAST_MO_DEFAUT: u64 = 2048;
/// Seuils du plan de performance (`docs/PERFORMANCE.md`) : durée Rust ≤ 1,2 × C, mémoire Rust ≤ 1,5 × C, ≤ 2 s par page A4 en absolu.
pub const SEUIL_DUREE: f64 = 1.2;
pub const SEUIL_MEMOIRE: f64 = 1.5;
pub const SEUIL_PAGE_MS: f64 = 2000.0;
/// Plafond du pic de mémoire du recto-verso de cinquante pages (Mo, du plan).
pub const PLAFOND_SPOOL_MO: u64 = 256;
/// Taille des blocs lus et écrits.
const BLOC: usize = 1 << 20;

/// Les paramètres de `cargo xtask perf`.
#[derive(Debug, PartialEq, Eq)]
pub struct Parametres {
    pub c: Option<PathBuf>,
    pub rust: Option<PathBuf>,
    pub genras: Option<PathBuf>,
    pub travail: Option<PathBuf>,
    pub repetitions: usize,
    pub froid: usize,
    pub memoire: usize,
    pub ballast_mo: u64,
    pub rapport: Option<PathBuf>,
    pub seulement: Vec<String>,
}

fn entier(option: &str, valeur: Option<&String>) -> Result<u64, String> {
    let v = valeur.ok_or_else(|| format!("{option} demande un nombre"))?;
    v.replace('_', "")
        .parse::<u64>()
        .map_err(|_| format!("{option} : « {v} » n'est pas un entier positif"))
}

fn taille(option: &str, valeur: Option<&String>) -> Result<usize, String> {
    usize::try_from(entier(option, valeur)?).map_err(|_| format!("{option} : hors limites"))
}

/// Lit les options de `perf` : rend les paramètres et la racine demandée (`--racine`).
pub fn analyser(args: &[String]) -> Result<(Parametres, Option<PathBuf>), String> {
    let mut p = Parametres {
        c: None,
        rust: None,
        genras: None,
        travail: None,
        repetitions: REPETITIONS_DEFAUT,
        froid: FROID_DEFAUT,
        memoire: MEMOIRE_DEFAUT,
        ballast_mo: BALLAST_MO_DEFAUT,
        rapport: None,
        seulement: Vec::new(),
    };
    let mut racine = None;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let chemin = |option: &str, v: Option<&String>| {
            v.map(PathBuf::from)
                .ok_or_else(|| format!("{option} demande un chemin"))
        };
        match a.as_str() {
            "--racine" => racine = Some(chemin("--racine", it.next())?),
            "--c" => p.c = Some(chemin("--c", it.next())?),
            "--rust" => p.rust = Some(chemin("--rust", it.next())?),
            "--genras" => p.genras = Some(chemin("--genras", it.next())?),
            "--travail" => p.travail = Some(chemin("--travail", it.next())?),
            "--rapport" => p.rapport = Some(chemin("--rapport", it.next())?),
            "--repetitions" => p.repetitions = taille("--repetitions", it.next())?,
            "--froid" => p.froid = taille("--froid", it.next())?,
            "--memoire" => p.memoire = taille("--memoire", it.next())?,
            "--ballast-mo" => p.ballast_mo = entier("--ballast-mo", it.next())?,
            "--seulement" => p.seulement.push(
                it.next()
                    .ok_or("--seulement demande un nom de cas")?
                    .clone(),
            ),
            autre => return Err(format!("perf : argument inconnu : {autre}")),
        }
    }
    if p.repetitions == 0 || p.froid == 0 || p.memoire == 0 {
        return Err("perf : --repetitions, --froid et --memoire doivent être au moins 1".into());
    }
    Ok((p, racine))
}

// --------------------------------------------------------------------------------------------------------------------
// Les six cas

/// D'où vient le raster d'un cas.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Entree {
    /// Une entrée gelée du jeu d'or (`tests/golden/entrees/<famille>/<cas>.ras.gz` et son `.cmd`).
    Or {
        famille: &'static str,
        cas: &'static str,
    },
    /// Des pages fabriquées par `genras` (une spécification par page).
    Genras(Vec<String>),
}

/// Un cas de la table T10.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Cas {
    nom: &'static str,
    description: &'static str,
    pages: usize,
    entree: Entree,
    /// Options CUPS (le jeu d'or donne les siennes dans son `.cmd`).
    options: String,
}

/// Une page A4 à 600 dpi (4758 x 6817) en 8 bits, motif et graine donnés.
fn page_a4(motif: &str, graine: usize) -> String {
    format!("4758x6817:comp=401,resx=600,resy=600,pw=595,ph=842,seed={graine},pattern={motif}")
}

fn cas_t10() -> Vec<Cas> {
    let motifs = ["sparse", "blocks", "rampx", "checker"];
    let pages_50: Vec<String> = motifs
        .iter()
        .cycle()
        .take(50)
        .enumerate()
        .map(|(i, motif)| page_a4(motif, i))
        .collect();
    vec![
        Cas {
            nom: "page-blanche",
            description: "une page A4 blanche (entrée gelée du jeu d'or)",
            pages: 1,
            entree: Entree::Or {
                famille: "a4-defaut",
                cas: "blanc",
            },
            options: String::new(),
        },
        Cas {
            nom: "texte",
            description: "une page A4 de texte (entrée gelée du jeu d'or)",
            pages: 1,
            entree: Entree::Or {
                famille: "a4-defaut",
                cas: "texte-A4",
            },
            options: String::new(),
        },
        Cas {
            nom: "bruit-dense",
            description: "une page A4 de bruit à 600 dpi (flux JBIG > 65 536 octets, plusieurs BID)",
            pages: 1,
            entree: Entree::Genras(vec![page_a4("noise", 1)]),
            options: "PageSize=A4".into(),
        },
        Cas {
            nom: "photo-tramee",
            description: "une page A4 de dégradé continu à 600 dpi (tous les gris de la tuile de tramage)",
            pages: 1,
            entree: Entree::Genras(vec![page_a4("rampx", 2)]),
            options: "PageSize=A4".into(),
        },
        Cas {
            nom: "travail-3-pages",
            description: "un travail de trois pages A4 (blocs, dégradé, éparse)",
            pages: 3,
            entree: Entree::Genras(vec![
                page_a4("blocks", 3),
                page_a4("rampy", 4),
                page_a4("sparse", 5),
            ]),
            options: "PageSize=A4".into(),
        },
        Cas {
            nom: "recto-verso-50",
            description: "un recto-verso manuel de cinquante pages A4 (pic de mémoire du spool)",
            pages: 50,
            entree: Entree::Genras(pages_50),
            options: "PageSize=A4 sides=two-sided-long-edge".into(),
        },
    ]
}

// --------------------------------------------------------------------------------------------------------------------
// Préparation des entrées

/// Écrit l'entrée d'un cas dans `travail/<nom>.ras` et rend (chemin, options, copies, titre).
fn preparer(
    racine: &Path,
    travail: &Path,
    genras: &Path,
    cas: &Cas,
) -> Result<(PathBuf, String, String, String), String> {
    let chemin = travail.join(format!("{}.ras", cas.nom));
    let sortie = File::create(&chemin).map_err(|e| format!("{} : {e}", chemin.display()))?;
    let mut options = cas.options.clone();
    let mut copies = "1".to_string();
    let mut titre = "essai".to_string();
    let statut = match &cas.entree {
        Entree::Or { famille, cas: nom } => {
            let base = racine.join("tests/golden/entrees").join(famille);
            let cmd = fs::read_to_string(base.join(format!("{nom}.cmd")))
                .map_err(|e| format!("{famille}/{nom}.cmd : {e}"))?;
            let champs: Vec<&str> = cmd.trim_end_matches('\n').split('\t').collect();
            options = champs.get(1).copied().unwrap_or_default().to_string();
            copies = champs.get(2).copied().unwrap_or("1").to_string();
            titre = champs.get(4).copied().unwrap_or("essai").to_string();
            Command::new("/usr/bin/gzip")
                .arg("-dc")
                .arg(base.join(format!("{nom}.ras.gz")))
                .stdout(sortie)
                .status()
        }
        Entree::Genras(specs) => Command::new(genras).args(specs).stdout(sortie).status(),
    }
    .map_err(|e| format!("{} : lancement impossible : {e}", cas.nom))?;
    if !statut.success() {
        return Err(format!(
            "{} : la fabrication de l'entrée a échoué ({statut})",
            cas.nom
        ));
    }
    Ok((chemin, options, copies, titre))
}

// --------------------------------------------------------------------------------------------------------------------
// Un lancement

/// Ce qu'un lancement a rendu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Lancement {
    duree: Duration,
    octets: u64,
    empreinte: u64,
}

/// Empreinte FNV-1a 64 bits, au fil de l'eau (aucune sortie n'est gardée).
fn fnv(mut h: u64, octets: &[u8]) -> u64 {
    for &o in octets {
        h ^= u64::from(o);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

const FNV_DEPART: u64 = 0xcbf2_9ce4_8422_2325;

/// Lit tout, compte et empreint ; ne garde rien.
fn compter(mut lecteur: impl Read) -> (u64, u64) {
    let mut tampon = vec![0_u8; BLOC];
    let (mut total, mut h) = (0_u64, FNV_DEPART);
    loop {
        match lecteur.read(&mut tampon) {
            Ok(0) | Err(_) => return (total, h),
            Ok(n) => {
                let lus = tampon.get(..n).unwrap_or_default();
                total = total.saturating_add(u64::try_from(n).unwrap_or(u64::MAX));
                h = fnv(h, lus);
            }
        }
    }
}

/// La commande d'un lancement : `prefixe` (vide, ou `/usr/bin/time -l -o FICHIER`) puis `sh -c 'exec "$0" "$@" 3</dev/null'` : le
/// descripteur 3 (canal retour) est branché sur /dev/null comme cupsd le laisse, et l'`exec` remplace le shell par le filtre.
fn commande(
    prefixe: &[std::ffi::OsString],
    binaire: &Path,
    argv: &[String],
    ppd: &Path,
) -> Command {
    let (programme, debut): (std::ffi::OsString, &[std::ffi::OsString]) =
        match prefixe.split_first() {
            Some((p, reste)) => (p.clone(), reste),
            None => ("/bin/sh".into(), &[]),
        };
    let mut c = Command::new(programme);
    c.args(debut);
    if !prefixe.is_empty() {
        c.arg("/bin/sh");
    }
    c.arg("-c")
        .arg(r#"exec "$0" "$@" 3</dev/null"#)
        .arg(binaire)
        .args(argv)
        .env_clear()
        .env("PATH", "/usr/bin:/bin");
    for (nom, valeur) in environnement(ppd) {
        c.env(nom, valeur);
    }
    c
}

/// Un lancement avec le délai ferme du banc (`DELAI`).
fn lancer(
    prefixe: &[std::ffi::OsString],
    binaire: &Path,
    entree: &Path,
    argv: &[String],
    ppd: &Path,
) -> Result<Lancement, String> {
    lancer_avec_delai(prefixe, binaire, entree, argv, ppd, DELAI)
}

/// Un lancement entier : l'entrée passe par un tube (un fil la lit dans le fichier, comme cupsd alimente un filtre), la sortie est
/// comptée au fil de l'eau, la durée va du `spawn` à la terminaison du processus (le démarrage de `/bin/sh`, qui pose le descripteur
/// 3 puis s'efface par `exec`, y est compris : identique des deux côtés, et chiffré à part par `plancher_du_banc`). Un délai dépassé
/// TUE le processus ; les fils d'alimentation et de lecture ne sont alors pas attendus (un petit-fils qui tiendrait le tube les
/// bloquerait), ils se terminent seuls à la fermeture du tube.
fn lancer_avec_delai(
    prefixe: &[std::ffi::OsString],
    binaire: &Path,
    entree: &Path,
    argv: &[String],
    ppd: &Path,
    delai: Duration,
) -> Result<Lancement, String> {
    let mut c = commande(prefixe, binaire, argv, ppd);
    c.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let debut = Instant::now();
    let mut enfant = c
        .spawn()
        .map_err(|e| format!("{} : lancement impossible : {e}", binaire.display()))?;
    let stdin = enfant.stdin.take();
    let stdout = enfant.stdout.take();
    let fichier = File::open(entree).map_err(|e| format!("{} : {e}", entree.display()))?;
    let alimenteur = thread::spawn(move || {
        let (Some(mut stdin), mut fichier) = (stdin, fichier) else {
            return;
        };
        let mut tampon = vec![0_u8; BLOC];
        loop {
            match fichier.read(&mut tampon) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    let Some(bloc) = tampon.get(..n) else { break };
                    if stdin.write_all(bloc).is_err() {
                        break;
                    }
                }
            }
        }
    });
    let (tx, rx) = mpsc::channel();
    let lecteur = thread::spawn(move || {
        if let Some(sortie) = stdout {
            let _ = tx.send(compter(sortie));
        }
    });
    let resultat = rx.recv_timeout(delai);
    let (octets, empreinte, statut, duree) = match resultat {
        Ok((octets, empreinte)) => {
            let statut = enfant.wait();
            (octets, empreinte, statut, debut.elapsed())
        }
        Err(_) => {
            let _ = enfant.kill();
            let _ = enfant.wait();
            return Err(format!(
                "{} : pas rendu la main en {} s (tué)",
                binaire.display(),
                delai.as_secs()
            ));
        }
    };
    let _ = alimenteur.join();
    let _ = lecteur.join();
    let statut = statut.map_err(|e| format!("{} : attente impossible : {e}", binaire.display()))?;
    if !statut.success() {
        return Err(format!("{} : sorti en échec ({statut})", binaire.display()));
    }
    Ok(Lancement {
        duree,
        octets,
        empreinte,
    })
}

/// Le pic de mémoire d'un lancement, lu dans la sortie de `/usr/bin/time -l` : (`maximum resident set size`, `peak memory footprint`), en octets.
fn lire_memoire(texte: &str) -> Option<(u64, u64)> {
    let valeur = |fin: &str| -> Option<u64> {
        texte
            .lines()
            .find(|l| l.trim_end().ends_with(fin))?
            .split_whitespace()
            .next()?
            .parse()
            .ok()
    };
    Some((
        valeur("maximum resident set size")?,
        valeur("peak memory footprint")?,
    ))
}

fn lancer_memoire(
    binaire: &Path,
    entree: &Path,
    argv: &[String],
    ppd: &Path,
    sortie_time: &Path,
) -> Result<(u64, u64), String> {
    let prefixe: Vec<std::ffi::OsString> = vec![
        "/usr/bin/time".into(),
        "-l".into(),
        "-o".into(),
        sortie_time.as_os_str().to_owned(),
    ];
    lancer(&prefixe, binaire, entree, argv, ppd)?;
    let texte =
        fs::read_to_string(sortie_time).map_err(|e| format!("{} : {e}", sortie_time.display()))?;
    lire_memoire(&texte).ok_or_else(|| {
        format!(
            "/usr/bin/time -l : pic de mémoire introuvable dans {}",
            sortie_time.display()
        )
    })
}

// --------------------------------------------------------------------------------------------------------------------
// Statistiques

fn en_f64(n: usize) -> f64 {
    f64::from(u32::try_from(n).unwrap_or(u32::MAX))
}

fn en_ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1000.0
}

fn trie(v: &[f64]) -> Vec<f64> {
    let mut s = v.to_vec();
    s.sort_by(f64::total_cmp);
    s
}

/// Médiane (moyenne des deux valeurs centrales quand le nombre est pair).
pub fn mediane(v: &[f64]) -> Option<f64> {
    let s = trie(v);
    let n = s.len();
    if n == 0 {
        return None;
    }
    let haut = *s.get(n / 2)?;
    if n % 2 == 1 {
        Some(haut)
    } else {
        let bas = *s.get((n / 2).checked_sub(1)?)?;
        Some((bas + haut) / 2.0)
    }
}

/// 95e centile au rang le plus proche (« nearest rank ») : la plus petite valeur dont au moins 95 % des mesures sont inférieures ou égales.
pub fn p95(v: &[f64]) -> Option<f64> {
    let s = trie(v);
    let n = s.len();
    if n == 0 {
        return None;
    }
    let rang = n.saturating_mul(95).saturating_add(99) / 100;
    s.get(rang.saturating_sub(1).min(n.saturating_sub(1)))
        .copied()
}

// --------------------------------------------------------------------------------------------------------------------
// Les séries mesurées

#[derive(Debug, Clone, Default)]
struct Serie {
    chaud_ms: Vec<f64>,
    froid_ms: Vec<f64>,
    rss: u64,
    empreinte_memoire: u64,
    octets_sortie: u64,
    empreinte: Option<u64>,
}

#[derive(Debug, Clone)]
struct Mesure {
    cas: Cas,
    c: Serie,
    rust: Serie,
    /// Charge de la machine (load average sur une minute) au début puis à la fin du cas : `None` si le système ne la dit pas.
    charge: (Option<f64>, Option<f64>),
}

/// Un seuil du plan, le ratio mesuré et s'il est tenu.
#[derive(Debug, Clone, PartialEq)]
pub struct Verdict {
    pub ratio_duree: f64,
    pub ratio_memoire: f64,
    pub rust_par_page_ms: f64,
    pub depasses: Vec<String>,
}

fn verdict(m: &Mesure) -> Option<Verdict> {
    let (c, r) = (mediane(&m.c.chaud_ms)?, mediane(&m.rust.chaud_ms)?);
    let ratio_duree = r / c;
    let ratio_memoire = r_sur_c(m.rust.rss, m.c.rss);
    let rust_par_page_ms = r / en_f64(m.cas.pages.max(1));
    let mut depasses = Vec::new();
    if ratio_duree > SEUIL_DUREE {
        depasses.push(format!(
            "durée {ratio_duree:.2} x le C (seuil {SEUIL_DUREE})"
        ));
    }
    if ratio_memoire > SEUIL_MEMOIRE {
        depasses.push(format!(
            "mémoire {ratio_memoire:.2} x le C (seuil {SEUIL_MEMOIRE})"
        ));
    }
    if rust_par_page_ms > SEUIL_PAGE_MS {
        depasses.push(format!(
            "{rust_par_page_ms:.0} ms par page (seuil {SEUIL_PAGE_MS:.0})"
        ));
    }
    if m.cas.pages >= 50 && m.rust.rss > PLAFOND_SPOOL_MO.saturating_mul(1 << 20) {
        depasses.push(format!("pic du spool au-dessus de {PLAFOND_SPOOL_MO} Mo"));
    }
    Some(Verdict {
        ratio_duree,
        ratio_memoire,
        rust_par_page_ms,
        depasses,
    })
}

fn r_sur_c(rust: u64, c: u64) -> f64 {
    let ko = |n: u64| f64::from(u32::try_from(n >> 10).unwrap_or(u32::MAX));
    ko(rust) / ko(c).max(1.0)
}

fn mo(octets: u64) -> String {
    let dixiemes = octets.saturating_mul(10) >> 20;
    format!("{}.{}", dixiemes / 10, dixiemes % 10)
}

/// Une cellule « médiane / p95 » en millisecondes.
fn cellule(v: &[f64]) -> String {
    match (mediane(v), p95(v)) {
        (Some(m), Some(p)) => format!("{m:.1} / {p:.1}"),
        _ => "n/a".into(),
    }
}

// --------------------------------------------------------------------------------------------------------------------
// Le rendu

fn sortie_de(commande: &str, args: &[&str]) -> String {
    Command::new(commande)
        .args(args)
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_else(|| "inconnu".into())
}

/// La machine, notée avec la mesure (D28) : un chiffre sans sa machine ne se compare à rien.
fn machine() -> Vec<(&'static str, String)> {
    vec![
        (
            "processeur",
            sortie_de("/usr/sbin/sysctl", &["-n", "machdep.cpu.brand_string"]),
        ),
        ("coeurs", sortie_de("/usr/sbin/sysctl", &["-n", "hw.ncpu"])),
        (
            "mémoire (octets)",
            sortie_de("/usr/sbin/sysctl", &["-n", "hw.memsize"]),
        ),
        ("macOS", sortie_de("/usr/bin/sw_vers", &["-productVersion"])),
        ("noyau", sortie_de("/usr/bin/uname", &["-sm"])),
        (
            "date (UTC)",
            sortie_de("/bin/date", &["-u", "+%Y-%m-%dT%H:%MZ"]),
        ),
    ]
}

/// Les trois moyennes de charge (1, 5, 15 minutes) lues dans la sortie de `sysctl -n vm.loadavg` (`{ 9.85 16.27 22.55 }`).
fn lire_charge(texte: &str) -> Option<[f64; 3]> {
    let champs: Vec<f64> = texte
        .trim()
        .trim_start_matches('{')
        .trim_end_matches('}')
        .split_whitespace()
        .map(str::parse::<f64>)
        .collect::<Result<_, _>>()
        .ok()?;
    match champs.as_slice() {
        [a, b, c] => Some([*a, *b, *c]),
        _ => None,
    }
}

/// La charge de la machine sur une minute, ou `None` : un chiffre de durée sans la charge sous laquelle il a été pris ne se juge pas.
fn charge_une_minute() -> Option<f64> {
    lire_charge(&sortie_de("/usr/sbin/sysctl", &["-n", "vm.loadavg"])).map(|c| c[0])
}

/// La machine était-elle calme pendant TOUS les cas ? Le banc lance un filtre à la fois (plus deux fils d'alimentation et de lecture) :
/// dès que la charge atteint la MOITIÉ des coeurs, d'autres processus se disputent le processeur et les durées (surtout le p95 et le
/// froid) ne sont plus celles du filtre seul. Une charge inconnue n'est pas « calme » : on ne le déclare pas sans l'avoir lue.
fn machine_calme(charges: &[(Option<f64>, Option<f64>)], plafond: f64) -> bool {
    !charges.is_empty()
        && charges.iter().all(
            |(debut, fin)| matches!((debut, fin), (Some(d), Some(f)) if *d < plafond && *f < plafond),
        )
}

fn rendu(
    mesures: &[Mesure],
    p: &Parametres,
    arbre: &(String, bool),
    tailles: (u64, u64),
    plancher: &[f64],
) -> String {
    let mut t = String::new();
    t.push_str("# Table T10 : performance du filtre C contre le filtre Rust\n\n");
    for (cle, valeur) in machine() {
        t.push_str(&format!("- {cle} : {valeur}\n"));
    }
    t.push_str(&format!(
        "- arbre : {} ({})\n",
        arbre.0.get(..12).unwrap_or(&arbre.0),
        if arbre.1 { "propre" } else { "NON propre" }
    ));
    t.push_str(&format!(
        "- binaire C : {} octets ; binaire Rust (release, D25) : {} octets\n",
        tailles.0, tailles.1
    ));
    t.push_str(&format!(
        "- plancher du banc (lancer `/usr/bin/true` par le même chemin, médiane / p95) : {} ms, compris dans toutes les durées ci-dessous\n",
        cellule(plancher)
    ));
    t.push_str(&format!(
        "- {} lancements chauds entrelacés par cas et par binaire (médiane / p95), {} lancements froids (premier lancement d'un exécutable neuf, cache non purgé, {} Mio lus avant chacun), {} lancements sous `/usr/bin/time -l`\n\n",
        p.repetitions, p.froid, p.ballast_mo, p.memoire
    ));
    t.push_str("| cas | pages | C chaud ms | Rust chaud ms | Rust / C | C froid ms | Rust froid ms | C pic Mo | Rust pic Mo | Rust / C | Rust ms par page | flux (octets) |\n");
    t.push_str("|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|\n");
    for m in mesures {
        let v = verdict(m);
        t.push_str(&format!(
            "| {} | {} | {} | {} | {} | {} | {} | {} | {} | {} | {} | {} |\n",
            m.cas.nom,
            m.cas.pages,
            cellule(&m.c.chaud_ms),
            cellule(&m.rust.chaud_ms),
            v.as_ref()
                .map_or_else(|| "n/a".into(), |v| format!("{:.2}", v.ratio_duree)),
            cellule(&m.c.froid_ms),
            cellule(&m.rust.froid_ms),
            mo(m.c.rss),
            mo(m.rust.rss),
            v.as_ref()
                .map_or_else(|| "n/a".into(), |v| format!("{:.2}", v.ratio_memoire)),
            v.as_ref()
                .map_or_else(|| "n/a".into(), |v| format!("{:.0}", v.rust_par_page_ms)),
            m.c.octets_sortie,
        ));
    }
    t.push_str("\nEmpreinte mémoire (`peak memory footprint`, Mo) : ");
    t.push_str(
        &mesures
            .iter()
            .map(|m| {
                format!(
                    "{} C {} / Rust {}",
                    m.cas.nom,
                    mo(m.c.empreinte_memoire),
                    mo(m.rust.empreinte_memoire)
                )
            })
            .collect::<Vec<_>>()
            .join(" ; "),
    );
    t.push_str(
        "\n\nCharge de la machine (load average sur 1 minute, début -> fin de chaque cas) : ",
    );
    let fmt_charge = |c: Option<f64>| c.map_or_else(|| "?".to_string(), |v| format!("{v:.1}"));
    t.push_str(
        &mesures
            .iter()
            .map(|m| {
                format!(
                    "{} {} -> {}",
                    m.cas.nom,
                    fmt_charge(m.charge.0),
                    fmt_charge(m.charge.1)
                )
            })
            .collect::<Vec<_>>()
            .join(" ; "),
    );
    let coeurs = sortie_de("/usr/sbin/sysctl", &["-n", "hw.ncpu"])
        .parse::<f64>()
        .unwrap_or(f64::INFINITY);
    let charges: Vec<_> = mesures.iter().map(|m| m.charge).collect();
    let plafond = coeurs / 2.0;
    if machine_calme(&charges, plafond) {
        t.push_str(&format!(
            "\n\nMachine calme : la charge est restée sous {plafond:.0} (la moitié des {coeurs:.0} coeurs) pendant tous les cas.\n"
        ));
    } else {
        t.push_str(&format!(
            "\n\nMACHINE NON CALME (ou charge inconnue) : la charge a atteint {plafond:.0} (la moitié des {coeurs:.0} coeurs) ou plus pendant au moins un cas, d'autres processus se disputaient le processeur : les durées, surtout le p95 et le froid, se lisent avec prudence et le verdict d'un seuil de durée ne vaut qu'après une seconde mesure sur machine calme.\n"
        ));
    }
    t.push_str("\n## Seuils du plan\n\n");
    t.push_str(&format!(
        "Rust <= {SEUIL_DUREE} x le C en durée, <= {SEUIL_MEMOIRE} x en mémoire, <= {SEUIL_PAGE_MS:.0} ms par page A4, spool de 50 pages <= {PLAFOND_SPOOL_MO} Mo.\n\n"
    ));
    for m in mesures {
        match verdict(m) {
            Some(v) if v.depasses.is_empty() => {
                t.push_str(&format!("- {} : tenus\n", m.cas.nom));
            }
            Some(v) => t.push_str(&format!(
                "- {} : DÉPASSÉS : {}\n",
                m.cas.nom,
                v.depasses.join(" ; ")
            )),
            None => t.push_str(&format!("- {} : non mesuré\n", m.cas.nom)),
        }
    }
    t
}

// --------------------------------------------------------------------------------------------------------------------
// Le banc

/// Lit `ballast` d'un bout à l'autre (le « fichier plus gros que le cache raisonnable ») sans rien en garder.
fn lire_ballast(ballast: &Path) -> Result<(), String> {
    let f = File::open(ballast).map_err(|e| format!("{} : {e}", ballast.display()))?;
    compter(f);
    Ok(())
}

/// Écrit le ballast : `mo` Mio de contenu déterministe, par blocs (la mémoire du banc ne grossit pas).
fn ecrire_ballast(ballast: &Path, mo: u64) -> Result<(), String> {
    let mut f = File::create(ballast).map_err(|e| format!("{} : {e}", ballast.display()))?;
    let mut bloc = vec![0_u8; BLOC];
    let mut graine: u64 = 0x9e37_79b9_7f4a_7c15;
    for _ in 0..mo {
        for o in &mut bloc {
            graine ^= graine << 13;
            graine ^= graine >> 7;
            graine ^= graine << 17;
            *o = graine.to_le_bytes().first().copied().unwrap_or(0);
        }
        f.write_all(&bloc)
            .map_err(|e| format!("{} : {e}", ballast.display()))?;
    }
    Ok(())
}

/// Une copie NEUVE de `binaire` sous un nom qui n'a jamais été lancé.
fn copie_neuve(binaire: &Path, dossier: &Path, nom: &str) -> Result<PathBuf, String> {
    use std::os::unix::fs::PermissionsExt;
    let cible = dossier.join(nom);
    let _ = fs::remove_file(&cible);
    fs::copy(binaire, &cible).map_err(|e| format!("copie de {} : {e}", binaire.display()))?;
    fs::set_permissions(&cible, fs::Permissions::from_mode(0o755))
        .map_err(|e| format!("{} : {e}", cible.display()))?;
    Ok(cible)
}

fn memoriser(serie: &mut Serie, l: &Lancement) -> Result<(), String> {
    match serie.empreinte {
        None => {
            serie.empreinte = Some(l.empreinte);
            serie.octets_sortie = l.octets;
        }
        Some(e) if e != l.empreinte || serie.octets_sortie != l.octets => {
            return Err(
                "deux lancements du même binaire sur le même cas rendent des octets différents"
                    .into(),
            );
        }
        Some(_) => {}
    }
    Ok(())
}

fn mesurer_cas(
    cas: &Cas,
    p: &Parametres,
    binaires: (&Path, &Path),
    travail: &Path,
    ballast: &Path,
    ppd: &Path,
    entree: &(PathBuf, String, String, String),
) -> Result<Mesure, String> {
    let (chemin, options, copies, titre) = entree;
    let argv: Vec<String> = vec![
        "1".into(),
        "sam".into(),
        titre.clone(),
        copies.clone(),
        options.clone(),
    ];
    let (c, rust) = binaires;
    let mut m = Mesure {
        cas: cas.clone(),
        c: Serie::default(),
        rust: Serie::default(),
        charge: (charge_une_minute(), None),
    };
    // FROID : le premier lancement d'un exécutable neuf, après la lecture du ballast, en alternant qui passe le premier.
    let froid = travail.join("froid");
    fs::create_dir_all(&froid).map_err(|e| format!("{} : {e}", froid.display()))?;
    for k in 0..p.froid {
        let ordre: [bool; 2] = if k % 2 == 0 {
            [true, false]
        } else {
            [false, true]
        };
        for est_c in ordre {
            let source = if est_c { c } else { rust };
            let neuf = copie_neuve(
                source,
                &froid,
                &format!("{}-{}-{k}", cas.nom, if est_c { "c" } else { "rust" }),
            )?;
            lire_ballast(ballast)?;
            let l = lancer(&[], &neuf, chemin, &argv, ppd)?;
            let serie = if est_c { &mut m.c } else { &mut m.rust };
            serie.froid_ms.push(en_ms(l.duree));
            memoriser(serie, &l)?;
            let _ = fs::remove_file(&neuf);
        }
    }
    // CHAUD : un lancement d'échauffement de chaque (écarté), puis A, B, A, B…
    for binaire in [c, rust] {
        lancer(&[], binaire, chemin, &argv, ppd)?;
    }
    for _ in 0..p.repetitions {
        for est_c in [true, false] {
            let binaire = if est_c { c } else { rust };
            let l = lancer(&[], binaire, chemin, &argv, ppd)?;
            let serie = if est_c { &mut m.c } else { &mut m.rust };
            serie.chaud_ms.push(en_ms(l.duree));
            memoriser(serie, &l)?;
        }
    }
    // MÉMOIRE : sous `/usr/bin/time -l`, entrelacée aussi ; le pic retenu est le plus grand vu.
    let sortie_time = travail.join("time.txt");
    for _ in 0..p.memoire {
        for est_c in [true, false] {
            let binaire = if est_c { c } else { rust };
            let (rss, empreinte) = lancer_memoire(binaire, chemin, &argv, ppd, &sortie_time)?;
            let serie = if est_c { &mut m.c } else { &mut m.rust };
            serie.rss = serie.rss.max(rss);
            serie.empreinte_memoire = serie.empreinte_memoire.max(empreinte);
        }
    }
    if m.c.empreinte != m.rust.empreinte || m.c.octets_sortie != m.rust.octets_sortie {
        return Err(format!(
            "{} : le C et le Rust ne rendent pas les mêmes octets ({} contre {}) : la mesure est sans objet",
            cas.nom, m.c.octets_sortie, m.rust.octets_sortie
        ));
    }
    m.charge.1 = charge_une_minute();
    Ok(m)
}

/// Le plancher du banc : la durée de lancer `/usr/bin/true` par le MÊME chemin que les filtres (`sh -c 'exec "$0"…' 3</dev/null`, tube
/// d'entrée, tube de sortie, fils d'alimentation et de lecture). Ce que le banc coûte à lui seul ; sans lui, la durée de la page
/// blanche (quelques millisecondes) ne se lirait pas.
fn plancher_du_banc(travail: &Path, ppd: &Path, n: usize) -> Result<Vec<f64>, String> {
    let entree = travail.join("plancher.in");
    fs::write(&entree, b"x").map_err(|e| format!("{} : {e}", entree.display()))?;
    let vrai = Path::new("/usr/bin/true");
    lancer(&[], vrai, &entree, &[], ppd)?;
    let mut mesures = Vec::with_capacity(n);
    for _ in 0..n {
        mesures.push(en_ms(lancer(&[], vrai, &entree, &[], ppd)?.duree));
    }
    let _ = fs::remove_file(&entree);
    Ok(mesures)
}

fn ou_defaut(donne: &Option<PathBuf>, defaut: PathBuf) -> PathBuf {
    donne.clone().unwrap_or(defaut)
}

/// `cargo xtask perf` : joue les six cas et écrit la table. Rend `true` quand la mesure est allée au bout (un seuil dépassé est un
/// RÉSULTAT, pas un échec).
pub fn lancer_perf(racine: &Path, p: &Parametres) -> Result<bool, String> {
    let c = ou_defaut(&p.c, racine.join("build/rastertom12w"));
    let rust = ou_defaut(&p.rust, racine.join("rust/target/release/rastertom12w"));
    let genras = ou_defaut(&p.genras, racine.join("build/genras"));
    let travail = ou_defaut(&p.travail, racine.join("build/perf"));
    for (nom, chemin) in [
        ("filtre C", &c),
        ("filtre Rust", &rust),
        ("genras", &genras),
    ] {
        if !chemin.is_file() {
            return Err(format!(
                "{nom} absent : {} ; make perf les construit",
                chemin.display()
            ));
        }
    }
    let ppd = reel::chemin_ppd_hp();
    if !ppd.is_file() {
        return Err(format!(
            "PPD de HP absent : {} (PPD_M12W=<chemin> pour le donner)",
            ppd.display()
        ));
    }
    fs::create_dir_all(&travail).map_err(|e| format!("{} : {e}", travail.display()))?;
    let ballast = travail.join("ballast.bin");
    eprintln!("perf : ballast de {} Mio…", p.ballast_mo);
    ecrire_ballast(&ballast, p.ballast_mo)?;
    let mut mesures = Vec::new();
    for cas in cas_t10()
        .into_iter()
        .filter(|c| p.seulement.is_empty() || p.seulement.iter().any(|s| s == c.nom))
    {
        eprintln!("perf : {} ({})", cas.nom, cas.description);
        let entree = preparer(racine, &travail, &genras, &cas)?;
        let m = mesurer_cas(&cas, p, (&c, &rust), &travail, &ballast, &ppd, &entree)?;
        let _ = fs::remove_file(&entree.0);
        mesures.push(m);
    }
    let _ = fs::remove_file(&ballast);
    let plancher = plancher_du_banc(&travail, &ppd, p.repetitions)?;
    let taille = |p: &Path| fs::metadata(p).map(|m| m.len()).unwrap_or(0);
    let texte = rendu(
        &mesures,
        p,
        &super::campagne::arbre_git(racine),
        (taille(&c), taille(&rust)),
        &plancher,
    );
    print!("{texte}");
    if let Some(rapport) = &p.rapport {
        fs::write(rapport, &texte).map_err(|e| format!("{} : {e}", rapport.display()))?;
        eprintln!("perf : table écrite dans {}", rapport.display());
    }
    Ok(!mesures.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn dossier(nom: &str) -> Result<PathBuf, String> {
        let d = std::env::temp_dir().join(format!("m12w-perf-{nom}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).map_err(|e| e.to_string())?;
        Ok(d)
    }

    fn faux(d: &Path, nom: &str, corps: &str) -> Result<PathBuf, String> {
        let chemin = d.join(nom);
        fs::write(&chemin, format!("#!/bin/sh\n{corps}\n")).map_err(|e| e.to_string())?;
        fs::set_permissions(&chemin, fs::Permissions::from_mode(0o755))
            .map_err(|e| e.to_string())?;
        Ok(chemin)
    }

    fn parametres() -> Parametres {
        Parametres {
            c: None,
            rust: None,
            genras: None,
            travail: None,
            repetitions: 3,
            froid: 2,
            memoire: 2,
            ballast_mo: 1,
            rapport: None,
            seulement: Vec::new(),
        }
    }

    #[test]
    fn la_mediane_et_le_p95_sont_ceux_de_la_definition() {
        assert_eq!(mediane(&[]), None);
        assert_eq!(mediane(&[3.0]), Some(3.0));
        assert_eq!(mediane(&[5.0, 1.0, 3.0]), Some(3.0));
        // Pair : la moyenne des deux centrales.
        assert_eq!(mediane(&[4.0, 1.0, 2.0, 3.0]), Some(2.5));
        // p95 au rang le plus proche : sur 30 valeurs, ceil(0,95 x 30) = 29e valeur ; sur 100, la 95e ; sur 1, elle-même.
        let trente: Vec<f64> = (1..=30).map(f64::from).collect();
        assert_eq!(p95(&trente), Some(29.0));
        let cent: Vec<f64> = (1..=100).map(f64::from).collect();
        assert_eq!(p95(&cent), Some(95.0));
        assert_eq!(p95(&[7.0]), Some(7.0));
        assert_eq!(p95(&[]), None);
    }

    #[test]
    fn le_pic_de_memoire_est_lu_dans_la_sortie_de_time() {
        let texte = "        0.03 real         0.02 user         0.00 sys\n\
                     \x20         14254080  maximum resident set size\n\
                     \x20             0  average shared memory size\n\
                     \x20          9831168  peak memory footprint\n";
        assert_eq!(lire_memoire(texte), Some((14_254_080, 9_831_168)));
        assert_eq!(lire_memoire("rien d'utile"), None);
        // Un seul des deux ne suffit pas : on ne rapporte pas un demi-résultat.
        assert_eq!(lire_memoire("   123  maximum resident set size\n"), None);
    }

    #[test]
    fn les_options_se_lisent_et_les_nombres_nuls_sont_refuses() -> Result<(), String> {
        let a = |v: &[&str]| v.iter().map(|s| (*s).to_string()).collect::<Vec<_>>();
        let (p, racine) = analyser(&a(&[
            "--repetitions",
            "7",
            "--froid",
            "2",
            "--seulement",
            "texte",
            "--racine",
            "/r",
        ]))?;
        assert_eq!(
            (p.repetitions, p.froid, p.seulement.clone()),
            (7, 2, vec!["texte".to_string()])
        );
        assert_eq!(racine, Some(PathBuf::from("/r")));
        assert!(analyser(&a(&["--repetitions", "0"])).is_err());
        assert!(analyser(&a(&["--froid"])).is_err());
        assert!(analyser(&a(&["--inconnue"])).is_err());
        let (defaut, _) = analyser(&[])?;
        assert_eq!(defaut.repetitions, REPETITIONS_DEFAUT);
        assert!(defaut.repetitions >= 30, "le brief exige N >= 30 par cas");
        Ok(())
    }

    #[test]
    fn les_six_cas_du_brief_y_sont() {
        let noms: Vec<&str> = cas_t10().iter().map(|c| c.nom).collect();
        assert_eq!(
            noms,
            vec![
                "page-blanche",
                "texte",
                "bruit-dense",
                "photo-tramee",
                "travail-3-pages",
                "recto-verso-50"
            ]
        );
        let rv = cas_t10().into_iter().last();
        assert_eq!(rv.as_ref().map(|c| c.pages), Some(50));
        assert!(matches!(rv.map(|c| c.entree), Some(Entree::Genras(v)) if v.len() == 50));
    }

    #[test]
    fn un_lancement_compte_et_empreint_la_sortie_sans_la_garder() -> Result<(), String> {
        let d = dossier("lancement")?;
        // Un faux filtre : relit l'entrée et la rend telle quelle.
        let filtre = faux(&d, "faux", "cat")?;
        let entree = d.join("entree.ras");
        fs::write(&entree, vec![7_u8; 3_000_000]).map_err(|e| e.to_string())?;
        let a = lancer(&[], &filtre, &entree, &[], Path::new("/ppd"))?;
        let b = lancer(&[], &filtre, &entree, &[], Path::new("/ppd"))?;
        assert_eq!(a.octets, 3_000_000);
        assert_eq!((a.octets, a.empreinte), (b.octets, b.empreinte));
        // Une entrée différente donne une autre empreinte.
        fs::write(&entree, vec![8_u8; 3_000_000]).map_err(|e| e.to_string())?;
        let c = lancer(&[], &filtre, &entree, &[], Path::new("/ppd"))?;
        assert_ne!(a.empreinte, c.empreinte);
        Ok(())
    }

    #[test]
    fn un_filtre_en_echec_est_une_erreur_nommee() -> Result<(), String> {
        let d = dossier("echec")?;
        let filtre = faux(&d, "echoue", "exit 3")?;
        let entree = d.join("e.ras");
        fs::write(&entree, b"x").map_err(|e| e.to_string())?;
        let r = lancer(&[], &filtre, &entree, &[], Path::new("/ppd"));
        assert!(
            r.is_err_and(|e| e.contains("échec")),
            "le code 3 doit être signalé"
        );
        Ok(())
    }

    #[test]
    fn le_fils_recoit_les_arguments_cupsd_l_environnement_et_le_descripteur_3_vide()
    -> Result<(), String> {
        let d = dossier("env")?;
        // Écrit sur stdout : les 5 arguments, PPD, et ce que le descripteur 3 donne à la lecture (rien : /dev/null).
        let filtre = faux(
            &d,
            "sonde",
            r#"printf '%s|%s|%s|%s|%s|%s|' "$1" "$2" "$3" "$4" "$5" "$PPD"; cat <&3 | wc -c | tr -d ' '"#,
        )?;
        let entree = d.join("e.ras");
        fs::write(&entree, b"x").map_err(|e| e.to_string())?;
        let argv: Vec<String> = ["1", "sam", "titre", "2", "PageSize=A4"]
            .iter()
            .map(|s| (*s).to_string())
            .collect();
        let l = lancer(&[], &filtre, &entree, &argv, Path::new("/le/ppd"))?;
        // `wc -c | tr -d ' '` ajoute le retour à la ligne final.
        let attendu = b"1|sam|titre|2|PageSize=A4|/le/ppd|0\n";
        assert_eq!(l.octets, u64::try_from(attendu.len()).unwrap_or(0));
        assert_eq!(l.empreinte, fnv(FNV_DEPART, attendu));
        Ok(())
    }

    #[test]
    fn la_duree_est_celle_du_processus_pas_celle_du_tube() -> Result<(), String> {
        let d = dossier("duree")?;
        let filtre = faux(&d, "dort", "sleep 1; exit 0")?;
        let entree = d.join("e.ras");
        fs::write(&entree, b"x").map_err(|e| e.to_string())?;
        let l = lancer(&[], &filtre, &entree, &[], Path::new("/ppd"))?;
        assert!(l.duree >= Duration::from_secs(1), "{:?}", l.duree);
        assert!(l.duree < Duration::from_secs(20), "{:?}", l.duree);
        Ok(())
    }

    #[test]
    fn un_filtre_qui_ne_rend_pas_la_main_est_tue_au_delai() -> Result<(), String> {
        let d = dossier("delai")?;
        // `exec` : le processus qui dort EST celui que le banc tue (pas un sh avec un petit-fils qui survivrait).
        let filtre = faux(&d, "bloque", "exec sleep 60")?;
        let entree = d.join("e.ras");
        fs::write(&entree, b"x").map_err(|e| e.to_string())?;
        let debut = Instant::now();
        let r = lancer_avec_delai(
            &[],
            &filtre,
            &entree,
            &[],
            Path::new("/ppd"),
            Duration::from_secs(1),
        );
        assert!(
            r.is_err_and(|e| e.contains("(tué)")),
            "le dépassement doit être nommé"
        );
        assert!(
            debut.elapsed() < Duration::from_secs(20),
            "le banc ne doit pas attendre les 60 s du faux"
        );
        Ok(())
    }

    #[test]
    fn le_plancher_du_banc_chiffre_le_lancement_a_vide() -> Result<(), String> {
        let d = dossier("plancher")?;
        let m = plancher_du_banc(&d, Path::new("/ppd"), 5)?;
        assert_eq!(m.len(), 5);
        assert!(m.iter().all(|ms| *ms > 0.0 && *ms < 5000.0), "{m:?}");
        Ok(())
    }

    // Ce test et le suivant jouent `mesurer_cas` en entier, donc `/usr/bin/time -l` (le `time` de BSD/macOS, avec `-l` : le `time` de
    // GNU n'a pas cette option et n'est pas dans l'image Linux). La mesure de performance est un banc du Mac (D24) ; sous Linux, tout
    // le reste de ce module (cas, tables, rapport, plancher, protocole) se joue et reste vert.
    #[cfg(target_os = "macos")]
    #[test]
    fn deux_filtres_qui_rendent_des_octets_differents_arretent_la_mesure() -> Result<(), String> {
        let d = dossier("differents")?;
        let c = faux(&d, "c", "cat")?;
        let rust = faux(&d, "rust", "cat; printf x")?;
        let genras = faux(&d, "genras", "printf '%s' RaS2")?;
        let ppd = d.join("m12w.ppd");
        fs::write(&ppd, b"*PPD").map_err(|e| e.to_string())?;
        let ballast = d.join("ballast.bin");
        ecrire_ballast(&ballast, 1)?;
        let cas = Cas {
            nom: "essai",
            description: "essai",
            pages: 1,
            entree: Entree::Genras(vec!["page".into()]),
            options: String::new(),
        };
        let entree = preparer(&d, &d, &genras, &cas)?;
        let r = mesurer_cas(
            &cas,
            &parametres(),
            (&c, &rust),
            &d,
            &ballast,
            &ppd,
            &entree,
        );
        assert!(r.is_err_and(|e| e.contains("pas les mêmes octets")));
        Ok(())
    }

    // Voir le commentaire du test précédent : `/usr/bin/time -l` n'existe que sous macOS.
    #[cfg(target_os = "macos")]
    #[test]
    fn la_mesure_entrelacee_rend_n_lancements_par_binaire_froid_et_chaud() -> Result<(), String> {
        let d = dossier("complet")?;
        let c = faux(&d, "c", "cat")?;
        let rust = faux(&d, "rust", "cat")?;
        let genras = faux(&d, "genras", "printf '%s' RaS2")?;
        let ppd = d.join("m12w.ppd");
        fs::write(&ppd, b"*PPD").map_err(|e| e.to_string())?;
        let ballast = d.join("ballast.bin");
        ecrire_ballast(&ballast, 1)?;
        let cas = Cas {
            nom: "essai",
            description: "essai",
            pages: 1,
            entree: Entree::Genras(vec!["page".into()]),
            options: String::new(),
        };
        let entree = preparer(&d, &d, &genras, &cas)?;
        let p = parametres();
        let m = mesurer_cas(&cas, &p, (&c, &rust), &d, &ballast, &ppd, &entree)?;
        for s in [&m.c, &m.rust] {
            assert_eq!(s.chaud_ms.len(), p.repetitions);
            assert_eq!(s.froid_ms.len(), p.froid);
            assert!(s.rss > 0, "le pic de mémoire vient de /usr/bin/time -l");
        }
        let v = verdict(&m).ok_or("verdict absent")?;
        assert!(v.ratio_duree > 0.0 && v.ratio_memoire > 0.0);
        // Les exécutables froids ne restent pas.
        let restes = fs::read_dir(d.join("froid"))
            .map_err(|e| e.to_string())?
            .count();
        assert_eq!(restes, 0);
        Ok(())
    }

    fn mesure(c_ms: f64, rust_ms: f64, c_rss: u64, rust_rss: u64, pages: usize) -> Mesure {
        let serie = |ms: f64, rss: u64| Serie {
            chaud_ms: vec![ms; 5],
            froid_ms: vec![ms; 2],
            rss,
            empreinte_memoire: rss,
            octets_sortie: 10,
            empreinte: Some(1),
        };
        Mesure {
            cas: Cas {
                nom: "x",
                description: "x",
                pages,
                entree: Entree::Genras(Vec::new()),
                options: String::new(),
            },
            c: serie(c_ms, c_rss),
            rust: serie(rust_ms, rust_rss),
            charge: (Some(1.5), Some(2.5)),
        }
    }

    #[test]
    fn les_seuils_du_plan_sont_juges_un_par_un() -> Result<(), String> {
        let go = 1 << 20;
        // Tout tenu : 1,1 x en durée, 1,4 x en mémoire, 100 ms par page.
        let ok = verdict(&mesure(100.0, 110.0, 10 * go, 14 * go, 1)).ok_or("verdict")?;
        assert!(ok.depasses.is_empty(), "{:?}", ok.depasses);
        // La durée seule dépasse.
        let d = verdict(&mesure(100.0, 130.0, 10 * go, 10 * go, 1)).ok_or("verdict")?;
        assert_eq!(d.depasses.len(), 1);
        assert!(d.depasses.iter().any(|s| s.starts_with("durée")));
        // La mémoire seule dépasse.
        let m = verdict(&mesure(100.0, 100.0, 10 * go, 16 * go, 1)).ok_or("verdict")?;
        assert!(m.depasses.iter().any(|s| s.starts_with("mémoire")));
        // L'absolu : 2 100 ms pour une page, même si le C est aussi lent.
        let a = verdict(&mesure(2_100.0, 2_100.0, go, go, 1)).ok_or("verdict")?;
        assert!(a.depasses.iter().any(|s| s.contains("par page")));
        // Le spool de 50 pages : au-dessus de 256 Mo.
        let s = verdict(&mesure(100.0, 100.0, 300 * go, 300 * go, 50)).ok_or("verdict")?;
        assert!(s.depasses.iter().any(|x| x.contains("spool")));
        Ok(())
    }

    #[test]
    fn la_table_dit_la_machine_les_seuils_et_ce_qui_depasse() {
        let m = mesure(100.0, 130.0, 10 << 20, 10 << 20, 1);
        let t = rendu(
            &[m],
            &parametres(),
            &("0123456789abcdef".into(), true),
            (100, 200),
            &[2.0, 2.2, 2.4],
        );
        assert!(t.contains("processeur"));
        assert!(t.contains("plancher du banc"));
        assert!(t.contains("DÉPASSÉS"));
        assert!(
            t.contains("cache non purgé"),
            "le froid dit qu'il n'est pas purgé"
        );
        assert!(t.contains("0123456789ab (propre)"));
        assert!(
            t.contains("Charge de la machine") && t.contains("x 1.5 -> 2.5"),
            "la charge du cas est dite : {t}"
        );
    }

    #[test]
    fn la_charge_se_lit_dans_la_sortie_de_sysctl() {
        assert_eq!(
            lire_charge("{ 9.85 16.27 22.55 }\n"),
            Some([9.85, 16.27, 22.55])
        );
        assert_eq!(lire_charge("{ 0.00 0.01 0.05 }"), Some([0.0, 0.01, 0.05]));
        assert_eq!(lire_charge("inconnu"), None);
        assert_eq!(lire_charge("{ 1.0 2.0 }"), None);
        assert_eq!(lire_charge(""), None);
    }

    #[test]
    fn une_machine_n_est_calme_que_si_la_charge_est_lue_et_sous_les_coeurs() {
        assert!(machine_calme(&[(Some(2.0), Some(3.0))], 5.0));
        assert!(!machine_calme(&[(Some(2.0), Some(5.0))], 5.0), "5 >= 5");
        assert!(!machine_calme(&[(Some(25.0), Some(3.0))], 5.0));
        assert!(!machine_calme(&[(Some(2.0), None)], 5.0), "inconnue");
        assert!(!machine_calme(&[], 5.0), "aucun cas, aucune preuve");
        assert!(
            !machine_calme(&[(Some(1.0), Some(1.0)), (Some(40.0), Some(1.0))], 5.0),
            "un seul cas chargé suffit"
        );
    }
}
