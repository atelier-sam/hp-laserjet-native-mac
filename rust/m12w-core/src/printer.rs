//! LA CONVERSATION AVEC L'IMPRIMANTE : ce que le canal retour veut dire et ce qu'on en montre à CUPS. Miroir de `src/printer.c` (hors
//! la lecture de l'environnement, le jeton tiré du pid et de l'horloge réelle, et l'horloge par défaut, qui sont du système : P3.5b).
//!
//! Quatre choses, aucune ne parle au système de fichiers ni au réseau :
//! - l'ÉMETTEUR D'ÉTATS : traduit un évènement de l'analyseur ([`crate::ustatus`]) en lignes `STATE:` / `INFO:` de cupsd, par la table
//!   ([`crate::states`]) et les lignes de [`crate::journal`] ;
//! - la POLITIQUE D'ATTENTE AVANT ENVOI : la sonde (l'imprimante répond-elle MAINTENANT ?) puis l'attente d'une intervention (papier,
//!   porte, bourrage) ou le refus immédiat d'une panne ;
//! - la POLITIQUE EN COURS DE TRAVAIL ET APRÈS : l'attente aux frontières, le jugement d'une panne fatale, les messages des écritures
//!   bornées, et l'attente du JOB END après l'épilogue, à deux régimes ;
//! - les DURÉES de tout cela ([`crate::durees`]).
//!
//! # Ratification D19 : quatre traits étroits, la pompe REND les octets
//!
//! Le C passe une horloge, une pompe et un test d'arrêt par pointeurs de fonction et `void *`, et la pompe rappelle le puits
//! (`m12w_printer_feed`) PENDANT qu'une attente tient la structure. Le Rust inverse le sens : la pompe ([`Pompe::tour`]) REND les octets
//! qu'elle a lus, et c'est l'[`Imprimante`] qui les donne à son propre analyseur. Personne ne rappelle personne, donc aucun `Rc`, aucun
//! `RefCell`, aucun `Cell` ici : une seule `&mut Imprimante` à la fois, et une boucle d'écriture bornée (le futur `emit`) peut, entre
//! deux `write`, appeler [`Imprimante::pomper`] puis [`Imprimante::fatale`] sans que deux emprunts se croisent (test
//! `une_boucle_d_ecriture_borne_se_compose_avec_la_pompe_et_l_imprimante`).
//!
//! - [`Horloge`] : l'heure en millisecondes, monotone ; l'imprimante la possède (elle y lit quand elle écrit) ;
//! - [`Journal`] : où partent les lignes `STATE:`/`INFO:`/`ERROR:`... (stderr en production, un tampon dans les bancs) ; l'imprimante
//!   le possède ;
//! - [`Pompe`] : attend au plus un délai que le canal retour parle et rend ce qui est venu ; donnée à chaque attente ;
//! - [`Arret`] : « un arrêt est demandé ? » ; donné à chaque attente.
//!
//! # Ratification D20 : la preuve de vie est un paramètre
//!
//! Qu'est-ce qui prouve que l'imprimante répond MAINTENANT : la réponse à NOTRE écho ([`Preuve::Echo`], le défaut du C), ou n'importe
//! quelle trame d'état valide ([`Preuve::Trame`]) ? C'est une constante de compilation du C (`M12W_PROBE_BY_ECHO`) ; ici un paramètre
//! du constructeur, de défaut [`PREUVE_PAR_DEFAUT`] (UN seul endroit à changer), et le différentiel joue LES DEUX branches.
//!
//! # Différences assumées avec le C
//!
//! - une raison ou un jeton est une suite d'octets : un NUL y est refusé (hors de `[a-z-]` ou de `[0-9A-Za-z_-]`), là où le C, qui lit
//!   une chaîne, aurait coupé au NUL. Le différentiel ne tire jamais de NUL ;
//! - une durée ne peut pas être négative ([`Duree`] est non signée) : le « 0 ms » que le C écrit pour un `int` négatif n'a pas d'objet ici ;
//! - le tableau fixe de huit raisons posées reste une limite ([`RAISONS_MAX`]), mais le tableau lui-même est un `Vec` : le C n'a pas de
//!   malloc, le Rust n'en a pas besoin de moins pour tenir la même borne.

use crate::durees::{Delai, Duree, Durees};
use crate::journal::{self, Niveau, RAISON_MAX};
use crate::states::{self, Classe, Langue};
use crate::ustatus::{self, Analyseur, Compteurs, EnLigne, Evenement, Genre, Phase, Resultat};

/// Raisons posées à la fois (`M12W_PRINTER_REASONS_MAX`) : une de plus est REFUSÉE.
pub const RAISONS_MAX: usize = 8;
/// Lignes d'état par travail (`M12W_PRINTER_LINES_MAX`) ; le retrait final passe outre.
pub const LIGNES_MAX: u32 = 200;
/// Octets du texte d'un état (`M12W_PRINTER_TEXT_MAX`, NUL compris) : la plus longue ligne de la table + « (code 99999) ».
pub const TEXTE_MAX: usize = 192;
/// Un tour d'attente ne dépasse pas ceci, en millisecondes (`M12W_WAIT_STEP_MS`) : l'arrêt demandé est vu à ce rythme au pire.
pub const PAS_MS: u32 = 200;

/// Qu'est-ce qui prouve que l'imprimante répond (D20).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Preuve {
    /// Seule la réponse à `@PJL ECHO <jeton>` au jeton EXACT de ce travail le prouve. La ligne d'écho est alors écrite dans le flux (une
    /// ligne de plus que le filtre HP, sur canal vivant seulement).
    ///
    /// POURQUOI : une réponse arrive parfois dans la session SUIVANTE et dans le désordre (mesuré le 26/10 : 5 sondes à vide sur 20 ont
    /// reçu deux STATUS, 5 seulement un PAGECOUNT) ; « une trame reçue » ne prouve donc pas que l'imprimante répond MAINTENANT.
    Echo,
    /// Toute trame d'état valide (DEVICE ou INFO STATUS avec un code) le prouve ; le flux n'a pas un octet de plus que celui de HP.
    Trame,
}

/// LA constante : changer la preuve par défaut de tout le produit est un commit d'une ligne ici.
pub const PREUVE_PAR_DEFAUT: Preuve = Preuve::Echo;

// ---------------------------------------------------------------------------------------------------------------- les quatre traits

/// L'heure, en millisecondes, MONOTONE (jamais en arrière). Le début de l'échelle n'a pas d'importance : on ne soustrait que deux
/// lectures de la même horloge.
pub trait Horloge {
    fn maintenant_ms(&mut self) -> u64;
}

impl<H: Horloge + ?Sized> Horloge for &mut H {
    fn maintenant_ms(&mut self) -> u64 {
        (**self).maintenant_ms()
    }
}

/// Là où partent les lignes écrites pour cupsd, déjà composées (`STATE: +media-needed-error\n`...). Une écriture qui échoue est
/// ignorée : stderr ne se rattrape pas (le C fait de même).
pub trait Journal {
    fn ecrire(&mut self, ligne: &[u8]);
}

impl<J: Journal + ?Sized> Journal for &mut J {
    fn ecrire(&mut self, ligne: &[u8]) {
        (**self).ecrire(ligne);
    }
}

/// Un tampon en mémoire est un journal : c'est celui des bancs.
impl Journal for Vec<u8> {
    fn ecrire(&mut self, ligne: &[u8]) {
        self.extend_from_slice(ligne);
    }
}

/// Un arrêt est-il demandé (SIGTERM) ? Appelé à chaque tour d'attente, jamais autrement.
pub trait Arret {
    fn demande(&mut self) -> bool;
}

