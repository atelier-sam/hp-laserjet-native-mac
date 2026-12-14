//! LE TRANSPORT : la moitié de `src/emit.c` que [`crate::flux`] laisse de côté (P3.5b, ratification D22) : écrire sur un tuyau qui
//! n'avale pas, surveiller le canal retour pendant ce temps, tenir les bornes de durée, abandonner sur panne, s'arrêter sur SIGTERM.
//!
//! POURQUOI ici et pas dans `m12w-sys`. Cette boucle est la partie du filtre où se cachent les défauts (le C ne la testait qu'en dormant,
//! ~18 bornes jouées en temps réel). Elle est écrite contre le trait SÛR [`Systeme`] de `m12w-sys` : `m12w-core` reste `forbid(unsafe_code)`,
//! et les tests la jouent sur un faux système scripté dont l'horloge n'avance que lorsqu'un `poll` attend (`transport/faux.rs`) : une borne de
//! dix minutes se vérifie à la milliseconde, sans dormir. Que le faux système ressemble au vrai est la preuve du banc de bout en bout (D23).
//!
//! CE QUE C'EST, point par point, par rapport au C :
//! - [`Transport::ecrire_tout`] est `write_all` + `emit_write` + `send_preamble` : `poll` sur la sortie (et le canal retour s'il y en a un),
//!   morceaux de [`ECRITURE_MAX`] (512 octets, atomiques sur un tuyau), le délai de `poll` est le plus court de [`POLL_MS`], de ce qu'il reste
//!   de chaque échéance et de [`ABANDON_MS`] (quand l'abandon est armé) ;
//! - `stall_ms` (aucun octet accepté pendant ce délai) et `close_ms` (l'épilogue entier) ne se jugent QUE quand la sortie n'avance pas
//!   (`blocked_stop`) : un backend lent mais vivant n'est pas en panne ;
//! - SIGTERM : rien de ce tampon n'est parti, on s'arrête dès que le backend n'avale pas ; une partie est partie, on finit le morceau tant
//!   que le backend avale et on ne renonce qu'après [`GRACE_ARRET_MS`] sans un octet de progrès (le flux est alors coupé) ;
//! - le préambule peut être coupé en DEUX autour de la porte (P2) : la 1re moitié porte la ligne d'écho de plus que HP, la porte attend que
//!   l'imprimante réponde, la 2re moitié est la suite exacte du préambule de HP.
//!
//! D19 : le transport REND ce qu'il lit sur le canal retour ([`Pompe::tour`] rend un [`Tour`] qui emprunte son tampon), il ne tient pas
//! l'imprimante. Ce que la boucle d'écriture doit dire à l'imprimante (octets, temps qui passe, canal fermé), elle le dit au [`Puits`] qu'on
//! lui prête CHAQUE FOIS ; `crate::hote::Hote` possède les deux et les prête l'un à l'autre par des champs distincts : ni `Rc` ni `RefCell`.
//!
//! Écarts voulus avec le C, tous mesurés par le banc : (1) `Tour::Rien` couvre aussi `EINTR` (le C rend 0 sans appeler le puits, ici
//! l'imprimante voit un tour vide : un `tick` de plus, qui n'écrit rien que le temps n'ait déjà dû écrire) ; (2) les durées sont des `u64`
//! de millisecondes de bout en bout, rognées en `i32` au dernier moment, au seul appel de `poll`.

use crate::durees::Duree;
use crate::erreurs::Erreur;
use crate::flux::{self, Ecrit, PREAMBULE_MAX, Segment};
use crate::printer::{Arret, Horloge, Pompe, Tour};
use crate::raster::{ErreurSource, Source};
use crate::tampon::Tampon;
use crate::ustatus;
use m12w_sys::{O_ACCMODE, O_WRONLY, POLLERR, POLLHUP, POLLIN, POLLNVAL, POLLOUT, PollFd, Systeme};

