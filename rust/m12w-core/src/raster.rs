//! Lecteur d'ENTRÉE raster CUPS : le miroir de `src/raster_in.c`, octet pour octet, sur un flux d'octets quelconque.
//!
//! C'est la frontière hostile du filtre : tout ce qui arrive ici vient d'un flux que l'on ne maîtrise pas (un tube de
//! cupsd, un fichier de test, un fuzzeur). Les règles, toutes héritées du C et tenues par le différentiel
//! (`cargo xtask differentiel raster`, la source de vérité est `src/raster_in.c`) :
//! - signatures `RaS3` (brut), `RaSt` (v1, en-tête de 420 octets) et `RaS2` (RLE), dans les deux boutismes ; le raster Apple
//!   (`UNIR`) et tout autre flux sont refusés en [`Erreur::Input`] ;
//! - aucune taille dictée par le flux ne décide d'une allocation avant d'avoir été comparée à un plafond
//!   ([`LIGNE_MAX`]) ; la seule allocation qui en dépende, la ligne décodée du RLE, passe par [`reserver`], qui rend
//!   [`Erreur::NoMem`] au lieu d'avorter, UNE fois par page (elle ne grandit que si la ligne de la nouvelle page est plus
//!   longue) ;
//! - la hauteur d'une page n'alloue rien : le lecteur ne garde qu'un compteur de lignes (`u64`), donc « hauteur 2^32 - 1 »
//!   est une page de 4 milliards de lignes qu'on ne lit ou ne saute que tant que le flux dure ;
//! - toute erreur de flux est DÉFINITIVE : tous les appels suivants rendent la même ; les erreurs d'appel ([`Erreur::Arg`], et
//!   [`Erreur::Trunc`] pour « pas de page ouverte » ou « toutes les lignes sont lues ») ne condamnent pas le flux.
//!
//! LA SOURCE (ratification D8). Le lecteur est écrit sur un trait d'octets étroit, [`Source`] : « remplis ce tampon, rends le
//! nombre d'octets, 0 à la fin ». Pas de `poll`, pas de descripteur, pas de `unsafe` ici : l'enveloppe sur un descripteur (le
//! `poll` borné d'une seconde qui laisse `SIGTERM` passer, `m12w_raster_open_fd` du C) viendra avec `m12w-sys` en P3.5, comme
//! UNE implémentation de plus de ce trait. Trois sortes de sources existent ici : un tampon mémoire d'un bloc
//! ([`SourceMemoire::new`]), le même par morceaux ([`SourceMemoire::par_morceaux`], un tube qui livre par petits bouts), et
//! [`SourceEnPanne`], une source de test qui se comporte comme un fichier lu par blocs et rend [`ErreurSource::Stop`] au
//! Nième remplissage ou [`ErreurSource::Es`] à tous. Le tampon de 64 Kio appartient au lecteur ; la source n'écrit que dedans.
//!
//! Différences voulues avec le C, toutes de type : un pointeur nul (`NULL`) n'existe pas ici, donc les `M12W_E_ARG` du C pour
//! `r`, `h`, `have`, `out` ou `row` nuls n'ont pas d'équivalent ; `have` et `h` deviennent un `Option<EnTete>`.

use crate::erreurs::Erreur;

/// Plafond de `cupsBytesPerLine` (`M12W_RASTER_LINE_MAX`) : au-delà, l'en-tête est refusé en [`Erreur::Input`] sans qu'aucun
/// octet soit alloué. Le filtre n'accepte de toute façon que `cupsBytesPerLine == cupsWidth <= 20000` ; 1 Mio borne la ligne du
/// décodeur RLE. `cargo xtask verifier` recoupe cette valeur avec `src/raster_in.h`.
pub const LIGNE_MAX: u32 = 1_048_576;

/// Signatures, lues comme un mot de 32 bits natif (c'est ainsi que libcups les définit). Le mot inversé est un flux écrit dans
/// l'autre boutisme : tous les champs de 32 bits de l'en-tête sont alors à retourner.
const SYNC_V3: u32 = 0x5261_5333; // « RaS3 » : en-tête de 1796 octets, lignes brutes
const SYNC_V3_INV: u32 = 0x3353_6152;
const SYNC_V1: u32 = 0x5261_5374; // « RaSt » : en-tête de 420 octets, lignes brutes
const SYNC_V1_INV: u32 = 0x7453_6152;
const SYNC_V2: u32 = 0x5261_5332; // « RaS2 » : en-tête de 1796 octets, lignes RLE
const SYNC_V2_INV: u32 = 0x3253_6152;

const LONGUEUR_ENTETE_V1: usize = 420;
const LONGUEUR_ENTETE_V2: usize = 1796;

/// Décalages de `cups_page_header2_t` (`/usr/include/cups/raster.h`), ceux de `src/raster_in.c`. Le différentiel les
/// vérifie contre un vrai en-tête libcups (valeur distincte par champ, `field_offsets` de `test_raster_ref.c`).
const OFF_COLLATE: usize = 264;
const OFF_HWRES_X: usize = 276;
const OFF_HWRES_Y: usize = 280;
const OFF_MEDIA_POSITION: usize = 324;
const OFF_NUM_COPIES: usize = 340;
const OFF_PAGESIZE_L: usize = 352;
const OFF_PAGESIZE_H: usize = 356;
const OFF_WIDTH: usize = 372;
const OFF_HEIGHT: usize = 376;
const OFF_MEDIA_TYPE: usize = 380;
const OFF_BITS_COLOR: usize = 384;
const OFF_BITS_PIXEL: usize = 388;
const OFF_BPL: usize = 392;
const OFF_ORDER: usize = 396;
const OFF_SPACE: usize = 400;
const OFF_COMPRESSION: usize = 404;

/// Taille du tampon de la source (`SRC_BUF`).
const TAMPON: usize = 1 << 16;
/// Pas d'un saut de lignes brutes (1 Mio) : le saut lit et jette par tranches, jamais d'un coup.
const PAS_DE_SAUT: u64 = 1 << 20;

/// Les champs de l'en-tête de page CUPS que le filtre lit (`cups_page_header2_t`), en entiers fixes (`m12w_hdr`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct EnTete {
    /// `cupsWidth`.
    pub largeur: u32,
    /// `cupsHeight`.
    pub hauteur: u32,
    /// `cupsBitsPerColor`.
    pub bits_couleur: u32,
    /// `cupsBitsPerPixel`.
    pub bits_pixel: u32,
    /// `cupsBytesPerLine`.
    pub octets_par_ligne: u32,
    /// `cupsColorOrder` (0 = chunky).
    pub ordre_couleur: u32,
    /// `cupsColorSpace` (0 = gris).
    pub espace_couleur: u32,
    /// `cupsCompression` : 401 = 600x400, 1 = 600x600 (champ propre à HP, pas une compression).
    pub compression: u32,
    /// `HWResolution[0]`.
    pub res_x: u32,
    /// `HWResolution[1]`.
    pub res_y: u32,
    /// `PageSize[0]`, en points ENTIERS (la table DMPAPER compare sans tolérance).
    pub page_l: u32,
    /// `PageSize[1]`.
    pub page_h: u32,
    /// `NumCopies`.
    pub copies: u32,
    /// `MediaPosition`.
    pub position_media: u32,
    /// `cupsMediaType`.
    pub type_media: u32,
    /// `Collate`.
    pub assemblage: u32,
}

