//! Différentiel `hostiles` (P3.6a, D27) : des TRAVAUX ENTIERS HOSTILES joués sur les DEUX binaires, le C (`build/rastertom12w`, l'oracle) et le
//! Rust (`rust/target/release/rastertom12w`, le livrable), lancés comme `cupsd` les lance (mêmes arguments, même environnement, flux raster
//! sur stdin, `3</dev/null`).
//!
//! D'OÙ VIENNENT LES TRAVAUX. Aucune nouvelle chaîne de tirage (D15) : les aides C `diff_raster` et `diff_job` écrivent, en mode `paires`,
//! l'enregistrement d'entrée de chaque cas. Le cas `k` d'un travail hostile prend :
//! - le FLUX de l'enregistrement `k` de `diff_raster` (les bases de `rasgen.h` : brut, RLE, PWG, puis les balayages de coupures à tous
//!   les octets, puis le tirage muté : en-têtes tronqués, surdimensionnés, incohérents, RLE malformé, ordres de pixels illisibles) ;
//! - le TITRE et les OPTIONS de l'enregistrement `k` de `diff_job` (vocabulaire d'options muté, valeurs de `pjlDensity` mal citées,
//!   `EconoMode` et `sides` sous toutes leurs formes, options qui dépassent le plafond des réglages PJL) ;
//! - le PPD de HP de la file du Mac (`PPD_M12W`, comme le jeu d'or) : celui du travail est un fichier, pas un paramètre du cas.
//!
//! Même graine, même numéro : mêmes octets. Un travail se rejoue seul : `diff_raster paires 1 <graine> <k>` et `diff_job paires 1 <graine> <k>`.
//!
//! CE QUI SE COMPARE, par travail : les octets de stdout, les LIGNES de stderr dans l'ordre (octet pour octet, donc ligne pour ligne ; le
//! premier écart est montré par numéro de ligne) et le code de sortie. Plus fin que `travail`, qui compare le flux et le succès ; c'est le
//! test de la couche que cupsd lit vraiment (`ERROR:`, `WARNING:`, `STATE:`, `ATTR:`).
//!
//! D27. Un travail est COMPARÉ quand les deux binaires ont rendu la main avec un code et que les trois canaux ont été confrontés.
//! `demandés = comparés + refus voulus` ; ici aucun refus voulu (un travail que les deux binaires refusent EST comparé : son stderr et son
//! code se confrontent). Une panique du Rust (la ligne `erreur interne du filtre` de la garde D24, ou une mort sur un signal) est comptée
//! à part, ne fait pas un cas comparé et doit rester ZÉRO ; un incident (le C mort sur un signal, un délai dépassé de l'un ou de l'autre)
//! aussi.
//!
//! CONTRÔLE POSITIF (`--controle`) : trois altérations du Rust (un octet de plus sur stdout, un octet de plus sur stderr, le code de
//! sortie décalé) et le banc doit rougir exactement trois fois, aux bons cas, en nommant le bon canal.
//!
//! REPRODUCTIBILITÉ (`--reproductibilite`) : les `min(cas, 2000)` premiers travaux sont joués DEUX fois ; l'empreinte de chaque travail
//! (entrée, sortie et stderr des deux binaires) doit être la même aux deux passes.
//!
//! VOLUME. Deux processus par travail (~8 ms chacun, plus le shell de `exec`) : le débit est de l'ordre de dizaines de travaux par seconde,
//! pas de milliers comme les aides en mode lot ; le nombre de travaux de la campagne est celui du rapport, jamais celui qu'on aurait voulu.

use super::travail::{environnement, localiser_filtre};
use super::{Parametres, campagne, echapper, enreg, hexa, job, premier_ecart, raster, reel};
use std::ffi::{OsStr, OsString};
use std::io::{BufReader, Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, SyncSender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

/// Délai maximal d'un binaire sur un travail (le garde-fou du banc de `travail`).
const DELAI: Duration = Duration::from_secs(60);
/// Octets de stdout gardés pour comparer ; au-delà ils sont comptés et empreints (jamais perdus de la comparaison).
const PLAFOND_STDOUT: usize = 32 << 20;
const PLAFOND_STDERR: usize = 4 << 20;
/// Longueur maximale d'un argument passé au filtre (la limite d'`execve` est ~1 Mio pour tout argv et environnement).
const ARGUMENT_MAX: usize = 128 << 10;
/// Travaux joués ensemble (deux binaires chacun) : la règle de charge du Mac est de deux lancements lourds au plus.
const OUVRIERS: usize = 2;
/// Travaux lus d'avance : borne la mémoire du producteur (un flux de base pèse jusqu'à quelques centaines de Kio).
const FILE_ATTENTE: usize = 8;
/// Travaux joués deux fois par `--reproductibilite`.
const REPRO_MAX: u64 = 2_000;
/// Travaux décrits en entier avant de ne plus que les compter.
const DECRITS: usize = 20;
const PAS_AVANCEMENT: u64 = 10_000;
const MIO: u64 = 1 << 20;
const FNV_DEBUT: u64 = 0xcbf2_9ce4_8422_2325;
const FNV_PREMIER: u64 = 0x0000_0100_0000_01b3;
/// La ligne que la garde D24 écrit quand le Rust attrape une panique (`rastertom12w/src/garde.rs`). Le C ne l'écrit jamais.
const MARQUE_PANIQUE: &[u8] = b"erreur interne du filtre";

// ---------------------------------------------------------------------------------------------------------------------
// Capturer un canal, lancer un binaire
// ---------------------------------------------------------------------------------------------------------------------

/// Un canal capturé : les premiers octets (jusqu'au plafond), puis le nombre et l'empreinte de ce qui dépasse.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Capture {
    octets: Vec<u8>,
    au_dela: u64,
    empreinte_au_dela: u64,
}

impl Default for Capture {
    fn default() -> Self {
        Self {
            octets: Vec::new(),
            au_dela: 0,
            empreinte_au_dela: FNV_DEBUT,
        }
    }
}

fn fnv(octets: &[u8], depart: u64) -> u64 {
    octets
        .iter()
        .fold(depart, |h, &o| (h ^ u64::from(o)).wrapping_mul(FNV_PREMIER))
}

impl Capture {
    fn ajouter(&mut self, morceau: &[u8], plafond: usize) {
        let place = plafond.saturating_sub(self.octets.len());
        let (garde, reste) = morceau.split_at_checked(place).unwrap_or((morceau, &[]));
        self.octets.extend_from_slice(garde);
        self.empreinte_au_dela = fnv(reste, self.empreinte_au_dela);
        self.au_dela = self
            .au_dela
            .saturating_add(u64::try_from(reste.len()).unwrap_or(u64::MAX));
    }

    fn longueur(&self) -> u64 {
        u64::try_from(self.octets.len())
            .unwrap_or(u64::MAX)
            .saturating_add(self.au_dela)
    }

    fn empreinte(&self) -> u64 {
        fnv(&self.octets, self.empreinte_au_dela)
    }
}