impl<A: Arret + ?Sized> Arret for &mut A {
    fn demande(&mut self) -> bool {
        (**self).demande()
    }
}

/// Pas d'arrêt possible (le `NULL` du C) : jamais demandé.
#[derive(Debug, Clone, Copy, Default)]
pub struct SansArret;

impl Arret for SansArret {
    fn demande(&mut self) -> bool {
        false
    }
}

/// Ce qu'un tour de pompe a vu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tour<'a> {
    /// Des octets sont arrivés (jamais vide). L'imprimante les donne à son analyseur.
    Octets(&'a [u8]),
    /// Rien n'est venu au bout du délai (ou sur un signal) : le temps a passé.
    Rien,
    /// Il n'y a plus de canal : fin de fichier, HUP, erreur, ou pas de pompe du tout.
    Ferme,
}

/// Le canal retour. Même contrat que `m12w_emit_pump` du C, avec une différence de sens : elle REND ce qu'elle lit.
pub trait Pompe {
    /// Attend au plus `delai_ms` (0 : ne pas attendre) que le canal parle. Le délai est entre 0 et [`PAS_MS`].
    fn tour(&mut self, delai_ms: u32) -> Tour<'_>;
}

impl<P: Pompe + ?Sized> Pompe for &mut P {
    fn tour(&mut self, delai_ms: u32) -> Tour<'_> {
        (**self).tour(delai_ms)
    }
}

/// Pas de pompe (le `NULL` du C) : le canal est fermé d'emblée.
#[derive(Debug, Clone, Copy, Default)]
pub struct SansPompe;

impl Pompe for SansPompe {
    fn tour(&mut self, _delai_ms: u32) -> Tour<'_> {
        Tour::Ferme
    }
}

/// Le résultat d'un tour de pompe vu de l'imprimante (les octets sont déjà passés à l'analyseur).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pompage {
    Octets,
    Rien,
    Ferme,
}

// ------------------------------------------------------------------------------------------------------------------ les résultats

/// Ce que rend [`Imprimante::sonder`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sonde {
    /// L'imprimante répond MAINTENANT : on continue.
    Repond,
    /// Le canal retour s'est fermé pendant l'attente : ce n'est pas une panne, on continue comme avant.
    Ferme,
    /// `SondeDure` écoulée sans réponse : ERROR écrit, le travail est refusé.
    Silence,
    /// Arrêt demandé : rien d'écrit par la sonde.
    Arrete,
}

impl Sonde {
    /// Le numéro du C (`m12w_probe_result`).
    #[must_use]
    pub const fn numero(self) -> u32 {
        match self {
            Self::Repond => 0,
            Self::Ferme => 1,
            Self::Silence => 2,
            Self::Arrete => 3,
        }
    }
}

/// Ce que rendent [`Imprimante::attendre_intervention`] et [`Imprimante::attendre_frontiere`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Attente {
    /// Rien à attendre (prêt, état inconnu, canal fermé) : le préambule peut finir de partir.
    Go,
    /// Panne qu'attendre ne règle pas : ERROR écrit, le travail est refusé.
    Fatale,
    /// Intervention demandée et non faite dans le délai : ERROR écrit, travail refusé.
    Delai,
    /// Arrêt demandé.
    Arrete,
}

impl Attente {
    /// Le numéro du C (`m12w_attention_result`).
    #[must_use]
    pub const fn numero(self) -> u32 {
        match self {
            Self::Go => 0,
            Self::Fatale => 1,
            Self::Delai => 2,
            Self::Arrete => 3,
        }
    }
}

/// Ce que rend [`Imprimante::attendre_fin_de_travail`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FinDeTravail {
    /// `RESULT=OK` : le travail est fini, sortie 0.
    Fait,
    /// Annulé sur l'imprimante (utilisateur, ordinateur, ressources) : ERROR écrit, sortie 1.
    Annule,
    /// Échéance sans état d'erreur : WARNING écrit, sortie 0 (l'imprimante n'a rien dit de contraire).
    NonConfirme,
    /// Échéance (ou canal fermé) AVEC un état d'erreur actif : ERROR écrit, sortie 1.
    Echec,
    /// Le canal s'est fermé sans verdict ni état d'erreur : WARNING écrit, sortie 0.
    SansCanal,
    /// Arrêt demandé : rien d'écrit.
    Arrete,
}

impl FinDeTravail {
    /// Le numéro du C (`m12w_jobend_result`).
    #[must_use]
    pub const fn numero(self) -> u32 {
        match self {
            Self::Fait => 0,
            Self::Annule => 1,
            Self::NonConfirme => 2,
            Self::Echec => 3,
            Self::SansCanal => 4,
            Self::Arrete => 5,
        }
    }
}

/// Ce que rend [`Imprimante::poser`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pose {
    /// Posée (ou l'était déjà).
    Posee,
    /// Le plafond de lignes l'a fait taire : rien n'est posé.
    Tue,
    /// Refusée : caractère hors `[a-z-]`, ou déjà [`RAISONS_MAX`] raisons posées.
    Refusee,
}

impl Pose {
    /// Le code du C : 0, 1, -1.
    #[must_use]
    pub const fn code(self) -> i32 {
        match self {
            Self::Posee => 0,
            Self::Tue => 1,
            Self::Refusee => -1,
        }
    }
}

/// Le jeton demandé est vide, trop long, ou hors de `[0-9A-Za-z_-]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct JetonRefuse;

/// Le jeton d'un travail : pid, horloge monotone en nanosecondes et compteur du processus, en hexadécimal (`%x-%llx-%x`) : 34 octets au
/// plus, donc toujours un jeton valide. Pur ; le processus donne le pid, l'horloge et le compteur (P3.5b).
#[must_use]
pub fn jeton_d_execution(pid: u32, ns: u64, compteur: u32) -> String {
    format!("{pid:x}-{ns:x}-{compteur:x}")
}

// ----------------------------------------------------------------------------------------------------------------- l'affichage

/// Ce qui est affiché dans la file : rien (`actif == false`), ou une raison et son texte.
///
/// Quand l'affichage s'éteint par [`Imprimante::retirer`] ou [`Imprimante::terminer`], la raison et le texte précédents RESTENT dans la
/// structure (comme dans le C, qui ne remet que le drapeau à zéro) : ils ne sont jamais lus tant que `actif` est faux, mais le
/// différentiel les compare, donc on les garde.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Vue {
    pub actif: bool,
    pub raison: &'static str,
    pub texte: String,
}

fn memes(a: &Vue, b: &Vue) -> bool {
    a.actif == b.actif && (!a.actif || (a.raison == b.raison && a.texte == b.texte))
}

/// Les compteurs d'une conversation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Stats {
    /// Changements différés par l'anti-rebond (un même état peut y compter plusieurs fois).
    pub differes: u64,
    /// Changements non écrits parce que le plafond de lignes était atteint.
    pub supprimes: u64,
    /// Raisons refusées : invalide, ou le tableau des raisons posées est plein.
    pub refuses: u64,
}

/// Le verdict d'un JOB END reçu après la marque de l'épilogue : le PREMIER reste.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Verdict {
    Rien,
    Fait,
    Annule,
}

impl Verdict {
    const fn numero(self) -> u32 {
        match self {
            Self::Rien => 0,
            Self::Fait => 1,
            Self::Annule => 2,
        }
    }
}

