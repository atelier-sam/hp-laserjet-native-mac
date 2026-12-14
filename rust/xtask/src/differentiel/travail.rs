//! Différentiel `travail` : le TRAVAIL ENTIER, de bout en bout, joué sur le VRAI binaire C (`build/rastertom12w`, l'oracle de D18) et sur
//! `m12w_core::travail::creer` + `m12w_core::traitement::traiter`, avec les mêmes entrées, et comparé à l'octet.
//!
//! Quatre familles de travaux :
//! - le JEU D'OR (`tests/golden/entrees/`, refus compris) : triple différentiel sur le flux COMPLET, `Rust = binaire C = captures/hp-*/*.zjs`
//!   (la comparaison de `tests/golden/run-golden.sh`, qui exige `rc == 0` et `cmp` égal, ou, pour `refus.txt`, un code non nul et AUCUN
//!   octet) ;
//! - le BANC aléatoire (`tests/diff/banc-travaux.py`, qui réutilise le tirage de `tools/banc-differentiel.py`) : Rust = binaire C, sans HP
//!   (HP n'est pas sur toutes les machines) ; fabriqué par morceaux et effacé au fur et à mesure (un travail pèse ~1,6 Mo) ;
//! - les travaux recto-verso à pages IMPAIRES (`--impairs` du même script) : HP PLANTE sur un nombre impair de pages
//!   (`docs/FORMAT-ZJS-M12W.md` §6, `captures/hp-duplex/p3.err`), donc son flux n'est pas gelé et ces travaux ne se comparent qu'au C. La
//!   page blanche, émise en tête et jamais comptée, n'a pas d'autre témoin.
//! - les travaux SANS PAGE (raster vide, signature seule dans les deux boutismes) : le C refuse et n'écrit AUCUN octet. Ni le jeu d'or
//!   ni le banc n'en contiennent un ; c'est le seul témoin de bout en bout de « un travail sans page n'écrit pas un octet ».
//!
//! Le binaire est lancé comme `run-golden.sh` le lance : mêmes arguments (`1 utilisateur titre copies options`), même environnement
//! (`PPD`, `CUPS_SERVERROOT`, `CUPS_DATADIR`, `DEVICE_URI`, `PRINTER`), `3</dev/null`, raster sur stdin, flux sur stdout, UN délai maximal
//! par cas (un filtre qui ne rend pas la main est un échec du banc, jamais un cas qui pend) et JAMAIS d'orphelin (le processus est tué et
//! attendu).
//!
//! Ce qui est comparé : le flux (octets), le succès (code 0 / échec) et, pour un refus, l'absence de tout octet. Le texte exact de stderr et le
//! code de sortie exact sont P3.5 (`main`), pas ici.

use super::{
    Bilan, Defaut, Ecart, Injection, Parametres, Source, echapper, hexa, premier_ecart, reel,
};
use m12w_core::ppd::{self, Ppd};
use m12w_core::raster::SourceMemoire;
use m12w_core::traitement;
use m12w_core::travail as coeur;
use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::fmt::Write as _;
use std::io::{Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

/// Délai maximal d'un cas du jeu d'or (le garde-fou de `run-golden.sh`).
const DELAI_OR: Duration = Duration::from_secs(120);
/// Délai maximal d'un travail du banc.
const DELAI_BANC: Duration = Duration::from_secs(60);
/// Travaux fabriqués d'un coup par le script du banc (puis effacés).
const MORCEAU: u64 = 50;
/// Travaux recto-verso à pages impaires joués à chaque lancement.
const IMPAIRS: u64 = 40;
/// Octets de stderr du C gardés pour un rapport.
const STDERR_GARDE: usize = 600;
const DEVICE_URI: &str = "usb://HP/HP%20LaserJet%20Pro%20M12w?serial=0000000000000000";
const PRINTER: &str = "HP_LaserJet_Pro_M12w";

/// L'issue du binaire C.
#[derive(Debug)]
struct IssueC {
    /// Le code de sortie (`None` : tué par un signal).
    code: Option<i32>,
    octets: Vec<u8>,
    erreur: Vec<u8>,
    delai_depasse: bool,
}

impl IssueC {
    fn reussi(&self) -> bool {
        self.code == Some(0)
    }
}

/// L'issue du Rust.
#[derive(Debug, Clone, PartialEq, Eq)]
struct IssueRust {
    reussi: bool,
    octets: Vec<u8>,
}

/// L'environnement du filtre, tel que `run-golden.sh` le pose : ce qui est déjà dans l'environnement (`CUPS_SERVERROOT`, `CUPS_DATADIR`)
/// est conservé, le reste a la valeur par défaut du script.
pub(super) fn environnement(ppd: &Path) -> Vec<(&'static str, std::ffi::OsString)> {
    let ou = |nom: &str, defaut: &str| std::env::var_os(nom).unwrap_or_else(|| defaut.into());
    vec![
        ("PPD", ppd.as_os_str().to_owned()),
        ("CUPS_SERVERROOT", ou("CUPS_SERVERROOT", "/etc/cups")),
        ("CUPS_DATADIR", ou("CUPS_DATADIR", "/usr/share/cups")),
        ("DEVICE_URI", DEVICE_URI.into()),
        ("PRINTER", PRINTER.into()),
    ]
}

/// Le filtre natif à jour. Absent ou plus ancien que `src/` ou `third_party/jbig/` : un ÉCHEC avec la commande à lancer (R8).
pub(super) fn localiser_filtre(racine: &Path) -> Result<PathBuf, String> {
    let filtre = super::dossier_build(racine).join("rastertom12w");
    let Some(date_filtre) = super::date(&filtre) else {
        return Err(format!(
            "filtre natif absent : {} ; le construire : make build/rastertom12w",
            filtre.display()
        ));
    };
    for dossier in ["src", "third_party/jbig"] {
        let Ok(rd) = std::fs::read_dir(racine.join(dossier)) else {
            continue;
        };
        for p in rd
            .filter_map(Result::ok)
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|x| x == "c" || x == "h"))
        {
            if super::date(&p).is_some_and(|d| d > date_filtre) {
                return Err(format!(
                    "filtre natif périmé : {} est plus récent que {} ; le reconstruire : make build/rastertom12w",
                    p.display(),
                    filtre.display()
                ));
            }
        }
    }
    Ok(filtre)
}