/// Ce qu'une source peut rendre comme échec : un arrêt demandé (`SIGTERM` de cupsd) ou une erreur d'entrée-sortie.
/// Volontairement étroit : une source ne dit rien du CONTENU du flux, seulement qu'elle ne peut plus en livrer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErreurSource {
    /// `M12W_E_STOP`.
    Stop,
    /// `M12W_E_IO`.
    Es,
}

impl From<ErreurSource> for Erreur {
    fn from(e: ErreurSource) -> Self {
        match e {
            ErreurSource::Stop => Self::Stop,
            ErreurSource::Es => Self::Io,
        }
    }
}

/// Une source d'octets : tout ce que le lecteur lui demande.
pub trait Source {
    /// Écrit au début de `dest` (jamais vide) au plus `dest.len()` octets et rend leur nombre ; `Ok(0)` dit la fin de la
    /// source, définitive. Une source qui rendrait plus que `dest.len()` est fautive : le lecteur la traite en
    /// [`Erreur::Io`] plutôt que de lui faire confiance.
    ///
    /// # Errors
    /// [`ErreurSource::Stop`] si un arrêt est demandé, [`ErreurSource::Es`] si la lecture est impossible.
    fn remplir(&mut self, dest: &mut [u8]) -> Result<usize, ErreurSource>;
}

/// Une source prêtée reste une source : l'appelant la garde, et peut la relire (compteur de remplissages d'une source de test)
/// même quand [`Raster::ouvrir`] a échoué.
impl<S: Source + ?Sized> Source for &mut S {
    fn remplir(&mut self, dest: &mut [u8]) -> Result<usize, ErreurSource> {
        (**self).remplir(dest)
    }
}

/// Un tampon mémoire : `m12w_raster_open_mem` (un seul bloc) et `m12w_raster_open_mem_chunked` (au plus `morceau` octets par
/// remplissage, 0 = sans limite) du C, en un seul type comme dans le C (l'un est l'autre avec `chunk = 0`).
#[derive(Debug, Clone)]
pub struct SourceMemoire<'a> {
    octets: &'a [u8],
    pos: usize,
    morceau: usize,
}

impl<'a> SourceMemoire<'a> {
    /// Tout le tampon, livré par blocs de la taille du tampon du lecteur.
    #[must_use]
    pub const fn new(octets: &'a [u8]) -> Self {
        Self {
            octets,
            pos: 0,
            morceau: 0,
        }
    }

    /// Le tampon livré par morceaux d'au plus `morceau` octets (0 = sans limite) : un tube qui livre petit à petit.
    #[must_use]
    pub const fn par_morceaux(octets: &'a [u8], morceau: usize) -> Self {
        Self {
            octets,
            pos: 0,
            morceau,
        }
    }
}

impl Source for SourceMemoire<'_> {
    fn remplir(&mut self, dest: &mut [u8]) -> Result<usize, ErreurSource> {
        let reste = self.octets.get(self.pos..).unwrap_or_default();
        let mut k = reste.len().min(dest.len());
        if self.morceau > 0 {
            k = k.min(self.morceau);
        }
        if let (Some(d), Some(s)) = (dest.get_mut(..k), reste.get(..k)) {
            d.copy_from_slice(s);
        }
        self.pos = self.pos.saturating_add(k);
        Ok(k)
    }
}

/// Ce que [`SourceEnPanne`] fait de mal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Panne {
    /// Rien : la source se comporte comme un fichier régulier lu par blocs.
    Aucune,
    /// Le remplissage de rang `rang` (le premier est le rang 1), et tous les suivants, rendent [`ErreurSource::Stop`] : ce que
    /// fait la fonction `stop` du C branchée sur un descripteur, comptée à chaque appel.
    StopAuRemplissage(u32),
    /// Tous les remplissages rendent [`ErreurSource::Es`] : `read` sur un descripteur de dossier.
    Es,
}

/// Une source de TEST qui compte ses remplissages : un fichier régulier lu par blocs de la taille du tampon, avec une panne au
/// choix. `appels()` vaut le nombre d'appels de `stop` que le C aurait comptés sur le même flux ; le différentiel le compare.
#[derive(Debug, Clone)]
pub struct SourceEnPanne<'a> {
    octets: &'a [u8],
    pos: usize,
    appels: u32,
    panne: Panne,
}

impl<'a> SourceEnPanne<'a> {
    /// Le flux `octets` avec la panne `panne`.
    #[must_use]
    pub const fn new(octets: &'a [u8], panne: Panne) -> Self {
        Self {
            octets,
            pos: 0,
            appels: 0,
            panne,
        }
    }

    /// Nombre de remplissages demandés jusqu'ici, celui qui a échoué compris.
    #[must_use]
    pub const fn appels(&self) -> u32 {
        self.appels
    }
}

impl Source for SourceEnPanne<'_> {
    fn remplir(&mut self, dest: &mut [u8]) -> Result<usize, ErreurSource> {
        self.appels = self.appels.saturating_add(1);
        match self.panne {
            Panne::Aucune => {}
            Panne::StopAuRemplissage(rang) => {
                if rang != 0 && self.appels >= rang {
                    return Err(ErreurSource::Stop);
                }
            }
            Panne::Es => return Err(ErreurSource::Es),
        }
        let reste = self.octets.get(self.pos..).unwrap_or_default();
        let k = reste.len().min(dest.len());
        if let (Some(d), Some(s)) = (dest.get_mut(..k), reste.get(..k)) {
            d.copy_from_slice(s);
        }
        self.pos = self.pos.saturating_add(k);
        Ok(k)
    }
}

/// Une incohérence interne que les invariants rendent impossible. Rendue en [`Erreur::Io`] plutôt que par une panique : un
/// filtre ne doit jamais s'effondrer sur une entrée hostile (le résultat sera de toute façon un échec de flux).
const fn incoherent() -> Erreur {
    Erreur::Io
}

/// Fait de `v` un tampon d'AU MOINS `n` octets (à zéro), ou rend [`Erreur::NoMem`] sans avorter.
///
/// POURQUOI : c'est la SEULE porte par où une taille venue du flux devient une allocation. `try_reserve_exact` refuse
/// proprement une taille que l'allocateur ne peut pas honorer (plus que `isize::MAX` : débordement de capacité, sans rien
/// allouer ; ou mémoire épuisée), là où `vec![0; n]` ou `Vec::with_capacity(n)` avorteraient le processus (R13). Un tampon
/// déjà assez grand n'est pas touché : on ne réalloue que lorsqu'une page a une ligne plus longue que les précédentes.
///
/// # Errors
/// [`Erreur::NoMem`] si la réservation est refusée ; `v` est alors inchangé.
pub fn reserver(v: &mut Vec<u8>, n: usize) -> Result<(), Erreur> {
    let a_ajouter = n.saturating_sub(v.len());
    if a_ajouter == 0 {
        return Ok(());
    }
    v.try_reserve_exact(a_ajouter).map_err(|_| Erreur::NoMem)?;
    v.resize(n, 0);
    Ok(())
}