/// Une écriture n'est jamais plus grosse que 512 octets : sur un tuyau, `poll` annonce « de la place pour une écriture atomique » et une
/// écriture de cette taille ne bloque pas ; au-delà, `write` bloquerait ou partirait en morceaux (`WRITE_CHUNK` du C).
///
/// 512 est le `PIPE_BUF` MINIMAL que POSIX garantit (`_POSIX_PIPE_BUF`) et la valeur de macOS, donc le `WRITE_CHUNK` du C à l'octet près
/// sur le Mac. Sous Linux le C prend le `PIPE_BUF` du système (4096) ; le Rust garde 512 : une écriture de 512 octets après un `poll` qui
/// annonce la sortie écrivable ne bloque sur AUCUN système POSIX (le minimum est garanti), le flux d'octets est identique, et le
/// comportement du transport (bornes, grâce d'arrêt, tuyau « plein » du faux système) se prouve UNE fois, sans dépendre de l'hôte. Le prix
/// : plus d'appels `write` par page sous Linux (8 fois), négligeable devant l'imprimante. Décision du 11/11/2026, voir
/// docs/dev/RUST-ARCHITECTURE.md.
pub const ECRITURE_MAX: usize = 512;
/// Le plus long qu'un `poll` attend d'un coup (`POLL_TIMEOUT_MS` du C).
pub const POLL_MS: u64 = 1000;
/// Le délai d'un `poll` quand l'abandon est armé : la panne fatale se relit au plus tous les 100 ms (`ABORT_POLL_MS`).
pub const ABANDON_MS: u64 = 100;
/// Après SIGTERM, le temps sans le moindre octet de progrès au bout duquel un morceau à moitié parti est abandonné (`STOP_GRACE_MS`).
pub const GRACE_ARRET_MS: u64 = 2000;
/// Ce que le transport lit d'un coup sur le canal retour (`scratch[4096]` du C).
pub const LECTURE_RETOUR: usize = 4096;

/// Rogne un délai en `i32` pour `poll`. Les durées du transport sont des `u64` jusqu'ici ; ce rognage est le seul, et un test
/// de la configuration optimisée en épingle le résultat (voir `docs/dev/RUST-ARCHITECTURE.md`, audit E de la mission 11).
fn delai_i32(ms: u64) -> i32 {
    i32::try_from(ms).unwrap_or(i32::MAX)
}

/// Le temps qu'il reste avant `limite_ms` à partir de `depuis`, entre 1 et [`POLL_MS`] (`until_ms` du C : jamais moins de 1, un `poll(…, 0)`
/// tournerait à vide).
fn jusqu_a(maintenant: u64, depuis: u64, limite_ms: u32) -> u64 {
    u64::from(limite_ms)
        .saturating_sub(maintenant.saturating_sub(depuis))
        .clamp(1, POLL_MS)
}

/// Ce que le transport dit à l'imprimante, et ce qu'il lui demande. Le contrat de `m12w_back_sink_fn`, `m12w_back_closed_fn`, de la
/// porte et de `abort_fn` du C, sur UN objet prêté à chaque appel.
pub trait Puits {
    /// Des octets sont arrivés sur le canal retour (jamais vide).
    fn octets(&mut self, octets: &[u8]);

    /// Le temps passe sans qu'un octet soit venu (`sink(NULL, 0)` du C).
    fn temps(&mut self);

    /// Le canal retour est perdu (fin de fichier, `HUP`, erreur, descripteur invalide) : appelé UNE fois, descripteur déjà lâché.
    fn ferme(&mut self);

    /// La dernière panne lue est fatale : une écriture bloquée est abandonnée (`abort_fn` du C). Ne parle pas et n'écrit rien.
    fn panne_fatale(&self) -> bool;

    /// LA PORTE entre les deux écritures du préambule : prouver que l'imprimante répond, puis attendre qu'elle soit prête. `pompe` est le
    /// transport lui-même (le canal retour).
    ///
    /// # Errors
    /// [`Erreur::Timeout`], [`Erreur::Stop`] ou [`Erreur::Io`] : le travail est refusé, le message est déjà parti.
    fn porte(&mut self, pompe: &mut dyn Pompe, arret: &mut dyn Arret) -> Result<(), Erreur>;
}