/// Lance le binaire C sur ce cas. `3</dev/null` est posé par un `exec` du shell (c'est ce que fait `run-golden.sh`, sans `unsafe` ici) :
/// le processus lancé EST le filtre (pas de petit-fils), donc le tuer ne laisse aucun orphelin.
fn lancer_c(
    filtre: &Path,
    env: &[(&'static str, std::ffi::OsString)],
    cas: &reel::CasOr,
    raster: &[u8],
    delai: Duration,
) -> Result<IssueC, String> {
    let mut commande = Command::new("/bin/sh");
    commande
        .arg("-c")
        .arg("exec \"$0\" \"$@\" 3</dev/null")
        .arg(filtre)
        .arg("1")
        .arg(OsStr::from_bytes(&cas.utilisateur))
        .arg(OsStr::from_bytes(&cas.titre))
        .arg(OsStr::from_bytes(&cas.copies))
        .arg(OsStr::from_bytes(&cas.options))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for (k, v) in env {
        commande.env(k, v);
    }
    let mut enfant = commande
        .spawn()
        .map_err(|e| format!("{} ne se lance pas : {e}", filtre.display()))?;
    let (Some(mut entree), Some(mut sortie), Some(mut erreur)) = (
        enfant.stdin.take(),
        enfant.stdout.take(),
        enfant.stderr.take(),
    ) else {
        let _ = enfant.kill();
        let _ = enfant.wait();
        return Err("tubes du filtre introuvables".into());
    };
    let debut = Instant::now();
    std::thread::scope(|s| {
        // Trois fils : le filtre peut s'arrêter avant d'avoir tout lu (refus), ou écrire plus que les tubes ne contiennent.
        let ecrivain = s.spawn(move || {
            // Un tube fermé par le filtre (refus avant la fin de la lecture) n'est pas une faute du banc.
            let _ = entree.write_all(raster);
        });
        let lecteur = s.spawn(move || {
            let mut v = Vec::new();
            let _ = sortie.read_to_end(&mut v);
            v
        });
        let diagnostic = s.spawn(move || {
            let mut v = Vec::new();
            let _ = erreur.read_to_end(&mut v);
            v.truncate(STDERR_GARDE);
            v
        });
        let (statut, delai_depasse) = loop {
            match enfant.try_wait() {
                Ok(Some(st)) => break (Some(st), false),
                Ok(None) if debut.elapsed() > delai => {
                    let _ = enfant.kill();
                    let _ = enfant.wait();
                    break (None, true);
                }
                Ok(None) => std::thread::sleep(Duration::from_millis(2)),
                Err(e) => {
                    let _ = enfant.kill();
                    let _ = enfant.wait();
                    return Err(format!("attente du filtre : {e}"));
                }
            }
        };
        let _ = ecrivain.join();
        let octets = lecteur
            .join()
            .map_err(|_| "lecture du flux du filtre : fil paniqué".to_string())?;
        let erreur = diagnostic.join().unwrap_or_default();
        Ok(IssueC {
            code: statut.and_then(|s| s.code()),
            octets,
            erreur,
            delai_depasse,
        })
    })
}

/// Le travail entier côté Rust : ce que `main` fait avant `traiter` (le travail, ou le refus qui ne laisse aucun octet), puis `traiter`.
fn jouer_rust(ppd: &Ppd, cas: &reel::CasOr, raster: &[u8]) -> IssueRust {
    let mut sans_journal = |_: &[u8]| {};
    let travail = match coeur::creer(&cas.titre, &cas.options, ppd, &mut sans_journal) {
        Ok(t) => t,
        Err(_) => {
            return IssueRust {
                reussi: false,
                octets: Vec::new(),
            };
        }
    };
    let mut sortie: Vec<u8> = Vec::new();
    let bilan = traitement::traiter(SourceMemoire::new(raster), &travail, &mut sortie, &mut ());
    IssueRust {
        reussi: bilan.reussi,
        octets: sortie,
    }
}

/// Ce que le jugement d'un cas rend.
#[derive(Debug)]
struct Verdict {
    /// `None` : le cas est conforme.
    ecart: Option<(usize, Vec<String>)>,
    rust_egal_c: bool,
    /// `Some(vrai)` : le cas a une capture de HP et le Rust lui est égal.
    rust_egal_hp: Option<bool>,
}

/// Compare une issue du Rust (éventuellement altérée par un contrôle positif) à celle du C et, pour un cas gelé, à la capture de HP.
fn juger(c: &IssueC, rust: &IssueRust, cas: &reel::CasOr, hp: Option<&[u8]>) -> Verdict {
    let mut notes = Vec::new();
    let mut decalage = premier_ecart(&c.octets, &rust.octets);
    if decalage.is_some() {
        notes.push("le flux du Rust n'est pas celui du binaire C".to_string());
    }
    if c.reussi() != rust.reussi {
        notes.push(format!(
            "issue différente : C {}, Rust {}",
            if c.reussi() {
                "a réussi"
            } else {
                "a échoué"
            },
            if rust.reussi {
                "a réussi"
            } else {
                "a échoué"
            }
        ));
        decalage = decalage.or(Some(c.octets.len().min(rust.octets.len())));
    }
    if cas.refuse {
        // Un refus voulu : code non nul ET aucun octet, des deux côtés (jamais un flux partiel).
        if c.reussi() || !c.octets.is_empty() {
            notes.push(format!(
                "refus voulu non tenu par le binaire C (réussi : {}, {} octets)",
                c.reussi(),
                c.octets.len()
            ));
            decalage = decalage.or(Some(0));
        }
        if rust.reussi || !rust.octets.is_empty() {
            notes.push(format!(
                "refus voulu non tenu par le Rust (réussi : {}, {} octets)",
                rust.reussi,
                rust.octets.len()
            ));
            decalage = decalage.or(Some(0));
        }
    }
    let mut rust_egal_hp = None;
    if let Some(hp) = hp {
        let egal = rust.octets == hp;
        rust_egal_hp = Some(egal);
        if !egal {
            notes.push(format!(
                "le flux du Rust n'est pas la capture de HP (cas gelé de {})",
                cas.etiquette()
            ));
            decalage = decalage.or_else(|| premier_ecart(hp, &rust.octets));
        }
        if c.octets != hp {
            notes.push("le flux du binaire C n'est pas la capture de HP".to_string());
            decalage = decalage.or_else(|| premier_ecart(hp, &c.octets));
        }
    }
    let rust_egal_c = premier_ecart(&c.octets, &rust.octets).is_none() && c.reussi() == rust.reussi;
    Verdict {
        ecart: decalage.map(|d| (d, notes)),
        rust_egal_c,
        rust_egal_hp,
    }
}

/// Le texte d'un écart, au même format que les autres modules (`mod.rs`), avec en plus les notes du jugement.
#[allow(clippy::too_many_arguments)]
fn rapport(
    indice: u64,
    origine: &str,
    cas: &reel::CasOr,
    raster: usize,
    c: &IssueC,
    rust: &IssueRust,
    decalage: usize,
    notes: &[String],
) -> String {
    let mut t = String::new();
    let _ = writeln!(t, "ÉCART travail : cas {indice} ({origine})");
    let _ = writeln!(
        t,
        "  entrée  : utilisateur {}, titre {}, copies {}, options {}, raster de {raster} octets",
        echapper(&cas.utilisateur),
        echapper(&cas.titre),
        echapper(&cas.copies),
        echapper(&cas.options)
    );
    let _ = writeln!(
        t,
        "  C       : {} ({} octets) [{}]",
        c.code
            .map_or_else(|| "tué par un signal".to_string(), |k| format!("code {k}")),
        c.octets.len(),
        hexa(c.octets.get(..c.octets.len().min(24)).unwrap_or_default())
    );
    let _ = writeln!(
        t,
        "  Rust    : {} ({} octets) [{}]",
        if rust.reussi { "réussi" } else { "échec" },
        rust.octets.len(),
        hexa(
            rust.octets
                .get(..rust.octets.len().min(24))
                .unwrap_or_default()
        )
    );
    if !c.erreur.is_empty() {
        let _ = writeln!(t, "  stderr du C : {}", echapper(&c.erreur));
    }
    for n in notes {
        let _ = writeln!(t, "  constat : {n}");
    }
    let _ = write!(
        t,
        "  premier octet différent : décalage {decalage} (C {}, Rust {}) ; longueurs C {}, Rust {}",
        c.octets
            .get(decalage)
            .map_or_else(|| "fin".to_string(), |o| format!("{o:#04x}")),
        rust.octets
            .get(decalage)
            .map_or_else(|| "fin".to_string(), |o| format!("{o:#04x}")),
        c.octets.len(),
        rust.octets.len()
    );
    t
}

/// Le contexte partagé par tous les cas d'un lancement.
struct Contexte<'a> {
    filtre: PathBuf,
    env: Vec<(&'static str, std::ffi::OsString)>,
    ppd: Ppd,
    graine: u64,
    injections: &'a [Injection],
}

/// Ce qui se compte, famille par famille.
#[derive(Debug, Default)]
struct Compte {
    cas: u64,
    refus_voulus: u64,
    refus_tenus: u64,
    rust_egal_c: u64,
    hp_gelés: u64,
    rust_egal_hp: u64,
    recto_verso: u64,
    octets: u64,
    ecarts: u64,
}

impl Compte {
    fn compter(&mut self, cas: &reel::CasOr, v: &Verdict, c: &IssueC) {
        self.cas = self.cas.saturating_add(1);
        self.octets = self
            .octets
            .saturating_add(u64::try_from(c.octets.len()).unwrap_or(u64::MAX));
        if v.rust_egal_c {
            self.rust_egal_c = self.rust_egal_c.saturating_add(1);
        }
        if let Some(egal) = v.rust_egal_hp {
            self.hp_gelés = self.hp_gelés.saturating_add(1);
            if egal {
                self.rust_egal_hp = self.rust_egal_hp.saturating_add(1);
            }
        }
        if cas.refuse {
            self.refus_voulus = self.refus_voulus.saturating_add(1);
            if v.ecart.is_none() {
                self.refus_tenus = self.refus_tenus.saturating_add(1);
            }
        }
        let rv = String::from_utf8_lossy(&cas.options).contains("sides=two-sided")
            || cas.nom.ends_with("-rv")
            || cas.nom.ends_with("-rvi");
        if rv {
            self.recto_verso = self.recto_verso.saturating_add(1);
        }
        if v.ecart.is_some() {
            self.ecarts = self.ecarts.saturating_add(1);
        }
    }
}

/// Joue UN cas : décompresse le raster, lance le C et le Rust ENSEMBLE, juge. `indice` est le rang du cas dans sa source (jeu d'or ou
/// banc), `origine` le texte du rapport.
#[allow(clippy::too_many_arguments)]
fn jouer_cas(
    ctx: &Contexte,
    source: Source,
    indice: u64,
    origine: &str,
    cas: &reel::CasOr,
    delai: Duration,
    bilan: &mut Bilan,
    compte: &mut Compte,
) -> Result<(), String> {
    let raster = super::triple::decompresser(&cas.ras)?;
    jouer_raster(
        ctx, source, indice, origine, cas, &raster, delai, bilan, compte,
    )
}

/// Joue UN cas dont le raster est déjà en mémoire (les travaux du jeu d'or et du banc le lisent d'un `.ras.gz`, les travaux sans page
/// le fabriquent). Le reste de `jouer_cas` : lance le C et le Rust ENSEMBLE, juge.
#[allow(clippy::too_many_arguments)]
fn jouer_raster(
    ctx: &Contexte,
    source: Source,
    indice: u64,
    origine: &str,
    cas: &reel::CasOr,
    raster: &[u8],
    delai: Duration,
    bilan: &mut Bilan,
    compte: &mut Compte,
) -> Result<(), String> {
    let hp = if cas.hp.as_os_str().is_empty() || cas.refuse {
        None
    } else {
        Some(std::fs::read(&cas.hp).map_err(|e| format!("{} illisible : {e}", cas.hp.display()))?)
    };
    let (c, mut rust) = std::thread::scope(|s| {
        // 64 Mio de pile : l'encodeur travaille sur des pages de plusieurs dizaines de Mo.
        let rust = std::thread::Builder::new()
            .stack_size(64 << 20)
            .spawn_scoped(s, || jouer_rust(&ctx.ppd, cas, raster))
            .map_err(|e| format!("fil du Rust : {e}"))?;
        let c = lancer_c(&ctx.filtre, &ctx.env, cas, raster, delai);
        let rust = rust
            .join()
            .map_err(|_| format!("{origine} : le Rust a PANIQUÉ"))?;
        Ok::<_, String>((c?, rust))
    })?;
    if c.delai_depasse {
        return Err(format!(
            "{origine} : le filtre C n'a pas rendu la main en {} s",
            delai.as_secs()
        ));
    }
    if c.code.is_none() {
        return Err(format!(
            "{origine} : le filtre C est mort sur un signal (stderr : {})",
            echapper(&c.erreur)
        ));
    }
    for i in ctx.injections {
        if i.source == source && i.cas == indice {
            i.defaut.appliquer(&mut rust.octets);
        }
    }
    let v = juger(&c, &rust, cas, hp.as_deref());
    compte.compter(cas, &v, &c);
    match source {
        Source::Reel => bilan.cas_reel = bilan.cas_reel.saturating_add(1),
        Source::Tirage => bilan.cas_tirage = bilan.cas_tirage.saturating_add(1),
    }
    if let Some((decalage, notes)) = v.ecart {
        match source {
            Source::Reel => bilan.ecarts_reel = bilan.ecarts_reel.saturating_add(1),
            Source::Tirage => bilan.ecarts_tirage = bilan.ecarts_tirage.saturating_add(1),
        }
        if bilan.premiers.len() < super::ECARTS_DECRITS {
            bilan.premiers.push(Ecart {
                source,
                cas: indice,
                c: c.octets.clone(),
                decalage,
                rapport: rapport(
                    indice,
                    origine,
                    cas,
                    raster.len(),
                    &c,
                    &rust,
                    decalage,
                    &notes,
                ),
            });
        }
    }
    Ok(())
}

/// Un dossier temporaire du banc, effacé à la sortie quoi qu'il arrive. Le compteur évite que deux dossiers du même processus (des tests
/// en parallèle) se marchent dessus.
struct DossierTemporaire(PathBuf);

static DOSSIERS: AtomicU64 = AtomicU64::new(0);

impl DossierTemporaire {
    fn creer() -> Result<Self, String> {
        let rang = DOSSIERS.fetch_add(1, Ordering::Relaxed);
        let d = std::env::temp_dir().join(format!("m12w-travail-{}-{rang}", std::process::id()));
        std::fs::create_dir_all(&d).map_err(|e| format!("{} : {e}", d.display()))?;
        Ok(Self(d))
    }

    /// Vide le dossier (sans le supprimer) entre deux morceaux.
    fn vider(&self) -> Result<(), String> {
        for e in std::fs::read_dir(&self.0)
            .map_err(|e| format!("{} : {e}", self.0.display()))?
            .filter_map(Result::ok)
        {
            std::fs::remove_file(e.path()).map_err(|x| format!("{} : {x}", e.path().display()))?;
        }
        Ok(())
    }
}

impl Drop for DossierTemporaire {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Fabrique `n` travaux du banc, à partir de l'indice `premier`, dans `dossier`.
fn fabriquer_banc(
    racine: &Path,
    dossier: &Path,
    premier: u64,
    n: u64,
    graine: u64,
    impairs: bool,
) -> Result<(), String> {
    let python = std::env::var_os("PYTHON").unwrap_or_else(|| "python3".into());
    let mut commande = Command::new(&python);
    commande
        .arg(racine.join("tests/diff/banc-travaux.py"))
        .arg("--sortie")
        .arg(dossier)
        .args(["--n", &n.to_string()])
        .args(["--graine", &graine.to_string()])
        .args(["--premier", &premier.to_string()])
        .current_dir(racine)
        .stdout(Stdio::null());
    if impairs {
        commande.arg("--impairs");
    }
    let statut = commande
        .status()
        .map_err(|e| format!("{} ne se lance pas : {e}", python.to_string_lossy()))?;
    match statut.code() {
        Some(0) => Ok(()),
        Some(78) => Err(
            "banc-travaux.py : environnement incomplet (build/genras absent) ; le construire : make diff-aides"
                .into(),
        ),
        autre => Err(format!(
            "banc-travaux.py a échoué (code {autre:?}) pour {n} travaux à partir de {premier}"
        )),
    }
}

/// Joue un lot de travaux du banc (`n` au plus, dans la limite de temps). Rend combien ont été joués.
#[allow(clippy::too_many_arguments)]
fn jouer_banc(
    racine: &Path,
    ctx: &Contexte,
    n: u64,
    impairs: bool,
    fin: Option<Instant>,
    bilan: &mut Bilan,
    compte: &mut Compte,
) -> Result<u64, String> {
    let tmp = DossierTemporaire::creer()?;
    let vide = BTreeSet::new();
    let mut fait = 0_u64;
    while fait < n && fin.is_none_or(|f| Instant::now() < f) {
        let k = MORCEAU.min(n.saturating_sub(fait));
        tmp.vider()?;
        fabriquer_banc(racine, &tmp.0, fait, k, ctx.graine, impairs)?;
        let famille = if impairs { "banc-impairs" } else { "banc" };
        let cas = reel::cas_du_dossier(&tmp.0, famille, &vide, &|_| PathBuf::new())?;
        for c in cas {
            if fin.is_some_and(|f| Instant::now() >= f) {
                break;
            }
            // Le rang du cas dans cette source : combien de cas du banc ont déjà été joués.
            let indice = bilan.cas_tirage;
            let origine = format!(
                "{} {}, graine {}, rejouer : tests/diff/banc-travaux.py --graine {} --premier {} --n 1{}",
                if impairs { "banc impair" } else { "banc" },
                c.nom,
                ctx.graine,
                ctx.graine,
                indice_du_nom(&c.nom).unwrap_or(0),
                if impairs { " --impairs" } else { "" }
            );
            jouer_cas(
                ctx,
                Source::Tirage,
                indice,
                &origine,
                &c,
                DELAI_BANC,
                bilan,
                compte,
            )?;
            fait = fait.saturating_add(1);
        }
        // Les travaux du morceau sont effacés avant le suivant : à 1,6 Mo le travail, 500 d'un coup seraient 800 Mo.
        tmp.vider()?;
        if fin.is_some_and(|f| Instant::now() >= f) {
            break;
        }
    }
    Ok(fait)
}

/// Les travaux SANS PAGE : un flux raster vide, ou réduit à sa signature (dans les deux boutismes). Le C refuse (« le flux raster ne
/// contient aucune page », code non nul) et n'écrit AUCUN octet ; le Rust doit faire de même. C'est le seul témoin de bout en bout de
/// « un travail sans page n'écrit pas un octet » (ni le jeu d'or ni le banc n'en contiennent un).
const SANS_PAGE: [(&str, &[u8]); 3] = [
    ("raster-vide", b""),
    ("signature-seule", b"RaS2"),
    ("signature-seule-inversee", b"2SaR"),
];

/// Joue les travaux sans page ([`SANS_PAGE`]) contre le binaire C : refus des deux côtés, aucun octet.
fn jouer_sans_page(ctx: &Contexte, bilan: &mut Bilan, compte: &mut Compte) -> Result<(), String> {
    for (nom, raster) in SANS_PAGE {
        let cas = reel::CasOr {
            famille: "limites".into(),
            nom: nom.into(),
            options: Vec::new(),
            copies: b"1".to_vec(),
            utilisateur: b"sam".to_vec(),
            titre: b"essai".to_vec(),
            ras: PathBuf::new(),
            hp: PathBuf::new(),
            refuse: true,
        };
        let indice = bilan.cas_tirage;
        jouer_raster(
            ctx,
            Source::Tirage,
            indice,
            &format!("travail sans page : {nom}"),
            &cas,
            raster,
            DELAI_BANC,
            bilan,
            compte,
        )?;
    }
    Ok(())
}

/// L'indice du tirage porté par le nom d'un travail du banc : `banc-<graine>-<indice>[-rv]` ou `banc-<graine>-<indice>-rvi`.
fn indice_du_nom(nom: &str) -> Option<u64> {
    nom.split('-').nth(2)?.parse().ok()
}

/// Qui jouer parmi les cas du jeu d'or : le rang du cas et le cas.
type Selection<'a> = &'a dyn Fn(usize, &reel::CasOr) -> bool;

/// Le jeu d'or ENTIER, refus compris, comme `run-golden.sh` le joue.
fn jouer_or(
    racine: &Path,
    ctx: &Contexte,
    selection: Option<Selection>,
    bilan: &mut Bilan,
    compte: &mut Compte,
) -> Result<(), String> {
    let mut indice = 0_u64;
    for (rang, c) in reel::cas_or(racine)?.into_iter().enumerate() {
        if selection.is_some_and(|f| !f(rang, &c)) {
            continue;
        }
        let origine = format!("jeu d'or : {}", c.etiquette());
        jouer_cas(
            ctx,
            Source::Reel,
            indice,
            &origine,
            &c,
            DELAI_OR,
            bilan,
            compte,
        )?;
        indice = indice.saturating_add(1);
    }
    Ok(())
}

fn ligne_compte(titre: &str, c: &Compte, duree: f64) -> String {
    let mut t = format!(
        "differentiel travail {titre} : {} cas, {} Mo de flux : Rust = binaire C sur {}",
        c.cas,
        c.octets / 1_000_000,
        c.rust_egal_c
    );
    if c.hp_gelés > 0 {
        let _ = write!(
            t,
            ", Rust = capture de HP sur {}/{} cas gelés",
            c.rust_egal_hp, c.hp_gelés
        );
    }
    if c.refus_voulus > 0 {
        let _ = write!(
            t,
            ", refus voulus tenus (code non nul, aucun octet, des deux côtés) {}/{}",
            c.refus_tenus, c.refus_voulus
        );
    }
    if c.recto_verso > 0 {
        let _ = write!(t, ", dont {} recto-verso manuel", c.recto_verso);
    }
    let _ = write!(t, " : {} écart(s) en {duree:.1} s", c.ecarts);
    t
}

/// Le contrôle positif : un octet du Rust est altéré sur des cas précis (jeu d'or, refus compris, et banc) et le banc DOIT rougir, sur ces
/// cas et pas ailleurs, au bon décalage, avec le bon message.
fn controler(racine: &Path, ctx_base: ContexteBase, p: &Parametres) -> Result<bool, String> {
    let debut = Instant::now();
    let tous = reel::cas_or(racine)?;
    // Les cas touchés : trois cas gelés (un par défaut), le premier refus voulu, au rang de chacun dans le sous-ensemble joué.
    let non_refuses: Vec<usize> = tous
        .iter()
        .enumerate()
        .filter(|(_, c)| !c.refuse)
        .map(|(i, _)| i)
        .take(10)
        .collect();
    let refus = tous
        .iter()
        .position(|c| c.refuse)
        .ok_or("aucun refus voulu dans le jeu d'or : le contrôle positif n'a rien à altérer")?;
    let mut jouer: Vec<usize> = non_refuses.clone();
    jouer.push(refus);
    jouer.sort_unstable();
    let rang = |i: usize| -> Result<u64, String> {
        jouer
            .iter()
            .position(|&j| j == i)
            .and_then(|r| u64::try_from(r).ok())
            .ok_or_else(|| "cas du contrôle introuvable".to_string())
    };
    let pris = |k: usize| -> Result<usize, String> {
        non_refuses
            .get(k)
            .copied()
            .ok_or_else(|| "pas assez de cas gelés".to_string())
    };
    let mut injections = vec![
        Injection {
            source: Source::Reel,
            cas: rang(pris(2)?)?,
            defaut: Defaut::Octet,
        },
        Injection {
            source: Source::Reel,
            cas: rang(pris(5)?)?,
            defaut: Defaut::Retrait,
        },
        Injection {
            source: Source::Reel,
            cas: rang(pris(8)?)?,
            defaut: Defaut::Ajout,
        },
        // Un refus qui se mettrait à écrire un octet : le seul défaut que « Rust = C » ne verrait pas si le C écrivait aussi.
        Injection {
            source: Source::Reel,
            cas: rang(refus)?,
            defaut: Defaut::Ajout,
        },
    ];
    // Et le banc : trois travaux, un octet retourné sur celui du milieu.
    injections.push(Injection {
        source: Source::Tirage,
        cas: 1,
        defaut: Defaut::Octet,
    });
    let ctx = ctx_base.contexte(p.graine, &injections)?;
    let garde: BTreeSet<usize> = jouer.iter().copied().collect();
    let mut bilan = Bilan::default();
    let mut compte = Compte::default();
    jouer_or(
        racine,
        &ctx,
        Some(&|rang, _| garde.contains(&rang)),
        &mut bilan,
        &mut compte,
    )?;
    jouer_banc(racine, &ctx, 3, false, None, &mut bilan, &mut compte)?;
    let duree = debut.elapsed().as_secs_f64();
    for e in &bilan.premiers {
        for ligne in e.rapport.lines() {
            println!("  | {ligne}");
        }
    }
    let manques = super::verifier_controle("travail", &injections, &bilan);
    if manques.is_empty() {
        println!(
            "differentiel travail --controle : rouge comme attendu ({} altération(s) injectée(s) sur {} cas du jeu d'or, refus compris, et {} du banc, {} écart(s) vu(s), chacun au bon cas, au bon décalage, avec le bon message) en {duree:.1} s",
            injections.len(),
            bilan.cas_reel,
            bilan.cas_tirage,
            bilan.ecarts()
        );
        Ok(true)
    } else {
        for x in &manques {
            eprintln!("CONTRÔLE POSITIF ÉCHOUÉ : {x}");
        }
        Ok(false)
    }
}

/// Ce qu'il faut pour bâtir un [`Contexte`] : le filtre natif et le PPD, localisés une seule fois.
struct ContexteBase {
    filtre: PathBuf,
    ppd_chemin: PathBuf,
}

impl ContexteBase {
    fn localiser(racine: &Path) -> Result<Self, String> {
        let filtre = localiser_filtre(racine)?;
        let ppd_chemin = reel::chemin_ppd_hp();
        if !ppd_chemin.is_file() {
            return Err(format!(
                "PPD de la file HP introuvable ({}) ; PPD_M12W=<chemin> pour le fournir (comme run-golden.sh)",
                ppd_chemin.display()
            ));
        }
        Ok(Self { filtre, ppd_chemin })
    }

    fn contexte<'a>(
        &self,
        graine: u64,
        injections: &'a [Injection],
    ) -> Result<Contexte<'a>, String> {
        let texte = std::fs::read(&self.ppd_chemin)
            .map_err(|e| format!("{} illisible : {e}", self.ppd_chemin.display()))?;
        let ppd = ppd::analyser(&texte)
            .map_err(|e| format!("{} : {}", self.ppd_chemin.display(), e.message()))?;
        Ok(Contexte {
            filtre: self.filtre.clone(),
            env: environnement(&self.ppd_chemin),
            ppd,
            graine,
            injections,
        })
    }
}

/// `cargo xtask differentiel travail` : rend `true` si tout est conforme (ou si le contrôle positif a bien rougi).
pub fn lancer(racine: &Path, p: &Parametres) -> Result<bool, String> {
    let base = ContexteBase::localiser(racine)?;
    if p.controle {
        return controler(racine, base, p);
    }
    let ctx = base.contexte(p.graine, &[])?;
    let mut bon = true;

    let debut = Instant::now();
    let (mut bilan, mut compte) = (Bilan::default(), Compte::default());
    jouer_or(racine, &ctx, None, &mut bilan, &mut compte)?;
    println!(
        "{}",
        ligne_compte("jeu d'or", &compte, debut.elapsed().as_secs_f64())
    );
    bon &= decrire_ecarts(&bilan);

    // La limite de temps s'applique au banc seul : le jeu d'or est joué en entier, toujours.
    let debut_banc = Instant::now();
    let fin = p
        .duree_max
        .and_then(|s| debut_banc.checked_add(Duration::from_secs(s)));
    let (mut bilan_banc, mut compte_banc) = (Bilan::default(), Compte::default());
    let joues = jouer_banc(
        racine,
        &ctx,
        p.travaux,
        false,
        fin,
        &mut bilan_banc,
        &mut compte_banc,
    )?;
    let duree_banc = debut_banc.elapsed().as_secs_f64();
    let borne = if joues < p.travaux {
        format!(
            " (arrêt à la limite de {} s : {joues} travaux joués sur {} demandés)",
            p.duree_max.unwrap_or(0),
            p.travaux
        )
    } else {
        String::new()
    };
    println!(
        "{}{borne}",
        ligne_compte(
            &format!(
                "banc (graine {}, indices 0 à {})",
                p.graine,
                joues.saturating_sub(1)
            ),
            &compte_banc,
            duree_banc
        )
    );
    bon &= decrire_ecarts(&bilan_banc);

    let debut_impairs = Instant::now();
    let (mut bilan_i, mut compte_i) = (Bilan::default(), Compte::default());
    jouer_banc(
        racine,
        &ctx,
        IMPAIRS,
        true,
        None,
        &mut bilan_i,
        &mut compte_i,
    )?;
    println!(
        "{} ; HP plante sur un nombre impair de pages : flux non gelé, comparés au C seul",
        ligne_compte(
            &format!("recto-verso impairs (graine {})", p.graine),
            &compte_i,
            debut_impairs.elapsed().as_secs_f64()
        )
    );
    bon &= decrire_ecarts(&bilan_i);

    let debut_vides = Instant::now();
    let (mut bilan_v, mut compte_v) = (Bilan::default(), Compte::default());
    jouer_sans_page(&ctx, &mut bilan_v, &mut compte_v)?;
    println!(
        "{}",
        ligne_compte(
            "travaux sans page (raster vide, signature seule)",
            &compte_v,
            debut_vides.elapsed().as_secs_f64()
        )
    );
    bon &= decrire_ecarts(&bilan_v);
    Ok(bon)
}

/// Montre les écarts décrits d'un bilan ; rend `true` s'il n'y en a aucun.
fn decrire_ecarts(bilan: &Bilan) -> bool {
    if bilan.ecarts() == 0 {
        return true;
    }
    for e in &bilan.premiers {
        eprintln!("{}", e.rapport);
    }
    let decrits = u64::try_from(bilan.premiers.len()).unwrap_or(0);
    if bilan.ecarts() > decrits {
        eprintln!(
            "  … {} autre(s) écart(s) non décrit(s)",
            bilan.ecarts().saturating_sub(decrits)
        );
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cas(refuse: bool) -> reel::CasOr {
        reel::CasOr {
            famille: "f".into(),
            nom: "x".into(),
            options: b"o".to_vec(),
            copies: b"1".to_vec(),
            utilisateur: b"u".to_vec(),
            titre: b"t".to_vec(),
            ras: PathBuf::new(),
            hp: PathBuf::new(),
            refuse,
        }
    }

    fn c(code: Option<i32>, octets: &[u8]) -> IssueC {
        IssueC {
            code,
            octets: octets.to_vec(),
            erreur: Vec::new(),
            delai_depasse: false,
        }
    }

    fn r(reussi: bool, octets: &[u8]) -> IssueRust {
        IssueRust {
            reussi,
            octets: octets.to_vec(),
        }
    }

    #[test]
    fn les_travaux_sans_page_n_ont_que_une_signature_ou_rien() {
        let mut noms: Vec<&str> = SANS_PAGE.iter().map(|(n, _)| *n).collect();
        noms.sort_unstable();
        noms.dedup();
        assert_eq!(noms.len(), SANS_PAGE.len(), "un nom par cas");
        for (nom, raster) in SANS_PAGE {
            assert!(
                raster.is_empty() || raster == b"RaS2" || raster == b"2SaR",
                "{nom} : ni vide ni signature seule, ce serait un autre cas que « sans page »"
            );
        }
    }

    #[test]
    fn deux_issues_identiques_sont_conformes() {
        let v = juger(&c(Some(0), b"abc"), &r(true, b"abc"), &cas(false), None);
        assert!(v.ecart.is_none());
        assert!(v.rust_egal_c);
    }

    #[test]
    fn un_octet_different_donne_son_decalage() {
        let v = juger(&c(Some(0), b"abc"), &r(true, b"abd"), &cas(false), None);
        assert_eq!(v.ecart.map(|e| e.0), Some(2));
    }

    #[test]
    fn une_issue_differente_est_un_ecart_meme_a_flux_egal() {
        let v = juger(&c(Some(0), b"abc"), &r(false, b"abc"), &cas(false), None);
        let (decalage, notes) = v.ecart.unwrap_or_default();
        assert_eq!(decalage, 3);
        assert!(
            notes.iter().any(|n| n.contains("issue différente")),
            "{notes:?}"
        );
    }

    #[test]
    fn un_refus_voulu_exige_un_echec_et_aucun_octet_des_deux_cotes() {
        let ok = juger(&c(Some(1), b""), &r(false, b""), &cas(true), None);
        assert!(ok.ecart.is_none());
        // Le Rust qui écrit un octet avant de refuser.
        let v = juger(&c(Some(1), b""), &r(false, b"x"), &cas(true), None);
        assert!(v.ecart.is_some());
        // Le C qui réussirait : le jeu d'or ne dit plus la vérité.
        let v = juger(&c(Some(0), b""), &r(false, b""), &cas(true), None);
        assert!(v.ecart.is_some());
    }

    #[test]
    fn la_capture_de_hp_est_un_troisieme_temoin() {
        let v = juger(
            &c(Some(0), b"abc"),
            &r(true, b"abc"),
            &cas(false),
            Some(b"abc"),
        );
        assert!(v.ecart.is_none());
        assert_eq!(v.rust_egal_hp, Some(true));
        let v = juger(
            &c(Some(0), b"abc"),
            &r(true, b"abc"),
            &cas(false),
            Some(b"abX"),
        );
        assert_eq!(v.rust_egal_hp, Some(false));
        assert_eq!(v.ecart.map(|e| e.0), Some(2));
    }

    #[test]
    fn le_rapport_porte_ce_que_le_controle_exige() {
        let t = rapport(
            7,
            "jeu d'or : f/x",
            &cas(false),
            10,
            &c(Some(0), b"abc"),
            &r(true, b"abd"),
            2,
            &[],
        );
        for morceau in [
            "ÉCART travail",
            "cas 7",
            "décalage 2",
            "C       :",
            "Rust    :",
            "entrée  :",
        ] {
            assert!(t.contains(morceau), "manque {morceau:?} dans\n{t}");
        }
    }

    #[test]
    fn l_indice_se_lit_dans_le_nom_du_travail() {
        assert_eq!(indice_du_nom("banc-1-0481-rv"), Some(481));
        assert_eq!(indice_du_nom("banc-1-0007"), Some(7));
        assert_eq!(indice_du_nom("banc"), None);
    }

    #[test]
    fn le_filtre_est_lance_avec_trois_vers_dev_null_et_sans_orphelin() -> Result<(), String> {
        // Un « filtre » de substitution : un script qui écrit ce qu'il voit, y compris le descripteur 3 (lisible, vide).
        let dossier = DossierTemporaire::creer()?;
        let script = dossier.0.join("filtre.sh");
        std::fs::write(
            &script,
            "#!/bin/sh\nread -r ligne\nprintf '%s|%s|%s|%s|%s|%s' \"$1\" \"$2\" \"$3\" \"$4\" \"$5\" \"$ligne\"\n\
             if read -r x <&3; then printf 'FD3-NON-VIDE'; fi\nexit 3\n",
        )
        .map_err(|e| e.to_string())?;
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755))
            .map_err(|e| e.to_string())?;
        let issue = lancer_c(
            &script,
            &[],
            &cas(false),
            b"bonjour\n",
            Duration::from_secs(20),
        )?;
        assert_eq!(issue.code, Some(3));
        assert_eq!(String::from_utf8_lossy(&issue.octets), "1|u|t|1|o|bonjour");
        Ok(())
    }

    #[test]
    fn un_filtre_qui_ne_rend_pas_la_main_est_tue_au_delai() -> Result<(), String> {
        let dossier = DossierTemporaire::creer()?;
        let script = dossier.0.join("pend.sh");
        std::fs::write(&script, "#!/bin/sh\nexec sleep 30\n").map_err(|e| e.to_string())?;
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755))
            .map_err(|e| e.to_string())?;
        let debut = Instant::now();
        let issue = lancer_c(&script, &[], &cas(false), b"", Duration::from_millis(300))?;
        assert!(issue.delai_depasse);
        assert!(
            debut.elapsed() < Duration::from_secs(10),
            "le délai n'est pas tenu"
        );
        Ok(())
    }
}