/// Tout l'état observable d'une [`Imprimante`], d'un seul coup : c'est ce que les bancs (tests, différentiel) relèvent après chaque appel.
/// Les champs portent les noms du C (`m12w_printer`) en français ; aucun n'est périmé (un différé qui n'en est pas un n'y figure pas).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Observation {
    /// Les raisons posées par nous et pas encore retirées, dans l'ordre de pose.
    pub posees: Vec<String>,
    /// Ce que les évènements affichent.
    pub montre: Vue,
    /// Un message `INFO:` de nous est affiché (à effacer à la fin).
    pub info_posee: bool,
    /// Le dernier changement différé par l'anti-rebond.
    pub en_attente: Option<Vue>,
    /// Le canal retour est fermé.
    pub ferme: bool,
    pub derniere_ecriture_ms: u64,
    pub a_ecrit: bool,
    /// Lignes comptées contre le plafond (hors retrait final).
    pub lignes: u32,
    /// La ligne `DEBUG:` du plafond est écrite.
    pub plafond_dit: bool,
    /// La ligne `DEBUG:` d'une raison refusée est écrite.
    pub refus_dit: bool,
    /// Le dernier évènement ignoré (code, ligne), pour ne pas écrire deux fois le même `DEBUG:`.
    pub ignore: Option<(u32, EnLigne)>,
    pub stats: Stats,
    pub preuve: Preuve,
    /// Le jeton imposé, armé ou non (que la preuve soit l'écho ou non).
    pub jeton: Option<Vec<u8>>,
    /// Une réponse ECHO au bon jeton est arrivée.
    pub echo_vu: bool,
    /// Une trame d'état valide (DEVICE ou INFO STATUS avec un code) est arrivée.
    pub trame_vue: bool,
    /// Réponses ECHO à un AUTRE jeton, écartées.
    pub echo_autre: u64,
    /// La classe du DERNIER état lu (`Info` tant qu'aucun n'est venu : on ne devine pas).
    pub att_classe: Classe,
    /// Son texte, vide pour `Info`.
    pub att_texte: String,
    /// Le dernier `INFO:` écrit par nous est « ne répond pas encore ».
    pub sonde_info: bool,
    pub epi_marque: bool,
    pub epi_ms: u64,
    pub progres_ms: u64,
    pub trames_avant: u64,
    pub trames_apres: u64,
    /// 0 = rien, 1 = RESULT=OK, 2 = annulé.
    pub verdict: u32,
    pub annule_par: Resultat,
    pub fatal_dit: bool,
    /// Les compteurs de l'analyseur.
    pub analyseur: Compteurs,
    /// Ce que rendent les accesseurs [`Imprimante::a_repondu`], [`Imprimante::fatale`] et [`Imprimante::jeton`].
    pub a_repondu: bool,
    pub fatale: bool,
    pub jeton_a_ecrire: Option<Vec<u8>>,
}

// ------------------------------------------------------------------------------------------------------------------ le cœur

/// « 45 s », « 10 minutes » : pour les messages.
fn duree_lisible(ms: u32) -> String {
    if ms >= 120_000 {
        format!("{} minutes", ms / 60_000)
    } else if ms >= 1000 {
        format!("{} s", ms / 1000)
    } else {
        format!("{ms} ms")
    }
}

/// Un tour d'attente : au plus [`PAS_MS`], au moins 1 ms.
///
/// POURQUOI `clamp` et pas `if reste > PAS_MS { PAS_MS } else { u32::try_from(reste.max(1)).unwrap_or(PAS_MS) }` : cette forme, plus
/// lisible, est MAL COMPILÉE par rustc 1.99.1 (opt-level >= 1, un seul site d'appel) et rend `reste` au lieu de `PAS_MS` : la pompe
/// recevait 5000 ms au lieu de 200, donc l'arrêt demandé n'était plus vu qu'à 5 s près (voir le test `un_tour_d_attente_est_borne` et
/// `docs/dev/RUST-ARCHITECTURE.md`). Le test est la garde : il rougit si une version future de la chaîne ou une réécriture la fait revenir.
fn pas(reste: u64) -> u32 {
    u32::try_from(reste.clamp(1, u64::from(PAS_MS))).unwrap_or(PAS_MS)
}

fn qui_a_annule(r: Resultat) -> &'static str {
    match r {
        Resultat::AnnuleParUtilisateur => "depuis l'imprimante (annulation par l'utilisateur)",
        Resultat::AnnuleParOrdinateur => "par l'ordinateur",
        Resultat::AnnuleParRessources => "par l'imprimante faute de ressources (mémoire)",
        Resultat::Aucun | Resultat::Ok | Resultat::Autre => "sur l'imprimante",
    }
}

/// Tout ce qui n'est pas l'analyseur : le reste de la structure du C, que l'analyseur rappelle à chaque évènement. Séparé de
/// l'analyseur pour que `Imprimante::alimenter` tienne les deux à la fois, sans `Rc` ni `RefCell` (D19).
#[derive(Debug)]
struct Coeur<H: Horloge, J: Journal> {
    durees: Durees,
    langue: Langue,
    preuve: Preuve,
    horloge: H,
    journal: J,
    posees: Vec<String>,
    montre: Vue,
    info_posee: bool,
    en_attente: Option<Vue>,
    ferme: bool,
    derniere_ecriture: u64,
    a_ecrit: bool,
    lignes: u32,
    plafond_dit: bool,
    refus_dit: bool,
    ignore: Option<(u32, EnLigne)>,
    stats: Stats,
    jeton: Option<String>,
    echo_vu: bool,
    trame_vue: bool,
    echo_autre: u64,
    att_classe: Classe,
    att_texte: String,
    sonde_info: bool,
    epi_marque: bool,
    epi_ms: u64,
    progres_ms: u64,
    trames_avant: u64,
    trames_apres: u64,
    verdict: Verdict,
    annule_par: Resultat,
    fatal_dit: bool,
}

impl<H: Horloge, J: Journal> Coeur<H, J> {
    fn ecrire(&mut self, niveau: Niveau, texte: &str) {
        self.journal
            .ecrire(&journal::ligne(niveau, texte.as_bytes()));
    }

    fn trouver(&self, raison: &[u8]) -> Option<usize> {
        self.posees.iter().position(|p| p.as_bytes() == raison)
    }

    /// Place pour `n` lignes sous le plafond ? Sinon rien n'est écrit, et la première fois UNE ligne DEBUG le dit (elle ne compte pas
    /// dans le plafond : c'est elle qui l'annonce). Le changement est refusé EN ENTIER : jamais `STATE: -ancien` sans le `STATE: +nouveau`
    /// qui le suit, ce qui laisserait la file dans un état que `montre` ne décrit pas.
    fn budget(&mut self, n: u32) -> bool {
        if self.lignes.saturating_add(n) <= LIGNES_MAX {
            return true;
        }
        self.stats.supprimes = self.stats.supprimes.saturating_add(1);
        if !self.plafond_dit {
            self.plafond_dit = true;
            self.ecrire(
                Niveau::Debug,
                &format!(
                    concat!(
                        "plafond de {} lignes d'état pour ce travail : un changement qui ne tient plus dans ce qui reste est refusé en ",
                        "entier (un plus court peut encore passer) ; le retrait d'une raison posée (STATE: -) et le retrait final ",
                        "passent toujours"
                    ),
                    LIGNES_MAX
                ),
            );
        }
        false
    }

    fn compter_ligne(&mut self, n: u32) {
        self.lignes = self.lignes.saturating_add(n);
    }

    fn toucher(&mut self) {
        self.derniere_ecriture = self.horloge.maintenant_ms();
        self.a_ecrit = true;
    }

    fn refuser(&mut self, pourquoi: &str) {
        self.stats.refuses = self.stats.refuses.saturating_add(1);
        if !self.refus_dit {
            self.refus_dit = true;
            self.ecrire(
                Niveau::Debug,
                &format!("raison d'état refusée : {pourquoi}"),
            );
        }
    }