/// Le tampon et la source : tout ce qui touche aux octets bruts, rien du format.
struct Flux<S: Source> {
    source: S,
    tampon: Vec<u8>,
    pos: usize,
    fin: usize,
    eof: bool,
}

impl<S: Source> Flux<S> {
    /// Remplit le tampon (vide) depuis la source. En sortie `Ok` : des octets disponibles, ou `eof`.
    fn remplir(&mut self) -> Result<(), Erreur> {
        self.pos = 0;
        self.fin = 0;
        let n = self.source.remplir(&mut self.tampon)?;
        if n > self.tampon.len() {
            return Err(Erreur::Io); // une source qui ment sur ce qu'elle a écrit
        }
        if n == 0 {
            self.eof = true;
        } else {
            self.fin = n;
        }
        Ok(())
    }

    /// Lit `n` octets dans `dest` (`None` = les jeter). Rend le nombre d'octets lus, `< n` seulement à la fin de la source.
    fn prendre(&mut self, mut dest: Option<&mut [u8]>, n: usize) -> Result<usize, Erreur> {
        let mut fait = 0usize;
        while fait < n {
            if self.pos == self.fin {
                if self.eof {
                    break;
                }
                self.remplir()?;
                if self.pos == self.fin {
                    break;
                }
            }
            let dispo = self.tampon.get(self.pos..self.fin).ok_or_else(incoherent)?;
            let k = dispo.len().min(n.saturating_sub(fait));
            if let Some(d) = dest.as_deref_mut() {
                let cible = d
                    .get_mut(fait..)
                    .and_then(|s| s.get_mut(..k))
                    .ok_or_else(incoherent)?;
                cible.copy_from_slice(dispo.get(..k).ok_or_else(incoherent)?);
            }
            self.pos = self.pos.saturating_add(k);
            fait = fait.saturating_add(k);
        }
        Ok(fait)
    }

    /// Un octet : [`Erreur::Trunc`] si la source s'arrête.
    fn octet(&mut self) -> Result<u8, Erreur> {
        let mut un = [0u8; 1];
        let n = self.prendre(Some(un.as_mut_slice()), 1)?;
        match (n, un.first()) {
            (1, Some(&b)) => Ok(b),
            _ => Err(Erreur::Trunc),
        }
    }
}

/// Le mot de 32 bits à `off` de l'en-tête brut, retourné si le flux est dans l'autre boutisme.
fn mot(entete: &[u8], off: usize, inverse: bool) -> Result<u32, Erreur> {
    let v = entete
        .get(off..off.saturating_add(4))
        .and_then(|s| <[u8; 4]>::try_from(s).ok())
        .map(u32::from_ne_bytes)
        .ok_or_else(incoherent)?;
    Ok(if inverse { v.swap_bytes() } else { v })
}

/// Un flux raster ouvert : lit les pages et leurs lignes. `S` est la source des octets.
pub struct Raster<S: Source> {
    flux: Flux<S>,
    /// Erreur de flux : définitive.
    echec: Option<Erreur>,
    /// Flux vide : aucune signature, aucune page.
    vide: bool,
    inverse: bool,
    v1: bool,
    compresse: bool,
    /// Page courante.
    en_page: bool,
    ordre: u32,
    octets_par_ligne: usize,
    octets_par_pixel: usize,
    lignes_restantes: u64,
    /// RLE : la ligne décodée, répétée `repetitions` fois.
    ligne: Vec<u8>,
    repetitions: u32,
}

impl<S: Source> Raster<S> {
    /// Ouvre un flux. Lit la signature tout de suite : un flux vide est une ouverture réussie sans page (c'est le programme
    /// principal qui en fait une erreur) ; 1 à 3 octets donnent [`Erreur::Trunc`] ; autre chose qu'une signature CUPS
    /// [`Erreur::Input`]. Le tampon de la source (64 Kio) est réservé par [`reserver`] : [`Erreur::NoMem`] plutôt qu'un abandon.
    ///
    /// # Errors
    /// Voir ci-dessus ; plus [`Erreur::Stop`] et [`Erreur::Io`] si la source échoue pendant la lecture de la signature.
    pub fn ouvrir(source: S) -> Result<Self, Erreur> {
        let mut tampon = Vec::new();
        reserver(&mut tampon, TAMPON)?;
        let mut r = Self {
            flux: Flux {
                source,
                tampon,
                pos: 0,
                fin: 0,
                eof: false,
            },
            echec: None,
            vide: false,
            inverse: false,
            v1: false,
            compresse: false,
            en_page: false,
            ordre: 0,
            octets_par_ligne: 0,
            octets_par_pixel: 1,
            lignes_restantes: 0,
            ligne: Vec::new(),
            repetitions: 0,
        };
        let mut s = [0u8; 4];
        let pris = r.flux.prendre(Some(s.as_mut_slice()), 4)?;
        if pris == 0 {
            r.vide = true; // flux vide : une fin propre sans page
            return Ok(r);
        }
        if pris < 4 {
            return Err(Erreur::Trunc);
        }
        match u32::from_ne_bytes(s) {
            SYNC_V3 | SYNC_V3_INV => {}
            SYNC_V1 | SYNC_V1_INV => r.v1 = true,
            SYNC_V2 | SYNC_V2_INV => r.compresse = true,
            // `UNIR` (raster Apple), PWG « PwgR », du texte : hors périmètre.
            _ => return Err(Erreur::Input),
        }
        r.inverse = matches!(
            u32::from_ne_bytes(s),
            SYNC_V3_INV | SYNC_V1_INV | SYNC_V2_INV
        );
        Ok(r)
    }

    /// La source, pour relire ses compteurs (remplissages d'une source de test).
    #[must_use]
    pub const fn source(&self) -> &S {
        &self.flux.source
    }

    fn echoue(&mut self, e: Erreur) -> Erreur {
        self.echec = Some(e);
        e
    }

    /// Décode le groupe de lignes suivant du flux RLE dans `ligne` et arme `repetitions`. Format (spec-raster de CUPS) : un
    /// octet « répétitions de la ligne - 1 », puis des segments jusqu'à `cupsBytesPerLine` octets : un octet `n < 128` = le
    /// pixel suivant (`octets_par_pixel` octets) répété `n + 1` fois ; `n >= 128` = les `257 - n` pixels suivants, tels quels.
    fn groupe_rle(&mut self) -> Result<(), Erreur> {
        let bpl = self.octets_par_ligne;
        let bpp = self.octets_par_pixel.max(1);
        if self.ligne.len() < bpl {
            reserver(&mut self.ligne, bpl)?;
        }
        let repetitions = u32::from(self.flux.octet()?).saturating_add(1);
        if u64::from(repetitions) > self.lignes_restantes {
            return Err(Erreur::Input); // le groupe déborde de la page
        }
        let mut pos = 0usize;
        while pos < bpl {
            let b = self.flux.octet()?;
            let restant = bpl.saturating_sub(pos);
            if b & 0x80 != 0 {
                // 257 - b, avec b dans 128..=255 : (255 - b) + 2, et 255 - b est `!b`.
                let pixels = usize::from(!b).saturating_add(2);
                let octets = pixels.checked_mul(bpp).ok_or(Erreur::Input)?;
                if octets > restant {
                    return Err(Erreur::Input);
                }
                let cible = self
                    .ligne
                    .get_mut(pos..pos.saturating_add(octets))
                    .ok_or_else(incoherent)?;
                if self.flux.prendre(Some(cible), octets)? < octets {
                    return Err(Erreur::Trunc);
                }
                pos = pos.saturating_add(octets);
            } else {
                let pixels = usize::from(b).saturating_add(1);
                let octets = pixels.checked_mul(bpp).ok_or(Erreur::Input)?;
                if octets > restant {
                    return Err(Erreur::Input);
                }
                let segment = self
                    .ligne
                    .get_mut(pos..pos.saturating_add(octets))
                    .ok_or_else(incoherent)?;
                let (modele, suite) = segment.split_at_mut_checked(bpp).ok_or_else(incoherent)?;
                if self.flux.prendre(Some(modele), bpp)? < bpp {
                    return Err(Erreur::Trunc);
                }
                for copie in suite.chunks_exact_mut(bpp) {
                    copie.copy_from_slice(modele);
                }
                pos = pos.saturating_add(octets);
            }
        }
        self.repetitions = repetitions;
        Ok(())
    }

