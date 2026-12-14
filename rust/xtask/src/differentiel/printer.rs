//! Différentiel `printer` : LA CONVERSATION AVEC L'IMPRIMANTE (`src/printer.c`) jouée par un SCRIPT d'appels sur le vrai C, dans un monde
//! SIMULÉ, contre `m12w_core::printer`. Joué en DEUX variantes (D20) : `printer` (la preuve de vie par l'écho, le défaut) et
//! `printer_trame` (toute trame d'état valide prouve que l'imprimante répond) ; le même script passe par les deux, seul le nom du
//! protocole change. Les aides C sont `build/diff_printer` et `build/diff_printer_trame` (même source, compilée avec
//! `-DM12W_PROBE_BY_ECHO=0` pour la seconde).
//!
//! Entrée (`tests/diff/diff_printer.c`, son en-tête est la référence) : CONFIG = 7 `u32` durées en ms (dans l'ordre de `m12w_duration_id`),
//! `u32` langue (0 en, 1 fr), `u64` heure de départ de l'horloge ; `u32` nombre d'appels, puis chaque appel : `u32` genre et ses arguments
//! (FEED, TICK, CLOSED, POSE, RETRACT, FINISH, SET_TOKEN, PROBE, WAIT_ATTENTION, WAIT_FRONTIER, EPILOGUE, WAIT_JOB_END, SAY_FATAL,
//! SAY_WRITE_TIMEOUT, ADV, SCHED_BYTES, SCHED_CLOSE, SCHED_STOP, STOP_AFTER, JITTER, OBSERVE).
//!
//! Sortie : après CHAQUE appel, `u32` code de retour, le champ des octets écrits sur `stderr` PENDANT l'appel, puis l'ÉTAT observable
//! (l'horloge, les compteurs du monde et tous les champs de la structure que le comportement lit). Voir [`etat`] pour l'ordre.
//!
//! LE MONDE SIMULÉ côté Rust reproduit celui de l'aide C, à la lettre : une horloge qui n'avance que par la pompe ou par ADV ; une pompe
//! qui rejoue un calendrier d'arrivées (rangées APRÈS celles de même date), puis une fermeture éventuelle, et laisse passer le temps
//! (liste JITTER cyclique : 0 exact, 1 plus tôt, 2 plus tard, 3 exact) quand rien ne vient ; un arrêt demandé à une date ou après un
//! nombre d'appels. Rien ne dort, rien ne lit un descripteur. La seule différence de câblage est celle de D19 : le C fait rappeler le puits
//! PAR sa pompe, le Rust fait RENDRE les octets par la sienne (`Tour::Octets`) et c'est l'imprimante qui les donne à son analyseur.
//!
//! Hors du champ de ce banc, par construction (gardé par `printer/tests.rs`) : `m12w_printer_init` (lit l'environnement),
//! `m12w_printer_arm` (pid et horloge réelle), l'horloge par défaut, une raison ou un jeton NULL, une pompe ou un arrêt qui viole son
//! contrat. Un NUL dans une raison ou un jeton est hors du domaine du C (une chaîne s'y arrête) : l'aide en meurt, le générateur n'en
//! tire pas, et le Rust le REFUSE (différence voulue, docs/dev/RUST-ARCHITECTURE.md).

use super::{CorpusReel, Module, echapper, enreg, retour_reel};
use m12w_core::durees::{DELAIS, Duree, Durees};
use m12w_core::printer::{
    Arret, Horloge, Imprimante, Observation, PAS_MS, Pompe, Preuve, SansArret, SansPompe, Tour, Vue,
};
use m12w_core::states::Langue;
use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;

pub const MODULE: Module = Module {
    nom: "printer",
    rust: rust_echo,
    decrire_entree,
    decrire_sortie,
    corpus_reel,
};

/// La variante où toute trame d'état valide prouve que l'imprimante répond.
pub const MODULE_TRAME: Module = Module {
    nom: "printer_trame",
    rust: rust_trame,
    decrire_entree,
    decrire_sortie,
    corpus_reel,
};

fn rust_echo(entree: &[u8]) -> Result<Vec<u8>, String> {
    jouer(&Script::lire(entree)?, Preuve::Echo)
}

fn rust_trame(entree: &[u8]) -> Result<Vec<u8>, String> {
    jouer(&Script::lire(entree)?, Preuve::Trame)
}

/// Une attente qui dépasse ceci à partir du début de l'appel ne finira pas : faute (de l'oracle comme du Rust), pas écart.
const GARDE_MS: u64 = 40 * 1000 * 1000;
const GARDE_TOURS: u64 = 4_000_000;
/// Le plus grand ms qu'un `int` du C porte : l'aide refuse une durée au-delà.
const DUREE_MAX: u32 = 0x7FFF_FFFF;

// --------------------------------------------------------------------------------------------------------------------- le script

/// Un appel du script, avec ses arguments.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Op {
    /// Des octets du canal retour ; vide : un tick.
    Feed(Vec<u8>),
    Tick,
    Closed,
    Pose(Vec<u8>),
    Retract(Vec<u8>),
    Finish,
    SetToken(Vec<u8>),
    /// Les quatre attentes ; le mode : bit 0 = pompe absente, bit 1 = arrêt absent.
    Probe(u32),
    WaitAttention(u32),
    WaitFrontier(u32),
    /// Mode : bit 0 = pompe absente.
    Epilogue(u32),
    WaitJobEnd(u32),
    SayFatal,
    /// La limite telle que le C la lit (un `int`), et `closing`.
    SayWriteTimeout(u32, u32),
    Adv(u32),
    /// Une arrivée à (horloge + délai).
    SchedBytes(u64, Vec<u8>),
    SchedClose(u64),
    SchedStop(u64),
    StopAfter(u32),
    Jitter(Vec<u32>),
    Observe,
}