fn capter<R: Read>(mut source: R, plafond: usize) -> Capture {
    let mut c = Capture::default();
    let mut tampon = vec![0_u8; 64 << 10];
    loop {
        match source.read(&mut tampon) {
            Ok(0) => break,
            Ok(n) => c.ajouter(tampon.get(..n).unwrap_or_default(), plafond),
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(_) => break,
        }
    }
    c
}

/// Ce qu'un binaire a rendu sur un travail.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Issue {
    /// `None` : tué par un signal (ou par nous, au délai).
    code: Option<i32>,
    signal: Option<i32>,
    stdout: Capture,
    stderr: Capture,
    delai_depasse: bool,
}

impl Issue {
    fn empreinte(&self) -> u64 {
        let mut h = fnv(&self.code.unwrap_or(i32::MIN).to_le_bytes(), FNV_DEBUT);
        h = fnv(&self.stdout.empreinte().to_le_bytes(), h);
        fnv(&self.stderr.empreinte().to_le_bytes(), h)
    }
}

/// Lance `filtre` comme `run-golden.sh` : `3</dev/null` posé par un `exec` du shell (le processus lancé EST le filtre : le tuer ne laisse
/// aucun orphelin), `args` après le programme, `entree` sur stdin. Un délai dépassé tue le filtre et le dit ; stdout et stderr sont lus
/// EN ENTIER (contrairement à `travail`, qui n'en garde que 600 octets : ici le texte des lignes est ce qu'on compare).
fn lancer_filtre(
    filtre: &Path,
    env: &[(&'static str, OsString)],
    args: &[&OsStr],
    entree: &[u8],
    delai: Duration,
) -> Result<Issue, String> {
    let mut commande = Command::new("/bin/sh");
    commande
        .arg("-c")
        .arg("exec \"$0\" \"$@\" 3</dev/null")
        .arg(filtre)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for (k, v) in env {
        commande.env(k, v);
    }
    let mut enfant = commande
        .spawn()
        .map_err(|e| format!("{} ne se lance pas : {e}", filtre.display()))?;
    let (Some(mut entree_filtre), Some(sortie), Some(erreur)) = (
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
            let _ = entree_filtre.write_all(entree);
        });
        let (fin_tx, fin_rx) = mpsc::channel::<()>();
        let lecteur_sortie = s.spawn(move || {
            let c = capter(sortie, PLAFOND_STDOUT);
            let _ = fin_tx.send(());
            c
        });
        let lecteur_erreur = s.spawn(move || capter(erreur, PLAFOND_STDERR));
        // Attendre la fin de stdout plutôt que sonder : un `sleep` de 2 ms dure 20 à 150 ms sur un Mac chargé (mesuré), ce qui ferait
        // de l'attente l'essentiel du coût d'un travail de 8 ms.
        let mut delai_depasse =
            matches!(fin_rx.recv_timeout(delai), Err(RecvTimeoutError::Timeout));
        let statut = if delai_depasse {
            let _ = enfant.kill();
            enfant.wait().ok()
        } else {
            let mut pause = Duration::from_micros(100);
            loop {
                match enfant.try_wait() {
                    Ok(Some(st)) => break Some(st),
                    Ok(None) if debut.elapsed() > delai => {
                        let _ = enfant.kill();
                        delai_depasse = true;
                        break enfant.wait().ok();
                    }
                    Ok(None) => {
                        std::thread::sleep(pause);
                        pause = pause.saturating_mul(2).min(Duration::from_millis(2));
                    }
                    Err(e) => {
                        let _ = enfant.kill();
                        let _ = enfant.wait();
                        return Err(format!("attente du filtre : {e}"));
                    }
                }
            }
        };
        let _ = ecrivain.join();
        let stdout = lecteur_sortie
            .join()
            .map_err(|_| "lecture de stdout du filtre : fil paniqué".to_string())?;
        let stderr = lecteur_erreur
            .join()
            .map_err(|_| "lecture de stderr du filtre : fil paniqué".to_string())?;
        Ok(Issue {
            code: statut.and_then(|s| s.code()),
            signal: statut.and_then(|s| s.signal()),
            stdout,
            stderr,
            delai_depasse,
        })
    })
}

// ---------------------------------------------------------------------------------------------------------------------
// Le travail, le jugement
// ---------------------------------------------------------------------------------------------------------------------

/// Un travail hostile : flux raster, titre, options (les deux derniers sont des octets quelconques jusqu'au premier NUL, comme argv).
struct Travail {
    rang: u64,
    flux: Vec<u8>,
    titre: Vec<u8>,
    options: Vec<u8>,
}

/// Un argument de ligne de commande : les octets jusqu'au premier NUL (argv n'en porte pas), bornés (E2BIG n'est pas un résultat).
fn argument(octets: &[u8]) -> OsString {
    let jusqu_au_nul = octets.split(|&o| o == 0).next().unwrap_or_default();
    let borne = jusqu_au_nul.get(..ARGUMENT_MAX).unwrap_or(jusqu_au_nul);
    OsStr::from_bytes(borne).to_owned()
}

/// Une altération volontaire du Rust, pour le contrôle positif : un défaut par canal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Alteration {
    Sortie,
    Diagnostic,
    Code,
}

impl Alteration {
    fn appliquer(self, rust: &mut Issue) {
        match self {
            Self::Sortie => rust.stdout.octets.push(0x5A),
            Self::Diagnostic => rust.stderr.octets.push(b'X'),
            Self::Code => rust.code = Some(rust.code.map_or(1, |c| c.wrapping_add(1))),
        }
    }

    /// Le mot que le constat doit contenir.
    const fn canal(self) -> &'static str {
        match self {
            Self::Sortie => "stdout",
            Self::Diagnostic => "stderr",
            Self::Code => "code de sortie",
        }
    }
}

/// Ce que le jugement d'un travail rend.
#[derive(Debug, Default)]
struct Verdict {
    /// Un constat par canal qui diffère (vide : le travail est conforme).
    notes: Vec<String>,
    panique: bool,
    /// Ni écart ni refus : le C mort sur un signal, un délai dépassé.
    incident: Option<String>,
}

fn contient(botte: &[u8], aiguille: &[u8]) -> bool {
    !aiguille.is_empty() && botte.windows(aiguille.len()).any(|w| w == aiguille)
}

fn texte_signal(i: &Issue) -> String {
    i.signal
        .map_or_else(|| "sans signal".to_string(), |s| format!("le signal {s}"))
}

/// La première LIGNE qui diffère entre deux stderr : (numéro à partir de 1, ligne de a, ligne de b). `None` = mêmes lignes.
type LigneDifferente = (usize, Option<Vec<u8>>, Option<Vec<u8>>);

fn premiere_ligne_differente(a: &[u8], b: &[u8]) -> Option<LigneDifferente> {
    let (mut ia, mut ib) = (a.split(|&o| o == b'\n'), b.split(|&o| o == b'\n'));
    let mut numero = 1_usize;
    loop {
        match (ia.next(), ib.next()) {
            (None, None) => return None,
            (Some(x), Some(y)) if x == y => numero = numero.saturating_add(1),
            (x, y) => return Some((numero, x.map(<[u8]>::to_vec), y.map(<[u8]>::to_vec))),
        }
    }
}