/// La porte posée : le jeton d'écho à écrire dans la 1re moitié du préambule, s'il y en a un (`m12w_emit_set_gate`).
#[derive(Debug, Clone, PartialEq, Eq)]
struct Porte {
    jeton: Option<Vec<u8>>,
}

/// Ce que lire le canal retour a donné (`read_back` du C).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Retour {
    /// Rien d'utilisable (lecture interrompue ou à réessayer, ou aucun événement).
    Rien,
    /// `n` octets sont dans le tampon de lecture.
    Octets(usize),
    /// Fin de fichier, erreur ou descripteur invalide : on ne regarde plus ce canal.
    Perdu,
}

/// Le transport d'UN travail : la sortie, le canal retour, les bornes, la porte, et ce que les échéances ont laissé.
#[derive(Debug)]
pub struct Transport<'s, S: Systeme + ?Sized> {
    sys: &'s S,
    sortie: i32,
    retour: Option<i32>,
    lecture: Vec<u8>,
    stall_ms: u32,
    close_ms: u32,
    abandon: bool,
    porte: Option<Porte>,
    refus_porte: bool,
    abandonnee: bool,
    limite: Option<Duree>,
}

impl<'s, S: Systeme + ?Sized> Transport<'s, S> {
    /// Un transport sur `sortie`, avec le canal retour `retour` s'il y en a un (`m12w_emit_init`). Sans borne, sans porte, sans abandon :
    /// l'écriture n'a alors d'autre fin que la sortie qui avale, se ferme ou tombe en erreur.
    #[must_use]
    pub fn new(sys: &'s S, sortie: i32, retour: Option<i32>) -> Self {
        Self {
            sys,
            sortie,
            retour,
            lecture: vec![0; LECTURE_RETOUR],
            stall_ms: 0,
            close_ms: 0,
            abandon: false,
            porte: None,
            refus_porte: false,
            abandonnee: false,
            limite: None,
        }
    }

    /// Aucun octet accepté pendant `d` = écriture bloquée (`m12w_emit_set_stall_ms` ; 0 = sans borne).
    pub const fn poser_stall(&mut self, d: Duree) {
        self.stall_ms = d.ms();
    }

    /// L'épilogue entier en `d` au plus (`m12w_emit_set_close_ms` ; 0 = sans borne).
    pub const fn poser_close(&mut self, d: Duree) {
        self.close_ms = d.ms();
    }

    /// Arme (ou non) l'abandon d'une écriture bloquée sur panne fatale (`m12w_emit_set_abort`).
    pub const fn poser_abandon(&mut self, actif: bool) {
        self.abandon = actif;
    }

    /// Pose la porte : le préambule est écrit en deux, avec elle entre les deux. `jeton` : la ligne d'écho à ajouter à la 1re moitié.
    pub fn poser_porte(&mut self, jeton: Option<Vec<u8>>) {
        self.porte = Some(Porte { jeton });
    }

    /// Le canal retour est-il encore regardé ?
    #[must_use]
    pub const fn retour_ouvert(&self) -> bool {
        self.retour.is_some()
    }

    /// Une écriture a été abandonnée parce que la panne fatale était connue (`aborted` du C ; ne retombe jamais).
    #[must_use]
    pub const fn abandonnee(&self) -> bool {
        self.abandonnee
    }

    /// L'échéance qui a coupé la dernière écriture expirée (`limit_hit_ms` du C ; ne retombe jamais).
    #[must_use]
    pub const fn limite_atteinte(&self) -> Option<Duree> {
        self.limite
    }

    /// La porte a refusé le dernier préambule (`gate_refused` du C : retombe au début du préambule suivant).
    #[must_use]
    pub const fn porte_refusee(&self) -> bool {
        self.refus_porte
    }

    /// Le canal est perdu : on le lâche et le puits est prévenu, UNE fois (`channel_lost`). Le SEUL endroit où `retour` retombe à `None`
    /// quand on a un puits sous la main.
    fn perdre(&mut self, puits: &mut dyn Puits) {
        if self.retour.take().is_some() {
            puits.ferme();
        }
    }

