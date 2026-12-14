//! LE FAUX SYSTÈME des tests du transport (D22) : un simulateur à événements discrets derrière le trait [`Systeme`].
//!
//! L'horloge n'avance QUE dans `sonder` : un `poll` qui attend fait avancer le temps simulé jusqu'au prochain événement scripté ou
//! jusqu'à son délai, jamais plus. `read`, `write` et les lectures de drapeaux ne coûtent rien. Un test n'attend donc jamais en
//! vrai : une borne de dix minutes se vérifie à la milliseconde près, en quelques microsecondes de calcul.
//!
//! CE QU'IL SIMULE, ce que le C faisait avec de vrais tuyaux et de vrais `sleep` :
//! - la SORTIE : un tuyau de capacité fixe (prête en écriture dès qu'il reste [`ECRITURE_MAX`] octets, une écriture de cette taille est
//!   atomique) vidé par des événements `Vide`, ou un fichier de taille limitée (`EFBIG` au-delà) ;
//! - le CANAL RETOUR : un tuyau lisible, ou l'un des descripteurs que le C teste un à un (`/dev/null` tel que macOS et Linux le
//!   annoncent, descripteur invalide, ouvert en écriture seule, lecture en erreur) ;
//! - SIGTERM : un événement qui lève le drapeau et interrompt (`EINTR`) un `poll` en cours, jamais un `poll` qui n'a pas commencé ;
//! - l'ENTRÉE raster (descripteur 0), pour la source du binaire.
//!
//! Il enregistre tout ce que le filtre lui a demandé (chaque `poll` : date, descripteurs, délai) : ce sont ces enregistrements qui
//! épinglent, en configuration optimisée, les endroits où une durée est rognée (audit E de la mission 11).

use m12w_sys::{
    EAGAIN, EBADF, EINTR, EINVAL, EPIPE, ErreurSys, O_RDONLY, O_WRONLY, POLLERR, POLLHUP, POLLIN,
    POLLNVAL, POLLOUT, PollFd, Systeme,
};

use super::ECRITURE_MAX;
use std::cell::RefCell;
use std::collections::VecDeque;

/// Le descripteur de l'entrée raster.
pub const ENTREE: i32 = 0;
/// Le descripteur de la sortie (vers le backend).
pub const SORTIE: i32 = 1;
/// Le descripteur du canal retour.
pub const RETOUR: i32 = 3;
/// `EFBIG` (Darwin) : un fichier a atteint sa taille limite.
pub const EFBIG: i32 = 27;
/// Où le temps simulé commence : jamais 0, pour qu'un « depuis 0 » du code ne passe pas pour « jamais ».
const DEPART_MS: u64 = 5_000;

/// Les PLAFONDS d'un faux système : ce qu'un seul test peut lui demander avant que le faux lui dise « stop ».
///
/// POURQUOI. Le vrai transport attend sur l'horloge RÉELLE et sur cupsd ; ici l'horloge est un compteur que seul `poll` fait avancer, donc
/// une boucle sans fin (un descripteur qui ne devient jamais prêt, une écriture de zéro octet, un test qui ne vide jamais) ne s'arrête
/// jamais d'elle-même ET enregistre chaque appel : le processus de test grossit à la vitesse du processeur (51 Go puis 84 Go mesurés les
/// 10/11 à 00:02 et 13:13, le Mac a paniqué deux fois). Chaque puits de mémoire et chaque sorte d'appel a donc une borne dure, qui
/// échoue le test en une fraction de seconde avec un message qui nomme la boucle. Les valeurs par défaut sont très au-dessus de tout
/// scénario réel (la relecture d'une capture octet par octet demande quelques milliers de sondages) et très en dessous du Go.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Plafonds {
    /// Les `poll` enregistrés.
    pub sondages: usize,
    /// Les écritures acceptées enregistrées.
    pub ecritures: usize,
    /// Les octets que la sortie reçoit en tout.
    pub octets: usize,
    /// Tous les appels du trait confondus (`read`, `write`, `poll`, `fcntl`, horloge, drapeau d'arrêt) : attrape la boucle qui ne
    /// grossit rien mais tourne sans fin.
    pub appels: usize,
}