    fn ecrire_etat(&mut self, pose: bool, raison: &str) {
        let ligne = if pose {
            journal::ligne_etat_pose(raison.as_bytes())
        } else {
            journal::ligne_etat_retire(raison.as_bytes())
        };
        if let Some(ligne) = ligne {
            self.journal.ecrire(&ligne);
        }
    }

    fn ecrire_info_vide(&mut self) {
        self.journal.ecrire(&journal::ligne_info_vide());
    }

    /// Écrit `STATE: +raison` et la note dans le tableau. La raison a déjà été validée et la place vérifiée par l'appelant.
    fn ajouter_posee(&mut self, raison: &str) {
        self.ecrire_etat(true, raison);
        self.posees.push(raison.to_owned());
    }

    /// Écrit `STATE: -raison` si, et seulement si, NOUS l'avons posée.
    fn deposer(&mut self, raison: &[u8]) {
        let Some(i) = self.trouver(raison) else {
            return;
        };
        let retiree = self.posees.remove(i);
        self.ecrire_etat(false, &retiree);
    }

    fn poser(&mut self, raison: &[u8]) -> Pose {
        if !journal::raison_valide(raison) {
            self.refuser("caractère ou longueur hors [a-z-]");
            return Pose::Refusee;
        }
        if self.trouver(raison).is_some() {
            return Pose::Posee;
        }
        if self.posees.len() >= RAISONS_MAX {
            self.refuser("trop de raisons posées à la fois");
            return Pose::Refusee;
        }
        if !self.budget(1) {
            return Pose::Tue;
        }
        // `raison_valide` ne laisse passer que [a-z-] : la conversion ne perd rien.
        let raison = String::from_utf8_lossy(raison).into_owned();
        self.ajouter_posee(&raison);
        self.compter_ligne(1);
        self.toucher();
        Pose::Posee
    }

    fn retirer(&mut self, raison: &[u8]) {
        self.deposer(raison);
        // Si c'était la raison que les évènements affichent, `montre` ne doit plus la décrire : un même état ré-annoncé la reposera.
        // Le texte qui l'accompagnait ne reste pas non plus à l'écran sans état : il s'efface (`STATE: -raison` puis `INFO:` vide, comme
        // un retour à « prêt »), et cette ligne-là passe SOUS le plafond comme toute ligne d'INFO. Si le plafond la refuse, le texte
        // reste affiché et `info_posee` (et `sonde_info`) continuent de le dire : c'est `terminer` qui l'efface.
        if self.montre.actif && self.montre.raison.as_bytes() == raison {
            self.montre.actif = false;
            if self.info_posee && self.budget(1) {
                self.ecrire_info_vide();
                self.info_posee = false;
                self.sonde_info = false;
                self.compter_ligne(1);
                self.toucher();
            }
        }
    }

    /// Remplace l'affichage par `t`. Rend `true` si c'est fait, `false` si le plafond ou le tableau plein l'a refusé (rien n'est écrit,
    /// `montre` reste ce qu'il était : ce qu'on affiche et ce que `montre` dit ne se séparent jamais). Les lignes, dans l'ordre :
    /// `STATE: -ancienne`, `STATE: +nouvelle`, `INFO: texte` ; et pour un retour à « prêt », `STATE: -ancienne` puis `INFO:` vide.
    fn appliquer(&mut self, t: &Vue) -> bool {
        let avait = self.montre.actif;
        let raison_change = t.actif && (!avait || self.montre.raison != t.raison);
        let retirer = avait && (!t.actif || raison_change);
        let poser = t.actif && raison_change;
        let info_ecrire = t.actif && (raison_change || self.montre.texte != t.texte);
        let info_effacer = !t.actif && self.info_posee;
        let besoin = [retirer, poser, info_ecrire, info_effacer]
            .into_iter()
            .map(u32::from)
            .fold(0_u32, u32::saturating_add);
        if besoin == 0 {
            self.montre = t.clone();
            return true;
        }
        // Tout se vérifie AVANT la première ligne : raison valide, place dans le tableau, place sous le plafond.
        if poser {
            if !journal::raison_valide(t.raison.as_bytes()) {
                self.refuser("raison de la table hors [a-z-]");
                return false;
            }
            // Le tableau après le retrait de l'ancienne raison (si elle y est) doit avoir une place pour la nouvelle.
            let liberee =
                usize::from(retirer && self.trouver(self.montre.raison.as_bytes()).is_some());
            if self.trouver(t.raison.as_bytes()).is_none()
                && self.posees.len().saturating_sub(liberee) >= RAISONS_MAX
            {
                self.refuser("trop de raisons posées à la fois");
                return false;
            }
        }
        if !self.budget(besoin) {
            return false;
        }
        if retirer {
            let ancienne = self.montre.raison;
            self.deposer(ancienne.as_bytes());
        }
        if poser && self.trouver(t.raison.as_bytes()).is_none() {
            self.ajouter_posee(t.raison);
        }
        if info_ecrire {
            self.ecrire(Niveau::Info, &t.texte);
            self.info_posee = true;
            self.sonde_info = false; // le message affiché n'est plus « ne répond pas encore »
        }
        if info_effacer {
            self.ecrire_info_vide();
            self.info_posee = false;
            self.sonde_info = false;
        }
        self.compter_ligne(besoin);
        self.toucher();
        self.montre = t.clone();
        true
    }

    /// Canal fermé : plus aucune trame ne peut venir, l'anti-rebond (qui attend qu'une trame plus récente remplace la précédente) n'a plus
    /// d'objet : tout changement s'écrit tout de suite.
    fn rebond_ecoule(&mut self) -> bool {
        if self.ferme || !self.a_ecrit {
            return true;
        }
        let ecoule = self
            .horloge
            .maintenant_ms()
            .saturating_sub(self.derniere_ecriture);
        ecoule >= u64::from(self.durees.get(Delai::Rebond).ms())
    }

    /// Un changement voulu : identique à l'affichage = rien (et un différé devenu inutile est oublié) ; trop proche de la dernière
    /// écriture = différé ; sinon écrit.
    fn soumettre(&mut self, t: Vue) {
        if memes(&self.montre, &t) {
            self.en_attente = None;
            return;
        }
        if !self.rebond_ecoule() {
            self.en_attente = Some(t);
            self.stats.differes = self.stats.differes.saturating_add(1);
            return;
        }
        self.en_attente = None;
        let _ = self.appliquer(&t);
    }

    fn tick(&mut self) {
        if self.en_attente.is_none() || !self.rebond_ecoule() {
            return;
        }
        let Some(t) = self.en_attente.take() else {
            return;
        };
        if !memes(&self.montre, &t) {
            let _ = self.appliquer(&t);
        }
    }

    /// Le canal retour est FERMÉ. POURQUOI : un changement d'état différé par l'anti-rebond ne s'écrit qu'au réveil suivant (`tick`) ; or
    /// plus personne ne réveille le puits d'un canal fermé, et `terminer` jette ce qui reste différé. Le dernier état lu n'était donc
    /// jamais affiché. Règle : canal fermé = plus aucune trame à attendre, donc plus d'anti-rebond ; ce qui était différé s'écrit TOUT DE
    /// SUITE (sous le plafond de lignes, comme toute ligne), et l'affichage finit égal au dernier état lu. Idempotente ; sans effet quand
    /// rien n'est différé.
    fn fermer(&mut self) {
        self.ferme = true;
        let Some(t) = self.en_attente.take() else {
            return;
        };
        if !memes(&self.montre, &t) {
            let _ = self.appliquer(&t);
        }
    }

