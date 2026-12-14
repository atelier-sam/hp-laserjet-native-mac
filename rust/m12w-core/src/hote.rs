//! L'HÔTE : le transport réel branché sur l'imprimante, et [`principal`], le `main` de `src/main.c` moins le processus (P3.5b, D22).
//!
//! POURQUOI un module à part. [`crate::transport`] sait écrire sur un tuyau et regarder un canal retour, [`crate::printer`] sait
//! lire ce que dit l'imprimante : aucun des deux ne connaît l'autre (D19, quatre traits étroits, ni `Rc` ni `RefCell`). Ici, UN objet
//! les possède TOUS LES DEUX comme champs distincts et se les prête l'un à l'autre à chaque appel :
//! - la boucle d'écriture du transport reçoit l'imprimante sous la forme d'un [`Puits`] (`Cote`, emprunt de ce seul champ) ;
//! - les attentes de l'imprimante reçoivent le transport sous la forme d'une [`Pompe`] (l'autre champ).
//!
//! C'est l'exacte substitution de `m12w_emit_set_back_sink` / `set_back_closed` / `set_gate` / `set_abort` du C, où les rappels
//! partageaient un pointeur : ici, deux emprunts disjoints que le compilateur vérifie.
//!
//! [`Hote`] implémente [`Sortie`] (le flux écrit par lui) ET [`Crochets`] (ce que `main.c` fait entre les pages : `frontier`,
//! `log_write_failure`, `await_job_end`...). [`principal`] en est la mise en œuvre complète : arguments, environnement, PPD, travail,
//! descripteur 3, garde d'URI, sortie. Il reçoit tout du dehors (système, arguments en OCTETS, environnement, journal) : le binaire n'a
//! plus qu'à lui donner le vrai, et les tests lui donnent le faux (`transport/faux.rs`).

use crate::durees::{Delai, Durees};
use crate::erreurs::Erreur;
use crate::flux::{Ecrit, Segment, Sortie};
use crate::journal::{self, Niveau};
use crate::printer::{Arret, Attente, FinDeTravail, Imprimante, Journal, Pompe, Sonde};
use crate::spool::Spool;
use crate::states::choisir_langue;
use crate::traitement::{Crochets, traiter_hote};
use crate::transport::{ArretSysteme, HorlogeSysteme, Puits, SourceDescripteur, Transport};
use crate::{ppd, travail};
use m12w_sys::Systeme;
use std::ffi::OsStr;
use std::fs::File;
use std::io::Write;
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

/// L'entrée standard : le flux raster quand cupsd n'en donne pas de fichier (`STDIN_FILENO`).
pub const ENTREE: i32 = 0;
/// La sortie : le backend (`STDOUT_FILENO`).
pub const SORTIE: i32 = 1;
/// Le canal retour que le backend `usb` de CUPS ouvre pour nous (`BACK_CHANNEL_FD` de `src/main.c`).
pub const RETOUR: i32 = 3;

/// Seule une imprimante jointe par `usb:` ou `socket:` est sondée (`m12w_emit_uri_probes`). La liste est FERMÉE : tout le reste (URI
/// absente, `ipp:`, `dnssd:`, `lpd:`, `file:`...) garde le flux de HP, sans jeton, sans ligne d'écho, sans attente. Sensible à la casse :
/// cupsd écrit le schéma en minuscules, et le « : » fait partie du schéma.
#[must_use]
pub fn uri_sondee(uri: Option<&[u8]>) -> bool {
    uri.is_some_and(|u| u.starts_with(b"usb:") || u.starts_with(b"socket:"))
}

/// Le journal de production : chaque ligne part en UNE écriture sur le flux donné (stderr), et un échec est ignoré (stderr ne se rattrape
/// pas, le C fait de même).
#[derive(Debug)]
pub struct JournalFlux<W: Write>(pub W);

impl<W: Write> Journal for JournalFlux<W> {
    fn ecrire(&mut self, ligne: &[u8]) {
        let _ = journal::ecrire_ligne(&mut self.0, ligne);
    }
}

/// L'imprimante vue du transport : ce que la boucle d'écriture lui dit, et ce qu'elle lui demande. Emprunte le SEUL champ imprimante de
/// l'hôte, le temps d'un appel.
struct Cote<'a, 's, S: Systeme + ?Sized, J: Journal>(&'a mut Imprimante<HorlogeSysteme<'s, S>, J>);

impl<S: Systeme + ?Sized, J: Journal> Puits for Cote<'_, '_, S, J> {
    fn octets(&mut self, octets: &[u8]) {
        self.0.alimenter(octets);
    }