impl Op {
    fn nom(&self) -> &'static str {
        match self {
            Self::Feed(_) => "FEED",
            Self::Tick => "TICK",
            Self::Closed => "CLOSED",
            Self::Pose(_) => "POSE",
            Self::Retract(_) => "RETRACT",
            Self::Finish => "FINISH",
            Self::SetToken(_) => "SET_TOKEN",
            Self::Probe(_) => "PROBE",
            Self::WaitAttention(_) => "WAIT_ATTENTION",
            Self::WaitFrontier(_) => "WAIT_FRONTIER",
            Self::Epilogue(_) => "EPILOGUE",
            Self::WaitJobEnd(_) => "WAIT_JOB_END",
            Self::SayFatal => "SAY_FATAL",
            Self::SayWriteTimeout(..) => "SAY_WRITE_TIMEOUT",
            Self::Adv(_) => "ADV",
            Self::SchedBytes(..) => "SCHED_BYTES",
            Self::SchedClose(_) => "SCHED_CLOSE",
            Self::SchedStop(_) => "SCHED_STOP",
            Self::StopAfter(_) => "STOP_AFTER",
            Self::Jitter(_) => "JITTER",
            Self::Observe => "OBSERVE",
        }
    }

    /// Les arguments, lisibles.
    fn arguments(&self) -> String {
        match self {
            Self::Feed(b) | Self::Pose(b) | Self::Retract(b) | Self::SetToken(b) => echapper(b),
            Self::Probe(m)
            | Self::WaitAttention(m)
            | Self::WaitFrontier(m)
            | Self::WaitJobEnd(m)
            | Self::Epilogue(m) => format!("mode {m}"),
            Self::SayWriteTimeout(l, c) => {
                format!("limite {} closing {c}", i32::from_ne_bytes(l.to_ne_bytes()))
            }
            Self::Adv(ms) => format!("{ms} ms"),
            Self::SchedBytes(d, b) => format!("+{d} ms {}", echapper(b)),
            Self::SchedClose(d) | Self::SchedStop(d) => format!("+{d} ms"),
            Self::StopAfter(n) => format!("après {n} appel(s)"),
            Self::Jitter(l) => format!("{l:?}"),
            Self::Tick | Self::Closed | Self::Finish | Self::SayFatal | Self::Observe => {
                String::new()
            }
        }
    }

    const fn genre(&self) -> u32 {
        match self {
            Self::Feed(_) => 0,
            Self::Tick => 1,
            Self::Closed => 2,
            Self::Pose(_) => 3,
            Self::Retract(_) => 4,
            Self::Finish => 5,
            Self::SetToken(_) => 6,
            Self::Probe(_) => 7,
            Self::WaitAttention(_) => 8,
            Self::WaitFrontier(_) => 9,
            Self::Epilogue(_) => 10,
            Self::WaitJobEnd(_) => 11,
            Self::SayFatal => 12,
            Self::SayWriteTimeout(..) => 13,
            Self::Adv(_) => 14,
            Self::SchedBytes(..) => 15,
            Self::SchedClose(_) => 16,
            Self::SchedStop(_) => 17,
            Self::StopAfter(_) => 18,
            Self::Jitter(_) => 19,
            Self::Observe => 20,
        }
    }
}

/// Un script complet : la CONFIG puis les appels.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Script {
    /// Les sept durées, en ms, dans l'ordre de `m12w_duration_id`.
    pub durees: [u32; 7],
    /// 0 anglais, 1 français.
    pub langue: u32,
    pub debut: u64,
    pub ops: Vec<Op>,
}

impl Script {
    /// Un script vide aux durées par défaut du C, en français.
    pub fn nouveau(debut: u64) -> Self {
        let mut durees = [0_u32; 7];
        for (d, delai) in durees.iter_mut().zip(DELAIS) {
            *d = delai.defaut().ms();
        }
        Self {
            durees,
            langue: 1,
            debut,
            ops: Vec::new(),
        }
    }

    pub fn ajouter(&mut self, op: Op) -> &mut Self {
        self.ops.push(op);
        self
    }

    /// Le format de l'aide C.
    pub fn octets(&self) -> Result<Vec<u8>, String> {
        let mut e = enreg::Ecrivain::default();
        for d in self.durees {
            e.u32(d);
        }
        e.u32(self.langue).u64(self.debut);
        e.u32(u32::try_from(self.ops.len()).map_err(|_| "trop d'appels")?);
        for op in &self.ops {
            e.u32(op.genre());
            match op {
                Op::Feed(b) | Op::Pose(b) | Op::Retract(b) | Op::SetToken(b) => {
                    e.champ(b)?;
                }
                Op::Probe(m)
                | Op::WaitAttention(m)
                | Op::WaitFrontier(m)
                | Op::Epilogue(m)
                | Op::WaitJobEnd(m) => {
                    e.u32(*m);
                }
                Op::SayWriteTimeout(l, c) => {
                    e.u32(*l).u32(*c);
                }
                Op::Adv(ms) => {
                    e.u32(*ms);
                }
                Op::SchedBytes(d, b) => {
                    e.u64(*d).champ(b)?;
                }
                Op::SchedClose(d) | Op::SchedStop(d) => {
                    e.u64(*d);
                }
                Op::StopAfter(n) => {
                    e.u32(*n);
                }
                Op::Jitter(l) => {
                    e.u32(u32::try_from(l.len()).map_err(|_| "trop d'écarts")?);
                    for j in l {
                        e.u32(*j);
                    }
                }
                Op::Tick | Op::Closed | Op::Finish | Op::SayFatal | Op::Observe => {}
            }
        }
        Ok(e.octets())
    }

    /// Relit le format de l'aide C. Une faute de format est une `Err`, jamais un écart.
    pub fn lire(entree: &[u8]) -> Result<Self, String> {
        let mut l = enreg::Lecteur::nouveau(entree);
        let mut durees = [0_u32; 7];
        for d in &mut durees {
            *d = l.u32()?;
        }
        let langue = l.u32()?;
        let debut = l.u64()?;
        let n = l.u32()?;
        let mut ops = Vec::new();
        for _ in 0..n {
            let genre = l.u32()?;
            ops.push(match genre {
                0 => Op::Feed(l.champ()?.to_vec()),
                1 => Op::Tick,
                2 => Op::Closed,
                3 => Op::Pose(l.champ()?.to_vec()),
                4 => Op::Retract(l.champ()?.to_vec()),
                5 => Op::Finish,
                6 => Op::SetToken(l.champ()?.to_vec()),
                7 => Op::Probe(l.u32()?),
                8 => Op::WaitAttention(l.u32()?),
                9 => Op::WaitFrontier(l.u32()?),
                10 => Op::Epilogue(l.u32()?),
                11 => Op::WaitJobEnd(l.u32()?),
                12 => Op::SayFatal,
                13 => Op::SayWriteTimeout(l.u32()?, l.u32()?),
                14 => Op::Adv(l.u32()?),
                15 => {
                    let d = l.u64()?;
                    Op::SchedBytes(d, l.champ()?.to_vec())
                }
                16 => Op::SchedClose(l.u64()?),
                17 => Op::SchedStop(l.u64()?),
                18 => Op::StopAfter(l.u32()?),
                19 => {
                    let nj = l.u32()?;
                    let mut j = Vec::new();
                    for _ in 0..nj {
                        j.push(l.u32()?);
                    }
                    Op::Jitter(j)
                }
                20 => Op::Observe,
                autre => return Err(format!("genre d'appel inconnu : {autre}")),
            });
        }
        l.fin()?;
        Ok(Self {
            durees,
            langue,
            debut,
            ops,
        })
    }
}

// --------------------------------------------------------------------------------------------------------------------- le monde

/// Une arrivée d'octets prévue : sa date et sa place dans la réserve.
#[derive(Debug, Clone, Copy)]
struct Livraison {
    a: u64,
    debut: usize,
    n: usize,
}