    /// Code inconnu d'une imprimante en ligne (ou sans indication de ligne) : rien n'est affiché ni retiré, une ligne DEBUG le dit, une
    /// seule fois pour un même code répété. Un état inconnu ne doit PAS effacer un état posé : une réponse périmée (une réponse à
    /// `INFO STATUS` peut arriver dans la session suivante) ne défait pas une trame d'état plus récente.
    fn noter_ignore(&mut self, code: u32, en_ligne: EnLigne) {
        if self.ignore == Some((code, en_ligne)) {
            return;
        }
        self.ignore = Some((code, en_ligne));
        if !self.budget(1) {
            return;
        }
        let ligne = if en_ligne == EnLigne::Vrai {
            "imprimante en ligne"
        } else {
            "sans indication de ligne"
        };
        self.ecrire(
            Niveau::Debug,
            &format!("état ignoré : code {code}, {ligne}"),
        );
        self.compter_ligne(1);
    }

    /// Un JOB ou un PAGE valide. AVANT la marque de l'épilogue il ne libère rien : c'est la fin d'un travail précédent, ou le début du
    /// nôtre. APRÈS : c'est un signe de vie (il repart la fenêtre du régime B), et un JOB END porte le verdict. Le PREMIER verdict reste.
    /// FORME MESURÉE le 27/10 (P5) : le vrai END porte RESULT=OK. On ne conclut que de ce que l'analyseur a lu sans ambiguïté (phase END
    /// avec RESULT=OK, ou une annulation) ; un END sans résultat lisible (jamais vu) n'est qu'un signe de vie.
    fn job_ou_page(&mut self, ev: &Evenement) {
        if !self.epi_marque {
            self.trames_avant = self.trames_avant.saturating_add(1);
            return;
        }
        self.trames_apres = self.trames_apres.saturating_add(1);
        self.progres_ms = self.horloge.maintenant_ms();
        if ev.genre != Genre::Job || self.verdict != Verdict::Rien {
            return;
        }
        if ev.phase == Phase::Annule {
            self.verdict = Verdict::Annule;
            self.annule_par = ev.resultat;
            return;
        }
        if ev.phase != Phase::Fin {
            return;
        }
        match ev.resultat {
            Resultat::Ok => self.verdict = Verdict::Fait,
            Resultat::AnnuleParUtilisateur
            | Resultat::AnnuleParOrdinateur
            | Resultat::AnnuleParRessources => {
                self.verdict = Verdict::Annule;
                self.annule_par = ev.resultat;
            }
            Resultat::Aucun | Resultat::Autre => {}
        }
    }

    /// Le rappel de l'analyseur : un évènement par trame acceptée.
    fn evenement(&mut self, ev: &Evenement) {
        match ev.genre {
            Genre::Echo => {
                // La réponse à NOTRE écho, ou celle d'une session précédente (un autre jeton) : seule la première compte. Un écho ne
                // dit rien d'un état à afficher.
                if self
                    .jeton
                    .as_ref()
                    .is_some_and(|j| j.as_bytes() == ev.jeton())
                {
                    self.echo_vu = true;
                } else {
                    self.echo_autre = self.echo_autre.saturating_add(1);
                }
                return;
            }
            // JOB et PAGE ne disent rien d'un état à afficher : ils servent à l'attente du JOB END après l'épilogue.
            Genre::Job | Genre::Page => {
                self.job_ou_page(ev);
                return;
            }
            Genre::Device | Genre::InfoStatus => {}
        }
        let Some(code) = ev.code else {
            return; // l'analyseur n'en laisse pas passer ; garde de ce contrat, pas une branche utile
        };
        self.trame_vue = true;
        let st = states::consulter(code, ev.en_ligne, self.langue);
        // Un code inconnu SANS indication de ligne ne dit pas que l'imprimante est rétablie (revue Codex, 05/11) : s'il remplaçait la
        // classe de l'attente, un « 41102 hors ligne » suivi d'une réponse périmée ou d'une trame inconnue libérerait l'envoi alors que
        // l'affichage garde l'erreur (`noter_ignore` ne touche pas à l'état posé). Il ne change donc NI l'affichage NI l'attente. Un
        // code inconnu « en ligne » reste une preuve de disponibilité : il passe plus bas et libère.
        if st.raison.is_none() && !st.connu && ev.en_ligne != EnLigne::Vrai {
            self.noter_ignore(code, ev.en_ligne);
            return;
        }
        // Le DERNIER état lu décide de l'attente avant envoi, indépendamment de ce que l'anti-rebond a déjà écrit : un « prêt », ou un
        // code inconnu que l'imprimante dit en ligne, est de classe INFO. Le texte est celui que l'affichage va porter.
        self.att_classe = st.classe;
        self.att_texte.clear();
        if st.raison.is_some() {
            let texte = st.texte.unwrap_or("");
            self.att_texte = if st.connu {
                texte.to_owned()
            } else {
                format!("{texte} (code {})", st.code)
            };
        }
        if st.raison.is_none() && !st.connu {
            self.noter_ignore(code, ev.en_ligne);
            return;
        }
        self.ignore = None;
        let vue = match st.raison {
            Some(raison) => {
                if raison.len() > RAISON_MAX {
                    self.refuser("raison de la table trop longue");
                    return;
                }
                // Une famille non listée dit son code : « (code 41120) », écrit ICI. Le texte reste une constante.
                Vue {
                    actif: true,
                    raison,
                    texte: self.att_texte.clone(),
                }
            }
            // sinon : « prêt » connu (10001, 10003, 10023) : une vue éteinte retire ce que nous avions posé
            None => Vue::default(),
        };
        self.soumettre(vue);
    }

    fn terminer(&mut self) {
        // Dans l'ordre inverse de la pose ; hors plafond (au plus 8 lignes, plus l'effacement du message) : sans ce retrait la raison
        // resterait affichée dans la file après la fin du travail.
        while let Some(raison) = self.posees.pop() {
            self.ecrire_etat(false, &raison);
        }
        if self.info_posee {
            self.ecrire_info_vide();
            self.info_posee = false;
        }
        self.montre.actif = false;
        self.en_attente = None;
    }

    /// LA décision « l'imprimante a répondu » : UN endroit (D20).
    fn a_repondu(&self) -> bool {
        match self.preuve {
            Preuve::Echo => self.echo_vu,
            Preuve::Trame => self.trame_vue,
        }
    }

    /// L'imprimante répond : le message « ne répond pas encore » n'a plus lieu d'être, il reste sinon affiché jusqu'à la fin du travail.
    /// Écrit seulement si c'est encore NOTRE dernier message. Si le plafond de lignes retient l'effacement, le texte RESTE à l'écran : le
    /// drapeau reste levé (il ne doit jamais dire qu'un texte est parti quand il est encore là), et c'est le retrait final (`terminer`,
    /// hors plafond) qui l'efface.
    fn retirer_info_sonde(&mut self) {
        if !self.sonde_info {
            return;
        }
        if self.info_posee {
            if !self.budget(1) {
                return;
            }
            self.ecrire_info_vide();
            self.info_posee = false;
            self.compter_ligne(1);
            self.toucher();
        }
        self.sonde_info = false;
    }

    fn dire_fatal(&mut self) {
        if self.fatal_dit {
            return;
        }
        self.fatal_dit = true;
        let raison = if self.att_texte.is_empty() {
            "panne matérielle"
        } else {
            &self.att_texte
        };
        let message = format!(
            "l'imprimante signale une panne qu'attendre ne règle pas : {raison} ; le travail est abandonné"
        );
        self.ecrire(Niveau::Erreur, &message);
    }