    fn temps(&mut self) {
        self.0.tick();
    }

    fn ferme(&mut self) {
        self.0.fermer();
    }

    fn panne_fatale(&self) -> bool {
        self.0.fatale()
    }

    /// `gate()` de `src/main.c` : la sonde d'abord (l'imprimante répond-elle ?), puis l'attente d'une intervention. Un refus a DÉJÀ été
    /// expliqué à cupsd par l'imprimante ; l'erreur rendue ne sert qu'à arrêter le travail.
    fn porte(&mut self, pompe: &mut dyn Pompe, arret: &mut dyn Arret) -> Result<(), Erreur> {
        match self.0.sonder(pompe, arret) {
            Sonde::Repond => {}
            // canal fermé en cours de sonde : ce n'est pas une panne, le travail part comme avant
            Sonde::Ferme => return Ok(()),
            Sonde::Silence => return Err(Erreur::Timeout),
            Sonde::Arrete => return Err(Erreur::Stop),
        }
        match self.0.attendre_intervention(pompe, arret) {
            Attente::Go => Ok(()),
            // une panne que l'attente ne règle pas : le travail est abandonné, le message est déjà parti
            Attente::Fatale => Err(Erreur::Io),
            Attente::Delai => Err(Erreur::Timeout),
            Attente::Arrete => Err(Erreur::Stop),
        }
    }
}

/// Le transport et l'imprimante d'UN travail, ensemble.
#[derive(Debug)]
pub struct Hote<'s, S: Systeme + ?Sized, J: Journal> {
    sys: &'s S,
    transport: Transport<'s, S>,
    imprimante: Imprimante<HorlogeSysteme<'s, S>, J>,
    /// L'URI est sondée : jeton, porte, abandon, attentes de frontière et de fin de travail (`armed` de `main.c`).
    arme: bool,
    /// Une échéance d'écriture (hors épilogue) a expiré : écrire la fin du travail ne servirait à rien (`g_wedged` de `main.c`).
    bloquee: bool,
}

impl<'s, S: Systeme + ?Sized, J: Journal> Hote<'s, S, J> {
    /// Un hôte qui écrit sur `sortie` et regarde `retour` s'il y en a un. L'épilogue est borné par `Fermeture` pour TOUTES les
    /// destinations (par `poll`, jamais par un signal d'horloge) ; le reste attend [`Hote::sonder_l_imprimante`].
    #[must_use]
    pub fn new(
        sys: &'s S,
        sortie: i32,
        retour: Option<i32>,
        imprimante: Imprimante<HorlogeSysteme<'s, S>, J>,
    ) -> Self {
        let mut transport = Transport::new(sys, sortie, retour);
        transport.poser_close(imprimante.duree(Delai::Fermeture));
        Self {
            sys,
            transport,
            imprimante,
            arme: false,
            bloquee: false,
        }
    }

    /// L'URI est sondée (`usb:`, `socket:`) : arme le jeton AVANT la première écriture (la réponse peut arriver pendant que le préambule
    /// part), pose la porte, borne l'écriture à `AttenteMilieu` (aucun octet accepté pendant ce temps au milieu d'un tampon = l'imprimante
    /// est bloquée) et arme l'abandon sur panne fatale. Une destination sans retour d'état garde l'écriture sans borne d'avant.
    pub fn sonder_l_imprimante(&mut self, pid: u32) {
        self.arme = true;
        self.imprimante.armer(pid, self.sys.maintenant_ns(), 0);
        self.transport
            .poser_porte(self.imprimante.jeton().map(<[u8]>::to_vec));
        self.transport
            .poser_stall(self.imprimante.duree(Delai::AttenteMilieu));
        self.transport.poser_abandon(true);
    }

    /// UN seul point de retrait, après la fin du travail quelle qu'en soit l'issue (succès, échec, SIGTERM) : une raison posée par ce
    /// travail ne doit pas rester dans la file (`m12w_printer_finish`).
    pub fn terminer(&mut self) {
        self.imprimante.terminer();
    }

    /// L'imprimante (les tests relisent ce qu'elle a vu).
    #[must_use]
    pub const fn imprimante(&self) -> &Imprimante<HorlogeSysteme<'s, S>, J> {
        &self.imprimante
    }

    /// Le transport (les tests relisent ses marques).
    #[must_use]
    pub const fn transport(&self) -> &Transport<'s, S> {
        &self.transport
    }

    /// Le journal de la conversation : le même que celui de l'imprimante, pour que toutes les lignes sortent dans l'ordre.
    pub fn journal_mut(&mut self) -> &mut J {
        self.imprimante.journal_mut()
    }

    /// Une ligne de journal du niveau `niveau`.
    fn dire(&mut self, niveau: Niveau, message: &str) {
        let ligne = journal::ligne(niveau, message.as_bytes());
        self.imprimante.journal_mut().ecrire(&ligne);
    }
}