    /// Lit ce que le canal retour a annoncé (`read_back`). Une lecture par appel : de quoi suivre le débit du backend sans jamais en
    /// retenir plus d'un tampon. `HUP` ne compte que s'il n'y a rien à lire : des octets avec la fermeture sont lus d'abord.
    fn lire_retour(&mut self, revents: i16) -> Retour {
        let Some(fd) = self.retour else {
            return Retour::Rien;
        };
        if revents & POLLNVAL != 0 {
            return Retour::Perdu;
        }
        if revents & POLLIN != 0 {
            return match self.sys.lire(fd, &mut self.lecture) {
                Ok(0) => Retour::Perdu,
                Ok(n) => Retour::Octets(n),
                Err(e) if e.est_interruption() || e.est_a_reessayer() => Retour::Rien,
                Err(_) => Retour::Perdu,
            };
        }
        if revents & (POLLHUP | POLLERR) != 0 {
            return Retour::Perdu;
        }
        Retour::Rien
    }

    /// `lire_retour` + ce qui en découle pour le puits. Rend le nombre d'octets donnés au puits.
    fn lire_et_donner(&mut self, revents: i16, puits: &mut dyn Puits) -> usize {
        match self.lire_retour(revents) {
            Retour::Octets(n) => {
                if let Some(octets) = self.lecture.get(..n) {
                    puits.octets(octets);
                }
                n
            }
            Retour::Perdu => {
                self.perdre(puits);
                0
            }
            Retour::Rien => 0,
        }
    }

    /// Le canal est-il VIVANT, maintenant (`m12w_emit_channel_alive`) ? Décidé AVANT d'écrire un octet d'écho : un `3</dev/null` doit donner le
    /// flux de HP à l'octet près, et un canal mort ne répondrait jamais à l'écho (45 s d'attente puis un travail refusé pour une imprimante
    /// qui va très bien). `poll` à 0 ms ne bloque pas. Un descripteur fermé ou ouvert en écriture seule est mort d'emblée.
    pub fn canal_vivant(&mut self, puits: &mut dyn Puits) -> bool {
        let Some(fd) = self.retour else {
            return false;
        };
        match self.sys.drapeaux_ouverture(fd) {
            Ok(fl) if fl & O_ACCMODE != O_WRONLY => {}
            _ => {
                self.perdre(puits);
                return false;
            }
        }
        let mut fds = [PollFd {
            fd,
            events: POLLIN,
            revents: 0,
        }];
        let sondage = loop {
            match self.sys.sonder(&mut fds, 0) {
                Err(e) if e.est_interruption() => {}
                autre => break autre,
            }
        };
        let revents = fds.first().map_or(0, |f| f.revents);
        if sondage.is_err() || revents & (POLLNVAL | POLLERR) != 0 {
            self.perdre(puits);
            return false;
        }
        if revents & POLLIN != 0 {
            self.lire_et_donner(revents, puits);
            if self.retour.is_none() {
                return false;
            }
        }
        revents & POLLHUP == 0
    }

    /// Écrit TOUTE la tranche au segment `segment` du flux (`m12w_emit_write`, `send_preamble` ou l'écriture de `finish`) et dit ce qui en
    /// est resté.
    pub fn ecrire_tout(&mut self, octets: &[u8], segment: Segment, puits: &mut dyn Puits) -> Ecrit {
        match segment {
            Segment::Preambule => self.envoyer_preambule(octets, puits),
            Segment::Corps => self.ecrire_borne(octets, self.stall_ms, 0, puits),
            Segment::Fin => self.ecrire_borne(octets, self.stall_ms, self.close_ms, puits),
        }
    }

    /// `emit_write` : la boucle, et la marque « coupé » si une partie est partie et que le reste ne partira pas.
    fn ecrire_borne(
        &mut self,
        octets: &[u8],
        stall_ms: u32,
        total_ms: u32,
        puits: &mut dyn Puits,
    ) -> Ecrit {
        let (resultat, reste) = self.boucle(octets, stall_ms, total_ms, puits);
        Ecrit {
            resultat,
            coupe: resultat.is_err() && reste < octets.len(),
        }
    }