/// Tout ce que partagent l'horloge, l'arrêt et la pompe d'un script. `Rc<RefCell<..>>` ICI (un banc) et nulle part dans la bibliothèque :
/// c'est la pompe qui fait avancer l'heure que l'imprimante lit, donc les trois se partagent un état, ce que D19 évite dans le code livré.
#[derive(Debug, Default)]
struct Monde {
    now: u64,
    prevues: Vec<Livraison>,
    reserve: Vec<u8>,
    prochaine: usize,
    fermeture: Option<u64>,
    arret_a: Option<u64>,
    limite_arret: Option<u64>,
    appels_arret: u64,
    appels_pompe: u64,
    appels_pompe_op: u64,
    ecarts: Vec<u32>,
    rang_ecart: usize,
    ferme_un_jour: bool,
    dernier_delai: u32,
    garde: u64,
    /// Une violation de contrat ou une attente sans borne : le script est ABANDONNÉ (l'aide C en meurt aussi).
    faute: Option<String>,
}

type Partage = Rc<RefCell<Monde>>;

impl Monde {
    /// Range une arrivée parmi celles pas encore livrées, APRÈS celles de même date.
    fn prevoir(&mut self, a: u64, octets: &[u8]) -> Result<(), String> {
        if octets.is_empty() {
            return Err("printer : une arrivée vide (la pompe rend 1 pour des octets)".into());
        }
        let debut = self.reserve.len();
        self.reserve.extend_from_slice(octets);
        let mut pos = self.prevues.len();
        while pos > self.prochaine
            && self
                .prevues
                .get(pos.saturating_sub(1))
                .is_some_and(|p| p.a > a)
        {
            pos = pos.saturating_sub(1);
        }
        self.prevues.insert(
            pos,
            Livraison {
                a,
                debut,
                n: octets.len(),
            },
        );
        Ok(())
    }
}

struct HorlogeMonde(Partage);

impl Horloge for HorlogeMonde {
    fn maintenant_ms(&mut self) -> u64 {
        self.0.borrow().now
    }
}

struct ArretMonde(Partage);

impl Arret for ArretMonde {
    fn demande(&mut self) -> bool {
        let mut m = self.0.borrow_mut();
        m.appels_arret = m.appels_arret.saturating_add(1);
        if m.arret_a.is_some_and(|t| m.now >= t) {
            return true;
        }
        m.limite_arret.is_some_and(|l| m.appels_arret > l)
    }
}

/// Le contrat de `m12w_emit_pump` : des octets arrivés (rendus), rien au bout du délai ou sur un signal (le temps a passé), canal fermé.
struct PompeMonde {
    monde: Partage,
    tampon: Vec<u8>,
}

impl Pompe for PompeMonde {
    fn tour(&mut self, delai_ms: u32) -> Tour<'_> {
        let mut m = self.monde.borrow_mut();
        m.appels_pompe = m.appels_pompe.saturating_add(1);
        if m.now > m.garde {
            m.faute.get_or_insert_with(|| {
                "printer : ATTENTE SANS BORNE (l'horloge a dépassé la garde sans verdict)".into()
            });
            return Tour::Ferme;
        }
        m.appels_pompe_op = m.appels_pompe_op.saturating_add(1);
        if m.appels_pompe_op > GARDE_TOURS {
            m.faute.get_or_insert_with(|| {
                "printer : ATTENTE SANS BORNE (trop de tours de pompe dans un appel)".into()
            });
            return Tour::Ferme;
        }
        if delai_ms > PAS_MS {
            m.faute.get_or_insert_with(|| {
                format!("printer : la pompe reçoit {delai_ms} ms, hors de 0..{PAS_MS} (contrat violé par le Rust)")
            });
            return Tour::Ferme;
        }
        m.dernier_delai = delai_ms;
        if m.ferme_un_jour {
            return Tour::Ferme;
        }
        let horizon = m.now.saturating_add(u64::from(delai_ms));
        if let Some(d) = m.prevues.get(m.prochaine).copied()
            && d.a <= horizon
        {
            m.prochaine = m.prochaine.saturating_add(1);
            if d.a > m.now {
                m.now = d.a;
            }
            let fin = d.debut.saturating_add(d.n);
            self.tampon.clear();
            if let Some(octets) = m.reserve.get(d.debut..fin) {
                self.tampon.extend_from_slice(octets);
            }
            return Tour::Octets(&self.tampon);
        }
        if m.prochaine >= m.prevues.len()
            && let Some(f) = m.fermeture
            && f <= horizon
        {
            if f > m.now {
                m.now = f;
            }
            m.ferme_un_jour = true;
            return Tour::Ferme;
        }
        let mut avance = 0_u64;
        if delai_ms > 0 {
            avance = u64::from(delai_ms);
            if !m.ecarts.is_empty() {
                let rang = m.rang_ecart.checked_rem(m.ecarts.len()).unwrap_or(0);
                m.rang_ecart = m.rang_ecart.saturating_add(1);
                let j = m.ecarts.get(rang).copied().unwrap_or(0);
                let v = j >> 2;
                match j & 3 {
                    1 => {
                        avance =
                            1_u64.saturating_add(u64::from(v.checked_rem(delai_ms).unwrap_or(0)));
                    }
                    2 => {
                        avance = u64::from(delai_ms).saturating_add(u64::from(v % 151));
                    }
                    _ => {}
                }
            }
        }
        m.now = m.now.saturating_add(avance);
        Tour::Rien
    }
}

// --------------------------------------------------------------------------------------------------------------------- l'état

fn vue(e: &mut enreg::Ecrivain, v: &Vue) -> Result<(), String> {
    e.u32(u32::from(v.actif))
        .champ(v.raison.as_bytes())?
        .champ(v.texte.as_bytes())?;
    Ok(())
}

fn option_champ(e: &mut enreg::Ecrivain, c: Option<&[u8]>) -> Result<(), String> {
    match c {
        Some(c) => {
            e.u32(1).champ(c)?;
        }
        None => {
            e.u32(0);
        }
    }
    Ok(())
}