fn ligne_ou_absente(l: Option<&Vec<u8>>) -> String {
    l.map_or_else(|| "(absente)".to_string(), |v| echapper(v))
}

fn comparer_flux(nom: &str, c: &Capture, r: &Capture) -> Option<String> {
    if c == r {
        return None;
    }
    Some(match premier_ecart(&c.octets, &r.octets) {
        Some(d) => format!(
            "{nom} : premier octet différent au décalage {d} (C {}, Rust {}) ; longueurs C {}, Rust {}",
            c.octets
                .get(d)
                .map_or_else(|| "fin".to_string(), |o| format!("{o:#04x}")),
            r.octets
                .get(d)
                .map_or_else(|| "fin".to_string(), |o| format!("{o:#04x}")),
            c.longueur(),
            r.longueur()
        ),
        None => format!(
            "{nom} : mêmes {} premiers octets, la suite (au-delà du plafond gardé) diffère ; longueurs C {}, Rust {}",
            c.octets.len(),
            c.longueur(),
            r.longueur()
        ),
    })
}

fn juger(c: &Issue, r: &Issue) -> Verdict {
    let mut v = Verdict::default();
    if c.delai_depasse {
        v.incident = Some(format!(
            "le filtre C n'a pas rendu la main en {} s",
            DELAI.as_secs()
        ));
    } else if r.delai_depasse {
        v.incident = Some(format!(
            "le filtre Rust n'a pas rendu la main en {} s",
            DELAI.as_secs()
        ));
    } else if c.code.is_none() {
        v.incident = Some(format!("le filtre C est mort sur {}", texte_signal(c)));
    }
    if v.incident.is_some() {
        return v;
    }
    if r.code.is_none() {
        v.panique = true;
        v.notes.push(format!(
            "le Rust est mort sur {} (hors de la garde D24)",
            texte_signal(r)
        ));
    }
    if contient(&r.stderr.octets, MARQUE_PANIQUE) {
        v.panique = true;
        v.notes
            .push("le Rust a attrapé une panique (« erreur interne du filtre »)".to_string());
    }
    if let Some(n) = comparer_flux("stdout", &c.stdout, &r.stdout) {
        v.notes.push(n);
    }
    if c.stderr != r.stderr {
        match premiere_ligne_differente(&c.stderr.octets, &r.stderr.octets) {
            Some((numero, lc, lr)) => v.notes.push(format!(
                "stderr : la ligne {numero} diffère (C {}, Rust {})",
                ligne_ou_absente(lc.as_ref()),
                ligne_ou_absente(lr.as_ref())
            )),
            None => v.notes.push(format!(
                "stderr : mêmes lignes dans la partie gardée, la suite diffère ; longueurs C {}, Rust {}",
                c.stderr.longueur(),
                r.stderr.longueur()
            )),
        }
    }
    if c.code != r.code && r.code.is_some() {
        v.notes.push(format!(
            "code de sortie : C {:?}, Rust {:?}",
            c.code, r.code
        ));
    }
    v
}

// ---------------------------------------------------------------------------------------------------------------------
// Le bilan d'une campagne
// ---------------------------------------------------------------------------------------------------------------------

/// Un travail décrit en entier (écart, panique ou incident).
#[derive(Debug, Clone)]
struct Detail {
    rang: u64,
    notes: Vec<String>,
    rapport: String,
}

#[derive(Debug, Default)]
struct Bilan {
    /// Travaux lus du tirage (D27 : ce que l'aide a rendu, comparé ou non).
    demandes: u64,
    compares: u64,
    ecarts: u64,
    panics: u64,
    incidents: u64,
    /// Parmi les comparés : refusés par les DEUX binaires (code non nul) et acceptés par les deux.
    refuses: u64,
    acceptes: u64,
    octets_c: u64,
    details: Vec<Detail>,
    /// (rang, empreinte du travail) : seulement quand `--reproductibilite` les demande.
    empreintes: Vec<(u64, u64)>,
}

impl Bilan {
    fn fusionner(&mut self, autre: Self) {
        self.demandes = self.demandes.saturating_add(autre.demandes);
        self.compares = self.compares.saturating_add(autre.compares);
        self.ecarts = self.ecarts.saturating_add(autre.ecarts);
        self.panics = self.panics.saturating_add(autre.panics);
        self.incidents = self.incidents.saturating_add(autre.incidents);
        self.refuses = self.refuses.saturating_add(autre.refuses);
        self.acceptes = self.acceptes.saturating_add(autre.acceptes);
        self.octets_c = self.octets_c.saturating_add(autre.octets_c);
        self.details.extend(autre.details);
        self.empreintes.extend(autre.empreintes);
    }

    fn ranger(&mut self) {
        self.details.sort_by_key(|d| d.rang);
        self.details.truncate(DECRITS);
        self.empreintes.sort_unstable();
    }
}

fn rapport_travail(
    graine: u64,
    t: &Travail,
    c: &Issue,
    r: &Issue,
    notes: &[String],
    incident: Option<&str>,
) -> String {
    let mut s = String::new();
    let titre = if incident.is_some() {
        "INCIDENT"
    } else {
        "ÉCART"
    };
    s.push_str(&format!(
        "{titre} hostiles : travail {} (graine {graine})\n",
        t.rang
    ));
    s.push_str(&format!(
        "  entrée  : flux de {} octets [{}], titre {}, options {}\n",
        t.flux.len(),
        hexa(t.flux.get(..t.flux.len().min(24)).unwrap_or_default()),
        echapper(&t.titre),
        echapper(&t.options)
    ));
    for (nom, i) in [("C   ", c), ("Rust", r)] {
        s.push_str(&format!(
            "  {nom}    : {} ; stdout {} octets, stderr {} octets{}\n",
            i.code.map_or_else(
                || format!("tué par {}", texte_signal(i)),
                |k| format!("code {k}")
            ),
            i.stdout.longueur(),
            i.stderr.longueur(),
            if i.stderr.octets.is_empty() {
                String::new()
            } else {
                format!(" : {}", echapper(&i.stderr.octets))
            }
        ));
    }
    if let Some(i) = incident {
        s.push_str(&format!("  incident : {i}\n"));
    }
    for n in notes {
        s.push_str(&format!("  constat : {n}\n"));
    }
    s.push_str(&format!(
        "  rejouer : build/diff_raster paires 1 {graine} {0} et build/diff_job paires 1 {graine} {0}",
        t.rang
    ));
    s
}

// ---------------------------------------------------------------------------------------------------------------------
// Où sont les binaires et les aides
// ---------------------------------------------------------------------------------------------------------------------