impl Default for Plafonds {
    fn default() -> Self {
        Self {
            sondages: 200_000,
            ecritures: 200_000,
            octets: 128 * 1024 * 1024,
            appels: 5_000_000,
        }
    }
}

/// Ce que le descripteur de la sortie est.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Aval {
    /// Un tuyau de `capacite` octets : prêt à écrire tant qu'il reste `ECRITURE_MAX` (512) octets libres.
    Tuyau { capacite: usize },
    /// Un fichier de `limite` octets : toujours prêt, `EFBIG` une fois la limite atteinte.
    Fichier { limite: usize },
}

/// Ce que le canal retour (ou l'entrée) est.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Canal {
    /// Pas de descripteur du tout (`fcntl` → `EBADF`).
    Aucun,
    /// Un tuyau lisible, fermable.
    Tuyau,
    /// `/dev/null` vu par macOS : `poll` annonce `POLLNVAL`.
    DevNullMac,
    /// `/dev/null` vu par Linux : `poll` annonce `POLLIN`, puis `read` rend 0.
    DevNullLinux,
    /// Ouvert en écriture seule : `poll` ne signale RIEN, `fcntl` dit `O_WRONLY`.
    EcritureSeule,
    /// `poll` annonce `POLLERR`.
    ErreurPoll,
    /// `poll` annonce `POLLIN`, `read` échoue avec cet `errno`.
    LectureEnErreur(i32),
}

/// Ce qui arrive à une date du script.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Evt {
    /// Le lecteur de la sortie consomme `n` octets du tuyau.
    Vide(usize),
    /// Le lecteur de la sortie s'en va : tuyau fermé de l'autre côté.
    LecteurFerme,
    /// Des octets arrivent sur le canal retour.
    Retour(Vec<u8>),
    /// Le canal retour se ferme (fin de fichier, `POLLHUP`).
    RetourFerme,
    /// Des octets arrivent sur l'entrée.
    Entree(Vec<u8>),
    /// L'entrée se ferme (fin de fichier).
    EntreeFerme,
    /// SIGTERM : le drapeau se lève, un `poll` en cours est interrompu.
    Arret,
}

/// Un appel de `poll` tel que le filtre l'a fait.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sondage {
    /// La date (ms depuis le départ) où l'appel a commencé.
    pub t: u64,
    /// `(fd, events)` de chaque descripteur demandé.
    pub fds: Vec<(i32, i16)>,
    /// Le délai demandé, négatif = sans borne.
    pub delai: i32,
}

#[derive(Debug)]
struct Etat {
    now: u64,
    script: Vec<(u64, Evt)>,
    aval: Aval,
    en_tuyau: usize,
    lecteur_ferme: bool,
    /// Ce que `poll` annonce sur la sortie quand le lecteur est parti.
    revents_lecteur_ferme: i16,
    recu: Vec<u8>,
    ecritures: Vec<(u64, usize)>,
    retour: Canal,
    retour_octets: VecDeque<u8>,
    retour_ferme: bool,
    entree: Canal,
    entree_octets: VecDeque<u8>,
    entree_ferme: bool,
    arret: bool,
    sondages: Vec<Sondage>,
    echecs: VecDeque<i32>,
    lectures_retour: usize,
    sondage_infini_vu: bool,
    sortie_invalide: bool,
    lecture_max: usize,
    plafonds: Plafonds,
    appels: usize,
}

/// Le faux système. `&self` partout, comme le trait : l'état est dans un `RefCell` (ICI, un test ; jamais dans la bibliothèque, D19).
#[derive(Debug)]
pub struct Faux {
    etat: RefCell<Etat>,
}

fn plus(a: usize, b: usize) -> usize {
    a.saturating_add(b)
}

impl Etat {
    /// Compte un appel du trait et échoue net au plafond : voir [`Plafonds`].
    fn compter_un_appel(&mut self) {
        self.appels = plus(self.appels, 1);
        assert!(
            self.appels <= self.plafonds.appels,
            "le transport a fait plus de {} appels système sans finir : une boucle sans fin sur le faux système",
            self.plafonds.appels
        );
    }