/// L'état observable, dans l'ordre exact de `put_state` de l'aide C.
fn etat(e: &mut enreg::Ecrivain, m: &Monde, o: &Observation) -> Result<(), String> {
    e.u64(m.now).u64(m.appels_pompe).u64(m.appels_arret);
    e.u32(u32::try_from(m.prochaine).map_err(|_| "prochaine")?);
    e.u32(u32::from(m.ferme_un_jour)).u32(m.dernier_delai);
    e.u32(u32::try_from(o.posees.len()).map_err(|_| "posees")?);
    for p in &o.posees {
        e.champ(p.as_bytes())?;
    }
    vue(e, &o.montre)?;
    e.u32(u32::from(o.info_posee));
    e.u32(u32::from(o.en_attente.is_some()));
    if let Some(v) = &o.en_attente {
        vue(e, v)?;
    }
    e.u32(u32::from(o.ferme)).u64(o.derniere_ecriture_ms);
    e.u32(u32::from(o.a_ecrit)).u32(o.lignes);
    e.u32(u32::from(o.plafond_dit)).u32(u32::from(o.refus_dit));
    e.u32(u32::from(o.ignore.is_some()));
    if let Some((code, ligne)) = o.ignore {
        e.u32(code).u32(ligne.numero());
    }
    e.u64(o.stats.differes)
        .u64(o.stats.supprimes)
        .u64(o.stats.refuses);
    e.u32(u32::from(o.preuve == Preuve::Echo));
    option_champ(e, o.jeton.as_deref())?;
    e.u32(u32::from(o.echo_vu)).u32(u32::from(o.trame_vue));
    e.u64(o.echo_autre);
    e.u32(o.att_classe.numero()).champ(o.att_texte.as_bytes())?;
    e.u32(u32::from(o.sonde_info));
    e.u32(u32::from(o.epi_marque)).u64(o.epi_ms);
    e.u64(o.progres_ms).u64(o.trames_avant).u64(o.trames_apres);
    e.u32(o.verdict).u32(o.annule_par.numero());
    e.u32(u32::from(o.fatal_dit));
    e.u64(o.analyseur.trames)
        .u64(o.analyseur.mal_formees)
        .u64(o.analyseur.lignes_jetees);
    e.u32(u32::from(o.a_repondu)).u32(u32::from(o.fatale));
    option_champ(e, o.jeton_a_ecrire.as_deref())?;
    Ok(())
}

// --------------------------------------------------------------------------------------------------------------------- jouer

fn langue_de(n: u32) -> Result<Langue, String> {
    match n {
        0 => Ok(Langue::En),
        1 => Ok(Langue::Fr),
        _ => Err("printer : langue hors de l'énumération".into()),
    }
}

fn sans_nul(b: &[u8]) -> Result<&[u8], String> {
    if b.contains(&0) {
        Err("printer : un NUL dans une chaîne C (le générateur n'en tire pas)".into())
    } else {
        Ok(b)
    }
}

/// Un code de retour signé du C (`-1`) écrit comme l'aide : l'`int` lu comme `u32`.
fn signe(code: i32) -> u32 {
    u32::from_ne_bytes(code.to_ne_bytes())
}

/// Joue un script sur `m12w_core::printer` avec la preuve donnée, et rend la sortie au format de l'aide C.
pub fn jouer(script: &Script, preuve: Preuve) -> Result<Vec<u8>, String> {
    let mut durees = Durees::defauts();
    for (delai, ms) in DELAIS.iter().zip(script.durees) {
        if ms > DUREE_MAX {
            return Err("printer : durée hors d'un int".into());
        }
        durees = durees.avec(*delai, Duree::depuis_ms(ms));
    }
    let monde: Partage = Rc::new(RefCell::new(Monde {
        now: script.debut,
        ..Monde::default()
    }));
    let mut imp = Imprimante::avec_preuve(
        durees,
        langue_de(script.langue)?,
        preuve,
        HorlogeMonde(Rc::clone(&monde)),
        Vec::<u8>::new(),
    );
    let mut pompe = PompeMonde {
        monde: Rc::clone(&monde),
        tampon: Vec::new(),
    };
    let mut arret = ArretMonde(Rc::clone(&monde));
    let mut sortie = enreg::Ecrivain::default();
    let mut rendu = 0_usize;
    for op in &script.ops {
        {
            let mut m = monde.borrow_mut();
            m.appels_pompe_op = 0;
            m.garde = m.now.saturating_add(GARDE_MS);
        }
        let mut sans_pompe = SansPompe;
        let mut sans_arret = SansArret;
        // Le mode d'une attente : bit 0 = pas de pompe (le NULL du C), bit 1 = pas d'arrêt.
        macro_rules! attente {
            ($mode:expr, $methode:ident, $numero:expr) => {{
                let p: &mut dyn Pompe = if $mode & 1 != 0 {
                    &mut sans_pompe
                } else {
                    &mut pompe
                };
                let a: &mut dyn Arret = if $mode & 2 != 0 {
                    &mut sans_arret
                } else {
                    &mut arret
                };
                $numero(imp.$methode(p, a))
            }};
        }
        let rc: u32 = match op {
            Op::Feed(b) => {
                imp.alimenter(b);
                0
            }
            Op::Tick => {
                imp.tick();
                0
            }
            Op::Closed => {
                imp.fermer();
                0
            }
            Op::Pose(r) => signe(imp.poser(sans_nul(r)?).code()),
            Op::Retract(r) => {
                imp.retirer(sans_nul(r)?);
                0
            }
            Op::Finish => {
                imp.terminer();
                0
            }
            Op::SetToken(t) => match imp.imposer_jeton(sans_nul(t)?) {
                Ok(()) => 0,
                Err(_) => signe(-1),
            },
            Op::Probe(mode) => attente!(*mode, sonder, |r: m12w_core::printer::Sonde| r.numero()),
            Op::WaitAttention(mode) => attente!(
                *mode,
                attendre_intervention,
                |r: m12w_core::printer::Attente| r.numero()
            ),
            Op::WaitFrontier(mode) => attente!(
                *mode,
                attendre_frontiere,
                |r: m12w_core::printer::Attente| r.numero()
            ),
            Op::WaitJobEnd(mode) => attente!(
                *mode,
                attendre_fin_de_travail,
                |r: m12w_core::printer::FinDeTravail| r.numero()
            ),
            Op::Epilogue(mode) => {
                let p: &mut dyn Pompe = if mode & 1 != 0 {
                    &mut sans_pompe
                } else {
                    &mut pompe
                };
                imp.epilogue_ecrit(p);
                0
            }
            Op::SayFatal => {
                imp.dire_fatal();
                0
            }
            Op::SayWriteTimeout(limite, fermeture) => {
                // Le C lit l'`int` : une limite négative s'écrit « 0 ms ». `Duree` est non signée, la conversion est ici.
                let limite = u32::try_from(i32::from_ne_bytes(limite.to_ne_bytes())).unwrap_or(0);
                imp.dire_ecriture_expiree(Duree::depuis_ms(limite), *fermeture != 0);
                0
            }
            Op::Adv(ms) => {
                let mut m = monde.borrow_mut();
                m.now = m.now.saturating_add(u64::from(*ms));
                0
            }
            Op::SchedBytes(delai, b) => {
                let mut m = monde.borrow_mut();
                let a = m.now.saturating_add(*delai);
                m.prevoir(a, b)?;
                0
            }
            Op::SchedClose(delai) => {
                let mut m = monde.borrow_mut();
                m.fermeture = Some(m.now.saturating_add(*delai));
                0
            }
            Op::SchedStop(delai) => {
                let mut m = monde.borrow_mut();
                m.arret_a = Some(m.now.saturating_add(*delai));
                0
            }
            Op::StopAfter(n) => {
                let mut m = monde.borrow_mut();
                m.limite_arret = Some(m.appels_arret.saturating_add(u64::from(*n)));
                0
            }
            Op::Jitter(liste) => {
                let mut m = monde.borrow_mut();
                m.ecarts.clone_from(liste);
                m.rang_ecart = 0;
                0
            }
            Op::Observe => 0,
        };
        if let Some(f) = monde.borrow_mut().faute.take() {
            return Err(f);
        }
        let journal = imp.journal();
        let nouveau = journal.get(rendu..).unwrap_or_default().to_vec();
        rendu = journal.len();
        sortie.u32(rc).champ(&nouveau)?;
        etat(&mut sortie, &monde.borrow(), &imp.observer())?;
    }
    Ok(sortie.octets())
}