    /// `blocked_stop` : la sortie n'a rien pu avaler à ce tour. La panne fatale connue coupe l'écriture tout de suite ; sinon on regarde si
    /// une échéance a expiré, `total` d'abord (c'est la plus courte, celle de l'épilogue : son message est le bon).
    fn bloque(
        &mut self,
        stall_ms: u32,
        total_ms: u32,
        debut: u64,
        dernier: u64,
        puits: &mut dyn Puits,
    ) -> Option<Erreur> {
        if self.abandon && puits.panne_fatale() {
            self.abandonnee = true;
            return Some(Erreur::Io);
        }
        let maintenant = self.sys.maintenant_ms();
        if total_ms > 0 && maintenant.saturating_sub(debut) >= u64::from(total_ms) {
            self.limite = Some(Duree::depuis_ms(total_ms));
            return Some(Erreur::Timeout);
        }
        if stall_ms > 0 && maintenant.saturating_sub(dernier) >= u64::from(stall_ms) {
            self.limite = Some(Duree::depuis_ms(stall_ms));
            return Some(Erreur::Timeout);
        }
        None
    }

    /// `write_all` : écrit `octets`, rend l'issue et ce qui n'est PAS parti (même quand une erreur interrompt la boucle : l'appelant sait ainsi
    /// si le flux s'arrête au milieu de cette tranche).
    fn boucle(
        &mut self,
        octets: &[u8],
        stall_ms: u32,
        total_ms: u32,
        puits: &mut dyn Puits,
    ) -> (Result<(), Erreur>, usize) {
        let total = octets.len();
        let mut restant = octets;
        let debut = self.sys.maintenant_ms();
        let mut dernier = debut;
        let mut resultat = Ok(());
        while !restant.is_empty() {
            let n = restant.len();
            let mut attente = POLL_MS;
            let maintenant = self.sys.maintenant_ms();
            if n < total && self.sys.arret_demande() {
                let ecoule = maintenant.saturating_sub(dernier);
                if ecoule >= GRACE_ARRET_MS {
                    resultat = Err(Erreur::Stop);
                    break;
                }
                attente = attente.min(GRACE_ARRET_MS.saturating_sub(ecoule));
            }
            if self.abandon {
                attente = attente.min(ABANDON_MS);
            }
            if stall_ms > 0 {
                attente = attente.min(jusqu_a(maintenant, dernier, stall_ms));
            }
            if total_ms > 0 {
                attente = attente.min(jusqu_a(maintenant, debut, total_ms));
            }
            let mut fds = [
                PollFd {
                    fd: self.sortie,
                    events: POLLOUT,
                    revents: 0,
                },
                PollFd {
                    fd: self.retour.unwrap_or(-1),
                    events: POLLIN,
                    revents: 0,
                },
            ];
            let nfds = if self.retour.is_some() { 2 } else { 1 };
            let sondage = self
                .sys
                .sonder(fds.get_mut(..nfds).unwrap_or_default(), delai_i32(attente));
            let pret = match sondage {
                Err(e) if e.est_interruption() => {
                    if n == total && self.sys.arret_demande() {
                        resultat = Err(Erreur::Stop);
                        break;
                    }
                    continue;
                }
                Err(_) => {
                    resultat = Err(Erreur::Io);
                    break;
                }
                Ok(pret) => pret,
            };
            if pret == 0 {
                puits.temps();
                if n == total && self.sys.arret_demande() {
                    resultat = Err(Erreur::Stop);
                    break;
                }
                if let Some(e) = self.bloque(stall_ms, total_ms, debut, dernier, puits) {
                    resultat = Err(e);
                    break;
                }
                continue;
            }
            let [sortie, retour] = fds;
            if nfds == 2 && retour.revents != 0 {
                self.lire_et_donner(retour.revents, puits);
            }
            if sortie.revents & (POLLERR | POLLNVAL) != 0 {
                resultat = Err(Erreur::Io);
                break;
            }
            if sortie.revents & (POLLOUT | POLLHUP) != 0 {
                let morceau = restant.get(..n.min(ECRITURE_MAX)).unwrap_or_default();
                match self.sys.ecrire(self.sortie, morceau) {
                    Err(e) if e.est_interruption() || e.est_a_reessayer() => {}
                    Err(_) => {
                        resultat = Err(Erreur::Io); // EPIPE : le backend est mort
                        break;
                    }
                    Ok(w) => {
                        if w > 0 {
                            dernier = self.sys.maintenant_ms();
                        }
                        match restant.get(w..) {
                            Some(suite) => restant = suite,
                            None => {
                                resultat = Err(Erreur::Io); // un système qui accepte plus qu'on ne lui donne est fautif
                                break;
                            }
                        }
                    }
                }
            } else if n == total && self.sys.arret_demande() {
                // Sortie non écrivable, mais le tour a été réveillé par le canal retour (`pret > 0`) : ni `pret == 0` ni EINTR
                // ne relisent alors le drapeau, et un SIGTERM arrivé entre deux poll resterait ignoré tant que le backend parle.
                // Rien de ce tampon n'est parti : on s'arrête dès que le backend n'avale pas (même règle qu'aux deux autres sorties).
                resultat = Err(Erreur::Stop);
                break;
            } else if let Some(e) = self.bloque(stall_ms, total_ms, debut, dernier, puits) {
                resultat = Err(e);
                break;
            }
        }
        (resultat, restant.len())
    }