    /// Applique les événements de date `<= now`. Rend vrai si l'un d'eux est `Arret`.
    fn appliquer_dus(&mut self) -> bool {
        let mut arret = false;
        while self.script.first().is_some_and(|(t, _)| *t <= self.now) {
            let (_, evt) = self.script.remove(0);
            match evt {
                Evt::Vide(n) => self.en_tuyau = self.en_tuyau.saturating_sub(n),
                Evt::LecteurFerme => self.lecteur_ferme = true,
                Evt::Retour(o) => self.retour_octets.extend(o),
                Evt::RetourFerme => self.retour_ferme = true,
                Evt::Entree(o) => self.entree_octets.extend(o),
                Evt::EntreeFerme => self.entree_ferme = true,
                Evt::Arret => {
                    self.arret = true;
                    arret = true;
                }
            }
        }
        arret
    }

    fn revents_sortie(&self) -> i16 {
        if self.sortie_invalide {
            return POLLNVAL;
        }
        if self.lecteur_ferme {
            return self.revents_lecteur_ferme;
        }
        match self.aval {
            Aval::Fichier { .. } => POLLOUT,
            Aval::Tuyau { capacite } => {
                if plus(self.en_tuyau, ECRITURE_MAX) <= capacite {
                    POLLOUT
                } else {
                    0
                }
            }
        }
    }

    fn revents_canal(canal: Canal, octets: &VecDeque<u8>, ferme: bool) -> i16 {
        match canal {
            Canal::Aucun | Canal::EcritureSeule => 0,
            Canal::Tuyau => {
                let mut r = 0;
                if !octets.is_empty() {
                    r |= POLLIN;
                }
                if ferme {
                    r |= POLLHUP;
                }
                r
            }
            Canal::DevNullMac => POLLNVAL,
            Canal::DevNullLinux | Canal::LectureEnErreur(_) => POLLIN,
            Canal::ErreurPoll => POLLERR,
        }
    }

    fn revents(&self, fd: i32) -> i16 {
        match fd {
            SORTIE => self.revents_sortie(),
            RETOUR => Self::revents_canal(self.retour, &self.retour_octets, self.retour_ferme),
            ENTREE => Self::revents_canal(self.entree, &self.entree_octets, self.entree_ferme),
            _ => POLLNVAL,
        }
    }

    fn lire_canal(
        canal: Canal,
        octets: &mut VecDeque<u8>,
        ferme: bool,
        tampon: &mut [u8],
        max: usize,
    ) -> Result<usize, ErreurSys> {
        match canal {
            Canal::Tuyau => {
                if octets.is_empty() {
                    return if ferme {
                        Ok(0)
                    } else {
                        Err(ErreurSys::depuis_errno(EAGAIN))
                    };
                }
                let mut n = 0;
                for case in tampon.iter_mut().take(max.max(1)) {
                    let Some(o) = octets.pop_front() else { break };
                    *case = o;
                    n = plus(n, 1);
                }
                Ok(n)
            }
            Canal::DevNullLinux => Ok(0),
            Canal::LectureEnErreur(errno) => Err(ErreurSys::depuis_errno(errno)),
            _ => Err(ErreurSys::depuis_errno(EBADF)),
        }
    }
}

impl Faux {
    fn nouveau(aval: Aval) -> Self {
        Self {
            etat: RefCell::new(Etat {
                now: DEPART_MS,
                script: Vec::new(),
                aval,
                en_tuyau: 0,
                lecteur_ferme: false,
                revents_lecteur_ferme: POLLERR,
                recu: Vec::new(),
                ecritures: Vec::new(),
                retour: Canal::Aucun,
                retour_octets: VecDeque::new(),
                retour_ferme: false,
                entree: Canal::Aucun,
                entree_octets: VecDeque::new(),
                entree_ferme: false,
                arret: false,
                sondages: Vec::new(),
                echecs: VecDeque::new(),
                lectures_retour: 0,
                sondage_infini_vu: false,
                sortie_invalide: false,
                lecture_max: usize::MAX,
                plafonds: Plafonds::default(),
                appels: 0,
            }),
        }
    }