impl<S: Systeme + ?Sized, J: Journal> Sortie for Hote<'_, S, J> {
    fn ecrire(&mut self, octets: &[u8]) -> Result<usize, Erreur> {
        self.ecrire_tout(octets, Segment::Corps)
            .resultat
            .map(|()| octets.len())
    }

    fn ecrire_tout(&mut self, octets: &[u8], segment: Segment) -> Ecrit {
        let Self {
            transport,
            imprimante,
            ..
        } = self;
        transport.ecrire_tout(octets, segment, &mut Cote(imprimante))
    }
}

impl<S: Systeme + ?Sized, J: Journal> Crochets for Hote<'_, S, J> {
    fn arret_demande(&mut self) -> bool {
        self.sys.arret_demande()
    }

    /// `frontier()` de `main.c`.
    fn frontiere(&mut self) -> bool {
        if !self.arme {
            return false;
        }
        let mut arret = ArretSysteme(self.sys);
        match self
            .imprimante
            .attendre_frontiere(&mut self.transport, &mut arret)
        {
            Attente::Go => false,
            Attente::Arrete => {
                self.dire(
                    Niveau::Info,
                    "arrêt demandé : le travail est interrompu pendant l'attente de l'imprimante",
                );
                true
            }
            Attente::Fatale | Attente::Delai => true,
        }
    }

    fn ligne(&mut self, ligne: &[u8]) {
        self.imprimante.journal_mut().ecrire(ligne);
    }

    /// `log_begin_failure` et `log_write_failure` de `main.c`, la part qui parle à l'imprimante.
    fn ecriture_expliquee(&mut self, erreur: Erreur, fermeture: bool) -> bool {
        // la porte, quand elle refuse, a déjà écrit son ERROR (sauf un arrêt demandé, qui reste un INFO comme partout)
        if !fermeture && self.transport.porte_refusee() && erreur != Erreur::Stop {
            return true;
        }
        if self.transport.abandonnee() {
            self.imprimante.dire_fatal();
            return true;
        }
        if erreur == Erreur::Timeout
            && let Some(limite) = self.transport.limite_atteinte()
        {
            self.imprimante.dire_ecriture_expiree(limite, fermeture);
            if !fermeture {
                self.bloquee = true;
            }
            return true;
        }
        false
    }

    fn imprimante_bloquee(&mut self) -> bool {
        self.bloquee
    }

    /// Quand l'épilogue est ENTIÈREMENT écrit, la marque est posée : l'attente du JOB END compte depuis là.
    fn epilogue_ecrit(&mut self) {
        if self.arme {
            self.imprimante.epilogue_ecrit(&mut self.transport);
        }
    }

    /// `await_job_end` de `main.c` : le travail est entièrement parti, on ne sort pas avant que l'imprimante ait dit ce qu'elle en a fait.
    /// Seulement si elle a répondu à la sonde (un canal absent, fermé ou muet ne dira rien).
    fn attendre_la_fin(&mut self) -> bool {
        if !(self.arme && self.imprimante.a_repondu()) {
            return false;
        }
        let mut arret = ArretSysteme(self.sys);
        match self
            .imprimante
            .attendre_fin_de_travail(&mut self.transport, &mut arret)
        {
            // l'avertissement est parti, l'imprimante n'a rien dit de contraire
            FinDeTravail::Fait | FinDeTravail::NonConfirme | FinDeTravail::SansCanal => false,
            FinDeTravail::Annule | FinDeTravail::Echec => true,
            FinDeTravail::Arrete => {
                self.dire(
                    Niveau::Info,
                    "arrêt demandé : l'attente de la fin du travail est interrompue",
                );
                true
            }
        }
    }
}