    /// `send_preamble` : le préambule d'un bloc, ou en deux avec la porte entre les deux.
    ///
    /// L'écriture 1 s'arrête après `@PJL INFO STATUS` et porte, quand un jeton est posé, la ligne `@PJL ECHO <jeton>` de plus que HP (la
    /// preuve de vie). L'écriture 2 est la suite EXACTE du préambule de HP. Le flux n'est « commencé » qu'APRÈS l'écriture 2, ou si une
    /// écriture est coupée au milieu : si la porte refuse, ou si l'écriture 2 ne part pas du tout, il n'y a ni JOB ni `START_DOC` à clore et
    /// la clôture n'écrit RIEN (surtout pas un `UEL` seul). C'est pourquoi `Ecrit::coupe` vient du transport.
    fn envoyer_preambule(&mut self, octets: &[u8], puits: &mut dyn Puits) -> Ecrit {
        self.refus_porte = false;
        let coupe_en = if self.porte.is_some() {
            flux::coupe_du_preambule(octets)
        } else {
            None
        };
        let Some(coupe_en) = coupe_en else {
            return self.ecrire_borne(octets, self.stall_ms, 0, puits);
        };
        let jeton = self.porte.as_ref().and_then(|p| p.jeton.clone());
        if jeton.as_deref().is_some_and(|j| !ustatus::jeton_valide(j)) {
            // un jeton qui ne passerait pas pour une ligne de l'imprimante ne doit JAMAIS atteindre le fil : refusé avant tout octet
            return Ecrit {
                resultat: Err(Erreur::Arg),
                coupe: false,
            };
        }
        if !self.canal_vivant(puits) {
            return self.ecrire_borne(octets, self.stall_ms, 0, puits);
        }
        let mut premier = Tampon::new(PREAMBULE_MAX);
        let compose = (|| {
            premier.ajouter(octets.get(..coupe_en).ok_or(Erreur::Io)?)?;
            if let Some(j) = &jeton {
                premier.ajouter(b"@PJL ECHO ")?;
                premier.ajouter(j)?;
                premier.ajouter(b"\r\n")?;
            }
            Ok::<(), Erreur>(())
        })();
        if let Err(e) = compose {
            return Ecrit {
                resultat: Err(e),
                coupe: false,
            };
        }
        let un = self.ecrire_borne(premier.octets(), self.stall_ms, 0, puits);
        if un.resultat.is_err() {
            return un; // coupée au milieu : `coupe`, et le flux est déclaré commencé par l'appelant
        }
        let mut arret = ArretSysteme(self.sys);
        if let Err(verdict) = puits.porte(self, &mut arret) {
            self.refus_porte = true;
            return Ecrit {
                resultat: Err(verdict),
                coupe: false,
            };
        }
        let suite = octets.get(coupe_en..).unwrap_or_default();
        self.ecrire_borne(suite, self.stall_ms, 0, puits)
    }
}