    /// Une sortie en tuyau de `capacite` octets, que seuls les événements `Vide` vident.
    #[must_use]
    pub fn tuyau(capacite: usize) -> Self {
        Self::nouveau(Aval::Tuyau { capacite })
    }

    /// Une sortie en fichier de `limite` octets.
    #[must_use]
    pub fn fichier(limite: usize) -> Self {
        Self::nouveau(Aval::Fichier { limite })
    }

    /// Une sortie en tuyau si grand qu'il n'est jamais plein.
    #[must_use]
    pub fn ouvert() -> Self {
        Self::tuyau(usize::MAX / 4)
    }

    /// Le type du canal retour (par défaut [`Canal::Aucun`]).
    #[must_use]
    pub fn avec_retour(self, canal: Canal) -> Self {
        self.etat.borrow_mut().retour = canal;
        self
    }

    /// Le type de l'entrée (par défaut [`Canal::Aucun`]).
    #[must_use]
    pub fn avec_entree(self, canal: Canal) -> Self {
        self.etat.borrow_mut().entree = canal;
        self
    }

    /// Ce que `poll` annonce sur la sortie une fois le lecteur parti (par défaut `POLLERR`).
    #[must_use]
    pub fn avec_lecteur_ferme_annonce(self, revents: i16) -> Self {
        self.etat.borrow_mut().revents_lecteur_ferme = revents;
        self
    }

    /// La sortie n'est pas un descripteur ouvert (`poll` annonce `POLLNVAL`, `write` rend `EBADF`).
    #[must_use]
    pub fn avec_sortie_invalide(self) -> Self {
        self.etat.borrow_mut().sortie_invalide = true;
        self
    }

    /// Des octets déjà dans le tuyau de la sortie au départ.
    #[must_use]
    pub fn avec_tuyau_rempli(self, octets: usize) -> Self {
        self.etat.borrow_mut().en_tuyau = octets;
        self
    }

    /// Des octets déjà sur le canal retour au départ (périmés, d'une session précédente).
    #[must_use]
    pub fn avec_retour_deja_la(self, octets: &[u8]) -> Self {
        self.etat.borrow_mut().retour_octets.extend(octets);
        self
    }

    /// Chaque `read` rend au plus `n` octets (le canal livre sa trame en morceaux : un octet à la fois, ou par sept).
    #[must_use]
    pub fn avec_lecture_max(self, n: usize) -> Self {
        self.etat.borrow_mut().lecture_max = n;
        self
    }

    /// Remplace les plafonds de ce faux (pour prouver qu'ils tiennent sans jouer des centaines de milliers de tours).
    #[must_use]
    pub fn avec_plafonds(self, plafonds: Plafonds) -> Self {
        self.etat.borrow_mut().plafonds = plafonds;
        self
    }

    /// Programme `evt` à la date `ms` (depuis le départ), après les événements déjà prévus à la même date.
    pub fn a(&self, ms: u64, evt: Evt) {
        let mut e = self.etat.borrow_mut();
        let t = DEPART_MS.saturating_add(ms);
        let pos = e
            .script
            .iter()
            .position(|(d, _)| *d > t)
            .unwrap_or(e.script.len());
        e.script.insert(pos, (t, evt));
    }

    /// Le lecteur de la sortie consomme `n` octets toutes les `periode` ms, `fois` fois, à partir de `debut`.
    pub fn vide_regulierement(&self, debut: u64, periode: u64, fois: u64, n: usize) {
        for k in 0..fois {
            self.a(
                debut.saturating_add(periode.saturating_mul(k)),
                Evt::Vide(n),
            );
        }
    }

    /// Les `n` prochains appels de `poll` échouent avec `errno` (sans faire passer le temps), dans l'ordre.
    pub fn echec_sondage(&self, errno: i32, n: usize) {
        let mut e = self.etat.borrow_mut();
        for _ in 0..n {
            e.echecs.push_back(errno);
        }
    }

    /// Le temps écoulé depuis le départ, en ms.
    #[must_use]
    pub fn ecoule(&self) -> u64 {
        self.etat.borrow().now.saturating_sub(DEPART_MS)
    }