    /// Pas de verdict de l'imprimante (échéance, ou canal fermé) : un état d'erreur actif (récupérable non résolu, ou fatal) fait
    /// échouer le travail ; sinon l'imprimante n'a rien dit de contraire et on sort 0 avec un WARNING. `ferme` : c'est le canal qui s'est
    /// fermé, non l'échéance qui est venue.
    fn non_confirme(&mut self, ferme: bool, depuis_ms: u64) -> FinDeTravail {
        let d = if depuis_ms > 0 && depuis_ms < u64::from(crate::durees::PLAFOND.ms()) {
            duree_lisible(u32::try_from(depuis_ms).unwrap_or(0))
        } else {
            duree_lisible(0)
        };
        if self.att_classe != Classe::Info {
            let pourquoi = if self.att_texte.is_empty() {
                "une panne"
            } else {
                &self.att_texte
            };
            let message = if ferme {
                format!(
                    concat!(
                        "le canal retour de l'imprimante s'est fermé {} après l'épilogue et elle signale : {} ; le travail ",
                        "n'a peut-être pas été imprimé"
                    ),
                    d, pourquoi
                )
            } else {
                format!(
                    concat!(
                        "l'imprimante n'a pas confirmé la fin du travail {} après l'épilogue et signale : {} ; le travail ",
                        "n'a peut-être pas été imprimé"
                    ),
                    d, pourquoi
                )
            };
            self.ecrire(Niveau::Erreur, &message);
            return FinDeTravail::Echec;
        }
        if ferme {
            let message = format!(
                concat!(
                    "le canal retour de l'imprimante s'est fermé {} après l'épilogue sans confirmer la fin du travail : on ne ",
                    "peut pas savoir s'il a été imprimé"
                ),
                d
            );
            self.ecrire(Niveau::Avertissement, &message);
            return FinDeTravail::SansCanal;
        }
        let message = format!(
            "l'imprimante n'a pas confirmé la fin du travail {d} après l'épilogue : on ne peut pas savoir s'il a été imprimé"
        );
        self.ecrire(Niveau::Avertissement, &message);
        FinDeTravail::NonConfirme
    }
}

// ------------------------------------------------------------------------------------------------------------------ l'imprimante

/// La conversation avec UNE imprimante pour UN travail. Voir le module pour D19 (pourquoi quatre traits) et D20 (la preuve).
#[derive(Debug)]
pub struct Imprimante<H: Horloge, J: Journal> {
    analyseur: Analyseur,
    c: Coeur<H, J>,
}

impl<H: Horloge, J: Journal> Imprimante<H, J> {
    /// Une conversation avec la preuve par défaut ([`PREUVE_PAR_DEFAUT`]).
    #[must_use]
    pub fn nouvelle(durees: Durees, langue: Langue, horloge: H, journal: J) -> Self {
        Self::avec_preuve(durees, langue, PREUVE_PAR_DEFAUT, horloge, journal)
    }

    /// Une conversation avec la preuve de vie donnée (D20).
    #[must_use]
    pub fn avec_preuve(
        durees: Durees,
        langue: Langue,
        preuve: Preuve,
        horloge: H,
        journal: J,
    ) -> Self {
        Self {
            analyseur: Analyseur::new(),
            c: Coeur {
                durees,
                langue,
                preuve,
                horloge,
                journal,
                posees: Vec::new(),
                montre: Vue::default(),
                info_posee: false,
                en_attente: None,
                ferme: false,
                derniere_ecriture: 0,
                a_ecrit: false,
                lignes: 0,
                plafond_dit: false,
                refus_dit: false,
                ignore: None,
                stats: Stats::default(),
                jeton: None,
                echo_vu: false,
                trame_vue: false,
                echo_autre: 0,
                att_classe: Classe::Info,
                att_texte: String::new(),
                sonde_info: false,
                epi_marque: false,
                epi_ms: 0,
                progres_ms: 0,
                trames_avant: 0,
                trames_apres: 0,
                verdict: Verdict::Rien,
                annule_par: Resultat::Aucun,
                fatal_dit: false,
            },
        }
    }

    /// L'horloge de cette conversation (les bancs relisent l'heure).
    pub fn horloge(&mut self) -> &mut H {
        &mut self.c.horloge
    }

    /// Le journal de cette conversation (les bancs relisent ce qui a été écrit).
    #[must_use]
    pub const fn journal(&self) -> &J {
        &self.c.journal
    }

    pub fn journal_mut(&mut self) -> &mut J {
        &mut self.c.journal
    }

    /// Une durée de cette conversation : le processus ne porte AUCUN nombre de durée, il demande.
    #[must_use]
    pub fn duree(&self, delai: Delai) -> Duree {
        self.c.durees.get(delai)
    }

    /// Le puits du canal retour (`m12w_printer_feed`) : d'abord ce qui était différé et dont l'heure est venue, puis les évènements de
    /// ces octets. `octets` vide : le temps a passé, rien d'autre.
    pub fn alimenter(&mut self, octets: &[u8]) {
        self.c.tick();
        if octets.is_empty() {
            return;
        }
        let c = &mut self.c;
        self.analyseur.nourrir(octets, &mut |ev| c.evenement(ev));
    }

    /// Un changement différé dont le délai est écoulé s'écrit.
    pub fn tick(&mut self) {
        self.c.tick();
    }

    /// Le canal retour est FERMÉ : plus aucune trame ne peut venir, l'anti-rebond n'a plus d'objet. Le changement DIFFÉRÉ, s'il y en a un,
    /// s'écrit tout de suite (sous le plafond de lignes, comme toute ligne) et ce qui arrive ensuite n'est plus différé : l'affichage
    /// finit égal au dernier état lu. Idempotente, sans effet si rien n'est différé. Aucun effet sur le flux d'impression.
    pub fn fermer(&mut self) {
        self.c.fermer();
    }

    /// UN tour de pompe, pour toutes les attentes : les octets rendus passent à l'analyseur (`alimenter`), un tour vide laisse le temps
    /// passer (`tick`), un canal fermé lâche ce que l'anti-rebond retenait (`fermer`). C'est aussi ce qu'appelle une boucle d'écriture
    /// bornée entre deux `write` (D19).
    pub fn pomper(&mut self, pompe: &mut dyn Pompe, delai_ms: u32) -> Pompage {
        match pompe.tour(delai_ms) {
            Tour::Octets(octets) => {
                self.alimenter(octets);
                Pompage::Octets
            }
            Tour::Rien => {
                self.c.tick();
                Pompage::Rien
            }
            Tour::Ferme => {
                self.c.fermer();
                Pompage::Ferme
            }
        }
    }

    /// Vide ce qui est DÉJÀ arrivé sur le canal, sans attendre (un tour de pompe à 0 ms tant qu'elle rend des octets, 64 tours au plus :
    /// un canal bavard ne retient pas l'appelant).
    fn vider(&mut self, pompe: &mut dyn Pompe) {
        for _ in 0..64 {
            if self.pomper(pompe, 0) != Pompage::Octets {
                return;
            }
        }
    }

    /// Pose UNE raison (sans `-error`) en dehors des évènements : pour les phases suivantes (sonde, attentes).
    pub fn poser(&mut self, raison: &[u8]) -> Pose {
        self.c.poser(raison)
    }

    /// Retire UNE raison posée par nous. N'écrit que pour une raison posée par nous et n'est jamais retenu par le plafond.
    pub fn retirer(&mut self, raison: &[u8]) {
        self.c.retirer(raison);
    }

    /// Fin du travail, quelle qu'en soit l'issue : retire TOUT ce que nous avons posé (jamais `STATE: none`), efface notre message
    /// `INFO:`, oublie l'état différé. Sans effet répété. À appeler à UN seul endroit, après la fin du travail.
    pub fn terminer(&mut self) {
        self.c.terminer();
    }