struct Contexte {
    c: PathBuf,
    rust: PathBuf,
    env: Vec<(&'static str, OsString)>,
    aide_raster: PathBuf,
    aide_job: PathBuf,
}

/// Les fichiers dont dépend le binaire, d'après le fichier de dépendances que rustc écrit à côté (`rastertom12w.d`, format Makefile : la
/// cible, `:`, puis les sources, séparées par des blancs ; un blanc dans un chemin est précédé d'une barre inverse). C'est la liste
/// EXACTE de ce qui est compilé : un parcours des dossiers y ajouterait les fichiers de test (`git checkout` rafraîchit leur date sans que
/// le binaire ait un octet de plus à changer) et le rouge n'apprendrait rien à personne.
fn dependances_du_binaire(fichier_d: &Path) -> Result<Vec<PathBuf>, String> {
    let texte = std::fs::read_to_string(fichier_d)
        .map_err(|e| format!("{} illisible : {e}", fichier_d.display()))?;
    let (_, apres) = texte.split_once(':').ok_or_else(|| {
        format!(
            "{} : pas de `:` (pas un fichier de dépendances)",
            fichier_d.display()
        )
    })?;
    let mut chemins = Vec::new();
    let mut courant = String::new();
    let mut echappe = false;
    for c in apres.chars() {
        match c {
            '\\' if !echappe => echappe = true,
            ' ' | '\n' | '\t' if !echappe => {
                if !courant.is_empty() {
                    chemins.push(PathBuf::from(std::mem::take(&mut courant)));
                }
            }
            _ => {
                // Une barre inverse suivie d'un saut de ligne est une continuation, pas un caractère de chemin.
                if !(echappe && c == '\n') {
                    courant.push(c);
                }
                echappe = false;
            }
        }
    }
    if !courant.is_empty() {
        chemins.push(PathBuf::from(courant));
    }
    if chemins.is_empty() {
        return Err(format!(
            "{} : aucune dépendance listée",
            fichier_d.display()
        ));
    }
    Ok(chemins)
}

/// Le premier de `fichiers` plus récent que `limite`, ou absent.
fn premier_perime(fichiers: &[PathBuf], limite: SystemTime) -> Option<&PathBuf> {
    fichiers
        .iter()
        .find(|f| super::date(f).is_none_or(|d| d > limite))
}

/// Le filtre Rust à jour. Absent ou plus ancien que ce qu'il compile : un ÉCHEC avec la commande à lancer (R8). `M12W_FILTRE_RUST` désigne un
/// autre binaire (une copie, une tranche x86_64) et dispense du contrôle de fraîcheur : c'est alors à l'appelant de savoir ce qu'il passe.
fn localiser_filtre_rust(racine: &Path) -> Result<PathBuf, String> {
    if let Some(autre) = std::env::var_os("M12W_FILTRE_RUST") {
        let chemin = PathBuf::from(autre);
        if super::date(&chemin).is_none() {
            return Err(format!(
                "M12W_FILTRE_RUST désigne {} qui n'existe pas",
                chemin.display()
            ));
        }
        return Ok(chemin);
    }
    let filtre = racine.join("rust/target/release/rastertom12w");
    let Some(date_filtre) = super::date(&filtre) else {
        return Err(format!(
            "filtre Rust absent : {} ; le construire : make build-rust",
            filtre.display()
        ));
    };
    let fichiers = dependances_du_binaire(&filtre.with_extension("d")).map_err(|e| {
        format!("{e} ; reconstruire le filtre pour qu'il l'écrive : make build-rust")
    })?;
    // Les manifestes ne sont pas dans cette liste, exprès : cargo juge un manifeste sur son CONTENU (un `git checkout` en rafraîchit la
    // date sans rien changer et ferait rougir à tort). Un changement de profil ou de dépendance, c'est `make build-rust` qui le voit, et
    // `make differentiel` et `make portes-rust` le lancent AVANT ce banc.
    if let Some(p) = premier_perime(&fichiers, date_filtre) {
        return Err(format!(
            "filtre Rust périmé : {} est absent ou plus récent que {} ; le reconstruire : make build-rust",
            p.display(),
            filtre.display()
        ));
    }
    Ok(filtre)
}

impl Contexte {
    fn localiser(racine: &Path) -> Result<Self, String> {
        let ppd = reel::chemin_ppd_hp();
        if !ppd.is_file() {
            return Err(format!(
                "PPD de HP absent : {} (PPD_M12W le désigne) ; sans lui ni le C ni le Rust ne lancent un travail",
                ppd.display()
            ));
        }
        Ok(Self {
            c: localiser_filtre(racine)?,
            rust: localiser_filtre_rust(racine)?,
            env: environnement(&ppd),
            aide_raster: super::localiser_aide(racine, &raster::MODULE)?,
            aide_job: super::localiser_aide(racine, &job::MODULE)?,
        })
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// Produire les travaux, les jouer
// ---------------------------------------------------------------------------------------------------------------------

fn jouer_travail(
    ctx: &Contexte,
    t: &Travail,
    alteration: Option<Alteration>,
) -> Result<(Issue, Issue), String> {
    let (titre, options) = (argument(&t.titre), argument(&t.options));
    let args = [
        OsStr::new("1"),
        OsStr::new("utilisateur"),
        titre.as_os_str(),
        OsStr::new("1"),
        options.as_os_str(),
    ];
    let c = lancer_filtre(&ctx.c, &ctx.env, &args, &t.flux, DELAI)?;
    let mut r = lancer_filtre(&ctx.rust, &ctx.env, &args, &t.flux, DELAI)?;
    if let Some(a) = alteration {
        a.appliquer(&mut r);
    }
    Ok((c, r))
}

/// Un ouvrier : prend les travaux un à un, les joue sur les deux binaires, les juge.
fn ouvrier(
    ctx: &Contexte,
    graine: u64,
    file: &Mutex<Receiver<Travail>>,
    alterations: &[(u64, Alteration)],
    empreintes: bool,
) -> Result<Bilan, String> {
    let mut bilan = Bilan::default();
    loop {
        let prochain = {
            let garde = file
                .lock()
                .map_err(|_| "file de travaux : verrou empoisonné".to_string())?;
            garde.recv()
        };
        let Ok(t) = prochain else { break };
        let alteration = alterations
            .iter()
            .find(|(k, _)| *k == t.rang)
            .map(|(_, a)| *a);
        let (c, r) = jouer_travail(ctx, &t, alteration)?;
        bilan.demandes = bilan.demandes.saturating_add(1);
        if empreintes {
            let h = fnv(&r.empreinte().to_le_bytes(), c.empreinte());
            bilan.empreintes.push((t.rang, h));
        }
        let v = juger(&c, &r);
        let decrire = |bilan: &mut Bilan, notes: &[String], incident: Option<&str>| {
            if bilan.details.len() < DECRITS {
                bilan.details.push(Detail {
                    rang: t.rang,
                    notes: notes.to_vec(),
                    rapport: rapport_travail(graine, &t, &c, &r, notes, incident),
                });
            }
        };
        if let Some(i) = &v.incident {
            bilan.incidents = bilan.incidents.saturating_add(1);
            decrire(&mut bilan, &[], Some(i.as_str()));
            continue;
        }
        if v.panique {
            bilan.panics = bilan.panics.saturating_add(1);
            bilan.ecarts = bilan.ecarts.saturating_add(1);
            decrire(&mut bilan, &v.notes, None);
            continue;
        }
        bilan.compares = bilan.compares.saturating_add(1);
        bilan.octets_c = bilan.octets_c.saturating_add(c.stdout.longueur());
        if c.code == Some(0) {
            bilan.acceptes = bilan.acceptes.saturating_add(1);
        } else {
            bilan.refuses = bilan.refuses.saturating_add(1);
        }
        if !v.notes.is_empty() {
            bilan.ecarts = bilan.ecarts.saturating_add(1);
            decrire(&mut bilan, &v.notes, None);
        }
    }
    Ok(bilan)
}

/// Lit les `cas` enregistrements des deux aides en parallèle et les envoie aux ouvriers.
fn produire(
    racine: &Path,
    ctx: &Contexte,
    cas: u64,
    graine: u64,
    envoi: &SyncSender<Travail>,
) -> Result<(), String> {
    let lancer = |aide: &Path| {
        Command::new(aide)
            .args(["paires", &cas.to_string(), &graine.to_string(), "0"])
            .current_dir(racine)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .map_err(|e| format!("{} ne se lance pas : {e}", aide.display()))
    };
    let mut enfant_raster = lancer(&ctx.aide_raster)?;
    let mut enfant_job = match lancer(&ctx.aide_job) {
        Ok(e) => e,
        Err(e) => {
            let _ = enfant_raster.kill();
            let _ = enfant_raster.wait();
            return Err(e);
        }
    };
    let (Some(sortie_raster), Some(sortie_job)) =
        (enfant_raster.stdout.take(), enfant_job.stdout.take())
    else {
        let _ = enfant_raster.kill();
        let _ = enfant_job.kill();
        let _ = enfant_raster.wait();
        let _ = enfant_job.wait();
        return Err("sortie d'une aide introuvable".into());
    };
    let mut flux_raster = BufReader::with_capacity(1 << 20, sortie_raster);
    let mut flux_job = BufReader::with_capacity(1 << 20, sortie_job);
    let resultat = (|| {
        for k in 0..cas {
            let manque = |aide: &str| {
                format!("hostiles : le flux de diff_{aide} s'arrête au cas {k} sur {cas}")
            };
            let entree_raster = enreg::lire(&mut flux_raster)?.ok_or_else(|| manque("raster"))?;
            // L'enregistrement suivant est la sortie du C pour le module : sans objet ici (le binaire entier est l'oracle).
            enreg::lire(&mut flux_raster)?.ok_or_else(|| manque("raster"))?;
            let entree_job = enreg::lire(&mut flux_job)?.ok_or_else(|| manque("job"))?;
            enreg::lire(&mut flux_job)?.ok_or_else(|| manque("job"))?;
            let flux = enreg::Lecteur::nouveau(&entree_raster).champ()?.to_vec();
            let mut lj = enreg::Lecteur::nouveau(&entree_job);
            let (_ppd, titre, options) = (lj.champ()?, lj.champ()?, lj.champ()?);
            let t = Travail {
                rang: k,
                flux,
                titre: titre.to_vec(),
                options: options.to_vec(),
            };
            envoi
                .send(t)
                .map_err(|_| "plus aucun ouvrier pour jouer les travaux".to_string())?;
            if k > 0 && k % PAS_AVANCEMENT == 0 {
                eprintln!("hostiles : {k} travaux lus sur {cas}");
            }
        }
        if enreg::lire(&mut flux_raster)?.is_some() || enreg::lire(&mut flux_job)?.is_some() {
            return Err(format!("hostiles : une aide a écrit plus de {cas} cas"));
        }
        Ok(())
    })();
    let abandon = resultat.is_err();
    let fin_raster = super::terminer(enfant_raster, abandon, "raster");
    let fin_job = super::terminer(enfant_job, abandon, "job");
    resultat.and(fin_raster).and(fin_job)
}

/// Joue `cas` travaux hostiles sur les deux binaires.
fn jouer(
    racine: &Path,
    ctx: &Contexte,
    cas: u64,
    graine: u64,
    alterations: &[(u64, Alteration)],
    empreintes: bool,
) -> Result<Bilan, String> {
    let (envoi, reception) = mpsc::sync_channel::<Travail>(FILE_ATTENTE);
    let file = Arc::new(Mutex::new(reception));
    std::thread::scope(|s| {
        let ouvriers: Vec<_> = (0..OUVRIERS)
            .map(|_| {
                let file = Arc::clone(&file);
                s.spawn(move || ouvrier(ctx, graine, &file, alterations, empreintes))
            })
            .collect();
        // Les ouvriers détiennent seuls la file : quand tous ont fini (ou sont tombés), `send` échoue au lieu de bloquer.
        drop(file);
        let production = produire(racine, ctx, cas, graine, &envoi);
        drop(envoi);
        let mut total = Bilan::default();
        let mut erreur = production.err();
        for o in ouvriers {
            match o.join() {
                Ok(Ok(b)) => total.fusionner(b),
                Ok(Err(e)) => erreur = erreur.or(Some(e)),
                Err(_) => erreur = erreur.or(Some("un ouvrier a paniqué".to_string())),
            }
        }
        total.ranger();
        erreur.map_or(Ok(total), Err)
    })
}

// ---------------------------------------------------------------------------------------------------------------------
// Les modes : différentiel, contrôle positif, reproductibilité
// ---------------------------------------------------------------------------------------------------------------------

/// Altère le Rust à trois travaux (un par canal) ; le banc doit rougir exactement là. Vide = il sait rougir.
fn verifier_controle(alterations: &[(u64, Alteration)], bilan: &Bilan) -> Vec<String> {
    let mut manques = Vec::new();
    if bilan.ecarts != u64::try_from(alterations.len()).unwrap_or(u64::MAX) {
        manques.push(format!(
            "{} altération(s) injectée(s) mais {} écart(s) vu(s)",
            alterations.len(),
            bilan.ecarts
        ));
    }
    if bilan.panics != 0 || bilan.incidents != 0 {
        manques.push(format!(
            "{} panique(s) et {} incident(s) pendant le contrôle : le banc n'est pas sain",
            bilan.panics, bilan.incidents
        ));
    }
    for (rang, a) in alterations {
        match bilan.details.iter().find(|d| d.rang == *rang) {
            None => manques.push(format!(
                "l'altération du canal « {} » au travail {rang} n'a pas été vue",
                a.canal()
            )),
            Some(d) => {
                if d.notes.len() != 1 {
                    manques.push(format!(
                        "travail {rang} : {} constat(s) au lieu d'un seul ({:?})",
                        d.notes.len(),
                        d.notes
                    ));
                }
                if !d.notes.iter().any(|n| n.contains(a.canal())) {
                    manques.push(format!(
                        "travail {rang} : le constat ne nomme pas le canal « {} » ({:?})",
                        a.canal(),
                        d.notes
                    ));
                }
            }
        }
    }
    manques
}

fn controler(racine: &Path, ctx: &Contexte, p: &Parametres) -> Result<bool, String> {
    let debut = Instant::now();
    let cas = p.cas.max(8);
    let alterations = [
        (cas / 4, Alteration::Sortie),
        (cas / 2, Alteration::Diagnostic),
        (cas.saturating_sub(cas / 4), Alteration::Code),
    ];
    let bilan = jouer(racine, ctx, cas, p.graine, &alterations, false)?;
    for d in &bilan.details {
        for l in d.rapport.lines() {
            println!("  | {l}");
        }
    }
    let manques = verifier_controle(&alterations, &bilan);
    let duree = debut.elapsed().as_secs_f64();
    if manques.is_empty() {
        println!(
            "differentiel hostiles --controle : rouge comme attendu (3 altérations du Rust, une par canal : stdout, stderr, code de sortie ; {} écart(s) vu(s), chacun au bon travail, avec le bon canal) en {duree:.1} s",
            bilan.ecarts
        );
        return Ok(true);
    }
    for x in &manques {
        eprintln!("CONTRÔLE POSITIF ÉCHOUÉ : {x}");
    }
    Ok(false)
}

#[allow(clippy::too_many_arguments)]
fn ecrire_rapport(
    racine: &Path,
    p: &Parametres,
    mode: &str,
    demandes: u64,
    bilan: &Bilan,
    compares: u64,
    ecarts: u64,
    duree: f64,
) -> Result<(), String> {
    let Some(dossier) = &p.campagne else {
        return Ok(());
    };
    let (arbre, propre) = campagne::arbre_git(racine);
    let chemin = campagne::ecrire(
        dossier,
        &campagne::Rapport {
            module: super::MODULE_HOSTILES.to_string(),
            mode: mode.to_string(),
            cas: p.cas,
            graine: p.graine,
            demandes,
            compares,
            refus_voulus: 0,
            ecarts,
            panics: bilan.panics,
            incidents: bilan.incidents,
            arbre,
            propre,
            duree_s: duree,
            complet: true,
        },
    )?;
    println!("rapport de campagne : {}", chemin.display());
    Ok(())
}

fn montrer_details(bilan: &Bilan) {
    for d in &bilan.details {
        eprintln!("{}", d.rapport);
    }
    let decrits = u64::try_from(bilan.details.len()).unwrap_or(0);
    let anomalies = bilan.ecarts.saturating_add(bilan.incidents);
    if anomalies > decrits {
        eprintln!(
            "  … {} autre(s) travail(aux) non décrit(s)",
            anomalies.saturating_sub(decrits)
        );
    }
}

fn reproductibilite(racine: &Path, ctx: &Contexte, p: &Parametres) -> Result<bool, String> {
    let debut = Instant::now();
    let cas = p.cas.min(REPRO_MAX);
    let (premiere, seconde) = (
        jouer(racine, ctx, cas, p.graine, &[], true)?,
        jouer(racine, ctx, cas, p.graine, &[], true)?,
    );
    let mut seconde_empreintes = seconde.empreintes.clone();
    if p.controle {
        // Contrôle positif : une empreinte de la seconde passe retournée doit faire rougir EXACTEMENT un cas, le bon.
        let cible = cas / 2;
        for (rang, h) in &mut seconde_empreintes {
            if *rang == cible {
                *h ^= 1;
            }
        }
    }
    let instables: Vec<u64> = premiere
        .empreintes
        .iter()
        .zip(&seconde_empreintes)
        .filter(|(a, b)| a != b)
        .map(|(a, _)| a.0)
        .collect();
    let longueurs_egales = premiere.empreintes.len() == seconde_empreintes.len();
    let compares =
        u64::try_from(premiere.empreintes.len().min(seconde_empreintes.len())).unwrap_or(0);
    let nb_instables = u64::try_from(instables.len())
        .unwrap_or(u64::MAX)
        .saturating_add(u64::from(!longueurs_egales));
    let duree = debut.elapsed().as_secs_f64();
    if p.controle {
        let cible = cas / 2;
        if instables == [cible] && longueurs_egales {
            println!(
                "reproductibilite hostiles --controle : rouge comme attendu (empreinte du travail {cible} retournée à la seconde passe, 1 cas instable vu, le bon) en {duree:.1} s"
            );
            return Ok(true);
        }
        eprintln!("CONTRÔLE POSITIF ÉCHOUÉ : cas instables vus {instables:?}, attendu [{cible}]");
        return Ok(false);
    }
    println!(
        "reproductibilite hostiles {cas} travaux entiers (graine {}), deux passes sur les deux binaires : {nb_instables} cas instable(s), {} incident(s) en {duree:.1} s",
        p.graine,
        premiere.incidents.saturating_add(seconde.incidents)
    );
    let mut bilan = Bilan {
        panics: premiere.panics.saturating_add(seconde.panics),
        incidents: premiere.incidents.saturating_add(seconde.incidents),
        ..Bilan::default()
    };
    bilan.details.extend(premiere.details);
    ecrire_rapport(
        racine,
        p,
        "reproductibilite",
        cas,
        &bilan,
        compares,
        nb_instables,
        duree,
    )?;
    for rang in instables.iter().take(DECRITS) {
        eprintln!("  instable : travail {rang} (graine {})", p.graine);
    }
    montrer_details(&bilan);
    Ok(nb_instables == 0 && bilan.panics == 0 && bilan.incidents == 0 && compares == cas)
}

pub fn lancer(racine: &Path, p: &Parametres) -> Result<bool, String> {
    let ctx = Contexte::localiser(racine)?;
    if p.reproductibilite {
        return reproductibilite(racine, &ctx, p);
    }
    if p.controle {
        return controler(racine, &ctx, p);
    }
    let debut = Instant::now();
    let bilan = jouer(racine, &ctx, p.cas, p.graine, &[], false)?;
    let duree = debut.elapsed().as_secs_f64();
    println!(
        "differentiel hostiles {} travaux entiers (graine {}) sur les deux binaires : comparés {} sur {} demandés (refusés par les deux {}, acceptés par les deux {}, {} Mo de flux C), {} écart(s), {} panique(s), {} incident(s) en {duree:.1} s",
        p.cas,
        p.graine,
        bilan.compares,
        p.cas,
        bilan.refuses,
        bilan.acceptes,
        bilan.octets_c / MIO,
        bilan.ecarts,
        bilan.panics,
        bilan.incidents
    );
    // D27 : demandés = comparés + refus voulus (zéro). Un compte qui ne tombe pas juste est un échec.
    let compte_juste = bilan.demandes == p.cas && bilan.compares == bilan.demandes;
    if !compte_juste {
        eprintln!(
            "D27 : hostiles : {} travaux demandés, {} lus, {} comparés, {} paniques, {} incidents",
            p.cas, bilan.demandes, bilan.compares, bilan.panics, bilan.incidents
        );
    }
    ecrire_rapport(
        racine,
        p,
        "differentiel",
        p.cas,
        &bilan,
        bilan.compares,
        bilan.ecarts,
        duree,
    )?;
    montrer_details(&bilan);
    Ok(compte_juste && bilan.ecarts == 0 && bilan.panics == 0 && bilan.incidents == 0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn issue(code: Option<i32>, out: &[u8], err: &[u8]) -> Issue {
        let mut c = Issue {
            code,
            signal: None,
            stdout: Capture::default(),
            stderr: Capture::default(),
            delai_depasse: false,
        };
        c.stdout.ajouter(out, PLAFOND_STDOUT);
        c.stderr.ajouter(err, PLAFOND_STDERR);
        c
    }

    fn dossier(nom: &str) -> Result<PathBuf, String> {
        let d = std::env::temp_dir().join(format!("m12w-hostiles-{nom}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).map_err(|e| e.to_string())?;
        Ok(d)
    }

    /// Un faux filtre : un script sh exécutable (`#!/bin/sh` puis `corps`).
    fn faux_filtre(d: &Path, corps: &str) -> Result<PathBuf, String> {
        let chemin = d.join("faux-filtre.sh");
        std::fs::write(&chemin, format!("#!/bin/sh\n{corps}\n")).map_err(|e| e.to_string())?;
        std::fs::set_permissions(&chemin, std::fs::Permissions::from_mode(0o755))
            .map_err(|e| e.to_string())?;
        Ok(chemin)
    }

    #[test]
    fn un_canal_depassant_le_plafond_est_compte_et_empreint() {
        let mut c = Capture::default();
        c.ajouter(&[1, 2, 3, 4], 3);
        c.ajouter(&[5, 6], 3);
        assert_eq!(c.octets, vec![1, 2, 3]);
        assert_eq!(c.au_dela, 3);
        assert_eq!(c.longueur(), 6);
        // Deux sorties qui ne diffèrent qu'AU-DELÀ du plafond ne sont pas égales.
        let (mut a, mut b) = (Capture::default(), Capture::default());
        a.ajouter(&[1, 2, 3, 4], 3);
        b.ajouter(&[1, 2, 3, 9], 3);
        assert_ne!(a, b);
        assert_ne!(a.empreinte(), b.empreinte());
    }

    #[test]
    fn capter_lit_tout_meme_au_dela_du_plafond() {
        let donnees: Vec<u8> = (0..200_000_u32)
            .map(|i| u8::try_from(i % 251).unwrap_or(0))
            .collect();
        let c = capter(donnees.as_slice(), 1_000);
        assert_eq!(c.octets.len(), 1_000);
        assert_eq!(c.longueur(), 200_000);
    }

    #[test]
    fn un_argument_s_arrete_au_premier_nul_et_reste_borne() {
        assert_eq!(argument(b"abc\0def"), OsString::from("abc"));
        assert_eq!(argument(b""), OsString::new());
        assert_eq!(argument(b"\0abc"), OsString::new());
        let long = vec![b'x'; ARGUMENT_MAX + 50];
        assert_eq!(argument(&long).len(), ARGUMENT_MAX);
    }

    #[test]
    fn deux_issues_identiques_sont_conformes() {
        let c = issue(Some(0), b"flux", b"STATE: x\nATTR: y\n");
        let v = juger(&c, &c.clone());
        assert!(
            v.notes.is_empty() && !v.panique && v.incident.is_none(),
            "{v:?}"
        );
    }

    #[test]
    fn chaque_canal_qui_diffère_est_nomme() {
        let c = issue(Some(0), b"flux", b"A\nB\n");
        let v = juger(&c, &issue(Some(0), b"fluy", b"A\nB\n"));
        assert!(
            v.notes.len() == 1 && v.notes.iter().any(|n| n.starts_with("stdout")),
            "{v:?}"
        );
        let v = juger(&c, &issue(Some(0), b"flux", b"A\nC\n"));
        assert!(
            v.notes.len() == 1 && v.notes.iter().any(|n| n.starts_with("stderr : la ligne 2")),
            "{v:?}"
        );
        let v = juger(&c, &issue(Some(1), b"flux", b"A\nB\n"));
        assert!(
            v.notes.len() == 1 && v.notes.iter().any(|n| n.starts_with("code de sortie")),
            "{v:?}"
        );
    }

    #[test]
    fn l_ordre_des_lignes_de_stderr_compte() {
        let c = issue(Some(0), b"", b"A\nB\n");
        let v = juger(&c, &issue(Some(0), b"", b"B\nA\n"));
        assert!(v.notes.iter().any(|n| n.contains("ligne 1")), "{v:?}");
        // Une ligne en plus ou en moins.
        let v = juger(&c, &issue(Some(0), b"", b"A\n"));
        assert!(v.notes.iter().any(|n| n.contains("ligne 2")), "{v:?}");
    }

    #[test]
    fn premiere_ligne_differente_distingue_absente_et_vide() {
        assert_eq!(premiere_ligne_differente(b"a\nb", b"a\nb"), None);
        assert_eq!(
            premiere_ligne_differente(b"a\n", b"a"),
            Some((2, Some(Vec::new()), None))
        );
    }

    #[test]
    fn une_panique_du_rust_n_est_jamais_un_cas_compare() {
        let c = issue(Some(1), b"", b"ERROR: refus\n");
        let r = issue(
            Some(1),
            b"",
            b"ERROR: erreur interne du filtre (indice hors limites, a.rs:1)\n",
        );
        let v = juger(&c, &r);
        assert!(v.panique, "{v:?}");
        let mut mort = issue(None, b"", b"");
        mort.signal = Some(11);
        assert!(juger(&c, &mort).panique);
    }

    #[test]
    fn un_incident_n_est_ni_un_ecart_ni_une_panique() {
        let c = issue(Some(0), b"x", b"");
        let mut lent = c.clone();
        lent.delai_depasse = true;
        assert!(juger(&lent, &c).incident.is_some());
        assert!(juger(&c, &lent).incident.is_some());
        let mut mort = issue(None, b"", b"");
        mort.signal = Some(9);
        let v = juger(&mort, &c);
        assert!(
            v.incident.is_some() && !v.panique && v.notes.is_empty(),
            "{v:?}"
        );
    }

    #[test]
    fn les_trois_alterations_sont_vues_sur_leur_canal() {
        for a in [Alteration::Sortie, Alteration::Diagnostic, Alteration::Code] {
            let c = issue(Some(0), b"flux", b"STATE: x\n");
            let mut r = c.clone();
            a.appliquer(&mut r);
            let v = juger(&c, &r);
            assert!(
                v.notes.len() == 1 && v.notes.iter().any(|n| n.contains(a.canal())),
                "{a:?} : {v:?}"
            );
        }
    }

    #[test]
    fn le_controle_exige_les_bons_travaux_et_les_bons_canaux() {
        let alterations = [
            (2, Alteration::Sortie),
            (4, Alteration::Diagnostic),
            (6, Alteration::Code),
        ];
        let detail = |rang, mot: &str| Detail {
            rang,
            notes: vec![format!("{mot} : x")],
            rapport: String::new(),
        };
        let bon = Bilan {
            ecarts: 3,
            details: vec![
                detail(2, "stdout"),
                detail(4, "stderr"),
                detail(6, "code de sortie"),
            ],
            ..Bilan::default()
        };
        assert!(verifier_controle(&alterations, &bon).is_empty());
        // Un écart de trop, un canal faux, une altération non vue : trois façons de rougir.
        let trop = Bilan {
            ecarts: 4,
            details: bon.details.clone(),
            ..Bilan::default()
        };
        assert!(!verifier_controle(&alterations, &trop).is_empty());
        let mut faux = bon.details.clone();
        if let Some(premier) = faux.get_mut(0) {
            *premier = detail(2, "stderr");
        }
        let faux = Bilan {
            ecarts: 3,
            details: faux,
            ..Bilan::default()
        };
        assert!(!verifier_controle(&alterations, &faux).is_empty());
        let manque = Bilan {
            ecarts: 2,
            details: bon.details.get(..2).unwrap_or_default().to_vec(),
            ..Bilan::default()
        };
        assert!(!verifier_controle(&alterations, &manque).is_empty());
    }

    #[test]
    fn un_faux_filtre_rend_ses_trois_canaux() -> Result<(), String> {
        let d = dossier("canaux")?;
        let f = faux_filtre(
            &d,
            "cat >/dev/null; printf 'sortie'; printf 'L1\\nL2\\n' >&2; exit 3",
        )?;
        let i = lancer_filtre(
            &f,
            &[],
            &[OsStr::new("1")],
            b"entree",
            Duration::from_secs(10),
        )?;
        assert_eq!(i.code, Some(3));
        assert_eq!(i.stdout.octets, b"sortie");
        assert_eq!(i.stderr.octets, b"L1\nL2\n");
        assert!(!i.delai_depasse);
        let _ = std::fs::remove_dir_all(&d);
        Ok(())
    }

    #[test]
    fn un_filtre_qui_ne_lit_pas_son_entree_n_est_pas_une_faute_du_banc() -> Result<(), String> {
        let d = dossier("refus")?;
        let f = faux_filtre(&d, "echo 'ERROR: refus' >&2; exit 1")?;
        let gros = vec![0_u8; 4 << 20];
        let i = lancer_filtre(&f, &[], &[], &gros, Duration::from_secs(10))?;
        assert_eq!(i.code, Some(1));
        assert_eq!(i.stderr.octets, b"ERROR: refus\n");
        let _ = std::fs::remove_dir_all(&d);
        Ok(())
    }

    #[test]
    fn un_filtre_qui_pend_est_tue_au_delai() -> Result<(), String> {
        let d = dossier("delai")?;
        let f = faux_filtre(&d, "exec sleep 30")?;
        let debut = Instant::now();
        let i = lancer_filtre(&f, &[], &[], b"", Duration::from_millis(300))?;
        assert!(i.delai_depasse);
        assert!(
            debut.elapsed() < Duration::from_secs(10),
            "le filtre n'a pas été tué"
        );
        let _ = std::fs::remove_dir_all(&d);
        Ok(())
    }

    #[test]
    fn un_filtre_tue_par_un_signal_est_vu_comme_tel() -> Result<(), String> {
        let d = dossier("signal")?;
        let f = faux_filtre(&d, "kill -SEGV $$")?;
        let i = lancer_filtre(&f, &[], &[], b"", Duration::from_secs(10))?;
        assert_eq!(i.code, None);
        assert_eq!(i.signal, Some(11));
        let _ = std::fs::remove_dir_all(&d);
        Ok(())
    }

    #[test]
    fn l_environnement_et_les_arguments_arrivent_au_filtre() -> Result<(), String> {
        let d = dossier("env")?;
        let f = faux_filtre(&d, "printf '%s|%s|%s' \"$PPD\" \"$1\" \"$2\"")?;
        let env = vec![("PPD", OsString::from("/chemin/x.ppd"))];
        let i = lancer_filtre(
            &f,
            &env,
            &[OsStr::new("a b"), OsStr::new("")],
            b"",
            Duration::from_secs(10),
        )?;
        assert_eq!(i.stdout.octets, b"/chemin/x.ppd|a b|");
        let _ = std::fs::remove_dir_all(&d);
        Ok(())
    }

    #[test]
    fn les_dependances_du_binaire_se_lisent_dans_le_fichier_de_rustc() -> Result<(), String> {
        let d = dossier("deps")?;
        let f = d.join("bin.d");
        std::fs::write(
            &f,
            "/x/target/release/bin: /x/a.rs /x/b c.rs \\\n /x/d.rs\n",
        )
        .map_err(|e| e.to_string())?;
        // « b c.rs » : un blanc non échappé sépare deux chemins ; l'antislash-saut de ligne est une continuation.
        assert_eq!(
            dependances_du_binaire(&f)?,
            ["/x/a.rs", "/x/b", "c.rs", "/x/d.rs"].map(PathBuf::from)
        );
        std::fs::write(&f, "/x/bin: /x/a\\ b.rs\n").map_err(|e| e.to_string())?;
        assert_eq!(dependances_du_binaire(&f)?, [PathBuf::from("/x/a b.rs")]);
        std::fs::write(&f, "pas de deux-points\n").map_err(|e| e.to_string())?;
        assert!(dependances_du_binaire(&f).is_err());
        std::fs::write(&f, "/x/bin:\n").map_err(|e| e.to_string())?;
        assert!(dependances_du_binaire(&f).is_err());
        assert!(dependances_du_binaire(&d.join("absent.d")).is_err());
        let _ = std::fs::remove_dir_all(&d);
        Ok(())
    }

    #[test]
    fn un_binaire_plus_ancien_que_ses_sources_est_perime() -> Result<(), String> {
        let d = dossier("frais")?;
        let src = d.join("a.rs");
        std::fs::write(&src, "x").map_err(|e| e.to_string())?;
        let date_src = super::super::date(&src).ok_or("date de la source")?;
        let futur = date_src
            .checked_add(Duration::from_secs(60))
            .ok_or("date hors limites")?;
        let passe = date_src
            .checked_sub(Duration::from_secs(3600))
            .ok_or("date hors limites")?;
        let fichiers = vec![src.clone(), d.join("absent.rs")];
        // Un fichier absent de la liste est un péremptoire : le binaire ne peut pas dire qu'il le compile.
        assert_eq!(premier_perime(&fichiers, futur), Some(&d.join("absent.rs")));
        assert_eq!(premier_perime(&fichiers, passe), Some(&src));
        assert_eq!(
            premier_perime(fichiers.get(..1).unwrap_or_default(), futur),
            None
        );
        let _ = std::fs::remove_dir_all(&d);
        Ok(())
    }
}