    /// Saute les lignes restantes de la page courante.
    fn sauter_lignes(&mut self) -> Result<(), Erreur> {
        if self.ordre != 0 {
            // La longueur d'une page à plans séparés n'est pas calculée : on ne devine pas où finit la page.
            return Err(Erreur::Input);
        }
        if self.compresse {
            while self.lignes_restantes > 0 {
                if self.repetitions == 0 {
                    self.groupe_rle()?;
                }
                // min(repetitions, lignes_restantes) ; repetitions tient dans un u32, donc lui aussi.
                let n = u32::try_from(self.lignes_restantes)
                    .map_or(self.repetitions, |reste| reste.min(self.repetitions));
                self.repetitions = self.repetitions.saturating_sub(n);
                self.lignes_restantes = self.lignes_restantes.saturating_sub(u64::from(n));
            }
        } else {
            // lignes_restantes <= 2^32 - 1 et octets_par_ligne <= 2^20 : le produit tient dans 52 bits.
            let ligne = u64::try_from(self.octets_par_ligne).map_err(|_| incoherent())?;
            let mut reste = self
                .lignes_restantes
                .checked_mul(ligne)
                .ok_or_else(incoherent)?;
            while reste > 0 {
                let pas = reste.min(PAS_DE_SAUT);
                let k = usize::try_from(pas).map_err(|_| incoherent())?;
                if self.flux.prendre(None, k)? < k {
                    return Err(Erreur::Trunc);
                }
                reste = reste.saturating_sub(pas);
            }
        }
        self.lignes_restantes = 0;
        Ok(())
    }

    /// Page suivante : `Some(en-tête)`, ou `None` à la fin PROPRE du flux (aucun octet restant). Les lignes que l'appelant n'a
    /// pas lues de la page précédente sont sautées.
    ///
    /// # Errors
    /// [`Erreur::Trunc`] : en-tête ou lignes coupés, ou en-tête complet sans ligne (`cupsBytesPerLine` ou `cupsHeight` nul) ;
    /// [`Erreur::Input`] : `cupsBytesPerLine` > [`LIGNE_MAX`], ordre des pixels non lisible, ligne RLE qui déborde ;
    /// [`Erreur::Stop`], [`Erreur::Io`], [`Erreur::NoMem`]. Toute erreur de flux est définitive : tous les appels suivants
    /// rendent la même.
    pub fn suivante(&mut self) -> Result<Option<EnTete>, Erreur> {
        if let Some(e) = self.echec {
            return Err(e);
        }
        if self.vide {
            return Ok(None);
        }
        if self.lignes_restantes > 0
            && let Err(e) = self.sauter_lignes()
        {
            return Err(self.echoue(e));
        }
        self.en_page = false;
        self.repetitions = 0;
        let longueur = if self.v1 {
            LONGUEUR_ENTETE_V1
        } else {
            LONGUEUR_ENTETE_V2
        };
        let mut brut = [0u8; LONGUEUR_ENTETE_V2];
        let cible = brut.get_mut(..longueur).ok_or_else(incoherent)?;
        let pris = match self.flux.prendre(Some(cible), longueur) {
            Ok(n) => n,
            Err(e) => return Err(self.echoue(e)),
        };
        if pris == 0 {
            return Ok(None); // fin propre : aucun octet après la dernière page
        }
        if pris < longueur {
            return Err(self.echoue(Erreur::Trunc));
        }
        let inv = self.inverse;
        let octets_par_ligne = mot(&brut, OFF_BPL, inv)?;
        let hauteur = mot(&brut, OFF_HEIGHT, inv)?;
        if octets_par_ligne > LIGNE_MAX {
            return Err(self.echoue(Erreur::Input));
        }
        if octets_par_ligne == 0 || hauteur == 0 {
            // Un en-tête complet qui ne porte aucune ligne n'est pas une page.
            return Err(self.echoue(Erreur::Trunc));
        }
        let h = EnTete {
            largeur: mot(&brut, OFF_WIDTH, inv)?,
            hauteur,
            bits_couleur: mot(&brut, OFF_BITS_COLOR, inv)?,
            bits_pixel: mot(&brut, OFF_BITS_PIXEL, inv)?,
            octets_par_ligne,
            ordre_couleur: mot(&brut, OFF_ORDER, inv)?,
            espace_couleur: mot(&brut, OFF_SPACE, inv)?,
            compression: mot(&brut, OFF_COMPRESSION, inv)?,
            res_x: mot(&brut, OFF_HWRES_X, inv)?,
            res_y: mot(&brut, OFF_HWRES_Y, inv)?,
            page_l: mot(&brut, OFF_PAGESIZE_L, inv)?,
            page_h: mot(&brut, OFF_PAGESIZE_H, inv)?,
            copies: mot(&brut, OFF_NUM_COPIES, inv)?,
            position_media: mot(&brut, OFF_MEDIA_POSITION, inv)?,
            type_media: mot(&brut, OFF_MEDIA_TYPE, inv)?,
            assemblage: mot(&brut, OFF_COLLATE, inv)?,
        };
        self.ordre = h.ordre_couleur;
        self.octets_par_ligne = usize::try_from(octets_par_ligne).map_err(|_| incoherent())?;
        // (bits + 7) / 8 en arithmétique de 32 bits, DÉBORDEMENT COMPRIS comme dans le C : 0xFFFFFFF9 + 7 donne 0.
        let bpp = usize::try_from(h.bits_pixel.wrapping_add(7) / 8).map_err(|_| incoherent())?;
        // libcups fait de même pour un champ nul ; un pixel plus large que la ligne ne peut pas se décoder.
        self.octets_par_pixel = if bpp == 0 || bpp > self.octets_par_ligne {
            1
        } else {
            bpp
        };
        self.lignes_restantes = u64::from(hauteur);
        self.en_page = true;
        Ok(Some(h))
    }