    /// Impose le jeton de CE travail (les bancs ; le processus passe par [`Imprimante::armer`]).
    ///
    /// # Errors
    /// [`JetonRefuse`] s'il est vide, trop long ou hors de `[0-9A-Za-z_-]`.
    pub fn imposer_jeton(&mut self, jeton: &[u8]) -> Result<(), JetonRefuse> {
        if !ustatus::jeton_valide(jeton) {
            return Err(JetonRefuse);
        }
        // `jeton_valide` ne laisse passer que de l'ASCII : la conversion ne perd rien.
        self.c.jeton = Some(String::from_utf8_lossy(jeton).into_owned());
        self.c.echo_vu = false;
        Ok(())
    }

    /// Arme le jeton de CE travail à partir du pid, de l'horloge monotone et d'un compteur du processus ([`jeton_d_execution`]). À faire
    /// AVANT la première écriture : la réponse peut arriver pendant que le préambule part. Sans effet si la preuve n'est pas l'écho.
    pub fn armer(&mut self, pid: u32, ns: u64, compteur: u32) {
        if self.c.preuve != Preuve::Echo {
            return;
        }
        // 34 octets au plus, alphabet [0-9a-f-] : toujours valide (test).
        let _ = self.imposer_jeton(jeton_d_execution(pid, ns, compteur).as_bytes());
    }

    /// Le jeton à écrire dans le flux, ou `None` (preuve par trame, ou rien d'armé) : alors `emit` n'écrit aucune ligne d'écho.
    #[must_use]
    pub fn jeton(&self) -> Option<&[u8]> {
        match (self.c.preuve, &self.c.jeton) {
            (Preuve::Echo, Some(j)) => Some(j.as_bytes()),
            _ => None,
        }
    }

    /// `true` si la sonde a eu sa réponse (l'écho au bon jeton, ou une trame d'état selon la preuve) : un canal qui n'a jamais répondu
    /// (absent, `/dev/null`, mort) ne sert à rien attendre après l'épilogue.
    #[must_use]
    pub fn a_repondu(&self) -> bool {
        self.c.a_repondu()
    }

    /// `true` si le DERNIER état lu est une panne qu'attendre ne règle pas (50xxx, moteur, four). C'est ce que demande l'abandon d'une
    /// écriture bloquée ; ne dit rien et n'écrit rien.
    #[must_use]
    pub fn fatale(&self) -> bool {
        self.c.att_classe == Classe::Fatale
    }

    /// Écrit l'ERROR: de la panne fatale (une seule fois par travail, même appelée deux fois).
    pub fn dire_fatal(&mut self) {
        self.c.dire_fatal();
    }

    /// L'ERROR: d'une écriture qui a expiré (`limite` dit après combien de temps). `fermeture` : c'était l'épilogue (le backend
    /// n'avale plus la fin du travail) et non un tampon de page. Dans les deux cas : éteindre puis rallumer.
    pub fn dire_ecriture_expiree(&mut self, limite: Duree, fermeture: bool) {
        let d = duree_lisible(limite.ms());
        let message = if fermeture {
            format!(
                concat!(
                    "l'imprimante n'a pas accepté la fin du travail en {} : éteignez puis rallumez l'imprimante, puis relancez ",
                    "l'impression"
                ),
                d
            )
        } else {
            format!(
                concat!(
                    "l'imprimante n'accepte plus de données, éteignez-la puis rallumez-la (aucun octet accepté en {}) : le ",
                    "travail est interrompu et la dernière page peut être coupée"
                ),
                d
            )
        };
        self.c.ecrire(Niveau::Erreur, &message);
    }

    /// La sonde : attend la réponse de l'imprimante. À `SondeDouce` de silence, UN `INFO:` « l'imprimante ne répond pas encore » (effacé
    /// dès la réponse) ; à `Sonde`, UN `ERROR:` qui dit quoi faire. Les échéances se mesurent à l'horloge depuis l'appel : un canal
    /// BAVARD (trames qui ne sont pas la réponse, échos d'un autre jeton) ne les repousse pas, et une réponse qui arrive après
    /// l'échéance ne sauve pas le travail.
    pub fn sonder(&mut self, pompe: &mut dyn Pompe, arret: &mut dyn Arret) -> Sonde {
        let t0 = self.c.horloge.maintenant_ms();
        let douce = u64::from(self.c.durees.get(Delai::SondeDouce).ms());
        let dure = u64::from(self.c.durees.get(Delai::Sonde).ms());
        let mut douce_dite = false;
        loop {
            if self.c.a_repondu() {
                self.c.retirer_info_sonde();
                return Sonde::Repond;
            }
            if arret.demande() {
                return Sonde::Arrete;
            }
            let ecoule = self.c.horloge.maintenant_ms().saturating_sub(t0);
            if ecoule >= dure {
                let d = duree_lisible(self.c.durees.get(Delai::Sonde).ms());
                let message = format!(
                    concat!(
                        "l'imprimante ne répond pas (aucune réponse en {}) : vérifiez qu'elle est allumée et reliée à ce Mac, ",
                        "éteignez-la puis rallumez-la, puis relancez l'impression"
                    ),
                    d
                );
                self.c.ecrire(Niveau::Erreur, &message);
                return Sonde::Silence;
            }
            if !douce_dite && ecoule >= douce {
                douce_dite = true;
                if self.c.budget(1) {
                    let d = duree_lisible(self.c.durees.get(Delai::Sonde).ms());
                    let message = format!(
                        "l'imprimante ne répond pas encore : attente de sa réponse (au plus {d})"
                    );
                    self.c.ecrire(Niveau::Info, &message);
                    self.c.info_posee = true;
                    self.c.sonde_info = true;
                    self.c.compter_ligne(1);
                    self.c.toucher();
                }
            }
            let mut reste = dure.saturating_sub(ecoule);
            if !douce_dite && douce.saturating_sub(ecoule) < reste {
                reste = douce.saturating_sub(ecoule);
            }
            if self.pomper(pompe, pas(reste)) == Pompage::Ferme {
                // plus de canal : ce n'est pas une panne. Mais ce que la dernière lecture a rendu compte d'abord.
                if self.c.a_repondu() {
                    self.c.retirer_info_sonde();
                    return Sonde::Repond;
                }
                self.c.retirer_info_sonde();
                return Sonde::Ferme;
            }
        }
    }

    /// L'attente d'une intervention, d'après le DERNIER état lu. `frontiere` : à une frontière du travail (limite `AttenteMilieu`, état
    /// rafraîchi d'abord, messages de milieu de travail) ; sinon avant le premier octet (limite `AttenteAvant`).
    fn attendre(
        &mut self,
        pompe: &mut dyn Pompe,
        arret: &mut dyn Arret,
        frontiere: bool,
    ) -> Attente {
        let delai = if frontiere {
            Delai::AttenteMilieu
        } else {
            Delai::AttenteAvant
        };
        let limite = u64::from(self.c.durees.get(delai).ms());
        if frontiere {
            // un canal qui vient de se fermer n'efface pas ce qu'il a dit : l'état est jugé plus bas
            self.vider(pompe);
        }
        let mut depart: Option<u64> = None;
        loop {
            if arret.demande() {
                return Attente::Arrete;
            }
            if self.c.att_classe == Classe::Fatale {
                self.c.dire_fatal();
                return Attente::Fatale;
            }
            if self.c.att_classe != Classe::Recuperable {
                return Attente::Go;
            }
            let maintenant = self.c.horloge.maintenant_ms();
            let t0 = *depart.get_or_insert(maintenant);
            let ecoule = maintenant.saturating_sub(t0);
            if ecoule >= limite {
                let d = duree_lisible(self.c.durees.get(delai).ms());
                let texte = &self.c.att_texte;
                let message = if frontiere {
                    format!(
                        concat!(
                            "intervention non faite après {} : {} ; le travail est clos là où il en est, relancez-le une fois ",
                            "l'imprimante prête"
                        ),
                        d, texte
                    )
                } else {
                    format!(
                        concat!(
                            "intervention non faite après {} : {} ; le travail est abandonné, relancez-le une fois l'imprimante ",
                            "prête"
                        ),
                        d, texte
                    )
                };
                self.c.ecrire(Niveau::Erreur, &message);
                return Attente::Delai;
            }
            if self.pomper(pompe, pas(limite.saturating_sub(ecoule))) == Pompage::Ferme {
                return Attente::Go; // plus de canal : on ne saura plus rien, on envoie comme avant
            }
        }
    }