    /// Tout ce que le filtre a écrit sur la sortie, dans l'ordre.
    #[must_use]
    pub fn recu(&self) -> Vec<u8> {
        self.etat.borrow().recu.clone()
    }

    /// Les écritures acceptées : `(date en ms depuis le départ, longueur)`.
    #[must_use]
    pub fn ecritures(&self) -> Vec<(u64, usize)> {
        self.etat
            .borrow()
            .ecritures
            .iter()
            .map(|(t, n)| (t.saturating_sub(DEPART_MS), *n))
            .collect()
    }

    /// Les appels de `poll`, dans l'ordre (dates en ms depuis le départ).
    #[must_use]
    pub fn sondages(&self) -> Vec<Sondage> {
        self.etat
            .borrow()
            .sondages
            .iter()
            .map(|s| Sondage {
                t: s.t.saturating_sub(DEPART_MS),
                ..s.clone()
            })
            .collect()
    }

    /// Le délai de chaque `poll`, dans l'ordre (négatif = sans borne).
    #[must_use]
    pub fn delais(&self) -> Vec<i32> {
        self.etat
            .borrow()
            .sondages
            .iter()
            .map(|s| s.delai)
            .collect()
    }

    /// Combien de fois le canal retour a été lu.
    #[must_use]
    pub fn lectures_retour(&self) -> usize {
        self.etat.borrow().lectures_retour
    }

    /// Un `poll` sans borne a été demandé alors qu'aucun événement n'était prévu : le vrai système aurait bloqué pour toujours.
    #[must_use]
    pub fn sondage_infini_vu(&self) -> bool {
        self.etat.borrow().sondage_infini_vu
    }

    /// Le tuyau de la sortie se remplit d'un coup (le backend n'avale plus rien).
    pub fn remplir(&self) {
        let mut e = self.etat.borrow_mut();
        if let Aval::Tuyau { capacite } = e.aval {
            e.en_tuyau = capacite;
        }
    }

    /// Le tuyau de la sortie se vide d'un coup (le backend se remet à lire).
    pub fn vider(&self) {
        self.etat.borrow_mut().en_tuyau = 0;
    }

    /// Lève le drapeau d'arrêt tout de suite (SIGTERM arrivé AVANT l'appel : rien n'est interrompu).
    pub fn leve_l_arret(&self) {
        self.etat.borrow_mut().arret = true;
    }
}

impl Systeme for Faux {
    fn lire(&self, fd: i32, tampon: &mut [u8]) -> Result<usize, ErreurSys> {
        let mut e = self.etat.borrow_mut();
        let e = &mut *e;
        e.compter_un_appel();
        match fd {
            RETOUR => {
                e.lectures_retour = plus(e.lectures_retour, 1);
                Etat::lire_canal(
                    e.retour,
                    &mut e.retour_octets,
                    e.retour_ferme,
                    tampon,
                    e.lecture_max,
                )
            }
            ENTREE => Etat::lire_canal(
                e.entree,
                &mut e.entree_octets,
                e.entree_ferme,
                tampon,
                e.lecture_max,
            ),
            _ => Err(ErreurSys::depuis_errno(EBADF)),
        }
    }

    fn ecrire(&self, fd: i32, octets: &[u8]) -> Result<usize, ErreurSys> {
        let mut e = self.etat.borrow_mut();
        e.compter_un_appel();
        if fd != SORTIE {
            return Err(ErreurSys::depuis_errno(EBADF));
        }
        if e.lecteur_ferme {
            return Err(ErreurSys::depuis_errno(EPIPE));
        }
        let place = match e.aval {
            Aval::Tuyau { capacite } => {
                let libre = capacite.saturating_sub(e.en_tuyau);
                if libre == 0 {
                    return Err(ErreurSys::depuis_errno(EAGAIN));
                }
                libre
            }
            Aval::Fichier { limite } => {
                let libre = limite.saturating_sub(e.recu.len());
                if libre == 0 {
                    return Err(ErreurSys::depuis_errno(EFBIG));
                }
                libre
            }
        };
        let n = octets.len().min(place);
        let accepte = octets.get(..n).unwrap_or_default();
        assert!(
            e.ecritures.len() < e.plafonds.ecritures,
            "le transport a écrit {} fois sans finir : une boucle d'écriture sans fin sur le faux système",
            e.plafonds.ecritures
        );
        assert!(
            plus(e.recu.len(), n) <= e.plafonds.octets,
            "la sortie a reçu plus de {} octets : une boucle d'écriture sans fin sur le faux système",
            e.plafonds.octets
        );
        e.recu.extend_from_slice(accepte);
        if matches!(e.aval, Aval::Tuyau { .. }) {
            e.en_tuyau = plus(e.en_tuyau, n);
        }
        let now = e.now;
        e.ecritures.push((now, n));
        Ok(n)
    }