    /// Lit la ligne suivante de la page courante dans `dest`, dont la longueur doit valoir exactement `cupsBytesPerLine`.
    ///
    /// # Errors
    /// [`Erreur::Arg`] si `dest` est vide ou n'a pas la longueur de la ligne (sans condamner le flux) ; [`Erreur::Trunc`] s'il
    /// n'y a pas de page ouverte ou si toutes ses lignes sont lues (sans condamner le flux), ou si le flux s'arrête avant la fin
    /// de la ligne (définitif) ; [`Erreur::Input`] pour un ordre de pixels illisible ou une ligne RLE qui déborde ; [`Erreur::Stop`],
    /// [`Erreur::Io`], [`Erreur::NoMem`].
    pub fn ligne(&mut self, dest: &mut [u8]) -> Result<(), Erreur> {
        if dest.is_empty() {
            return Err(Erreur::Arg);
        }
        if let Some(e) = self.echec {
            return Err(e);
        }
        if !self.en_page || self.lignes_restantes == 0 {
            return Err(Erreur::Trunc); // pas de page ouverte, ou toutes ses lignes sont lues
        }
        if dest.len() != self.octets_par_ligne {
            return Err(Erreur::Arg);
        }
        if self.ordre != 0 {
            return Err(self.echoue(Erreur::Input));
        }
        let n = dest.len();
        let lu = if self.compresse {
            self.ligne_rle(dest)
        } else {
            match self.flux.prendre(Some(dest), n) {
                Ok(pris) if pris < n => Err(Erreur::Trunc),
                Ok(_) => Ok(()),
                Err(e) => Err(e),
            }
        };
        if let Err(e) = lu {
            return Err(self.echoue(e));
        }
        self.lignes_restantes = self.lignes_restantes.saturating_sub(1);
        Ok(())
    }

    fn ligne_rle(&mut self, dest: &mut [u8]) -> Result<(), Erreur> {
        if self.repetitions == 0 {
            self.groupe_rle()?;
        }
        dest.copy_from_slice(self.ligne.get(..dest.len()).ok_or_else(incoherent)?);
        self.repetitions = self.repetitions.saturating_sub(1);
        Ok(())
    }
}

