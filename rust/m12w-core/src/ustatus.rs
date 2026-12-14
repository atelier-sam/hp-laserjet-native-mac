//! L'analyseur des trames d'état que l'imprimante renvoie sur le canal retour du backend (descripteur 3) : `@PJL USTATUS
//! DEVICE|JOB|PAGE`, la réponse à `@PJL INFO STATUS` et la réponse à `@PJL ECHO <jeton>`. Miroir de `src/ustatus.c`, évènement pour
//! évènement et compteur pour compteur (`cargo xtask differentiel ustatus`).
//!
//! Une trame est une ligne d'en-tête, des lignes `CLE=valeur` terminées par CR LF, puis FF (0x0C) :
//!
//! ```text
//! @PJL INFO STATUS CR LF  CODE=41102 CR LF  DISPLAY="Normal" CR LF  ONLINE=FALSE CR LF  FF
//! ```
//!
//! LE CANAL RETOUR EST UNE ENTRÉE NON FIABLE : l'imprimante y renvoie `NAME=`, le titre choisi par l'utilisateur du document, et
//! `DISPLAY=`, un texte localisé et libre. Donc `CODE=`, `ONLINE=`, `PAGES=` et `RESULT=` ne comptent que s'ils COMMENCENT une
//! ligne, et `NAME=` et `DISPLAY=` n'ont aucune branche : ils ne sont ni lus ni copiés (un évènement ne porte AUCUN texte venu de
//! l'imprimante, hormis le jeton d'un écho, une suite de `[0-9A-Za-z_-]` d'au plus [`JETON_MAX`] octets). La mémoire est bornée
//! d'avance : un tampon de ligne de [`LIGNE_MAX`] octets, aucune allocation par trame, au plus [`LIGNES_MAX`] lignes lues par trame ;
//! une ligne trop longue est JETÉE jusqu'au CR LF suivant (jamais tronquée en une ligne qui aurait l'air valide). Ce qui n'est pas
//! reconnu est rejeté ou ignoré, jamais deviné. Le résultat ne dépend pas du découpage de l'entrée.
//!
//! Types : le C range `has_code` + `code` et `pages` (-1 si absent) dans l'évènement ; ici ce sont deux `Option<u32>`. Le C appelle un
//! puits `(fn, ctx)` ; ici [`Analyseur::nourrir`] reçoit une fermeture `FnMut(&Evenement)` à CHAQUE appel, ce qui laisse l'appelant
//! (l'imprimante, `crate::printer`) emprunter ses autres champs sans `Rc` ni `RefCell` (D19). Les compteurs sont des `u64` qui
//! saturent : un compteur qui repasse à 0 ferait croire à une entrée saine.
//!
//! Différence voulue : le C accepte un puits NUL (les compteurs tournent quand même, gardé par `test_ustatus.c`) ; ici la fermeture est
//! obligatoire, `|_| {}` la remplace.

/// Octets d'une ligne (CR LF exclus) ; au-delà, elle est jetée jusqu'au CR LF suivant.
pub const LIGNE_MAX: usize = 128;
/// Lignes lues par trame, l'en-tête exclu ; les suivantes sont ignorées (une ligne jetée pour sa longueur compte quand même).
pub const LIGNES_MAX: u32 = 32;
/// `CODE=` et `PAGES=` : 1 à 5 chiffres, zéros en tête compris.
pub const CODE_MAX: u32 = 99_999;
/// Octets du jeton d'une réponse `@PJL ECHO` ; au-delà, la trame est rejetée.
pub const JETON_MAX: usize = 40;

const FF: u8 = 0x0C;
const CHIFFRES_MAX: usize = 5;

/// La nature d'une trame acceptée.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Genre {
    /// `@PJL USTATUS DEVICE`
    Device,
    /// La réponse à `@PJL INFO STATUS`.
    InfoStatus,
    /// `@PJL USTATUS JOB` : début, fin ou annulation d'un travail.
    Job,
    /// `@PJL USTATUS PAGE`
    Page,
    /// La réponse à `@PJL ECHO <jeton>` : `@PJL ECHO <jeton> CR LF FF`, rien d'autre (mesuré le 26/10).
    Echo,
}

impl Genre {
    /// Le numéro du C (`m12w_ustatus_kind`) : 1 à 5. Sert au différentiel.
    #[must_use]
    pub const fn numero(self) -> u32 {
        match self {
            Self::Device => 1,
            Self::InfoStatus => 2,
            Self::Job => 3,
            Self::Page => 4,
            Self::Echo => 5,
        }
    }
}

/// `ONLINE=` : absent ou illisible (la trame est alors rejetée), faux ou vrai.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EnLigne {
    Inconnu,
    Faux,
    Vrai,
}

impl EnLigne {
    /// Le numéro du C (`m12w_ustatus_online`) : 0 à 2.
    #[must_use]
    pub const fn numero(self) -> u32 {
        match self {
            Self::Inconnu => 0,
            Self::Faux => 1,
            Self::Vrai => 2,
        }
    }
}

/// La phase d'une trame JOB.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Aucune,
    Debut,
    Fin,
    Annule,
}

impl Phase {
    /// Le numéro du C (`m12w_ustatus_phase`) : 0 à 3.
    #[must_use]
    pub const fn numero(self) -> u32 {
        match self {
            Self::Aucune => 0,
            Self::Debut => 1,
            Self::Fin => 2,
            Self::Annule => 3,
        }
    }
}

/// `RESULT=` d'une trame JOB.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Resultat {
    Aucun,
    Ok,
    AnnuleParUtilisateur,
    AnnuleParOrdinateur,
    AnnuleParRessources,
    /// `RESULT=` présent mais d'une autre valeur : jamais lu comme un succès, jamais rejeté.
    Autre,
}

impl Resultat {
    /// Le numéro du C (`m12w_ustatus_result`) : 0 à 5.
    #[must_use]
    pub const fn numero(self) -> u32 {
        match self {
            Self::Aucun => 0,
            Self::Ok => 1,
            Self::AnnuleParUtilisateur => 2,
            Self::AnnuleParOrdinateur => 3,
            Self::AnnuleParRessources => 4,
            Self::Autre => 5,
        }
    }
}

/// Une trame close par FF et acceptée. Aucun champ texte hors du jeton, exprès.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Evenement {
    pub genre: Genre,
    /// Le `CODE=` valide (0 à [`CODE_MAX`]) ; toujours `Some` pour `Device` et `InfoStatus` (sans code, la trame est rejetée).
    pub code: Option<u32>,
    pub en_ligne: EnLigne,
    pub phase: Phase,
    pub resultat: Resultat,
    /// `PAGES=` (0 à [`CODE_MAX`]) ; `None` s'il est absent ou illisible.
    pub pages: Option<u32>,
    jeton: [u8; JETON_MAX],
    jeton_longueur: usize,
}

impl Evenement {
    fn neuf(genre: Genre, phase: Phase) -> Self {
        Self {
            genre,
            code: None,
            en_ligne: EnLigne::Inconnu,
            phase,
            resultat: Resultat::Aucun,
            pages: None,
            jeton: [0; JETON_MAX],
            jeton_longueur: 0,
        }
    }

    /// Le jeton de l'en-tête d'un écho (vide pour toute autre trame).
    #[must_use]
    pub fn jeton(&self) -> &[u8] {
        self.jeton.get(..self.jeton_longueur).unwrap_or(&[])
    }
}

/// Compteurs observables : saturent, ne rebouclent pas.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Compteurs {
    /// Trames acceptées, donc évènements émis.
    pub trames: u64,
    /// Trames rejetées : valeur illisible ou ambiguë, code absent, trame abandonnée par un nouvel en-tête.
    pub mal_formees: u64,
    /// Lignes plus longues que [`LIGNE_MAX`], ou coupées par un FF avant leur CR LF.
    pub lignes_jetees: u64,
}

fn compter(c: &mut u64) {
    *c = c.saturating_add(1);
}