    fn sonder(&self, fds: &mut [PollFd], delai_ms: i32) -> Result<usize, ErreurSys> {
        let mut e = self.etat.borrow_mut();
        e.compter_un_appel();
        // Une boucle de transport qui ne rend jamais la main avance l'horloge FAUSSE sans fin : sans cette garde le test pend (et
        // `sondages` grossit jusqu'à la mort du processus). Elle devient un échec net, en quelques millisecondes réelles.
        assert!(
            e.sondages.len() < e.plafonds.sondages,
            "le transport a sondé {} fois sans rendre la main : une boucle sans fin sur l'horloge fausse",
            e.plafonds.sondages
        );
        let debut = e.now;
        e.sondages.push(Sondage {
            t: debut,
            fds: fds.iter().map(|f| (f.fd, f.events)).collect(),
            delai: delai_ms,
        });
        if let Some(errno) = e.echecs.pop_front() {
            return Err(ErreurSys::depuis_errno(errno));
        }
        let limite = u64::try_from(delai_ms)
            .ok()
            .map(|d| debut.saturating_add(d));
        e.appliquer_dus();
        loop {
            let mut prets = 0usize;
            for f in fds.iter_mut() {
                f.revents = e.revents(f.fd) & (f.events | POLLERR | POLLHUP | POLLNVAL);
                if f.revents != 0 {
                    prets = plus(prets, 1);
                }
            }
            if prets > 0 {
                return Ok(prets);
            }
            let prochain = e.script.first().map(|(t, _)| *t);
            match (prochain, limite) {
                (Some(t), Some(l)) if t <= l => {
                    e.now = t;
                }
                (Some(t), None) => {
                    e.now = t;
                }
                (_, Some(l)) => {
                    e.now = l;
                    return Ok(0);
                }
                (None, None) => {
                    e.sondage_infini_vu = true;
                    return Err(ErreurSys::depuis_errno(EINVAL));
                }
            }
            if e.appliquer_dus() {
                return Err(ErreurSys::depuis_errno(EINTR));
            }
        }
    }

    fn drapeaux_descripteur(&self, fd: i32) -> Result<i32, ErreurSys> {
        let mut e = self.etat.borrow_mut();
        e.compter_un_appel();
        let ouvert = match fd {
            SORTIE => true,
            RETOUR => e.retour != Canal::Aucun,
            ENTREE => e.entree != Canal::Aucun,
            _ => false,
        };
        if ouvert {
            Ok(0)
        } else {
            Err(ErreurSys::depuis_errno(EBADF))
        }
    }

    fn drapeaux_ouverture(&self, fd: i32) -> Result<i32, ErreurSys> {
        let mut e = self.etat.borrow_mut();
        e.compter_un_appel();
        let canal = match fd {
            RETOUR => e.retour,
            ENTREE => e.entree,
            SORTIE => return Ok(O_WRONLY),
            _ => Canal::Aucun,
        };
        match canal {
            Canal::Aucun => Err(ErreurSys::depuis_errno(EBADF)),
            Canal::EcritureSeule => Ok(O_WRONLY),
            _ => Ok(O_RDONLY),
        }
    }

    fn maintenant_ns(&self) -> u64 {
        let mut e = self.etat.borrow_mut();
        e.compter_un_appel();
        e.now.saturating_mul(1_000_000)
    }

    fn arret_demande(&self) -> bool {
        let mut e = self.etat.borrow_mut();
        e.compter_un_appel();
        e.arret
    }
}