/// Le canal retour vu de l'imprimante : un tour de `poll` sur lui seul (`m12w_emit_pump`), qui REND ce qu'il lit (D19).
impl<S: Systeme + ?Sized> Pompe for Transport<'_, S> {
    fn tour(&mut self, delai_ms: u32) -> Tour<'_> {
        let Some(fd) = self.retour else {
            return Tour::Ferme;
        };
        let mut fds = [PollFd {
            fd,
            events: POLLIN,
            revents: 0,
        }];
        match self.sys.sonder(&mut fds, delai_i32(u64::from(delai_ms))) {
            Err(e) if e.est_interruption() => Tour::Rien,
            Err(_) => {
                self.retour = None;
                Tour::Ferme
            }
            Ok(0) => Tour::Rien,
            Ok(_) => {
                let revents = fds.first().map_or(0, |f| f.revents);
                match self.lire_retour(revents) {
                    Retour::Octets(n) => Tour::Octets(self.lecture.get(..n).unwrap_or_default()),
                    Retour::Perdu => {
                        self.retour = None;
                        Tour::Ferme
                    }
                    Retour::Rien => Tour::Rien,
                }
            }
        }
    }
}

/// L'horloge de l'imprimante : `CLOCK_MONOTONIC` du système, en millisecondes entières.
#[derive(Debug)]
pub struct HorlogeSysteme<'s, S: Systeme + ?Sized>(pub &'s S);

impl<S: Systeme + ?Sized> Horloge for HorlogeSysteme<'_, S> {
    fn maintenant_ms(&mut self) -> u64 {
        self.0.maintenant_ms()
    }
}

/// L'arrêt demandé de l'imprimante : le drapeau « SIGTERM reçu » du système.
#[derive(Debug)]
pub struct ArretSysteme<'s, S: Systeme + ?Sized>(pub &'s S);

impl<S: Systeme + ?Sized> Arret for ArretSysteme<'_, S> {
    fn demande(&mut self) -> bool {
        self.0.arret_demande()
    }
}

/// L'entrée raster sur un descripteur (`src_fill` de `src/raster_in.c`, branche `fd`) : un `poll` d'au plus [`POLL_MS`] avant chaque
/// lecture, pour relire le drapeau d'arrêt même quand cupsd n'envoie rien ; `EINTR` et `EAGAIN` réessaient.
#[derive(Debug)]
pub struct SourceDescripteur<'s, S: Systeme + ?Sized> {
    sys: &'s S,
    fd: i32,
}

impl<'s, S: Systeme + ?Sized> SourceDescripteur<'s, S> {
    /// La source qui lit `fd`.
    #[must_use]
    pub const fn new(sys: &'s S, fd: i32) -> Self {
        Self { sys, fd }
    }
}

impl<S: Systeme + ?Sized> Source for SourceDescripteur<'_, S> {
    fn remplir(&mut self, dest: &mut [u8]) -> Result<usize, ErreurSource> {
        loop {
            if self.sys.arret_demande() {
                return Err(ErreurSource::Stop);
            }
            let mut fds = [PollFd {
                fd: self.fd,
                events: POLLIN,
                revents: 0,
            }];
            match self.sys.sonder(&mut fds, delai_i32(POLL_MS)) {
                Err(e) if e.est_interruption() => continue, // SIGTERM : la boucle relit l'arrêt
                Err(_) => return Err(ErreurSource::Es),
                Ok(0) => continue,
                Ok(_) => {}
            }
            match self.sys.lire(self.fd, dest) {
                Ok(n) => return Ok(n), // 0 = fin du flux, définitive
                Err(e) if e.est_interruption() || e.est_a_reessayer() => {}
                Err(_) => return Err(ErreurSource::Es),
            }
        }
    }
}

#[cfg(test)]
pub(crate) mod faux;
#[cfg(test)]
mod tests;