/// `true` si `jeton` est un jeton d'écho bien formé : 1 à [`JETON_MAX`] octets de `[0-9A-Za-z_-]`, rien d'autre.
///
/// UNE seule définition pour ce que nous ÉCRIVONS (le flux, `crate::printer`) et ce que nous LISONS (l'analyseur) : un jeton que nous
/// mettons sur le fil est toujours un jeton que nous reconnaissons au retour, et un octet quelconque n'y passe jamais.
#[must_use]
pub fn jeton_valide(jeton: &[u8]) -> bool {
    !jeton.is_empty()
        && jeton.len() <= JETON_MAX
        && jeton
            .iter()
            .all(|&c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-')
}

/// 1 à 5 chiffres, rien d'autre : ni signe, ni espace, ni lettre, ni chiffre de plus. Un zéro en tête compte dans les 5.
fn lire_nombre(texte: &[u8]) -> Option<u32> {
    if texte.is_empty() || texte.len() > CHIFFRES_MAX {
        return None;
    }
    let mut v: u32 = 0;
    for &c in texte {
        if !c.is_ascii_digit() {
            return None;
        }
        v = v
            .saturating_mul(10)
            .saturating_add(u32::from(c.saturating_sub(b'0')));
    }
    Some(v)
}

/// Une ligne d'en-tête reconnue : exactement ces cinq, rien derrière. Pour un écho, le reste de la ligne est le jeton, jugé plus tard.
/// `USTATUS JOB` peut porter sa phase sur la même ligne (`USTATUS JOB END`).
fn en_tete(ligne: &[u8]) -> Option<(Genre, Phase, &[u8])> {
    let p = ligne.strip_prefix(b"@PJL ")?;
    if let Some(jeton) = p.strip_prefix(b"ECHO ") {
        return Some((Genre::Echo, Phase::Aucune, jeton));
    }
    match p {
        b"INFO STATUS" => return Some((Genre::InfoStatus, Phase::Aucune, &[])),
        b"USTATUS DEVICE" => return Some((Genre::Device, Phase::Aucune, &[])),
        b"USTATUS PAGE" => return Some((Genre::Page, Phase::Aucune, &[])),
        _ => {}
    }
    let reste = p.strip_prefix(b"USTATUS JOB")?;
    let phase = match reste {
        b"" => Phase::Aucune,
        b" START" => Phase::Debut,
        b" END" => Phase::Fin,
        b" CANCELED" => Phase::Annule,
        _ => return None,
    };
    Some((Genre::Job, phase, &[]))
}

fn phase_de(texte: &[u8]) -> Phase {
    match texte {
        b"START" => Phase::Debut,
        b"END" => Phase::Fin,
        b"CANCELED" => Phase::Annule,
        _ => Phase::Aucune,
    }
}

/// Toute valeur inconnue (ou vide) est `Autre` : jamais lue comme un succès, jamais rejetée.
fn resultat_de(texte: &[u8]) -> Resultat {
    match texte {
        b"OK" => Resultat::Ok,
        b"USER_CANCELED" => Resultat::AnnuleParUtilisateur,
        b"HOST_CANCELED" => Resultat::AnnuleParOrdinateur,
        b"RESOURCE_CANCELED" => Resultat::AnnuleParRessources,
        _ => Resultat::Autre,
    }
}

/// L'état de la trame en cours, séparé du tampon de ligne pour que l'un se lise pendant que l'autre s'écrit (emprunts disjoints).
#[derive(Debug, Clone, Copy)]
struct Trame {
    en_trame: bool,
    /// La trame en cours est ambiguë ou illisible : elle sera rejetée à son FF.
    mauvaise: bool,
    /// Lignes de la trame en cours, l'en-tête exclu.
    lignes: u32,
    ev: Evenement,
    compteurs: Compteurs,
}

impl Trame {
    /// Une ligne complète (CR LF reçu, plus courte que le tampon).
    fn sur_ligne(&mut self, ligne: &[u8]) {
        if let Some((genre, phase, jeton)) = en_tete(ligne) {
            if self.en_trame {
                compter(&mut self.compteurs.mal_formees); // un nouvel en-tête avant le FF : la trame précédente est abandonnée
            }
            self.commencer(genre, phase, jeton);
            return;
        }
        if self.en_trame {
            self.ligne_du_corps(ligne);
        }
        // hors trame : octets parasites, `@PJL` inconnu... ignorés jusqu'au prochain en-tête reconnu
    }

    fn commencer(&mut self, genre: Genre, phase: Phase, jeton: &[u8]) {
        self.ev = Evenement::neuf(genre, phase);
        self.en_trame = true;
        self.mauvaise = false;
        self.lignes = 0;
        if genre != Genre::Echo {
            return;
        }
        // Un jeton vide, trop long ou hors alphabet : la trame est rejetée à son FF. On ne copie rien de ce qu'on rejette.
        if !jeton_valide(jeton) {
            self.mauvaise = true;
            return;
        }
        if let Some(dest) = self.ev.jeton.get_mut(..jeton.len()) {
            dest.copy_from_slice(jeton);
            self.ev.jeton_longueur = jeton.len();
        }
    }

    /// Une ligne `CLE=valeur` du corps de la trame. Seules quatre clés comptent, et seulement en début de ligne ; `NAME=` et
    /// `DISPLAY=` n'ont AUCUNE branche : ce qu'elles contiennent, même un `CODE=40021` au milieu, n'est jamais lu.
    ///
    /// Qui décide d'un état (`CODE`, `ONLINE`, `RESULT`) est strict : valeur illisible, ou clé répétée avec une AUTRE valeur, rejette
    /// la trame. `PAGES` ne sert qu'à l'affichage : illisible, elle est ignorée.
    fn ligne_du_corps(&mut self, ligne: &[u8]) {
        if self.lignes >= LIGNES_MAX {
            return;
        }
        self.lignes = self.lignes.saturating_add(1);
        if self.ev.genre == Genre::Echo {
            return; // la réponse à ECHO se réduit à son en-tête : un corps éventuel ne dit rien et n'est pas lu
        }
        if let Some(valeur) = ligne.strip_prefix(b"CODE=") {
            match lire_nombre(valeur) {
                None => self.mauvaise = true,
                Some(v) if self.ev.code.is_some_and(|c| c != v) => self.mauvaise = true,
                Some(v) => self.ev.code = Some(v),
            }
        } else if let Some(valeur) = ligne.strip_prefix(b"ONLINE=") {
            let lu = match valeur {
                b"TRUE" => EnLigne::Vrai,
                b"FALSE" => EnLigne::Faux,
                _ => EnLigne::Inconnu,
            };
            if lu == EnLigne::Inconnu
                || (self.ev.en_ligne != EnLigne::Inconnu && self.ev.en_ligne != lu)
            {
                self.mauvaise = true;
            } else {
                self.ev.en_ligne = lu;
            }
        } else if let Some(valeur) = ligne.strip_prefix(b"PAGES=") {
            if let Some(v) = lire_nombre(valeur) {
                if self.ev.pages.is_some_and(|p| p != v) {
                    self.mauvaise = true;
                } else {
                    self.ev.pages = Some(v);
                }
            }
        } else if let Some(valeur) = ligne.strip_prefix(b"RESULT=") {
            let lu = resultat_de(valeur);
            if self.ev.resultat != Resultat::Aucun && self.ev.resultat != lu {
                self.mauvaise = true;
            } else {
                self.ev.resultat = lu;
            }
        } else if self.lignes == 1 && self.ev.genre == Genre::Job {
            // Seconde forme possible de la phase : une ligne seule, `START`, `END` ou `CANCELED`, en première ligne du corps. C'est
            // la forme RÉELLE de la M12w pour START et END (mesurée le 27/10, P5) ; la phase sur l'en-tête l'est aussi, par
            // prudence : on accepte les deux, et deux phases contradictoires rejettent la trame.
            let phase = phase_de(ligne);
            if phase != Phase::Aucune {
                if self.ev.phase != Phase::Aucune && self.ev.phase != phase {
                    self.mauvaise = true;
                } else {
                    self.ev.phase = phase;
                }
            }
        }
        // tout autre champ (NAME, DISPLAY, inconnu) : ignoré
    }

    fn cloturer(&mut self, sortie: &mut impl FnMut(&Evenement)) {
        self.en_trame = false;
        let besoin_de_code = matches!(self.ev.genre, Genre::Device | Genre::InfoStatus);
        if self.mauvaise || (besoin_de_code && self.ev.code.is_none()) {
            compter(&mut self.compteurs.mal_formees);
            return;
        }
        compter(&mut self.compteurs.trames);
        let copie = self.ev; // copie : la fermeture ne tient pas notre structure en main
        sortie(&copie);
    }
}

/// L'analyseur : un automate octet par octet à tampon de ligne fixe. Une instance = une structure, sans état global ; plusieurs
/// analyseurs coexistent.
#[derive(Debug, Clone)]
pub struct Analyseur {
    ligne: [u8; LIGNE_MAX],
    longueur: usize,
    /// Un CR vient d'arriver : il fait partie de la ligne si un autre octet que LF le suit.
    cr_en_attente: bool,
    /// La ligne en cours a dépassé le tampon : on la jette jusqu'au CR LF.
    deborde: bool,
    trame: Trame,
}

impl Default for Analyseur {
    fn default() -> Self {
        Self::new()
    }
}

impl Analyseur {
    #[must_use]
    pub fn new() -> Self {
        Self {
            ligne: [0; LIGNE_MAX],
            longueur: 0,
            cr_en_attente: false,
            deborde: false,
            trame: Trame {
                en_trame: false,
                mauvaise: false,
                lignes: 0,
                ev: Evenement::neuf(Genre::Device, Phase::Aucune),
                compteurs: Compteurs::default(),
            },
        }
    }

    /// Les compteurs, à lire de l'extérieur.
    #[must_use]
    pub const fn compteurs(&self) -> Compteurs {
        self.trame.compteurs
    }

    /// Consomme des octets quelconques (0x00 et 8 bits compris), par morceaux de n'importe quelle taille. `sortie` est appelée une
    /// fois par trame acceptée, quand le FF la clôt.
    pub fn nourrir(&mut self, octets: &[u8], sortie: &mut impl FnMut(&Evenement)) {
        for &c in octets {
            self.octet(c, sortie);
        }
    }

    fn octet(&mut self, c: u8, sortie: &mut impl FnMut(&Evenement)) {
        if c == FF {
            self.sur_ff(sortie);
            return;
        }
        // Fin de ligne = CR LF, exactement. Un LF seul est un octet de contenu, pas une fin de ligne : sinon un titre qui en
        // contiendrait un ferait commencer une ligne `CODE=` de son choix.
        if c == b'\n' && self.cr_en_attente {
            self.fin_de_ligne();
            return;
        }
        if self.cr_en_attente {
            self.pousser(b'\r'); // le CR d'avant n'était pas suivi de LF : c'est du contenu
            self.cr_en_attente = false;
        }
        if c == b'\r' {
            self.cr_en_attente = true;
            return;
        }
        self.pousser(c);
    }

    /// Octet de contenu de ligne. À la 129e, la ligne est jetée en entier (jusqu'au CR LF) : jamais coupée en une ligne qui pourrait
    /// être lue comme valide.
    fn pousser(&mut self, c: u8) {
        if self.deborde {
            return;
        }
        match self.ligne.get_mut(self.longueur) {
            Some(case) => {
                *case = c;
                self.longueur = self.longueur.saturating_add(1);
            }
            None => {
                self.deborde = true;
                self.longueur = 0;
                compter(&mut self.trame.compteurs.lignes_jetees);
            }
        }
    }

    fn fin_de_ligne(&mut self) {
        if self.deborde {
            // la ligne jetée compte parmi les lignes lues de la trame : le plafond de 32 borne le travail, quoi que contiennent
            // les lignes
            if self.trame.en_trame && self.trame.lignes < LIGNES_MAX {
                self.trame.lignes = self.trame.lignes.saturating_add(1);
            }
        } else {
            let Self {
                ligne,
                longueur,
                trame,
                ..
            } = self;
            trame.sur_ligne(ligne.get(..*longueur).unwrap_or(&[]));
        }
        self.longueur = 0;
        self.deborde = false;
        self.cr_en_attente = false;
    }

    fn sur_ff(&mut self, sortie: &mut impl FnMut(&Evenement)) {
        // une ligne commencée mais jamais finie par CR LF n'est pas une ligne : jetée, et comptée
        if !self.deborde && (self.longueur > 0 || self.cr_en_attente) {
            compter(&mut self.trame.compteurs.lignes_jetees);
        }
        self.longueur = 0;
        self.deborde = false;
        self.cr_en_attente = false;
        if self.trame.en_trame {
            self.trame.cloturer(sortie);
        }
        // un FF hors trame est ignoré
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::PathBuf;

    type Essai = Result<(), String>;

    /// Ce qu'un analyseur a rendu pour une entrée.
    struct Passe {
        evs: Vec<Evenement>,
        c: Compteurs,
    }

    /// Joue `donnees` sur un analyseur neuf, par morceaux de `morceau` octets (0 = d'un bloc).
    fn jouer(donnees: &[u8], morceau: usize) -> Passe {
        let mut a = Analyseur::new();
        let mut evs = Vec::new();
        if morceau == 0 {
            a.nourrir(donnees, &mut |e| evs.push(*e));
        } else {
            for m in donnees.chunks(morceau) {
                a.nourrir(m, &mut |e| evs.push(*e));
            }
        }
        Passe {
            evs,
            c: a.compteurs(),
        }
    }

    fn un(donnees: &[u8]) -> Passe {
        jouer(donnees, 0)
    }

    type Forme = (Genre, Option<u32>, EnLigne, Phase, Resultat, Option<u32>);

    fn forme(e: &Evenement) -> Forme {
        (e.genre, e.code, e.en_ligne, e.phase, e.resultat, e.pages)
    }

    /// Une trame DEVICE ou INFO STATUS : un code, ONLINE donné, rien d'autre.
    fn etat(genre: Genre, code: u32, en_ligne: EnLigne) -> Forme {
        (
            genre,
            Some(code),
            en_ligne,
            Phase::Aucune,
            Resultat::Aucun,
            None,
        )
    }

    /// Une trame JOB (sans code) ou PAGE.
    fn job(phase: Phase, resultat: Resultat, pages: Option<u32>) -> Forme {
        (Genre::Job, None, EnLigne::Inconnu, phase, resultat, pages)
    }

    fn sans_rien(genre: Genre) -> Forme {
        (
            genre,
            None,
            EnLigne::Inconnu,
            Phase::Aucune,
            Resultat::Aucun,
            None,
        )
    }

    fn eq_ev(p: &Passe, i: usize, attendu: Forme) -> Essai {
        let e = p
            .evs
            .get(i)
            .ok_or_else(|| format!("évènement {i} absent ({} reçus)", p.evs.len()))?;
        if forme(e) == attendu {
            Ok(())
        } else {
            Err(format!(
                "évènement {i} : {:?}, attendu {attendu:?}",
                forme(e)
            ))
        }
    }

    fn eq_echo(p: &Passe, i: usize, jeton: &[u8]) -> Essai {
        eq_ev(p, i, sans_rien(Genre::Echo))?;
        let e = p.evs.get(i).ok_or("évènement absent")?;
        if e.jeton() == jeton {
            Ok(())
        } else {
            Err(format!("jeton {:?}, attendu {jeton:?}", e.jeton()))
        }
    }

    fn eq_compteurs(p: &Passe, trames: u64, mal: u64, jetees: u64) -> Essai {
        let c = p.c;
        if (c.trames, c.mal_formees, c.lignes_jetees) == (trames, mal, jetees) {
            Ok(())
        } else {
            Err(format!(
                "compteurs {:?}, attendu ({trames}, {mal}, {jetees})",
                (c.trames, c.mal_formees, c.lignes_jetees)
            ))
        }
    }

    fn nb(p: &Passe, n: usize) -> Essai {
        if p.evs.len() == n {
            Ok(())
        } else {
            Err(format!("{} évènements, attendu {n}", p.evs.len()))
        }
    }

    const FF_: &str = "\x0c";

    const REAL_41102: &[u8] =
        b"@PJL INFO STATUS\r\nCODE=41102\r\nDISPLAY=\"Normal\"\r\nONLINE=FALSE\r\n\x0c";
    const REAL_10209: &[u8] =
        b"@PJL INFO STATUS\r\nCODE=10209\r\nDISPLAY=\"Normal\"\r\nONLINE=TRUE\r\n\x0c";
    const DEV_10001: &[u8] =
        b"@PJL USTATUS DEVICE\r\nCODE=10001\r\nDISPLAY=\"Pret\"\r\nONLINE=TRUE\r\n\x0c";
    const DEV_40021: &[u8] =
        b"@PJL USTATUS DEVICE\r\nCODE=40021\r\nDISPLAY=\"Porte ouverte\"\r\nONLINE=FALSE\r\n\x0c";
    const JOB_END: &[u8] =
        b"@PJL USTATUS JOB END\r\nNAME=\"essai\"\r\nPAGES=2\r\nRESULT=OK\r\n\x0c";
    /// La réponse RÉELLE à `@PJL ECHO m12w-jeton-0001` (55 octets) : un PAGECOUNT périmé, puis l'écho.
    const REAL_ECHO_CAPTURE: &[u8] =
        b"@PJL INFO PAGECOUNT\r\n427\r\n\x0c@PJL ECHO m12w-jeton-0001\r\n\x0c";

    fn cat(parts: &[&[u8]]) -> Vec<u8> {
        parts.concat()
    }

    // ---- test_ustatus.c : real_frames ----
    #[test]
    fn les_trames_reelles() -> Essai {
        assert_eq!(REAL_41102.len(), 63);
        let p = un(REAL_41102);
        nb(&p, 1)?;
        eq_ev(&p, 0, etat(Genre::InfoStatus, 41102, EnLigne::Faux))?;
        eq_compteurs(&p, 1, 0, 0)?;
        eq_ev(
            &un(REAL_10209),
            0,
            etat(Genre::InfoStatus, 10209, EnLigne::Vrai),
        )?;
        eq_ev(&un(DEV_10001), 0, etat(Genre::Device, 10001, EnLigne::Vrai))?;
        eq_ev(&un(DEV_40021), 0, etat(Genre::Device, 40021, EnLigne::Faux))?;
        // le canal bavard de tests/e2e/test_robust.py : 40 trames d'un bloc
        let p = un(&DEV_10001.repeat(40));
        nb(&p, 40)?;
        eq_compteurs(&p, 40, 0, 0)
    }

    // ---- test_ustatus.c : chunk_independent (le critère) ----
    fn independant(donnees: &[u8]) -> Essai {
        let reference = jouer(donnees, 0);
        for morceau in [1, 2, 3, 5, 7, 13, 64, 127, 128, 129, 1000] {
            let p = jouer(donnees, morceau);
            if p.evs != reference.evs || p.c != reference.c {
                return Err(format!("morceaux de {morceau} : résultat différent"));
            }
        }
        // coupé en deux à CHAQUE position (y compris 0 et n), au milieu d'un CR LF, d'un en-tête, d'une valeur
        for coupe in 0..=donnees.len() {
            let (a, b) = donnees.split_at(coupe);
            let mut an = Analyseur::new();
            let mut evs = Vec::new();
            an.nourrir(a, &mut |e| evs.push(*e));
            an.nourrir(b, &mut |e| evs.push(*e));
            if evs != reference.evs || an.compteurs() != reference.c {
                return Err(format!("coupé à {coupe} : résultat différent"));
            }
        }
        Ok(())
    }

    // ---- test_ustatus.c : chunking ----
    #[test]
    fn le_decoupage_ne_change_rien() -> Essai {
        independant(REAL_41102)?;
        independant(&cat(&[REAL_10209, DEV_10001, DEV_40021, JOB_END]))?;
        independant(&cat(&[
            b"\x0c\x0c@PJL ECHO x\r\n",
            REAL_41102,
            b"junk\r\n\x0c",
            DEV_40021,
        ]))?;
        independant(REAL_ECHO_CAPTURE)?;
        independant(&cat(&[
            REAL_ECHO_CAPTURE,
            REAL_41102,
            b"@PJL ECHO 1a2b-3c4d\r\nCODE=40021\r\nONLINE=FALSE\r\n\x0c",
            DEV_10001,
        ]))?;
        independant(b"@PJL ECHO abc\r\n@PJL ECHO def\r\n\x0c")?; // l'en-tête suivant abandonne le premier
        independant(b"@PJL ECHO \r\n\x0c@PJL ECHO a b\r\n\x0c@PJL ECHO\r\n\x0c")?; // jeton vide, avec espace, sans espace
        independant(&cat(&[
            b"@PJL USTATUS DEVICE\r\nCODE=40021\r\n",
            REAL_41102,
        ]))?; // trame abandonnée
        independant(b"@PJL USTATUS DEVICE\r\nCODE=41102\r\nCODE=40021\r\nONLINE=TRUE\r\n\x0c")?; // ambiguë
        independant(b"@PJL USTATUS DEVICE\r\nCODE=41102\r\rONLINE=TRUE\r\n\x0c")?; // CR CR, CR seul
        independant(b"@PJL USTATUS DEVICE\r\nCODE=41\n102\r\nCODE=41102\r\n\x0c")?; // LF seul
        independant(b"@PJL INFO STATUS\0\r\nCODE=41102\r\n\x0c\0\xff\x80\r\n")?;
        independant(
            b"@PJL USTATUS JOB\r\nEND\r\nNAME=\"x CODE=40021\"\r\nPAGES=7\r\nRESULT=OK\r\n\x0c",
        )?;
        independant(b"@PJL USTATUS DEVICE\r\nCODE=41102\r\nONLINE=TRU\x0c")?; // ligne coupée par le FF
        let mut gros = b"@PJL USTATUS DEVICE\r\n".to_vec();
        gros.extend_from_slice(&[b'x'; 300]); // ligne au-delà du plafond
        gros.extend_from_slice(b"\r\nCODE=41102\r\nONLINE=FALSE\r\n\x0c");
        independant(&gros)
    }

    // ---- test_ustatus.c : two_frames_in_one_read ----
    #[test]
    fn deux_trames_dans_une_lecture() -> Essai {
        let p = un(&cat(&[REAL_41102, DEV_40021]));
        nb(&p, 2)?;
        eq_ev(&p, 0, etat(Genre::InfoStatus, 41102, EnLigne::Faux))?;
        eq_ev(&p, 1, etat(Genre::Device, 40021, EnLigne::Faux))?;
        eq_compteurs(&p, 2, 0, 0)?;
        // une trame complète, puis le début d'une autre : seule la première sort, la seconde attend son FF
        let p = un(&cat(&[
            REAL_41102,
            b"@PJL USTATUS DEVICE\r\nCODE=40021\r\nONLINE=FALSE\r\n",
        ]));
        nb(&p, 1)?;
        eq_compteurs(&p, 1, 0, 0)?;
        // un état ne déteint pas sur la trame suivante : ONLINE, PAGES, RESULT repartent de zéro
        let p = un(
            b"@PJL USTATUS DEVICE\r\nCODE=41102\r\nONLINE=FALSE\r\nPAGES=3\r\nRESULT=OK\r\n\x0c@PJL INFO STATUS\r\nCODE=10209\r\n\x0c",
        );
        nb(&p, 2)?;
        eq_ev(
            &p,
            0,
            (
                Genre::Device,
                Some(41102),
                EnLigne::Faux,
                Phase::Aucune,
                Resultat::Ok,
                Some(3),
            ),
        )?;
        eq_ev(&p, 1, etat(Genre::InfoStatus, 10209, EnLigne::Inconnu))
    }

    // ---- test_ustatus.c : a_rejected_frame_leaves_nothing_behind ----
    #[test]
    fn une_trame_rejetee_ne_laisse_rien_derriere_elle() -> Essai {
        let mauvaises: [&[u8]; 7] = [
            b"@PJL USTATUS DEVICE\r\nCODE=1\r\nCODE=2\r\n\x0c",
            b"@PJL USTATUS DEVICE\r\nCODE=zz\r\n\x0c",
            b"@PJL USTATUS DEVICE\r\nONLINE=TRUE\r\nONLINE=FALSE\r\n\x0c",
            b"@PJL USTATUS DEVICE\r\nONLINE=TRUE\r\n\x0c",
            b"@PJL USTATUS JOB\r\nRESULT=OK\r\nRESULT=USER_CANCELED\r\n\x0c",
            b"@PJL USTATUS JOB START\r\nEND\r\n\x0c",
            b"@PJL USTATUS DEVICE\r\nCODE=1\r\n@PJL USTATUS DEVICE\r\nCODE=2\r\n",
        ];
        for mauvaise in mauvaises {
            let p = un(&cat(&[mauvaise, REAL_41102]));
            let dernier = p.evs.len().checked_sub(1).ok_or("aucun évènement")?;
            eq_ev(&p, dernier, etat(Genre::InfoStatus, 41102, EnLigne::Faux))?;
            assert!(p.c.mal_formees >= 1);
        }
        Ok(())
    }

    // ---- test_ustatus.c : ff_closes_the_frame ----
    #[test]
    fn le_ff_clot_la_trame() -> Essai {
        let mut a = Analyseur::new();
        let mut evs = Vec::new();
        // FF absent : rien ne sort, la trame attend
        a.nourrir(
            b"@PJL INFO STATUS\r\nCODE=41102\r\nONLINE=FALSE\r\n",
            &mut |e| evs.push(*e),
        );
        assert!(evs.is_empty());
        assert_eq!(a.compteurs(), Compteurs::default());
        // puis FF présent : elle sort
        a.nourrir(FF_.as_bytes(), &mut |e| evs.push(*e));
        assert_eq!(evs.len(), 1);
        // un second FF juste après : hors trame, ignoré
        a.nourrir(b"\x0c\x0c\x0c", &mut |e| evs.push(*e));
        assert_eq!(evs.len(), 1);
        assert_eq!(a.compteurs().trames, 1);
        // un FF hors trame ne casse rien et ne compte pour rien
        let p = un(&cat(&[b"\x0c\x0c", REAL_41102]));
        nb(&p, 1)?;
        eq_compteurs(&p, 1, 0, 0)?;
        // un nouvel en-tête avant le FF abandonne la trame en cours : une trame malformée, la seconde sort
        let p = un(&cat(&[
            b"@PJL USTATUS DEVICE\r\nCODE=40021\r\nONLINE=FALSE\r\n",
            REAL_41102,
        ]));
        nb(&p, 1)?;
        eq_ev(&p, 0, etat(Genre::InfoStatus, 41102, EnLigne::Faux))?;
        eq_compteurs(&p, 1, 1, 0)?;
        // la dernière ligne n'a pas son CR LF : ce n'est pas une ligne, elle est jetée (et comptée), la trame sort sans elle
        let p = un(b"@PJL USTATUS DEVICE\r\nCODE=41102\r\nONLINE=FALSE\x0c");
        nb(&p, 1)?;
        eq_ev(&p, 0, etat(Genre::Device, 41102, EnLigne::Inconnu))?;
        eq_compteurs(&p, 1, 0, 1)?;
        // même chose pour un CR final sans LF
        let p = un(b"@PJL USTATUS DEVICE\r\nCODE=41102\r\nONLINE=FALSE\r\x0c");
        eq_ev(&p, 0, etat(Genre::Device, 41102, EnLigne::Inconnu))?;
        eq_compteurs(&p, 1, 0, 1)
    }

    // ---- test_ustatus.c : garbage_outside_frames ----
    #[test]
    fn le_bruit_hors_des_trames() -> Essai {
        // des lignes `CODE=` hors de toute trame ne sont pas un état
        let p = un(b"CODE=41102\r\nONLINE=FALSE\r\n\x0c");
        nb(&p, 0)?;
        eq_compteurs(&p, 0, 0, 0)?;
        // @PJL inconnus et octets parasites : ignorés jusqu'au prochain en-tête reconnu, sans compter de trame malformée
        let p = un(&cat(&[
            b"bruit\r\n@PJL COMMENT x\r\n@PJL USTATUS FOO\r\nCODE=40021\r\nONLINE=FALSE\r\n\x0c",
            REAL_41102,
        ]));
        nb(&p, 1)?;
        eq_ev(&p, 0, etat(Genre::InfoStatus, 41102, EnLigne::Faux))?;
        eq_compteurs(&p, 1, 0, 0)?;
        // un @PJL inconnu DANS une trame n'en défait pas la forme
        let p = un(b"@PJL USTATUS DEVICE\r\n@PJL COMMENT x\r\nCODE=41102\r\nONLINE=FALSE\r\n\x0c");
        nb(&p, 1)?;
        eq_ev(&p, 0, etat(Genre::Device, 41102, EnLigne::Faux))?;
        // en-têtes presque justes : aucun ne démarre une trame
        let pas_des_en_tetes: [&[u8]; 19] = [
            b" @PJL INFO STATUS",
            b"@pjl info status",
            b"@PJL INFO STATUS ",
            b"@PJL INFO  STATUS",
            b"@PJL INFO STATUSX",
            b"@PJL USTATUS DEVICEX",
            b"@PJL USTATUS DEVICE ",
            b"@PJL USTATUS PAGEX",
            b"@PJL USTATUS JOBX",
            b"@PJL USTATUS JOB FOO",
            b"@PJL USTATUS JOB  END",
            b"@PJL USTATUS JOB END ",
            b"@PJL USTATUS",
            b"@PJL",
            b"PJL INFO STATUS",
            b"@PJL INFO STATUS=1",
            b"x@PJL INFO STATUS",
            b"@PJL USTATUS JOB end",
            b"\x1b%-12345X@PJL INFO STATUS",
        ];
        for entete in pas_des_en_tetes {
            let p = un(&cat(&[entete, b"\r\nCODE=41102\r\nONLINE=FALSE\r\n\x0c"]));
            nb(&p, 0)?;
            eq_compteurs(&p, 0, 0, 0)?;
        }
        // les quatre en-têtes, et les trois phases de JOB sur la ligne d'en-tête
        let p = un(
            b"@PJL USTATUS DEVICE\r\nCODE=1\r\n\x0c@PJL INFO STATUS\r\nCODE=2\r\n\x0c@PJL USTATUS JOB\r\n\x0c@PJL USTATUS PAGE\r\n\x0c",
        );
        nb(&p, 4)?;
        eq_ev(&p, 0, etat(Genre::Device, 1, EnLigne::Inconnu))?;
        eq_ev(&p, 1, etat(Genre::InfoStatus, 2, EnLigne::Inconnu))?;
        eq_ev(&p, 2, job(Phase::Aucune, Resultat::Aucun, None))?;
        eq_ev(&p, 3, sans_rien(Genre::Page))?;
        let p = un(
            b"@PJL USTATUS JOB START\r\n\x0c@PJL USTATUS JOB END\r\n\x0c@PJL USTATUS JOB CANCELED\r\n\x0c",
        );
        nb(&p, 3)?;
        eq_ev(&p, 0, job(Phase::Debut, Resultat::Aucun, None))?;
        eq_ev(&p, 1, job(Phase::Fin, Resultat::Aucun, None))?;
        eq_ev(&p, 2, job(Phase::Annule, Resultat::Aucun, None))
    }

    /// `CODE=<valeur>` dans une trame DEVICE : 1 à 5 chiffres, rien d'autre.
    fn code_case(valeur: &[u8], attendu: Option<u32>) -> Essai {
        let p = un(&cat(&[
            b"@PJL USTATUS DEVICE\r\nCODE=",
            valeur,
            b"\r\nONLINE=TRUE\r\n\x0c",
        ]));
        match attendu {
            Some(v) => {
                nb(&p, 1)?;
                eq_ev(&p, 0, etat(Genre::Device, v, EnLigne::Vrai))?;
                eq_compteurs(&p, 1, 0, 0)
            }
            None => {
                nb(&p, 0).map_err(|e| format!("CODE={valeur:?} accepté à tort ({e})"))?;
                eq_compteurs(&p, 0, 1, 0)
            }
        }
    }

    // ---- test_ustatus.c : code_values ----
    #[test]
    fn les_valeurs_de_code() -> Essai {
        for (v, ok) in [
            (&b"0"[..], Some(0)),
            (b"7", Some(7)),
            (b"41102", Some(41102)),
            (b"99999", Some(99999)),
            (b"00041", Some(41)), // 5 caractères : zéros en tête permis
            (b"00000", Some(0)),
            (b"100000", None), // > 99999
            (b"000041", None), // zéros en tête au-delà de 5 caractères
            (b"0000000", None),
            (b"", None),
            (b"-1", None),
            (b"-0", None),
            (b"+1", None),
            (b"4x", None),
            (b"x4", None),
            (b"abc", None),
            (b" 41", None),
            (b"41 ", None),
            (b"4 1", None),
            (b"41\t", None),
            (b"0x29", None),
            (b"4.1", None),
            (b"4e3", None),
            (b"4294967296", None), // 2^32 : un strtoul 32 bits le ferait boucler à 0
            (b"18446744073709551616", None),
            (b"99999999999999999999", None),
            ("４１".as_bytes(), None), // chiffres pleine largeur (UTF-8)
            ("٤١".as_bytes(), None),   // chiffres arabes
        ] {
            code_case(v, ok)?;
        }
        // octets 0x00 et 8 bits dans la valeur
        let p = un(b"@PJL USTATUS DEVICE\r\nCODE=41102\0\r\n\x0c");
        nb(&p, 0)?;
        eq_compteurs(&p, 0, 1, 0)?;
        nb(&un(b"@PJL USTATUS DEVICE\r\nCODE=4\x001\r\n\x0c"), 0)?;
        nb(&un(b"@PJL USTATUS DEVICE\r\nCODE=41\xff\r\n\x0c"), 0)?;
        // `CODE=` répété à l'identique : accepté, y compris écrit autrement (41 et 00041 sont le même nombre)
        let p = un(b"@PJL USTATUS DEVICE\r\nCODE=41102\r\nCODE=41102\r\nONLINE=FALSE\r\n\x0c");
        nb(&p, 1)?;
        eq_ev(&p, 0, etat(Genre::Device, 41102, EnLigne::Faux))?;
        let p = un(b"@PJL USTATUS DEVICE\r\nCODE=41\r\nCODE=00041\r\n\x0c");
        nb(&p, 1)?;
        eq_ev(&p, 0, etat(Genre::Device, 41, EnLigne::Inconnu))?;
        // répété avec une AUTRE valeur : la trame est rejetée, aucun état fabriqué ; dans les deux ordres
        for flux in [
            &b"@PJL USTATUS DEVICE\r\nCODE=41102\r\nCODE=40021\r\nONLINE=FALSE\r\n\x0c"[..],
            b"@PJL USTATUS DEVICE\r\nCODE=40021\r\nCODE=41102\r\nONLINE=FALSE\r\n\x0c",
            b"@PJL USTATUS DEVICE\r\nCODE=abc\r\nCODE=41102\r\n\x0c",
            b"@PJL USTATUS DEVICE\r\nONLINE=FALSE\r\n\x0c",
            b"@PJL INFO STATUS\r\n\x0c",
        ] {
            let p = un(flux);
            nb(&p, 0)?;
            eq_compteurs(&p, 0, 1, 0)?;
        }
        // une valeur valide puis une illisible : rejetée aussi
        nb(
            &un(b"@PJL USTATUS DEVICE\r\nCODE=41102\r\nCODE=abc\r\n\x0c"),
            0,
        )
    }

    // ---- test_ustatus.c : online_values ----
    #[test]
    fn les_valeurs_de_online() -> Essai {
        for (flux, attendu) in [
            (&b"ONLINE=TRUE"[..], EnLigne::Vrai),
            (b"ONLINE=FALSE", EnLigne::Faux),
            (b"ONLINE=TRUE\r\nONLINE=TRUE", EnLigne::Vrai),
            (b"", EnLigne::Inconnu), // absent : inconnu, la trame sort quand même
        ] {
            let corps = if flux.is_empty() {
                Vec::new()
            } else {
                cat(&[flux, b"\r\n"])
            };
            let p = un(&cat(&[b"@PJL INFO STATUS\r\nCODE=1\r\n", &corps, b"\x0c"]));
            eq_ev(&p, 0, etat(Genre::InfoStatus, 1, attendu))?;
        }
        // ambiguë ou illisible : trame rejetée
        let mauvaises: [&[u8]; 10] = [
            b"ONLINE=TRUE\r\nONLINE=FALSE",
            b"ONLINE=FALSE\r\nONLINE=TRUE",
            b"ONLINE=true",
            b"ONLINE=False",
            b"ONLINE=",
            b"ONLINE=TRUE ",
            b"ONLINE= TRUE",
            b"ONLINE=1",
            b"ONLINE=TRUEX",
            b"ONLINE=TRUE\r\nONLINE=x",
        ];
        for mauvaise in mauvaises {
            let p = un(&cat(&[
                b"@PJL INFO STATUS\r\nCODE=1\r\n",
                mauvaise,
                b"\r\n\x0c",
            ]));
            nb(&p, 0)?;
            eq_compteurs(&p, 0, 1, 0)?;
        }
        Ok(())
    }

    // ---- test_ustatus.c : hostile_titles ----
    #[test]
    fn les_titres_hostiles() -> Essai {
        let fin_ok = job(Phase::Fin, Resultat::Ok, Some(1));
        // le titre contient un CODE= : aucune ligne ne COMMENCE par CODE=, donc aucun état
        let p =
            un(b"@PJL USTATUS JOB\r\nEND\r\nNAME=\"x CODE=40021\"\r\nPAGES=1\r\nRESULT=OK\r\n\x0c");
        nb(&p, 1)?;
        eq_ev(&p, 0, fin_ok)?;
        // titre qui finit par une barre oblique inverse : pas de séquence d'échappement qui avale la fin de ligne
        let p = un(b"@PJL USTATUS JOB\r\nEND\r\nNAME=\"x\\\"\r\nPAGES=1\r\nRESULT=OK\r\n\x0c");
        nb(&p, 1)?;
        eq_ev(&p, 0, fin_ok)?;
        // titre qui contient ONLINE=FALSE, RESULT=… et PAGES=… au milieu
        let p = un(
            b"@PJL USTATUS JOB\r\nSTART\r\nNAME=\"ONLINE=FALSE RESULT=USER_CANCELED PAGES=9 CODE=50003\"\r\n\x0c",
        );
        nb(&p, 1)?;
        eq_ev(&p, 0, job(Phase::Debut, Resultat::Aucun, None))?;
        // titre qui contient un en-tête : ne démarre pas de trame, n'abandonne pas la trame en cours
        let p = un(b"@PJL USTATUS JOB\r\nEND\r\nNAME=\"@PJL USTATUS DEVICE\"\r\nRESULT=OK\r\n\x0c");
        nb(&p, 1)?;
        eq_ev(&p, 0, job(Phase::Fin, Resultat::Ok, None))?;
        eq_compteurs(&p, 1, 0, 0)?;
        // le piège le plus court : la clé suit le guillemet, sans espace
        let p = un(b"@PJL INFO STATUS\r\nNAME=\"CODE=40021\"\r\nONLINE=FALSE\r\n\x0c");
        nb(&p, 0)?;
        eq_compteurs(&p, 0, 1, 0)?;
        let p = un(b"@PJL INFO STATUS\r\nNAME=\"ONLINE=FALSE\"\r\nCODE=10209\r\n\x0c");
        nb(&p, 1)?;
        eq_ev(&p, 0, etat(Genre::InfoStatus, 10209, EnLigne::Inconnu))?;
        let p = un(b"@PJL USTATUS JOB END\r\nDISPLAY=\"RESULT=OK\"\r\nNAME=\"PAGES=5\"\r\n\x0c");
        nb(&p, 1)?;
        eq_ev(&p, 0, job(Phase::Fin, Resultat::Aucun, None))?;
        // un CR qui n'est pas suivi de LF est du CONTENU : il ne peut pas « réparer » une valeur illisible
        let p = un(b"@PJL USTATUS DEVICE\r\nCODE=4\r1102\r\nONLINE=FALSE\r\n\x0c");
        nb(&p, 0)?;
        eq_compteurs(&p, 0, 1, 0)?;
        nb(
            &un(b"@PJL USTATUS DEVICE\r\nCODE=41102\r\r\nONLINE=FALSE\r\n\x0c"),
            0,
        )?;
        let p = un(b"@PJL USTATUS DEVICE\r\nCODE=41102\r\nONLINE=FALSE\r\r\n\x0c");
        nb(&p, 0)?; // « FALSE\r » n'est pas « FALSE » : illisible, la trame entière est rejetée
        eq_compteurs(&p, 0, 1, 0)?;
        // une trame d'ÉTAT dont le seul CODE est dans un NAME ou un DISPLAY : sans code, donc rejetée
        for flux in [
            &b"@PJL USTATUS DEVICE\r\nNAME=\"x CODE=40021\"\r\nONLINE=FALSE\r\n\x0c"[..],
            b"@PJL INFO STATUS\r\nDISPLAY=\"CODE=40021\"\r\nONLINE=FALSE\r\n\x0c",
        ] {
            let p = un(flux);
            nb(&p, 0)?;
            eq_compteurs(&p, 0, 1, 0)?;
        }
        // … et avec un vrai CODE ailleurs, c'est lui qui compte, pas celui du titre
        for flux in [
            &b"@PJL INFO STATUS\r\nDISPLAY=\"CODE=40021 ONLINE=TRUE\"\r\nCODE=41102\r\nONLINE=FALSE\r\n\x0c"[..],
            b"@PJL INFO STATUS\r\nNAME=\"x CODE=40021\"\r\nCODE=41102\r\nONLINE=FALSE\r\n\x0c",
            // LF seul ou CR seul dans le titre : ce n'est pas une fin de ligne (fin de ligne = CR LF)
            b"@PJL INFO STATUS\r\nNAME=\"x\nCODE=40021\"\r\nCODE=41102\r\nONLINE=FALSE\r\n\x0c",
            b"@PJL INFO STATUS\r\nNAME=\"x\rCODE=40021\"\r\nCODE=41102\r\nONLINE=FALSE\r\n\x0c",
        ] {
            let p = un(flux);
            nb(&p, 1)?;
            eq_ev(&p, 0, etat(Genre::InfoStatus, 41102, EnLigne::Faux))?;
        }
        // LA LIMITE : « CR CR LF » dans le titre : le premier CR est du contenu, le CR LF qui suit termine la ligne NAME=, et la
        // ligne suivante est une vraie ligne (c'est `pjl::assainir_titre` qui l'empêche en amont)
        let p = un(b"@PJL INFO STATUS\r\nNAME=\"x\r\r\nCODE=40021\r\n\x0c");
        nb(&p, 1)?;
        eq_ev(&p, 0, etat(Genre::InfoStatus, 40021, EnLigne::Inconnu))?;
        // clés écrites autrement : pas des clés
        let pas_des_cles: [&[u8]; 10] = [
            b" CODE=40021",
            b"code=40021",
            b"Code=40021",
            b"CODE =40021",
            b"CODE:40021",
            b"\tCODE=40021",
            b"XCODE=40021",
            b"\"CODE=40021",
            b"CODES=40021",
            b"MYCODE=40021",
        ];
        for cle in pas_des_cles {
            let p = un(&cat(&[
                b"@PJL USTATUS DEVICE\r\n",
                cle,
                b"\r\nONLINE=FALSE\r\n\x0c",
            ]));
            nb(&p, 0)?;
            eq_compteurs(&p, 0, 1, 0)?;
        }
        let pas_online: [&[u8]; 4] = [
            b" ONLINE=FALSE",
            b"online=FALSE",
            b"XONLINE=FALSE",
            b"\"ONLINE=FALSE",
        ];
        for cle in pas_online {
            let p = un(&cat(&[
                b"@PJL USTATUS DEVICE\r\nCODE=1\r\n",
                cle,
                b"\r\n\x0c",
            ]));
            nb(&p, 1)?;
            eq_ev(&p, 0, etat(Genre::Device, 1, EnLigne::Inconnu))?;
        }
        Ok(())
    }

    // ---- test_ustatus.c : binary_bytes ----
    #[test]
    fn les_octets_binaires() -> Essai {
        // NUL et octets hauts dans DISPLAY et dans le bruit entre les trames : la trame se lit normalement
        let p = un(
            b"\0\0\xff\x80\xfe\r\n@PJL USTATUS DEVICE\r\nDISPLAY=\"\xff\0\x80 \xc3\xa9\"\r\nCODE=41102\r\nONLINE=FALSE\r\n\x0c\0\xff",
        );
        nb(&p, 1)?;
        eq_ev(&p, 0, etat(Genre::Device, 41102, EnLigne::Faux))?;
        // un NUL dans l'en-tête : pas un en-tête, donc ni trame ni état
        let p = un(b"@PJL INFO STATUS\0\r\nCODE=41102\r\nONLINE=FALSE\r\n\x0c");
        nb(&p, 0)?;
        eq_compteurs(&p, 0, 0, 0)?;
        nb(&un(b"@PJL INFO\0STATUS\r\nCODE=41102\r\n\x0c"), 0)?;
        // un NUL dans la clé, ou après la valeur
        let p = un(b"@PJL INFO STATUS\r\nCO\0DE=40021\r\nCODE=41102\r\n\x0c");
        nb(&p, 1)?;
        eq_ev(&p, 0, etat(Genre::InfoStatus, 41102, EnLigne::Inconnu))?;
        let p = un(b"@PJL INFO STATUS\r\nCODE=41102\r\nONLINE=FALSE\0\r\n\x0c");
        nb(&p, 0)?;
        eq_compteurs(&p, 0, 1, 0)?;
        // les 256 valeurs d'octet, dans l'ordre, avant puis après une trame : le bruit ne gêne pas la trame
        let mut tout: Vec<u8> = (0..=255u8).collect();
        tout.extend_from_slice(b"\r\n");
        tout.extend_from_slice(REAL_41102);
        tout.extend((0..=255u8).rev());
        let p = un(&tout);
        nb(&p, 1)?;
        eq_ev(&p, 0, etat(Genre::InfoStatus, 41102, EnLigne::Faux))?;
        independant(&tout)
    }

    // ---- test_ustatus.c : line_cap ----
    #[test]
    fn le_plafond_de_ligne() -> Essai {
        // une ligne de 128 octets (le plafond) passe ; de 129, elle est jetée ; dans les deux cas le reste de la trame se lit
        for longueur in 126..=131usize {
            let mut flux = b"@PJL USTATUS DEVICE\r\n".to_vec();
            flux.extend(std::iter::repeat_n(b'x', longueur));
            flux.extend_from_slice(b"\r\nCODE=41102\r\nONLINE=FALSE\r\n\x0c");
            let p = un(&flux);
            nb(&p, 1)?;
            eq_ev(&p, 0, etat(Genre::Device, 41102, EnLigne::Faux))?;
            eq_compteurs(&p, 1, 0, u64::from(longueur > LIGNE_MAX))?;
        }
        // un CR de plus ou de moins à la frontière : 128 octets puis CR seul puis un octet = 130 de contenu -> jetée
        let mut flux = b"@PJL USTATUS DEVICE\r\n".to_vec();
        flux.extend(std::iter::repeat_n(b'x', 128));
        flux.extend_from_slice(b"\ry\r\nCODE=41102\r\n\x0c");
        let p = un(&flux);
        nb(&p, 1)?;
        eq_compteurs(&p, 1, 0, 1)?;
        // une ligne `CODE=` qu'on étire au-delà du plafond n'est PAS tronquée en un CODE valide : elle est jetée
        let mut flux = b"@PJL USTATUS DEVICE\r\nCODE=41102".to_vec();
        flux.extend(std::iter::repeat_n(b' ', 200));
        flux.extend_from_slice(b"\r\nONLINE=FALSE\r\n\x0c");
        let p = un(&flux);
        nb(&p, 0)?;
        eq_compteurs(&p, 0, 1, 1)?;
        // même chose avec une valeur dont les 128 premiers octets seraient lisibles
        let mut flux = b"@PJL USTATUS DEVICE\r\nCODE=".to_vec();
        flux.extend(std::iter::repeat_n(b'0', 300));
        flux.extend_from_slice(b"41102\r\nONLINE=FALSE\r\n\x0c");
        let p = un(&flux);
        nb(&p, 0)?;
        eq_compteurs(&p, 0, 1, 1)?;
        // un titre de 255 octets (le maximum du filtre) fait une ligne NAME= de 262 octets : jetée, sans gêner le reste du JOB
        let mut flux = b"@PJL USTATUS JOB\r\nEND\r\nNAME=\"".to_vec();
        flux.extend(std::iter::repeat_n(b'a', 255));
        flux.extend_from_slice(b"\"\r\nPAGES=4\r\nRESULT=OK\r\n\x0c");
        let p = un(&flux);
        nb(&p, 1)?;
        eq_ev(&p, 0, job(Phase::Fin, Resultat::Ok, Some(4)))?;
        eq_compteurs(&p, 1, 0, 1)?;
        // une ligne sans fin (1 Mio, sans CR LF) puis un FF : mémoire bornée, une seule ligne jetée, rien d'émis ; la suite se lit
        let mut flux = b"@PJL USTATUS DEVICE\r\n".to_vec();
        flux.extend(std::iter::repeat_n(b'q', 1 << 20));
        flux.push(0x0C);
        flux.extend_from_slice(REAL_41102);
        for morceau in [0, 1] {
            let p = jouer(&flux, morceau);
            nb(&p, 1)?; // seule la trame INFO STATUS qui suit
            eq_ev(&p, 0, etat(Genre::InfoStatus, 41102, EnLigne::Faux))?;
            eq_compteurs(&p, 1, 1, 1)?;
        }
        Ok(())
    }

    // ---- test_ustatus.c : lines_cap ----
    #[test]
    fn le_plafond_de_lignes() -> Essai {
        for inutiles in 29..=34u32 {
            let mut flux = b"@PJL USTATUS DEVICE\r\n".to_vec();
            for i in 0..inutiles {
                flux.extend_from_slice(format!("FOO={i}\r\n").as_bytes());
            }
            flux.extend_from_slice(b"CODE=41102\r\n\x0c");
            let p = un(&flux);
            if inutiles < LIGNES_MAX {
                // CODE est la ligne inutiles+1
                nb(&p, 1)?;
                eq_compteurs(&p, 1, 0, 0)?;
            } else {
                // au-delà de la 32e : ignorée, donc trame sans code
                nb(&p, 0)?;
                eq_compteurs(&p, 0, 1, 0)?;
            }
        }
        Ok(())
    }

    // ---- test_ustatus.c : lines_cap_with_long_lines ----
    #[test]
    fn les_lignes_jetees_comptent_dans_le_plafond() -> Essai {
        let mut flux = b"@PJL USTATUS DEVICE\r\n".to_vec();
        for _ in 0..LIGNES_MAX {
            flux.extend(std::iter::repeat_n(b'z', 200));
            flux.extend_from_slice(b"\r\n");
        }
        flux.extend_from_slice(b"CODE=41102\r\n\x0c");
        let p = un(&flux);
        nb(&p, 0)?; // 32 lignes jetées ont épuisé le plafond : CODE= est la 33e
        eq_compteurs(&p, 0, 1, u64::from(LIGNES_MAX))
    }

    // ---- test_ustatus.c : job_frames ----
    #[test]
    fn les_trames_de_travail() -> Essai {
        // phase sur la ligne d'en-tête, ou en première ligne du corps
        eq_ev(
            &un(b"@PJL USTATUS JOB\r\nSTART\r\nNAME=\"t\"\r\n\x0c"),
            0,
            job(Phase::Debut, Resultat::Aucun, None),
        )?;
        eq_ev(
            &un(b"@PJL USTATUS JOB\r\nEND\r\nNAME=\"t\"\r\nPAGES=3\r\nRESULT=OK\r\n\x0c"),
            0,
            job(Phase::Fin, Resultat::Ok, Some(3)),
        )?;
        eq_ev(
            &un(b"@PJL USTATUS JOB\r\nCANCELED\r\nRESULT=USER_CANCELED\r\n\x0c"),
            0,
            job(Phase::Annule, Resultat::AnnuleParUtilisateur, None),
        )?;
        eq_ev(&un(JOB_END), 0, job(Phase::Fin, Resultat::Ok, Some(2)))?;
        // « END » ailleurs qu'en première ligne du corps n'est pas une phase
        eq_ev(
            &un(b"@PJL USTATUS JOB\r\nNAME=\"t\"\r\nEND\r\n\x0c"),
            0,
            job(Phase::Aucune, Resultat::Aucun, None),
        )?;
        let p = un(
            b"@PJL USTATUS JOB\r\nend\r\n\x0c@PJL USTATUS JOB\r\nEND \r\n\x0c@PJL USTATUS JOB\r\nENDED\r\n\x0c",
        );
        nb(&p, 3)?;
        for i in 0..3 {
            eq_ev(&p, i, job(Phase::Aucune, Resultat::Aucun, None))?;
        }
        // hors JOB, une ligne « END » seule n'est rien
        eq_ev(
            &un(b"@PJL USTATUS DEVICE\r\nEND\r\nCODE=1\r\n\x0c"),
            0,
            etat(Genre::Device, 1, EnLigne::Inconnu),
        )?;
        // même phase des deux côtés : acceptée ; phases contradictoires : trame rejetée
        let p = un(b"@PJL USTATUS JOB END\r\nEND\r\n\x0c");
        nb(&p, 1)?;
        eq_ev(&p, 0, job(Phase::Fin, Resultat::Aucun, None))?;
        let p = un(b"@PJL USTATUS JOB START\r\nEND\r\n\x0c");
        nb(&p, 0)?;
        eq_compteurs(&p, 0, 1, 0)?;

        // RESULT : les quatre valeurs nommées, et toute autre est Autre (jamais un succès, jamais rejetée)
        for (v, attendu) in [
            (&b"OK"[..], Resultat::Ok),
            (b"USER_CANCELED", Resultat::AnnuleParUtilisateur),
            (b"HOST_CANCELED", Resultat::AnnuleParOrdinateur),
            (b"RESOURCE_CANCELED", Resultat::AnnuleParRessources),
            (b"FOO", Resultat::Autre),
            (b"", Resultat::Autre),
            (b"ok", Resultat::Autre),
            (b"OK ", Resultat::Autre),
            (b"OKAY", Resultat::Autre),
            (b"USER_CANCELED_", Resultat::Autre),
        ] {
            let p = un(&cat(&[b"@PJL USTATUS JOB END\r\nRESULT=", v, b"\r\n\x0c"]));
            nb(&p, 1)?;
            eq_ev(&p, 0, job(Phase::Fin, attendu, None))?;
        }
        // RESULT répété : identique accepté, différent rejeté
        let p = un(b"@PJL USTATUS JOB END\r\nRESULT=OK\r\nRESULT=OK\r\n\x0c");
        nb(&p, 1)?;
        eq_ev(&p, 0, job(Phase::Fin, Resultat::Ok, None))?;
        let p = un(b"@PJL USTATUS JOB END\r\nRESULT=OK\r\nRESULT=USER_CANCELED\r\n\x0c");
        nb(&p, 0)?;
        eq_compteurs(&p, 0, 1, 0)?;

        // PAGES : 0 à 99999 ; illisible = ignorée (la trame sort, pages = None) ; répétée différente = rejetée
        for (v, attendu) in [
            (&b"0"[..], Some(0)),
            (b"1", Some(1)),
            (b"99999", Some(99999)),
            (b"00007", Some(7)),
            (b"100000", None),
            (b"-1", None),
            (b"", None),
            (b"3x", None),
            (b" 3", None),
        ] {
            let p = un(&cat(&[b"@PJL USTATUS JOB END\r\nPAGES=", v, b"\r\n\x0c"]));
            nb(&p, 1)?;
            eq_ev(&p, 0, job(Phase::Fin, Resultat::Aucun, attendu))?;
        }
        eq_ev(
            &un(b"@PJL USTATUS JOB END\r\nPAGES=2\r\nPAGES=2\r\n\x0c"),
            0,
            job(Phase::Fin, Resultat::Aucun, Some(2)),
        )?;
        eq_ev(
            &un(b"@PJL USTATUS JOB END\r\nPAGES=2\r\nPAGES=x\r\n\x0c"),
            0,
            job(Phase::Fin, Resultat::Aucun, Some(2)),
        )?;
        let p = un(b"@PJL USTATUS JOB END\r\nPAGES=2\r\nPAGES=3\r\n\x0c");
        nb(&p, 0)?;
        eq_compteurs(&p, 0, 1, 0)?;

        // une trame JOB peut porter un CODE : lu s'il est valide ; illisible, il rejette la trame comme ailleurs
        eq_ev(
            &un(b"@PJL USTATUS JOB END\r\nCODE=41102\r\n\x0c"),
            0,
            (
                Genre::Job,
                Some(41102),
                EnLigne::Inconnu,
                Phase::Fin,
                Resultat::Aucun,
                None,
            ),
        )?;
        let p = un(b"@PJL USTATUS JOB END\r\nCODE=zz\r\n\x0c");
        nb(&p, 0)?;
        eq_compteurs(&p, 0, 1, 0)?;

        // USTATUS PAGE : sort sans code ; PAGES lu s'il est là
        let p = un(b"@PJL USTATUS PAGE\r\nPAGES=1\r\n\x0c");
        nb(&p, 1)?;
        eq_ev(
            &p,
            0,
            (
                Genre::Page,
                None,
                EnLigne::Inconnu,
                Phase::Aucune,
                Resultat::Aucun,
                Some(1),
            ),
        )?;

        // un champ inconnu est ignoré, quelle que soit la forme
        let p = un(b"@PJL USTATUS JOB END\r\nFOO=bar\r\n=\r\n\r\nBAZ\r\nRESULT=OK\r\n\x0c");
        nb(&p, 1)?;
        eq_ev(&p, 0, job(Phase::Fin, Resultat::Ok, None))
    }

    // ---- test_ustatus.c : echo_token_valid ----
    #[test]
    fn la_definition_unique_du_jeton() {
        let quarante_et_un = [b'a'; JETON_MAX + 1];
        assert!(!jeton_valide(&quarante_et_un[..0]));
        assert!(jeton_valide(&quarante_et_un[..1]));
        assert!(jeton_valide(&quarante_et_un[..JETON_MAX]));
        assert!(!jeton_valide(&quarante_et_un));
        for c in 0..=255u8 {
            let attendu = c.is_ascii_digit()
                || c.is_ascii_uppercase()
                || c.is_ascii_lowercase()
                || c == b'_'
                || c == b'-';
            assert_eq!(jeton_valide(&[c]), attendu, "{c:#04x}");
            // un octet hors alphabet en queue n'est pas excusé par le reste
            assert_eq!(jeton_valide(&[b'a', c]), attendu, "a{c:#04x}");
        }
    }

    // ---- test_ustatus.c : echo_frames ----
    #[test]
    fn les_trames_d_echo() -> Essai {
        // La capture RÉELLE : le PAGECOUNT périmé n'est pas une trame d'état (en-tête inconnu), l'écho en est une.
        assert_eq!(REAL_ECHO_CAPTURE.len(), 55);
        let p = un(REAL_ECHO_CAPTURE);
        nb(&p, 1)?;
        eq_echo(&p, 0, b"m12w-jeton-0001")?;
        eq_compteurs(&p, 1, 0, 0)?;
        // Les formes du jeton qu'on écrit nous-mêmes : pid et horloge en hexadécimal.
        let p = un(b"@PJL ECHO 1a2b-3c4d5e6f\r\n\x0c");
        nb(&p, 1)?;
        eq_echo(&p, 0, b"1a2b-3c4d5e6f")?;
        // Les bornes : 1 octet passe, 40 passent, 41 sont rejetés (et rien n'en sort).
        for longueur in 0..=45usize {
            let jeton = vec![b'a'; longueur];
            let flux = cat(&[b"@PJL ECHO ", &jeton, b"\r\n\x0c"]);
            let p = un(&flux);
            if (1..=JETON_MAX).contains(&longueur) {
                nb(&p, 1)?;
                eq_echo(&p, 0, &jeton)?;
                eq_compteurs(&p, 1, 0, 0)?;
            } else {
                nb(&p, 0)?; // vide ou trop long : la trame entière est rejetée
                eq_compteurs(&p, 0, 1, 0)?;
            }
            independant(&flux)?;
        }
        // Le jeton est de l'ASCII [0-9A-Za-z_-] : toute autre chose rejette la trame, sans rien copier.
        let mauvais: [&[u8]; 18] = [
            b"a b",
            b"a\"b",
            b"a;b",
            b"a=b",
            b"a.b",
            b"a/b",
            b"a\tb",
            b"a\x7f",
            "aé".as_bytes(),
            b"a\xff",
            b"a\x80b",
            b"a b ",
            b" a",
            b"a ",
            b"%",
            b"<",
            b"a,b",
            b"a:b",
        ];
        for jeton in mauvais {
            let p = un(&cat(&[b"@PJL ECHO ", jeton, b"\r\n\x0c"]));
            nb(&p, 0)?;
            eq_compteurs(&p, 0, 1, 0)?;
        }
        let p = un(b"@PJL ECHO a\0b\r\n\x0c"); // un NUL dans le jeton
        nb(&p, 0)?;
        eq_compteurs(&p, 0, 1, 0)?;
        // Les lettres majuscules, le tiret bas et le tiret passent (captures et bancs en portent).
        eq_echo(&un(b"@PJL ECHO Abc_9-Z\r\n\x0c"), 0, b"Abc_9-Z")?;
        // Une ligne plus longue que le tampon est jetée en entier : pas d'en-tête, pas de trame.
        let flux = cat(&[b"@PJL ECHO ", &[b'a'; 119], b"\r\n\x0c"]); // 10 + 119 = 129 octets : un de trop
        let p = un(&flux);
        nb(&p, 0)?;
        eq_compteurs(&p, 0, 0, 1)?;
        independant(&flux)?;
        // 128 octets exactement : une ligne valide, mais un jeton de 118 octets : rejeté comme trop long
        let p = un(&cat(&[b"@PJL ECHO ", &[b'a'; 118], b"\r\n\x0c"]));
        nb(&p, 0)?;
        eq_compteurs(&p, 0, 1, 0)?;
        // L'en-tête est ANCRÉ en début de ligne et exact.
        let pas_des_en_tetes: [&[u8]; 8] = [
            b" @PJL ECHO a\r\n\x0c",
            b"x@PJL ECHO a\r\n\x0c",
            b"@PJL  ECHO a\r\n\x0c",
            b"@PJL echo a\r\n\x0c",
            b"@PJL ECHO\r\n\x0c",
            b"@PJLECHO a\r\n\x0c",
            b"PJL ECHO a\r\n\x0c",
            b"@PJL ECHOa\r\n\x0c",
        ];
        for flux in pas_des_en_tetes {
            let p = un(flux);
            nb(&p, 0)?;
            eq_compteurs(&p, 0, 0, 0)?;
        }
        // Titre piégé : un NAME= qui contient la ligne d'écho (avec un LF seul) ne fabrique pas d'écho, ni un CODE.
        let p = un(
            b"@PJL USTATUS JOB\r\nNAME=\"x\n@PJL ECHO tok\"\r\nDISPLAY=\"@PJL ECHO tok\"\r\n\x0c",
        );
        nb(&p, 1)?;
        eq_ev(&p, 0, job(Phase::Aucune, Resultat::Aucun, None))?;
        assert!(p.evs.first().ok_or("absent")?.jeton().is_empty());
        // Le corps d'une trame ECHO n'est pas lu.
        let p = un(
            b"@PJL ECHO tok\r\nCODE=41102\r\nONLINE=FALSE\r\nRESULT=OK\r\nPAGES=3\r\nSTART\r\n\x0c",
        );
        nb(&p, 1)?;
        eq_echo(&p, 0, b"tok")?;
        eq_compteurs(&p, 1, 0, 0)?;
        let p = un(b"@PJL ECHO tok\r\nCODE=oops\r\nONLINE=maybe\r\n\x0c"); // même un corps illisible ne rejette pas l'écho
        nb(&p, 1)?;
        eq_echo(&p, 0, b"tok")?;
        // Un nouvel en-tête avant le FF abandonne l'écho (comme toute trame) ; la suivante sort seule.
        let p = un(b"@PJL ECHO abc\r\n@PJL ECHO def\r\n\x0c");
        nb(&p, 1)?;
        eq_echo(&p, 0, b"def")?;
        eq_compteurs(&p, 1, 1, 0)?;
        let p = un(&cat(&[b"@PJL ECHO abc\r\n", REAL_41102]));
        nb(&p, 1)?;
        eq_ev(&p, 0, etat(Genre::InfoStatus, 41102, EnLigne::Faux))?;
        assert!(p.evs.first().ok_or("absent")?.jeton().is_empty()); // le jeton de la trame abandonnée ne déteint pas
        eq_compteurs(&p, 1, 1, 0)?;
        // Dans l'ordre d'arrivée, mêlé aux trames d'état ; une trame d'état après un écho n'hérite pas du jeton.
        let p = un(&cat(&[
            REAL_10209,
            b"@PJL ECHO aa-bb\r\n\x0c",
            DEV_40021,
            b"@PJL ECHO cc\r\n\x0c",
        ]));
        nb(&p, 4)?;
        eq_ev(&p, 0, etat(Genre::InfoStatus, 10209, EnLigne::Vrai))?;
        eq_echo(&p, 1, b"aa-bb")?;
        eq_ev(&p, 2, etat(Genre::Device, 40021, EnLigne::Faux))?;
        assert!(p.evs.get(2).ok_or("absent")?.jeton().is_empty());
        eq_echo(&p, 3, b"cc")?;
        eq_compteurs(&p, 4, 0, 0)?;
        // Un écho dont le FF n'arrive jamais ne sort pas : il attend.
        nb(&un(b"@PJL ECHO tok\r\n"), 0)?;
        // Un FF d'écho sans CR LF avant lui : la ligne d'en-tête n'est pas finie, pas de trame.
        let p = un(b"@PJL ECHO tok\x0c");
        nb(&p, 0)?;
        eq_compteurs(&p, 0, 0, 1)?;
        // Un LF seul n'est pas une fin de ligne : « tok\n » n'est pas le jeton « tok » (octet hors alphabet).
        let p = un(b"@PJL ECHO tok\n\r\n\x0c");
        nb(&p, 0)?;
        eq_compteurs(&p, 0, 1, 0)?;
        // Le même jeton redit deux fois est deux évènements (c'est l'appelant qui juge).
        let p = un(b"@PJL ECHO t\r\n\x0c@PJL ECHO t\r\n\x0c");
        nb(&p, 2)?;
        eq_echo(&p, 0, b"t")?;
        eq_echo(&p, 1, b"t")
    }

    // ---- test_ustatus.c : sink_and_counters ----
    #[test]
    fn la_fermeture_et_les_compteurs() -> Essai {
        // les compteurs tournent, une fermeture qui ignore tout suffit
        let mut a = Analyseur::new();
        a.nourrir(&[], &mut |_| {});
        a.nourrir(
            &cat(&[REAL_41102, DEV_10001, b"@PJL INFO STATUS\r\n\x0c"]),
            &mut |_| {},
        );
        assert_eq!(a.compteurs().trames, 2);
        assert_eq!(a.compteurs().mal_formees, 1);
        // les compteurs saturent au lieu de reboucler
        let mut a = Analyseur::new();
        a.trame.compteurs.trames = u64::MAX;
        a.trame.compteurs.mal_formees = u64::MAX;
        a.trame.compteurs.lignes_jetees = u64::MAX;
        a.nourrir(
            &cat(&[REAL_41102, b"@PJL INFO STATUS\r\n\x0c", b"\x0c"]),
            &mut |_| {},
        );
        a.nourrir(b"@PJL INFO STATUS\r\nCODE=1\r", &mut |_| {});
        a.nourrir(b"\x0c", &mut |_| {});
        assert_eq!(a.compteurs().trames, u64::MAX);
        assert_eq!(a.compteurs().mal_formees, u64::MAX);
        assert_eq!(a.compteurs().lignes_jetees, u64::MAX);
        // deux analyseurs indépendants, nourris en alternance : aucun état partagé
        let mut a = Analyseur::new();
        let mut b = Analyseur::new();
        let (mut ea, mut eb) = (Vec::new(), Vec::new());
        for i in 0..REAL_41102.len().max(DEV_40021.len()) {
            if let Some(o) = REAL_41102.get(i..=i) {
                a.nourrir(o, &mut |e| ea.push(*e));
            }
            if let Some(o) = DEV_40021.get(i..=i) {
                b.nourrir(o, &mut |e| eb.push(*e));
            }
        }
        assert_eq!(ea.len(), 1);
        assert_eq!(eb.len(), 1);
        assert_eq!(
            forme(ea.first().ok_or("absent")?),
            etat(Genre::InfoStatus, 41102, EnLigne::Faux)
        );
        assert_eq!(
            forme(eb.first().ok_or("absent")?),
            etat(Genre::Device, 40021, EnLigne::Faux)
        );
        Ok(())
    }

    // ---- test_ustatus.c : noise ----
    #[test]
    fn du_bruit_a_graine_fixe() -> Essai {
        let mut x: u64 = 0x9E37_79B9_7F4A_7C15;
        let morceaux: [&[u8]; 14] = [
            b"@PJL USTATUS DEVICE\r\n",
            b"@PJL INFO STATUS\r\n",
            b"CODE=",
            b"ONLINE=TRUE",
            b"ONLINE=FALSE",
            b"\r\n",
            b"\x0c",
            b"4",
            b"1",
            b"0",
            b"\r",
            b"\n",
            b"@PJL ECHO a1\r\n",
            b"@PJL ECHO ",
        ];
        for _ in 0..40 {
            let mut tampon = Vec::new();
            while tampon.len() + 24 < 3000 {
                x ^= x.wrapping_shl(13);
                x ^= x.wrapping_shr(7);
                x ^= x.wrapping_shl(17);
                if x & 3 == 0 {
                    tampon.push(u8::try_from((x >> 8) & 0xFF).map_err(|e| e.to_string())?);
                } else {
                    let k = usize::try_from((x >> 8) % 14).map_err(|e| e.to_string())?;
                    tampon.extend_from_slice(morceaux.get(k).ok_or("indice")?);
                }
            }
            let reference = jouer(&tampon, 0);
            for morceau in [1, 17] {
                let p = jouer(&tampon, morceau);
                if p.evs != reference.evs || p.c != reference.c {
                    return Err(format!("morceaux de {morceau} : résultat différent"));
                }
            }
            // un évènement par trame acceptée, ni plus ni moins
            assert_eq!(
                u64::try_from(reference.evs.len()).map_err(|e| e.to_string())?,
                reference.c.trames
            );
        }
        Ok(())
    }

    // ---- test_ustatus.c : real_frames_p5 ----
    const P5_ECHO: &[u8] = b"@PJL ECHO 2b57-17e4a985d9848-0\r\n\x0c";
    const P5_DEV_10023: &[u8] =
        b"@PJL USTATUS DEVICE\r\nCODE=10023\r\nDISPLAY=\"\"\r\nONLINE=TRUE\r\n\x0c";
    const P5_JOB_START: &[u8] = b"@PJL USTATUS JOB\r\nSTART\r\n\x0c";
    const P5_PAGE: &[u8] = b"@PJL USTATUS PAGE\r\n1\r\n\x0c";
    const P5_JOB_END: &[u8] = b"@PJL USTATUS JOB\r\nEND\r\nRESULT=OK\r\nPAGES=1\r\n\x0c";
    const P5_DEV_41104: &[u8] =
        b"@PJL USTATUS DEVICE\r\nCODE=41104\r\nDISPLAY=\"Normal\"\r\nONLINE=FALSE\r\n\x0c";
    const P5_INFO_10209: &[u8] =
        b"@PJL INFO STATUS\r\nCODE=10209\r\nDISPLAY=\"\"\r\nONLINE=TRUE\r\n\x0c";
    const P5_DEV_10209: &[u8] =
        b"@PJL USTATUS DEVICE\r\nCODE=10209\r\nDISPLAY=\"\"\r\nONLINE=TRUE\r\n\x0c";

    #[test]
    fn les_trames_reelles_du_27_10() -> Essai {
        assert_eq!(
            [
                P5_INFO_10209.len(),
                P5_ECHO.len(),
                P5_DEV_10023.len(),
                P5_JOB_START.len(),
                P5_PAGE.len(),
                P5_JOB_END.len(),
                P5_DEV_41104.len(),
                P5_DEV_10209.len()
            ],
            [56, 33, 59, 26, 23, 44, 66, 59]
        );
        // chaque trame seule
        let p = un(P5_PAGE);
        nb(&p, 1)?;
        eq_ev(&p, 0, sans_rien(Genre::Page))?; // le numéro de page n'est pas lu : un signe de vie
        eq_compteurs(&p, 1, 0, 0)?;
        let p = un(P5_JOB_END);
        nb(&p, 1)?;
        eq_ev(&p, 0, job(Phase::Fin, Resultat::Ok, Some(1)))?;
        eq_compteurs(&p, 1, 0, 0)?;
        eq_ev(
            &un(P5_JOB_START),
            0,
            job(Phase::Debut, Resultat::Aucun, None),
        )?;
        let p = un(P5_DEV_41104);
        nb(&p, 1)?;
        eq_ev(&p, 0, etat(Genre::Device, 41104, EnLigne::Faux))?;
        eq_ev(
            &un(P5_DEV_10023),
            0,
            etat(Genre::Device, 10023, EnLigne::Vrai),
        )?;
        // le travail entier, dans l'ordre où le backend l'a rendu : sept trames, sept évènements, aucune ligne jetée
        let travail = cat(&[
            P5_INFO_10209,
            P5_ECHO,
            P5_DEV_10023,
            P5_JOB_START,
            P5_PAGE,
            P5_JOB_END,
            P5_DEV_10209,
        ]);
        assert_eq!(travail.len(), 300); // la taille de travail-auto-1page.bin
        let p = un(&travail);
        nb(&p, 7)?;
        eq_ev(&p, 0, etat(Genre::InfoStatus, 10209, EnLigne::Vrai))?;
        eq_echo(&p, 1, b"2b57-17e4a985d9848-0")?;
        eq_ev(&p, 2, etat(Genre::Device, 10023, EnLigne::Vrai))?;
        eq_ev(&p, 3, job(Phase::Debut, Resultat::Aucun, None))?;
        eq_ev(&p, 4, sans_rien(Genre::Page))?;
        eq_ev(&p, 5, job(Phase::Fin, Resultat::Ok, Some(1)))?;
        eq_ev(&p, 6, etat(Genre::Device, 10209, EnLigne::Vrai))?;
        eq_compteurs(&p, 7, 0, 0)?;
        independant(&travail)?;
        // la page tenue au bac manuel : cinq trames, la dernière est 41104 ONLINE=FALSE
        let tenue = cat(&[
            P5_INFO_10209,
            b"@PJL ECHO 15eef-17e763e643d20-0\r\n\x0c",
            P5_DEV_10023,
            P5_JOB_START,
            P5_DEV_41104,
        ]);
        assert_eq!(tenue.len(), 241); // la taille de travail-manuel-page-tenue-41104.bin
        let p = un(&tenue);
        nb(&p, 5)?;
        eq_ev(&p, 4, etat(Genre::Device, 41104, EnLigne::Faux))?;
        eq_compteurs(&p, 5, 0, 0)?;
        independant(&tenue)
    }

    // ---- les fixtures du dépôt, lues telles quelles ----

    fn fixture(nom: &str) -> Result<Vec<u8>, String> {
        let chemin: PathBuf = [
            env!("CARGO_MANIFEST_DIR"),
            "..",
            "..",
            "tests",
            "unit",
            "retour-reel",
            nom,
        ]
        .iter()
        .collect();
        fs::read(&chemin).map_err(|e| format!("{} : {e}", chemin.display()))
    }

    /// Les neuf captures de `tests/unit/retour-reel/` : d'un bloc, puis un octet à la fois, le même résultat ; et ce que chacune
    /// contient (README.md de ce dossier).
    #[test]
    fn les_captures_reelles_du_dossier_retour_reel() -> Essai {
        let attendus: [(&str, usize, Vec<Forme>); 9] = [
            (
                "essai-A-manuel-JOB-START-41102.bin",
                207,
                vec![
                    etat(Genre::InfoStatus, 10209, EnLigne::Vrai),
                    etat(Genre::Device, 10023, EnLigne::Vrai),
                    job(Phase::Debut, Resultat::Aucun, None),
                    etat(Genre::Device, 41102, EnLigne::Faux),
                ],
            ),
            (
                "etat-41102-apres-travail.bin",
                63,
                vec![etat(Genre::InfoStatus, 41102, EnLigne::Faux)],
            ),
            (
                "repos-10209.bin",
                56,
                vec![etat(Genre::InfoStatus, 10209, EnLigne::Vrai)],
            ),
            (
                "deux-INFO-STATUS-dont-une-perimee.bin",
                112,
                vec![
                    etat(Genre::InfoStatus, 10209, EnLigne::Vrai),
                    etat(Genre::InfoStatus, 10209, EnLigne::Vrai),
                ],
            ),
            ("pagecount-seul-sans-trame-d-etat.bin", 27, vec![]),
            (
                "pagecount-puis-info-status.bin",
                83,
                vec![etat(Genre::InfoStatus, 10209, EnLigne::Vrai)],
            ),
            (
                "echo-jeton-avec-pagecount-perime.bin",
                55,
                vec![sans_rien(Genre::Echo)],
            ),
            (
                "travail-auto-1page.bin",
                300,
                vec![
                    etat(Genre::InfoStatus, 10209, EnLigne::Vrai),
                    sans_rien(Genre::Echo),
                    etat(Genre::Device, 10023, EnLigne::Vrai),
                    job(Phase::Debut, Resultat::Aucun, None),
                    sans_rien(Genre::Page),
                    job(Phase::Fin, Resultat::Ok, Some(1)),
                    etat(Genre::Device, 10209, EnLigne::Vrai),
                ],
            ),
            (
                "travail-manuel-page-tenue-41104.bin",
                241,
                vec![
                    etat(Genre::InfoStatus, 10209, EnLigne::Vrai),
                    sans_rien(Genre::Echo),
                    etat(Genre::Device, 10023, EnLigne::Vrai),
                    job(Phase::Debut, Resultat::Aucun, None),
                    etat(Genre::Device, 41104, EnLigne::Faux),
                ],
            ),
        ];
        for (nom, taille, formes) in attendus {
            let octets = fixture(nom)?;
            assert_eq!(octets.len(), taille, "{nom}");
            let entier = jouer(&octets, 0);
            let un_a_un = jouer(&octets, 1);
            if entier.evs != un_a_un.evs || entier.c != un_a_un.c {
                return Err(format!(
                    "{nom} : un octet à la fois donne un autre résultat"
                ));
            }
            let obtenus: Vec<Forme> = entier.evs.iter().map(forme).collect();
            if obtenus != formes {
                return Err(format!("{nom} : {obtenus:?}, attendu {formes:?}"));
            }
            eq_compteurs(
                &entier,
                u64::try_from(formes.len()).map_err(|e| e.to_string())?,
                0,
                0,
            )
            .map_err(|e| format!("{nom} : {e}"))?;
            independant(&octets).map_err(|e| format!("{nom} : {e}"))?;
        }
        // les jetons des deux captures de travail et de la capture d'écho
        let p = jouer(&fixture("echo-jeton-avec-pagecount-perime.bin")?, 0);
        eq_echo(&p, 0, b"m12w-jeton-0001")?;
        let p = jouer(&fixture("travail-auto-1page.bin")?, 0);
        eq_echo(&p, 1, b"2b57-17e4a985d9848-0")?;
        let p = jouer(&fixture("travail-manuel-page-tenue-41104.bin")?, 0);
        eq_echo(&p, 1, b"15eef-17e763e643d20-0")
    }
}