    /// L'attente AVANT le premier octet de travail, d'après le DERNIER état lu. Récupérable (papier, porte, bourrage...) : on attend
    /// qu'un état sans intervention arrive, au plus `AttenteAvant` depuis le premier constat ; l'échéance n'est pas repoussée par un
    /// état qui change. Fatal : refus tout de suite. Aucun état lu : on ne devine pas, on continue.
    pub fn attendre_intervention(
        &mut self,
        pompe: &mut dyn Pompe,
        arret: &mut dyn Arret,
    ) -> Attente {
        self.attendre(pompe, arret, false)
    }

    /// L'attente à une FRONTIÈRE (entre deux pages, après la PAUSE du recto-verso) : d'abord on vide ce qui est déjà arrivé sur le canal
    /// (l'état lu est celui de MAINTENANT), puis même décision que [`Imprimante::attendre_intervention`] mais bornée par `AttenteMilieu`.
    /// Panne fatale : refus tout de suite. Intervention non faite à l'échéance : [`Attente::Delai`], ERROR écrit ; l'appelant clôt alors
    /// proprement le flux et sort en 1.
    pub fn attendre_frontiere(&mut self, pompe: &mut dyn Pompe, arret: &mut dyn Arret) -> Attente {
        self.attendre(pompe, arret, true)
    }

    /// À appeler quand notre épilogue est ENTIÈREMENT écrit : vide d'abord ce qui est déjà arrivé (un JOB END d'un travail précédent, lu
    /// juste avant, ne doit rien libérer), puis pose la marque. Les JOB/PAGE reçus AVANT ne libèrent rien ; ceux d'APRÈS comptent.
    pub fn epilogue_ecrit(&mut self, pompe: &mut dyn Pompe) {
        self.vider(pompe); // ce qui était déjà là est d'AVANT notre épilogue : il passe par `evenement`, non marqué
        self.c.epi_marque = true;
        self.c.epi_ms = self.c.horloge.maintenant_ms();
    }

    /// L'attente du JOB END APRÈS l'épilogue, comptée depuis la marque ([`Imprimante::epilogue_ecrit`]). Deux régimes :
    /// - A. un état RÉCUPÉRABLE est actif (le Go se joue ici : papier, porte, PAUSE) : jusqu'à `AttenteMilieu` ;
    /// - B. sinon : `FinDeTravail`, REPARTI À ZÉRO par tout JOB ou PAGE valide reçu après la marque (un document de 50 pages imprime
    ///   plus d'une minute), sans jamais dépasser `AttenteMilieu` depuis l'épilogue. Quand l'intervention est faite (A -> B), la fenêtre
    ///   repart aussi : sans cela un Go pressé à la minute 9 laisserait zéro seconde à l'impression.
    ///
    /// FORMES MESURÉES le 27/10 (P5) : le JOB END réel est `@PJL USTATUS JOB CR LF END CR LF RESULT=OK CR LF PAGES=1 CR LF FF` et la
    /// trame PAGE `@PJL USTATUS PAGE CR LF 1 CR LF FF`. Un END SANS `RESULT=` (ou d'une autre valeur) n'est ni un succès ni une
    /// annulation : il compte comme un signe de vie et l'attente continue.
    pub fn attendre_fin_de_travail(
        &mut self,
        pompe: &mut dyn Pompe,
        arret: &mut dyn Arret,
    ) -> FinDeTravail {
        if !self.c.epi_marque {
            self.epilogue_ecrit(pompe);
        }
        let fenetre = u64::from(self.c.durees.get(Delai::FinDeTravail).ms());
        let plafond = self
            .c
            .epi_ms
            .saturating_add(u64::from(self.c.durees.get(Delai::AttenteMilieu).ms()));
        let mut depuis = self.c.epi_ms; // d'où court la fenêtre du régime B
        let mut etait_recuperable = false;
        let mut ferme = false;
        loop {
            match self.c.verdict {
                Verdict::Fait => return FinDeTravail::Fait,
                Verdict::Annule => {
                    let message = format!(
                        "le travail a été annulé {} : rien de plus ne sera imprimé",
                        qui_a_annule(self.c.annule_par)
                    );
                    self.c.ecrire(Niveau::Erreur, &message);
                    return FinDeTravail::Annule;
                }
                Verdict::Rien => {}
            }
            let maintenant = self.c.horloge.maintenant_ms();
            if ferme {
                let depuis_epilogue = maintenant.saturating_sub(self.c.epi_ms);
                return self.c.non_confirme(true, depuis_epilogue);
            }
            if arret.demande() {
                return FinDeTravail::Arrete;
            }
            let recuperable = self.c.att_classe == Classe::Recuperable;
            if etait_recuperable && !recuperable {
                depuis = maintenant; // l'intervention est faite : l'impression commence, la fenêtre repart d'ici
            }
            etait_recuperable = recuperable;
            if self.c.progres_ms > depuis {
                depuis = self.c.progres_ms;
            }
            let limite = if recuperable {
                plafond
            } else {
                depuis.saturating_add(fenetre)
            }
            .min(plafond);
            if maintenant >= limite {
                let depuis_epilogue = maintenant.saturating_sub(self.c.epi_ms);
                return self.c.non_confirme(false, depuis_epilogue);
            }
            if self.pomper(pompe, pas(limite.saturating_sub(maintenant))) == Pompage::Ferme {
                ferme = true; // ce que cette dernière lecture a rendu compte d'abord (haut de boucle)
            }
        }
    }

    /// Tout l'état observable, d'un coup.
    #[must_use]
    pub fn observer(&self) -> Observation {
        let c = &self.c;
        Observation {
            posees: c.posees.clone(),
            montre: c.montre.clone(),
            info_posee: c.info_posee,
            en_attente: c.en_attente.clone(),
            ferme: c.ferme,
            derniere_ecriture_ms: c.derniere_ecriture,
            a_ecrit: c.a_ecrit,
            lignes: c.lignes,
            plafond_dit: c.plafond_dit,
            refus_dit: c.refus_dit,
            ignore: c.ignore,
            stats: c.stats,
            preuve: c.preuve,
            jeton: c.jeton.as_ref().map(|j| j.as_bytes().to_vec()),
            echo_vu: c.echo_vu,
            trame_vue: c.trame_vue,
            echo_autre: c.echo_autre,
            att_classe: c.att_classe,
            att_texte: c.att_texte.clone(),
            sonde_info: c.sonde_info,
            epi_marque: c.epi_marque,
            epi_ms: c.epi_ms,
            progres_ms: c.progres_ms,
            trames_avant: c.trames_avant,
            trames_apres: c.trames_apres,
            verdict: c.verdict.numero(),
            annule_par: c.annule_par,
            fatal_dit: c.fatal_dit,
            analyseur: self.analyseur.compteurs(),
            a_repondu: self.a_repondu(),
            fatale: self.fatale(),
            jeton_a_ecrire: self.jeton().map(<[u8]>::to_vec),
        }
    }
}

#[cfg(test)]
mod tests;