/// `pub(crate)` : les modules de `bitmap` et `encode` fabriquent leurs flux de test avec les mêmes outils (`entete`, `page_brute`,
/// `ligne_attendue`) plutôt que d'en recopier une seconde version.
#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    type R = Result<(), Erreur>;

    /// Un en-tête de test : gris 8 bits `largeur` x `hauteur`, ligne de `octets_par_ligne` octets, avec des valeurs que le
    /// lecteur doit recopier telles quelles.
    pub(crate) fn entete(largeur: u32, hauteur: u32, octets_par_ligne: u32) -> EnTete {
        EnTete {
            largeur,
            hauteur,
            bits_couleur: 8,
            bits_pixel: 8,
            octets_par_ligne,
            ordre_couleur: 0,
            espace_couleur: 0,
            compression: 401,
            res_x: 600,
            res_y: 400,
            page_l: 595,
            page_h: 842,
            copies: 1,
            position_media: 0,
            type_media: 0,
            assemblage: 0,
        }
    }

    fn poser(v: &mut [u8], off: usize, val: u32) -> R {
        v.get_mut(off..off.saturating_add(4))
            .ok_or(Erreur::Arg)?
            .copy_from_slice(&val.to_ne_bytes());
        Ok(())
    }

    /// L'en-tête de `h`, au format v3/v2 (1796 octets) ou v1 (420), dans l'ordre natif ou inversé.
    fn en_tete_brut(h: &EnTete, v1: bool, inverse: bool) -> Result<Vec<u8>, Erreur> {
        let mut v = vec![0u8; if v1 { 420 } else { 1796 }];
        let champs = [
            (OFF_WIDTH, h.largeur),
            (OFF_HEIGHT, h.hauteur),
            (OFF_BITS_COLOR, h.bits_couleur),
            (OFF_BITS_PIXEL, h.bits_pixel),
            (OFF_BPL, h.octets_par_ligne),
            (OFF_ORDER, h.ordre_couleur),
            (OFF_SPACE, h.espace_couleur),
            (OFF_COMPRESSION, h.compression),
            (OFF_HWRES_X, h.res_x),
            (OFF_HWRES_Y, h.res_y),
            (OFF_PAGESIZE_L, h.page_l),
            (OFF_PAGESIZE_H, h.page_h),
            (OFF_NUM_COPIES, h.copies),
            (OFF_MEDIA_POSITION, h.position_media),
            (OFF_MEDIA_TYPE, h.type_media),
            (OFF_COLLATE, h.assemblage),
        ];
        for (off, val) in champs {
            poser(&mut v, off, if inverse { val.swap_bytes() } else { val })?;
        }
        Ok(v)
    }

    fn signature(mot: u32, inverse: bool) -> Vec<u8> {
        (if inverse { mot.swap_bytes() } else { mot })
            .to_ne_bytes()
            .to_vec()
    }

    /// Un octet de pixel qui dépend de la colonne et de la ligne.
    fn pixel(x: u32, y: u32) -> u8 {
        u8::try_from(x.wrapping_mul(7).wrapping_add(y.wrapping_mul(13)) & 0xFF).unwrap_or(0)
    }

    pub(crate) fn ligne_attendue(largeur: u32, y: u32) -> Vec<u8> {
        (0..largeur).map(|x| pixel(x, y)).collect()
    }

    /// Une page brute : signature `RaS3` (ou `RaSt` en v1) si demandée, en-tête, puis `lignes` lignes de dégradé.
    pub(crate) fn page_brute(
        h: &EnTete,
        lignes: u32,
        v1: bool,
        inverse: bool,
        avec_signature: bool,
    ) -> Result<Vec<u8>, Erreur> {
        let mut flux = if avec_signature {
            signature(if v1 { SYNC_V1 } else { SYNC_V3 }, inverse)
        } else {
            Vec::new()
        };
        flux.extend(en_tete_brut(h, v1, inverse)?);
        for y in 0..lignes {
            flux.extend((0..h.octets_par_ligne).map(|x| pixel(x, y)));
        }
        Ok(flux)
    }

    /// Une page RLE : signature `RaS2` si demandée, en-tête, puis les octets donnés tels quels.
    fn page_rle(h: &EnTete, donnees: &[u8], avec_signature: bool) -> Result<Vec<u8>, Erreur> {
        let mut flux = if avec_signature {
            signature(SYNC_V2, false)
        } else {
            Vec::new()
        };
        flux.extend(en_tete_brut(h, false, false)?);
        flux.extend_from_slice(donnees);
        Ok(flux)
    }

    fn ouvrir(flux: &[u8]) -> Result<Raster<SourceMemoire<'_>>, Erreur> {
        Raster::ouvrir(SourceMemoire::new(flux))
    }

    fn lire(r: &mut Raster<impl Source>, n: u32) -> Result<Vec<u8>, Erreur> {
        let mut v = vec![0u8; usize::try_from(n).map_err(|_| Erreur::Arg)?];
        r.ligne(&mut v)?;
        Ok(v)
    }

    /// Ouvre, parcourt toutes les pages en lisant `lignes` lignes de `bpl` octets à chacune, rend le nombre de pages vues ou la
    /// première erreur.
    fn parcours(flux: &[u8], lignes: u32, bpl: u32) -> Result<u32, Erreur> {
        let mut r = ouvrir(flux)?;
        let mut pages = 0u32;
        while r.suivante()?.is_some() {
            pages = pages.saturating_add(1);
            for _ in 0..lignes {
                lire(&mut r, bpl)?;
            }
        }
        Ok(pages)
    }

    // ---- les tests de test_raster_in.c ----

    #[test]
    fn roundtrip_brut_deux_pages() -> R {
        let h1 = entete(40, 5, 40);
        let mut h2 = entete(20, 3, 20);
        h2.compression = 1;
        h2.res_y = 600;
        h2.copies = 3;
        let mut flux = page_brute(&h1, 5, false, false, true)?;
        flux.extend(page_brute(&h2, 3, false, false, false)?);
        for morceau in [0usize, 1, 3, 7, 395, 5000] {
            let mut r = Raster::ouvrir(SourceMemoire::par_morceaux(&flux, morceau))?;
            assert_eq!(r.suivante()?, Some(h1));
            for y in 0..5 {
                assert_eq!(lire(&mut r, 40)?, ligne_attendue(40, y), "page 1 ligne {y}");
            }
            assert_eq!(r.suivante()?, Some(h2));
            for y in 0..3 {
                assert_eq!(lire(&mut r, 20)?, ligne_attendue(20, y), "page 2 ligne {y}");
            }
            assert_eq!(r.suivante()?, None);
            assert_eq!(r.suivante()?, None, "une fin propre se répète");
        }
        Ok(())
    }

    #[test]
    fn un_flux_vide_et_le_texte_etranger() -> R {
        let mut r = ouvrir(b"")?;
        assert_eq!(r.suivante()?, None);
        assert_eq!(r.suivante()?, None);
        assert_eq!(lire(&mut r, 4), Err(Erreur::Trunc));
        for court in [&b"R"[..], b"Ra", b"RaS"] {
            assert_eq!(ouvrir(court).err(), Some(Erreur::Trunc), "{court:?}");
        }
        for etranger in [
            &b"UNIR\0\0\0\0"[..],
            b"RINU\0\0\0\0",
            b"PwgR\0\0\0\0",
            b"%PDF-1.7",
            b"RaS4\0\0\0\0",
            b"PAS DU RASTER, DU TEXTE",
        ] {
            assert_eq!(ouvrir(etranger).err(), Some(Erreur::Input), "{etranger:?}");
        }
        // la signature seule : ouverte, mais la page manque
        let seule = signature(SYNC_V3, false);
        assert_eq!(ouvrir(&seule)?.suivante()?, None);
        Ok(())
    }

    #[test]
    fn les_coupures_donnent_trunc_et_restent_definitives() -> R {
        let h = entete(17, 3, 17);
        let brut = page_brute(&h, 3, false, false, true)?;
        let rle: Vec<u8> = {
            let d: Vec<u8> = (0u8..3).flat_map(|y| [0u8, 16, y]).collect();
            page_rle(&h, &d, true)?
        };
        for flux in [&brut, &rle] {
            for coupe in 0..=flux.len() {
                let tranche = flux.get(..coupe).ok_or(Erreur::Arg)?;
                let vu = parcours(tranche, 3, 17);
                if coupe == 0 || coupe == 4 {
                    assert_eq!(vu, Ok(0), "coupe {coupe} : flux vide ou signature seule");
                } else if coupe == flux.len() {
                    assert_eq!(vu, Ok(1), "flux entier");
                } else {
                    assert_eq!(vu, Err(Erreur::Trunc), "coupe {coupe}");
                }
            }
            // coupé au milieu des lignes : l'erreur est définitive, pour un en-tête comme pour une ligne
            let tranche = flux
                .get(..flux.len().saturating_sub(2))
                .ok_or(Erreur::Arg)?;
            let mut r = ouvrir(tranche)?;
            r.suivante()?;
            let mut ligne = vec![0u8; 17];
            let premiere = (0..3).find_map(|_| r.ligne(&mut ligne).err());
            assert_eq!(premiere, Some(Erreur::Trunc));
            assert_eq!(r.suivante().err(), Some(Erreur::Trunc));
            assert_eq!(r.ligne(&mut ligne).err(), Some(Erreur::Trunc));
        }
        Ok(())
    }

    #[test]
    fn les_erreurs_d_appel_ne_condamnent_pas_le_flux() -> R {
        let h = entete(8, 4, 8);
        let flux = page_brute(&h, 4, false, false, true)?;
        let mut r = ouvrir(&flux)?;
        // une ligne avant la première page : TRUNC, sans condamner
        assert_eq!(lire(&mut r, 8), Err(Erreur::Trunc));
        assert_eq!(r.ligne(&mut []), Err(Erreur::Arg));
        assert_eq!(r.suivante()?, Some(h));
        // mauvaises longueurs : ARG, la ligne n'est pas consommée
        assert_eq!(lire(&mut r, 7), Err(Erreur::Arg));
        assert_eq!(lire(&mut r, 9), Err(Erreur::Arg));
        assert_eq!(r.ligne(&mut []), Err(Erreur::Arg));
        for y in 0..4 {
            assert_eq!(lire(&mut r, 8)?, ligne_attendue(8, y));
        }
        // toutes lues : TRUNC non définitif, y compris avec une mauvaise longueur (TRUNC passe avant ARG)
        assert_eq!(lire(&mut r, 8), Err(Erreur::Trunc));
        assert_eq!(lire(&mut r, 3), Err(Erreur::Trunc));
        assert_eq!(r.suivante()?, None);
        Ok(())
    }

    #[test]
    fn la_source_qui_s_arrete_ou_qui_echoue() -> R {
        let h = entete(40, 5, 40);
        let flux = page_brute(&h, 5, false, false, true)?;
        // arrêt au 1er remplissage : l'ouverture elle-même
        let mut s = SourceEnPanne::new(&flux, Panne::StopAuRemplissage(1));
        assert_eq!(Raster::ouvrir(&mut s).err(), Some(Erreur::Stop));
        assert_eq!(s.appels(), 1);
        // arrêt au 2e : le flux tient dans un seul remplissage, c'est le remplissage de fin de flux qui est arrêté
        let mut s = SourceEnPanne::new(&flux, Panne::StopAuRemplissage(2));
        let mut r = Raster::ouvrir(&mut s)?;
        assert_eq!(r.suivante()?, Some(h));
        for y in 0..5 {
            assert_eq!(lire(&mut r, 40)?, ligne_attendue(40, y));
        }
        assert_eq!(r.suivante().err(), Some(Erreur::Stop));
        assert_eq!(r.suivante().err(), Some(Erreur::Stop), "définitif");
        assert_eq!(s.appels(), 2);
        // jamais d'arrêt : deux remplissages (les données, puis la fin)
        let mut s = SourceEnPanne::new(&flux, Panne::Aucune);
        let mut r = Raster::ouvrir(&mut s)?;
        assert_eq!(r.suivante()?, Some(h));
        for _ in 0..5 {
            lire(&mut r, 40)?;
        }
        assert_eq!(r.suivante()?, None);
        assert_eq!(s.appels(), 2);
        // erreur d'entrée-sortie (un dossier) : dès l'ouverture, un seul appel
        let mut s = SourceEnPanne::new(&flux, Panne::Es);
        assert_eq!(Raster::ouvrir(&mut s).err(), Some(Erreur::Io));
        assert_eq!(s.appels(), 1);
        Ok(())
    }

    #[test]
    fn une_source_qui_ment_sur_ce_qu_elle_a_ecrit_est_une_erreur_d_es() {
        struct Menteuse;
        impl Source for Menteuse {
            fn remplir(&mut self, dest: &mut [u8]) -> Result<usize, ErreurSource> {
                Ok(dest.len().saturating_add(1))
            }
        }
        assert_eq!(Raster::ouvrir(Menteuse).err(), Some(Erreur::Io));
    }

    #[test]
    fn cups_bytes_per_line_0x7fffffff_est_refuse_sans_rien_allouer() -> R {
        for morceau in [0usize, 1, 3, 7, 391, 392, 396, 400, 5000] {
            for bpl in [0x7FFF_FFFFu32, 0xFFFF_FFFF, LIGNE_MAX.saturating_add(1)] {
                // 1re page, ordre natif ou inversé : refusée, et le flux reste refusé
                for inverse in [false, true] {
                    let mut h = entete(40, 5, 40);
                    h.octets_par_ligne = bpl;
                    let mut flux = signature(SYNC_V3, inverse);
                    flux.extend(en_tete_brut(&h, false, inverse)?);
                    flux.extend(std::iter::repeat_n(0u8, 400));
                    let mut r = Raster::ouvrir(SourceMemoire::par_morceaux(&flux, morceau))?;
                    assert_eq!(r.suivante().err(), Some(Erreur::Input));
                    assert_eq!(r.suivante().err(), Some(Erreur::Input));
                    assert_eq!(r.ligne.capacity(), 0, "rien n'a été alloué pour la ligne");
                }
            }
            // le plafond lui-même passe
            let h = entete(40, 2, LIGNE_MAX);
            let mut flux = signature(SYNC_V3, false);
            flux.extend(en_tete_brut(&h, false, false)?);
            let mut r = Raster::ouvrir(SourceMemoire::par_morceaux(&flux, morceau))?;
            assert_eq!(r.suivante()?.map(|e| e.octets_par_ligne), Some(LIGNE_MAX));
        }
        // 2e page seulement : la 1re se lit, la 2e est refusée
        let h1 = entete(40, 5, 40);
        let mut h2 = entete(20, 3, 20);
        h2.octets_par_ligne = 0xFFFF_FFFF;
        let mut flux = page_brute(&h1, 5, false, false, true)?;
        flux.extend(page_brute(&h2, 0, false, false, false)?);
        let mut r = ouvrir(&flux)?;
        assert_eq!(r.suivante()?, Some(h1));
        for _ in 0..5 {
            lire(&mut r, 40)?;
        }
        assert_eq!(r.suivante().err(), Some(Erreur::Input));
        Ok(())
    }

    #[test]
    fn hauteur_2_puissance_32_moins_1() -> R {
        let mut h = entete(40, 5, 40);
        h.hauteur = u32::MAX;
        for morceau in [0usize, 1, 7, 5000] {
            for rle in [false, true] {
                let flux = if rle {
                    // cinq groupes d'une seule ligne : cinq lignes existent, la sixième manque
                    let d: Vec<u8> = (0u8..5).flat_map(|y| [0u8, 39, y]).collect();
                    page_rle(&h, &d, true)?
                } else {
                    page_brute(&h, 5, false, false, true)?
                };
                // on lit ce qui existe, puis la 6e manque
                let mut r = Raster::ouvrir(SourceMemoire::par_morceaux(&flux, morceau))?;
                assert_eq!(r.suivante()?.map(|e| e.hauteur), Some(u32::MAX));
                for _ in 0..5 {
                    lire(&mut r, 40)?;
                }
                assert_eq!(lire(&mut r, 40), Err(Erreur::Trunc));
                assert_eq!(r.suivante().err(), Some(Erreur::Trunc));
                assert!(r.ligne.capacity() < 1024, "la hauteur n'alloue rien");
                // on ne lit rien : sauter 2^32 - 1 lignes va jusqu'au bout du flux
                let mut r = Raster::ouvrir(SourceMemoire::par_morceaux(&flux, morceau))?;
                assert_eq!(r.suivante()?.map(|e| e.hauteur), Some(u32::MAX));
                assert_eq!(r.suivante().err(), Some(Erreur::Trunc));
                assert_eq!(lire(&mut r, 40), Err(Erreur::Trunc));
            }
        }
        Ok(())
    }

    // ---- les tests de test_raster_ref.c (le reste est dans le différentiel) ----

    #[test]
    fn chaque_champ_a_sa_valeur_dans_les_trois_formats_et_les_deux_boutismes() -> R {
        let h = EnTete {
            largeur: 101,
            hauteur: 2,
            bits_couleur: 103,
            bits_pixel: 104,
            octets_par_ligne: 105,
            ordre_couleur: 0,
            espace_couleur: 107,
            compression: 108,
            res_x: 109,
            res_y: 110,
            page_l: 111,
            page_h: 112,
            copies: 113,
            position_media: 114,
            type_media: 115,
            assemblage: 116,
        };
        for inverse in [false, true] {
            for v1 in [false, true] {
                let flux = page_brute(&h, 2, v1, inverse, true)?;
                assert_eq!(
                    ouvrir(&flux)?.suivante()?,
                    Some(h),
                    "v1={v1} inverse={inverse}"
                );
            }
            // RLE : bits_pixel 8 pour que les pixels fassent un octet (104 bits en feraient 13, plus que la ligne ne peut
            // en porter en une course)
            let h8 = EnTete { bits_pixel: 8, ..h };
            let mut flux = signature(SYNC_V2, inverse);
            flux.extend(en_tete_brut(&h8, false, inverse)?);
            flux.extend([1u8, 104, 7]);
            let mut r = ouvrir(&flux)?;
            assert_eq!(r.suivante()?, Some(h8), "rle inverse={inverse}");
            assert_eq!(lire(&mut r, 105)?, vec![7u8; 105]);
        }
        Ok(())
    }

    #[test]
    fn le_rle_se_lit_en_travers_des_groupes_et_se_saute() -> R {
        // 12 lignes : 5 + 5 + 2 ; trois lues, puis la page suivante saute les neuf autres
        let h = entete(8, 12, 8);
        let d = [4u8, 7, 0x21, 4, 7, 0x22, 1, 7, 0x23];
        let h2 = entete(8, 2, 8);
        let mut flux = page_rle(&h, &d, true)?;
        flux.extend(page_rle(&h2, &[1, 7, 0x23], false)?);
        let mut r = ouvrir(&flux)?;
        assert_eq!(r.suivante()?, Some(h));
        for _ in 0..3 {
            assert_eq!(lire(&mut r, 8)?, vec![0x21u8; 8]);
        }
        assert_eq!(r.suivante()?, Some(h2));
        assert_eq!(lire(&mut r, 8)?, vec![0x23u8; 8]);
        assert_eq!(lire(&mut r, 8)?, vec![0x23u8; 8]);
        assert_eq!(r.suivante()?, None);
        Ok(())
    }

    #[test]
    fn le_rle_malforme_est_refuse() -> R {
        let h = entete(8, 4, 8);
        let f1: [u8; 19] = [
            0, 0xF0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17,
        ];
        // (octets du flux RLE, ce que rend la première ligne lue)
        let cas: [(&[u8], Erreur); 8] = [
            (&[9, 7, 0x55], Erreur::Input),       // 10 répétitions pour 4 lignes
            (&f1, Erreur::Input),                 // 17 pixels littéraux dans 8
            (&[0, 0x80], Erreur::Input),          // 129 pixels littéraux dans 8
            (&[0, 8, 0x55], Erreur::Input),       // course de 9 pixels dans 8
            (&[3], Erreur::Trunc),                // le groupe s'arrête avant le premier segment
            (&[3, 7], Erreur::Trunc),             // la course n'a pas son pixel
            (&[0, 0xF9, 1, 2, 3], Erreur::Trunc), // littéral coupé
            (&[], Erreur::Trunc),                 // plus aucun groupe
        ];
        for (i, (d, attendu)) in cas.iter().enumerate() {
            let flux = page_rle(&h, d, true)?;
            let mut r = ouvrir(&flux)?;
            r.suivante()?;
            assert_eq!(lire(&mut r, 8), Err(*attendu), "cas {i}");
            assert_eq!(lire(&mut r, 8), Err(*attendu), "cas {i} : définitif");
        }
        // sauter une page malformée donne la même erreur
        let flux = page_rle(&h, &[0, 0x0F, 0x55], true)?;
        let mut r = ouvrir(&flux)?;
        r.suivante()?;
        assert_eq!(r.suivante().err(), Some(Erreur::Input));
        Ok(())
    }

    #[test]
    fn les_bits_par_pixel_se_calculent_en_32_bits_sans_paniquer() -> R {
        // (bits par pixel, octets par pixel retenus) pour une ligne de 12 octets : (bits + 7) / 8 en 32 bits, 0 ou plus large que la
        // ligne ramené à 1. 0xFFFFFFF9 + 7 déborde ; un `+` ordinaire paniquerait en débogage.
        for (bits, attendu) in [
            (8u32, 1usize),
            (16, 2),
            (24, 3),
            (32, 4),
            (0, 1),
            (1, 1),
            (7, 1),
            (9, 2),
            (64, 8),
            (96, 12),
            (104, 1),
            (0xFFFF_FFF8, 1),
            (0xFFFF_FFF9, 1),
            (0xFFFF_FFFF, 1),
        ] {
            let mut h = entete(12, 1, 12);
            h.bits_pixel = bits;
            let flux = page_rle(&h, &[0, 0xF4, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12], true)?;
            let mut r = ouvrir(&flux)?;
            r.suivante()?;
            assert_eq!(r.octets_par_pixel, attendu, "bits_pixel {bits:#x}");
        }
        Ok(())
    }

    #[test]
    fn le_rle_a_pixels_de_trois_octets() -> R {
        // bpl 12, bpp 3 : un littéral de 2 pixels (6 octets), puis une course de 2 pixels (3 octets répétés)
        let mut h = entete(4, 1, 12);
        h.bits_pixel = 24;
        let flux = page_rle(&h, &[0, 0xFF, 1, 2, 3, 4, 5, 6, 1, 7, 8, 9], true)?;
        let mut r = ouvrir(&flux)?;
        r.suivante()?;
        assert_eq!(lire(&mut r, 12)?, vec![1, 2, 3, 4, 5, 6, 7, 8, 9, 7, 8, 9]);
        Ok(())
    }

    #[test]
    fn un_ordre_de_pixels_illisible_est_refuse_en_lignes_et_en_saut() -> R {
        for ordre in [1u32, 2, 3, 0x7FFF_FFFF] {
            let mut h = entete(8, 4, 8);
            h.ordre_couleur = ordre;
            let flux = page_brute(&h, 4, false, false, true)?;
            let mut r = ouvrir(&flux)?;
            r.suivante()?;
            assert_eq!(lire(&mut r, 8), Err(Erreur::Input));
            assert_eq!(r.suivante().err(), Some(Erreur::Input), "définitif");
            // sauter sans avoir lu
            let mut r = ouvrir(&flux)?;
            r.suivante()?;
            assert_eq!(r.suivante().err(), Some(Erreur::Input));
            assert_eq!(lire(&mut r, 8), Err(Erreur::Input));
        }
        Ok(())
    }

    #[test]
    fn des_octets_en_trop_apres_la_derniere_page() -> R {
        let h = entete(8, 2, 8);
        let page = page_brute(&h, 2, false, false, true)?;
        for trop in [0usize, 1, 100, 1795, 1796] {
            let mut flux = page.clone();
            flux.extend(std::iter::repeat_n(0u8, trop));
            let mut r = ouvrir(&flux)?;
            assert_eq!(r.suivante()?, Some(h));
            let fin = r.suivante();
            if trop == 0 {
                assert_eq!(fin, Ok(None));
            } else {
                // en-tête coupé, ou en-tête nul sans aucune ligne : dans les deux cas TRUNC
                assert_eq!(fin, Err(Erreur::Trunc), "{trop} octets en trop");
            }
        }
        Ok(())
    }

    #[test]
    fn reserver_refuse_proprement_ce_que_l_allocateur_ne_peut_pas_honorer() {
        // Plus que isize::MAX : `try_reserve_exact` rend un débordement de capacité sans rien allouer (un `vec![0; n]` avorterait).
        let mut v: Vec<u8> = Vec::new();
        assert_eq!(reserver(&mut v, usize::MAX), Err(Erreur::NoMem));
        assert_eq!(v.capacity(), 0);
        assert!(v.is_empty());
        let trop = usize::try_from(isize::MAX).map_or(usize::MAX, |m| m.saturating_add(1));
        assert_eq!(reserver(&mut v, trop), Err(Erreur::NoMem));
        assert_eq!(v.capacity(), 0);
        // un tampon déjà assez grand n'est pas touché
        let mut w = vec![9u8; 100];
        assert_eq!(reserver(&mut w, 50), Ok(()));
        assert_eq!(w.len(), 100);
        // et un tampon qui grandit garde son contenu et complète par des zéros
        assert_eq!(reserver(&mut w, 120), Ok(()));
        assert_eq!(w.len(), 120);
        assert_eq!(w.first(), Some(&9));
        assert_eq!(w.last(), Some(&0));
    }

    #[test]
    fn la_ligne_rle_ne_grandit_qu_avec_une_page_plus_large() -> R {
        let h1 = entete(8, 3, 8);
        let mut flux = page_rle(&h1, &[2, 7, 0x41], true)?;
        let h2 = entete(4, 2, 4);
        flux.extend(page_rle(&h2, &[1, 3, 0x42], false)?);
        let mut r = ouvrir(&flux)?;
        r.suivante()?;
        lire(&mut r, 8)?;
        let capacite = r.ligne.capacity();
        assert_eq!(r.ligne.len(), 8);
        r.suivante()?; // saute 2 lignes de la page 1 puis ouvre la page 2 (plus étroite)
        lire(&mut r, 4)?;
        assert_eq!(
            r.ligne.len(),
            8,
            "pas de réallocation pour une ligne plus courte"
        );
        assert_eq!(r.ligne.capacity(), capacite);
        Ok(())
    }
}