/// Le filtre, de ses arguments à son code de sortie (`main` de `src/main.c`).
///
/// - `args` : `argv` EN OCTETS, `argv[0]` compris (5 ou 6 arguments de CUPS) ;
/// - `env` : l'environnement lu en octets (`PPD`, `DEVICE_URI`, `LC_ALL`, `LC_MESSAGES`, `LANG` et les sept durées) ;
/// - `journal` : ce qui part sur stderr, ligne par ligne.
///
/// Les signaux ne sont PAS installés ici : c'est l'affaire du processus (`m12w_sys::installer_signaux`, une fois). Rend 0 si tout le
/// travail est parti et que l'imprimante n'a rien dit de contraire, 1 sinon.
pub fn principal<S: Systeme + ?Sized, J: Journal>(
    sys: &S,
    args: &[Vec<u8>],
    env: &dyn Fn(&str) -> Option<Vec<u8>>,
    journal: &mut J,
) -> i32 {
    if args.len() != 6 && args.len() != 7 {
        journal.ecrire(&journal::ligne(
            Niveau::Erreur,
            b"usage: rastertom12w job utilisateur titre copies options [fichier]",
        ));
        return 1;
    }
    // Le canal retour (descripteur 3, ouvert par cupsd quand le backend en a un) se décide AVANT d'ouvrir le fichier raster.
    // WHY : sans descripteur 3 (ligne de commande, `cupsfilter`), `open()` rend le plus petit numéro libre, donc 3 ; testé
    // APRÈS, le fichier raster passait pour le canal retour, le transport en lisait des octets (offset partagé) comme des
    // réponses de l'imprimante, et le filtre perdait des pages (« flux raster tronqué », ou une page manquante sans erreur
    // quand la coupure tombait entre deux pages). Défaut hérité du filtre C (`back_channel()`), corrigé dans les deux ;
    // trouvé à la revue terminale du 11/11/2026.
    let retour = sys.drapeaux_descripteur(RETOUR).ok().map(|_| RETOUR);
    let fichier = match args.get(6) {
        None => None,
        Some(chemin) => match File::open(Path::new(OsStr::from_bytes(chemin))) {
            Ok(f) => Some(f),
            Err(_) => {
                let message = [
                    "impossible d'ouvrir le fichier raster « ".as_bytes(),
                    chemin,
                    " »".as_bytes(),
                ]
                .concat();
                journal.ecrire(&journal::ligne(Niveau::Erreur, &message));
                return 1;
            }
        },
    };
    let entree = fichier.as_ref().map_or(ENTREE, AsRawFd::as_raw_fd);

    let durees = Durees::charger(env);
    let lc_all = env("LC_ALL");
    let lc_messages = env("LC_MESSAGES");
    let lang = env("LANG");
    let langue = choisir_langue(lc_all.as_deref(), lc_messages.as_deref(), lang.as_deref());
    let imprimante = Imprimante::nouvelle(durees, langue, HorlogeSysteme(sys), &mut *journal);
    let mut hote = Hote::new(sys, SORTIE, retour, imprimante);

    let reussi = executer(sys, &mut hote, args, env, entree);
    // UN seul point de retrait, quelle que soit l'issue ; le fichier raster ne se ferme qu'après (comme `close(in_fd)` du C)
    hote.terminer();
    drop(fichier);
    i32::from(!reussi)
}

/// `run()` de `src/main.c` : du PPD à la fin du travail. Rend vrai si tout est parti et confirmé.
fn executer<S: Systeme + ?Sized, J: Journal>(
    sys: &S,
    hote: &mut Hote<'_, S, J>,
    args: &[Vec<u8>],
    env: &dyn Fn(&str) -> Option<Vec<u8>>,
    entree: i32,
) -> bool {
    let Some(chemin) = env("PPD").filter(|p| !p.is_empty()) else {
        hote.dire(
            Niveau::Erreur,
            "la variable PPD est absente : cupsd ne l'a pas fournie",
        );
        return false;
    };
    let ppd = match ppd::charger(Path::new(OsStr::from_bytes(&chemin))) {
        Ok(p) => p,
        Err(e) => {
            let message = [
                "PPD « ".as_bytes(),
                &chemin,
                " » : ".as_bytes(),
                e.message().as_bytes(),
            ]
            .concat();
            hote.ligne(&journal::ligne(Niveau::Erreur, &message));
            return false;
        }
    };
    let titre = args.get(3).map_or(&[][..], Vec::as_slice);
    let options = args.get(5).map_or(&[][..], Vec::as_slice);
    let Ok(travail) = travail::creer(titre, options, &ppd, &mut |l: &[u8]| hote.ligne(l)) else {
        return false; // le message qui nomme l'option est déjà parti
    };
    // Garde d'URI : le jeton est armé ICI, avant la première écriture
    if uri_sondee(env("DEVICE_URI").as_deref()) {
        hote.sonder_l_imprimante(std::process::id());
    }
    traiter_hote(
        SourceDescripteur::new(sys, entree),
        &travail,
        &mut *hote,
        Spool::production(),
    )
    .reussi
}

#[cfg(test)]
mod tests;