// --------------------------------------------------------------------------------------------------------------------- lire une sortie

/// Un champ nommé de la sortie d'un appel, avec sa valeur lisible.
type Champ = (&'static str, String);

fn nombre(l: &mut enreg::Lecteur, nom: &'static str, v: &mut Vec<Champ>) -> Result<u32, String> {
    let n = l.u32()?;
    v.push((nom, n.to_string()));
    Ok(n)
}

fn grand(l: &mut enreg::Lecteur, nom: &'static str, v: &mut Vec<Champ>) -> Result<(), String> {
    v.push((nom, l.u64()?.to_string()));
    Ok(())
}

fn octets_nommes(
    l: &mut enreg::Lecteur,
    nom: &'static str,
    v: &mut Vec<Champ>,
) -> Result<(), String> {
    v.push((nom, echapper(l.champ()?)));
    Ok(())
}

fn vue_nommee(
    l: &mut enreg::Lecteur,
    noms: [&'static str; 3],
    v: &mut Vec<Champ>,
) -> Result<(), String> {
    let [actif, raison, texte] = noms;
    nombre(l, actif, v)?;
    octets_nommes(l, raison, v)?;
    octets_nommes(l, texte, v)
}

/// La relecture, champ par champ et dans l'ordre, de ce que [`etat`] écrit (et de `put_state` du C) : sert à décrire une sortie et à
/// dire QUEL champ de QUEL appel diffère.
fn champs_de_sortie(sortie: &[u8]) -> Result<Vec<Vec<Champ>>, String> {
    let mut l = enreg::Lecteur::nouveau(sortie);
    let mut appels = Vec::new();
    while l.fin().is_err() {
        let mut v: Vec<Champ> = Vec::new();
        nombre(&mut l, "rc", &mut v)?;
        octets_nommes(&mut l, "stderr", &mut v)?;
        grand(&mut l, "horloge", &mut v)?;
        grand(&mut l, "tours_de_pompe", &mut v)?;
        grand(&mut l, "appels_d_arret", &mut v)?;
        nombre(&mut l, "arrivees_livrees", &mut v)?;
        nombre(&mut l, "ferme_un_jour", &mut v)?;
        nombre(&mut l, "dernier_delai", &mut v)?;
        let posees = nombre(&mut l, "posees", &mut v)?;
        for _ in 0..posees {
            octets_nommes(&mut l, "posee", &mut v)?;
        }
        vue_nommee(
            &mut l,
            ["montre.actif", "montre.raison", "montre.texte"],
            &mut v,
        )?;
        nombre(&mut l, "info_posee", &mut v)?;
        if nombre(&mut l, "en_attente", &mut v)? != 0 {
            vue_nommee(
                &mut l,
                ["attente.actif", "attente.raison", "attente.texte"],
                &mut v,
            )?;
        }
        nombre(&mut l, "ferme", &mut v)?;
        grand(&mut l, "derniere_ecriture_ms", &mut v)?;
        nombre(&mut l, "a_ecrit", &mut v)?;
        nombre(&mut l, "lignes", &mut v)?;
        nombre(&mut l, "plafond_dit", &mut v)?;
        nombre(&mut l, "refus_dit", &mut v)?;
        if nombre(&mut l, "ignore", &mut v)? != 0 {
            nombre(&mut l, "ignore.code", &mut v)?;
            nombre(&mut l, "ignore.ligne", &mut v)?;
        }
        grand(&mut l, "differes", &mut v)?;
        grand(&mut l, "supprimes", &mut v)?;
        grand(&mut l, "refuses", &mut v)?;
        nombre(&mut l, "preuve_echo", &mut v)?;
        if nombre(&mut l, "jeton_arme", &mut v)? != 0 {
            octets_nommes(&mut l, "jeton", &mut v)?;
        }
        nombre(&mut l, "echo_vu", &mut v)?;
        nombre(&mut l, "trame_vue", &mut v)?;
        grand(&mut l, "echo_autre", &mut v)?;
        nombre(&mut l, "att_classe", &mut v)?;
        octets_nommes(&mut l, "att_texte", &mut v)?;
        nombre(&mut l, "sonde_info", &mut v)?;
        nombre(&mut l, "epi_marque", &mut v)?;
        grand(&mut l, "epi_ms", &mut v)?;
        grand(&mut l, "progres_ms", &mut v)?;
        grand(&mut l, "trames_avant", &mut v)?;
        grand(&mut l, "trames_apres", &mut v)?;
        nombre(&mut l, "verdict", &mut v)?;
        nombre(&mut l, "annule_par", &mut v)?;
        nombre(&mut l, "fatal_dit", &mut v)?;
        grand(&mut l, "analyseur.trames", &mut v)?;
        grand(&mut l, "analyseur.mal_formees", &mut v)?;
        grand(&mut l, "analyseur.lignes_jetees", &mut v)?;
        nombre(&mut l, "a_repondu", &mut v)?;
        nombre(&mut l, "fatale", &mut v)?;
        if nombre(&mut l, "jeton_a_ecrire", &mut v)? != 0 {
            octets_nommes(&mut l, "jeton_ecrit", &mut v)?;
        }
        appels.push(v);
    }
    Ok(appels)
}

/// QUEL appel et QUEL champ diffèrent : le premier appel dont les champs ne sont pas identiques, avec chaque champ qui change (C puis
/// Rust). Sert aux rapports d'écart (`mod.rs`) ; `None` si l'une des sorties ne se relit pas ou si elles sont identiques.
pub fn expliquer(entree: &[u8], c: &[u8], rust: &[u8]) -> Option<String> {
    let script = Script::lire(entree).ok();
    let (cc, rr) = match (champs_de_sortie(c), champs_de_sortie(rust)) {
        (Ok(cc), Ok(rr)) => (cc, rr),
        (Err(e), _) => return Some(format!("la sortie du C ne se relit pas : {e}")),
        (_, Err(e)) => return Some(format!("la sortie du Rust ne se relit pas : {e}")),
    };
    for k in 0..cc.len().max(rr.len()) {
        let (a, b) = (cc.get(k), rr.get(k));
        if a == b {
            continue;
        }
        let nom = script
            .as_ref()
            .and_then(|s| s.ops.get(k))
            .map_or_else(String::new, |op| {
                format!(" ({} {})", op.nom(), op.arguments())
            });
        let (Some(a), Some(b)) = (a, b) else {
            return Some(format!(
                "l'appel {k}{nom} : {} appel(s) rendu(s) par le C, {} par le Rust",
                cc.len(),
                rr.len()
            ));
        };
        let mut t = format!("l'appel {k}{nom} diffère :");
        for (x, y) in a.iter().zip(b) {
            if x != y {
                t.push_str(&format!(" {} C={} Rust={} ;", x.0, x.1, y.1));
            }
        }
        if a.len() != b.len() {
            t.push_str(&format!(
                " {} champ(s) pour le C, {} pour le Rust",
                a.len(),
                b.len()
            ));
        }
        return Some(t);
    }
    None
}

fn decrire_entree(entree: &[u8]) -> String {
    let Ok(s) = Script::lire(entree) else {
        return "(illisible)".into();
    };
    let mut t = format!(
        "durées {:?} ms, langue {}, départ {} ; {} appel(s) :",
        s.durees,
        if s.langue == 0 { "en" } else { "fr" },
        s.debut,
        s.ops.len()
    );
    for (k, op) in s.ops.iter().enumerate().take(40) {
        t.push_str(&format!(" #{k} {} {};", op.nom(), op.arguments()));
    }
    if s.ops.len() > 40 {
        t.push_str(&format!(" … ({} autres)", s.ops.len().saturating_sub(40)));
    }
    t
}

/// Un résumé par appel (code de retour, ce qui est écrit sur `stderr`, l'horloge et les tours de pompe) : de quoi aligner les deux
/// sorties d'un écart. Le détail champ par champ est dans l'« explication » du rapport.
fn decrire_sortie(sortie: &[u8]) -> String {
    let Ok(appels) = champs_de_sortie(sortie) else {
        return "(illisible)".into();
    };
    let valeur = |a: &[Champ], nom: &str| {
        a.iter()
            .find(|(n, _)| *n == nom)
            .map_or_else(String::new, |(_, v)| v.clone())
    };
    let mut t = format!("{} appel(s) :", appels.len());
    for (k, a) in appels.iter().enumerate().take(40) {
        t.push_str(&format!(
            " #{k} rc {} stderr {} horloge {} tours {};",
            valeur(a, "rc"),
            valeur(a, "stderr"),
            valeur(a, "horloge"),
            valeur(a, "tours_de_pompe")
        ));
    }
    if appels.len() > 40 {
        t.push_str(&format!(" … ({} autres)", appels.len().saturating_sub(40)));
    }
    t
}

// --------------------------------------------------------------------------------------------------------------------- corpus réel

/// Le jeton de la PREMIÈRE ligne `@PJL ECHO <jeton>` des octets, s'il y en a une.
fn jeton_d_echo(octets: &[u8]) -> Option<Vec<u8>> {
    const CLE: &[u8] = b"@PJL ECHO ";
    let i = octets.windows(CLE.len()).position(|w| w == CLE)?;
    let reste = octets.get(i.checked_add(CLE.len())?..)?;
    let jeton: Vec<u8> = reste
        .iter()
        .copied()
        .take_while(|&o| o != b'\r' && o != b'\n' && o != 0x0C)
        .collect();
    (!jeton.is_empty()).then_some(jeton)
}

const JETON_PAR_DEFAUT: &[u8] = b"m12w-jeton-0001";
/// Une heure de départ qui n'est pas 0 : une horloge qui commence à zéro cache les différences de signe et de débordement.
const DEPART: u64 = 123_456_789;
/// Des durées courtes : les échéances tombent DANS la chronologie réelle (un JOB END à 6,9 s, une sonde à 5 s).
const DUREES_COURTES: [u32; 7] = [800, 2500, 3000, 3000, 400, 1500, 120];

/// Une conversation complète sur des arrivées datées : le jeton, les arrivées prévues, la sonde, l'attente, (la frontière), l'épilogue,
/// l'attente du JOB END, la fin du travail.
fn vie_complete(
    arrivees: &[(u64, Vec<u8>)],
    jeton: &[u8],
    frontiere: bool,
    durees: Option<[u32; 7]>,
) -> Script {
    let mut s = Script::nouveau(DEPART);
    if let Some(d) = durees {
        s.durees = d;
    }
    s.ajouter(Op::SetToken(jeton.to_vec()));
    for (ms, octets) in arrivees {
        s.ajouter(Op::SchedBytes(*ms, octets.clone()));
    }
    s.ajouter(Op::Probe(0)).ajouter(Op::WaitAttention(0));
    if frontiere {
        s.ajouter(Op::WaitFrontier(0));
    }
    s.ajouter(Op::Epilogue(0))
        .ajouter(Op::WaitJobEnd(0))
        .ajouter(Op::Finish);
    s
}

fn corpus_reel(racine: &Path) -> Result<CorpusReel, String> {
    let mut sortie: CorpusReel = Vec::new();
    let mut ajouter = |etiquette: String, s: &Script| -> Result<(), String> {
        sortie.push((etiquette, s.octets()?));
        Ok(())
    };
    for b in retour_reel::brutes(racine)? {
        let jeton = jeton_d_echo(&b.octets).unwrap_or_else(|| JETON_PAR_DEFAUT.to_vec());
        // 1. le tout d'un bloc dans le puits, puis la fin du travail.
        let mut s = Script::nouveau(DEPART);
        s.ajouter(Op::SetToken(jeton.clone()))
            .ajouter(Op::Feed(b.octets.clone()))
            .ajouter(Op::Observe)
            .ajouter(Op::Finish);
        ajouter(format!("{} d'un bloc dans le puits", b.nom), &s)?;
        // 2. octet par octet, le temps passant (l'anti-rebond).
        let mut s = Script::nouveau(DEPART);
        s.ajouter(Op::SetToken(jeton.clone()));
        for o in &b.octets {
            s.ajouter(Op::Feed(vec![*o])).ajouter(Op::Adv(7));
        }
        s.ajouter(Op::Finish);
        ajouter(format!("{} octet par octet", b.nom), &s)?;
        // 3. toute la vie d'un travail : la capture arrive d'un bloc 300 ms après le début.
        ajouter(
            format!("{} vie complète, durées du C", b.nom),
            &vie_complete(&[(300, b.octets.clone())], &jeton, false, None),
        )?;
        ajouter(
            format!("{} vie complète, durées courtes, frontière", b.nom),
            &vie_complete(
                &[(300, b.octets.clone())],
                &jeton,
                true,
                Some(DUREES_COURTES),
            ),
        )?;
    }
    for c in retour_reel::chronologies(racine)? {
        let jeton = c
            .arrivees
            .iter()
            .find_map(|(_, o)| jeton_d_echo(o))
            .unwrap_or_else(|| JETON_PAR_DEFAUT.to_vec());
        for (frontiere, durees, nom) in [
            (false, None, "durées du C"),
            (true, None, "durées du C, frontière"),
            (false, Some(DUREES_COURTES), "durées courtes"),
            (true, Some(DUREES_COURTES), "durées courtes, frontière"),
        ] {
            ajouter(
                format!("{} (heures réelles), {nom}", c.nom),
                &vie_complete(&c.arrivees, &jeton, frontiere, durees),
            )?;
        }
        // Les arrivées REJOUÉES dans le puits aux dates réelles, sans attente : le chemin de l'anti-rebond pur.
        let mut s = Script::nouveau(DEPART);
        s.ajouter(Op::SetToken(jeton));
        let mut avant = 0_u64;
        for (ms, octets) in &c.arrivees {
            let dt = ms.saturating_sub(avant);
            s.ajouter(Op::Adv(u32::try_from(dt).map_err(|_| "écart de temps")?))
                .ajouter(Op::Feed(octets.clone()));
            avant = *ms;
        }
        s.ajouter(Op::Closed).ajouter(Op::Finish);
        ajouter(format!("{} (heures réelles) dans le puits", c.nom), &s)?;
    }
    Ok(sortie)
}

#[cfg(test)]
mod tests {
    use super::*;

    const TOK: &[u8] = b"m12w-jeton-0001";
    const ECHO: &[u8] = b"@PJL ECHO m12w-jeton-0001\r\n\x0c";
    const ETAT_41102: &[u8] =
        b"@PJL INFO STATUS\r\nCODE=41102\r\nDISPLAY=\"Normal\"\r\nONLINE=FALSE\r\n\x0c";
    const REPOS: &[u8] = b"@PJL INFO STATUS\r\nCODE=10209\r\nONLINE=TRUE\r\n\x0c";
    const FIN_OK: &[u8] = b"@PJL USTATUS JOB\r\nEND\r\nRESULT=OK\r\nPAGES=1\r\n\x0c";

    fn racine() -> std::path::PathBuf {
        std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
    }

    fn script(ops: Vec<Op>) -> Script {
        let mut s = Script::nouveau(1000);
        s.ops = ops;
        s
    }

    /// Le dernier appel d'une sortie, champ par champ.
    fn dernier(sortie: &[u8]) -> Result<Vec<Champ>, String> {
        champs_de_sortie(sortie)?
            .pop()
            .ok_or_else(|| "aucun appel".to_string())
    }

    fn valeur(a: &[Champ], nom: &str) -> Result<String, String> {
        a.iter()
            .find(|(n, _)| *n == nom)
            .map(|(_, v)| v.clone())
            .ok_or_else(|| format!("champ {nom} absent"))
    }

    #[test]
    fn un_script_fait_l_aller_retour_avec_tous_les_genres() -> Result<(), String> {
        let mut s = Script::nouveau(42);
        s.langue = 0;
        s.durees = [1, 2, 3, 4, 5, 6, 7];
        for op in [
            Op::Feed(b"ab".to_vec()),
            Op::Tick,
            Op::Closed,
            Op::Pose(b"cover-open".to_vec()),
            Op::Retract(b"x".to_vec()),
            Op::Finish,
            Op::SetToken(TOK.to_vec()),
            Op::Probe(3),
            Op::WaitAttention(1),
            Op::WaitFrontier(2),
            Op::Epilogue(1),
            Op::WaitJobEnd(0),
            Op::SayFatal,
            Op::SayWriteTimeout(u32::MAX, 1),
            Op::Adv(9),
            Op::SchedBytes(5, b"zz".to_vec()),
            Op::SchedClose(6),
            Op::SchedStop(7),
            Op::StopAfter(8),
            Op::Jitter(vec![1, 2, 3]),
            Op::Observe,
        ] {
            s.ajouter(op);
        }
        let genres: Vec<u32> = s.ops.iter().map(Op::genre).collect();
        assert_eq!(genres, (0..=20).collect::<Vec<u32>>());
        assert_eq!(Script::lire(&s.octets()?)?, s);
        Ok(())
    }

    #[test]
    fn un_script_mal_forme_est_une_faute() -> Result<(), String> {
        let mut octets = script(vec![Op::Observe]).octets()?;
        octets.push(0);
        assert!(Script::lire(&octets).is_err()); // un octet en trop
        let mut octets = script(vec![Op::Observe]).octets()?;
        octets.truncate(octets.len().saturating_sub(1));
        assert!(Script::lire(&octets).is_err()); // tronqué
        let mut s = script(vec![]);
        s.durees = [DUREE_MAX.saturating_add(1), 0, 0, 0, 0, 0, 0];
        assert!(jouer(&s, Preuve::Echo).is_err()); // une durée hors d'un int
        Ok(())
    }

    #[test]
    fn la_sonde_repond_a_l_ecoute_de_l_echo_au_bon_moment() -> Result<(), String> {
        let sortie = jouer(
            &script(vec![
                Op::SetToken(TOK.to_vec()),
                Op::SchedBytes(300, ECHO.to_vec()),
                Op::Probe(0),
            ]),
            Preuve::Echo,
        )?;
        let a = dernier(&sortie)?;
        assert_eq!(valeur(&a, "rc")?, "0"); // Repond
        assert_eq!(valeur(&a, "horloge")?, "1300"); // 1000 + 300 : la pompe a avancé l'heure jusqu'à l'arrivée
        assert_eq!(valeur(&a, "echo_vu")?, "1");
        assert_eq!(valeur(&a, "a_repondu")?, "1");
        Ok(())
    }

    #[test]
    fn les_deux_preuves_ne_jugent_pas_pareil() -> Result<(), String> {
        // Une trame d'état seule, pas d'écho : la variante TRAME répond, la variante ÉCHO se tait jusqu'à l'échéance dure.
        let ops = vec![
            Op::SetToken(TOK.to_vec()),
            Op::SchedBytes(100, REPOS.to_vec()),
            Op::Probe(0),
        ];
        let echo = dernier(&jouer(&script(ops.clone()), Preuve::Echo)?)?;
        let trame = dernier(&jouer(&script(ops), Preuve::Trame)?)?;
        assert_eq!(valeur(&trame, "rc")?, "0"); // Repond
        assert_eq!(valeur(&trame, "horloge")?, "1100");
        assert_eq!(valeur(&echo, "rc")?, "2"); // Silence
        assert_eq!(valeur(&echo, "horloge")?, "46000"); // 1000 + les 45 000 ms de la sonde
        assert!(valeur(&echo, "stderr")?.contains("ERROR"));
        Ok(())
    }

    #[test]
    fn les_arrivees_de_meme_date_gardent_l_ordre_d_envoi() -> Result<(), String> {
        let mut m = Monde::default();
        m.prevoir(10, b"a")?;
        m.prevoir(5, b"b")?;
        m.prevoir(10, b"c")?;
        m.prevoir(7, b"d")?;
        let ordre: Vec<(u64, u8)> = m
            .prevues
            .iter()
            .map(|p| (p.a, m.reserve.get(p.debut).copied().unwrap_or(0)))
            .collect();
        assert_eq!(ordre, [(5, b'b'), (7, b'd'), (10, b'a'), (10, b'c')]);
        assert!(m.prevoir(1, b"").is_err()); // une arrivée vide n'existe pas
        Ok(())
    }

    #[test]
    fn une_attente_sans_borne_est_une_faute_pas_un_blocage() {
        // Une attente de 2^31 - 1 ms (la fin du travail et son plafond) et rien qui arrive jamais : la garde de 40 000 s coupe, comme
        // celle de l'aide C, au lieu de tourner indéfiniment.
        let mut s = script(vec![Op::Epilogue(0), Op::WaitJobEnd(0)]);
        s.durees = [5000, 45000, 5000, DUREE_MAX, 5000, DUREE_MAX, 500];
        let r = jouer(&s, Preuve::Echo);
        assert!(
            r.as_ref().is_err_and(|e| e.contains("SANS BORNE")),
            "{:?}",
            r.map(|o| o.len())
        );
    }

    #[test]
    fn un_arret_demande_a_une_date_est_vu_a_un_pas_pres() -> Result<(), String> {
        let sortie = jouer(
            &script(vec![
                Op::SchedStop(1000),
                Op::SetToken(TOK.to_vec()),
                Op::Probe(0),
            ]),
            Preuve::Echo,
        )?;
        let a = dernier(&sortie)?;
        assert_eq!(valeur(&a, "rc")?, "3"); // Arrete
        // Vu au premier tour dont l'heure atteint la date : jamais plus de PAS_MS après.
        let horloge: u64 = valeur(&a, "horloge")?.parse().map_err(|_| "horloge")?;
        assert!(
            (2000..2000 + u64::from(PAS_MS)).contains(&horloge),
            "{horloge}"
        );
        Ok(())
    }

    #[test]
    fn la_fermeture_attend_la_derniere_arrivee() -> Result<(), String> {
        let sortie = jouer(
            &script(vec![
                Op::SetToken(TOK.to_vec()),
                Op::SchedClose(50),
                Op::SchedBytes(200, ECHO.to_vec()),
                Op::Probe(0),
            ]),
            Preuve::Echo,
        )?;
        let a = dernier(&sortie)?;
        // La fermeture prévue à +50 ne passe qu'APRÈS les arrivées encore à livrer : l'écho de +200 est lu d'abord.
        assert_eq!(valeur(&a, "rc")?, "0");
        assert_eq!(valeur(&a, "echo_vu")?, "1");
        Ok(())
    }

    #[test]
    fn la_sortie_se_relit_champ_par_champ_et_l_explication_nomme_le_champ() -> Result<(), String> {
        let ops = vec![Op::Pose(b"cover-open".to_vec()), Op::Observe];
        let entree = script(ops).octets()?;
        let c = jouer(&Script::lire(&entree)?, Preuve::Echo)?;
        assert_eq!(champs_de_sortie(&c)?.len(), 2);
        assert_eq!(expliquer(&entree, &c, &c), None);
        // Le code de retour de l'appel 0 (le premier octet de la sortie) retourné : l'explication dit l'appel et le champ.
        let mut rust = c.clone();
        if let Some(o) = rust.first_mut() {
            *o ^= 1;
        }
        let x = expliquer(&entree, &c, &rust).ok_or("pas d'explication")?;
        assert!(x.contains("l'appel 0 (POSE"), "{x}");
        assert!(x.contains("rc C=0 Rust=1"), "{x}");
        // Une sortie qui ne se relit plus (tronquée) est dite telle, jamais un silence.
        let courte = rust.get(..rust.len().saturating_sub(3)).unwrap_or_default();
        let y = expliquer(&entree, &c, courte).ok_or("pas d'explication")?;
        assert!(y.contains("ne se relit pas"), "{y}");
        Ok(())
    }

    #[test]
    fn le_jeton_de_la_capture_est_celui_de_son_echo() {
        assert_eq!(
            jeton_d_echo(b"xx@PJL ECHO abc-1\r\n\x0c"),
            Some(b"abc-1".to_vec())
        );
        assert_eq!(jeton_d_echo(b"@PJL INFO STATUS\r\n"), None);
        assert_eq!(jeton_d_echo(b"@PJL ECHO \r\n"), None);
    }

    #[test]
    fn chaque_cas_du_corpus_reel_se_joue_dans_les_deux_variantes() -> Result<(), String> {
        let corpus = corpus_reel(&racine())?;
        assert!(corpus.len() > 40, "{} cas", corpus.len());
        for (etiquette, entree) in &corpus {
            for preuve in [Preuve::Echo, Preuve::Trame] {
                jouer(&Script::lire(entree)?, preuve)
                    .map_err(|e| format!("{etiquette} ({preuve:?}) : {e}"))?;
            }
        }
        Ok(())
    }

    #[test]
    fn la_vie_complete_d_un_travail_reel_se_termine_par_un_job_end_ok() -> Result<(), String> {
        let sortie = jouer(
            &script(vec![
                Op::SetToken(TOK.to_vec()),
                Op::SchedBytes(100, ECHO.to_vec()),
                Op::SchedBytes(150, ETAT_41102.to_vec()),
                Op::SchedBytes(20_000, REPOS.to_vec()),
                Op::Probe(0),
                Op::WaitAttention(0),
                Op::Epilogue(0),
                Op::SchedBytes(700, FIN_OK.to_vec()),
                Op::WaitJobEnd(0),
                Op::Finish,
            ]),
            Preuve::Echo,
        )?;
        let appels = champs_de_sortie(&sortie)?;
        // WAIT_JOB_END est le 9e appel (indice 8) : 0 = Fait (`RESULT=OK`).
        let fin = appels.get(8).ok_or("pas de WAIT_JOB_END")?;
        assert_eq!(valeur(fin, "rc")?, "0");
        assert_eq!(valeur(fin, "verdict")?, "1");
        Ok(())
    }

    #[test]
    fn la_description_ne_panique_pas_sur_n_importe_quoi() {
        for octets in [&b""[..], b"\x01", &[0xFF; 64], &[0; 60]] {
            let _ = decrire_entree(octets);
            let _ = decrire_sortie(octets);
            let _ = expliquer(octets, octets, b"");
        }
    }
}
