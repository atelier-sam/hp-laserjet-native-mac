//! Géométrie d'une page et traduction de son en-tête : le miroir de `src/page.c`.
//!
//! C'est la SEULE place où `VIDEO_X/Y`, `RASTER_X/Y` et `XD/YD` se calculent (docs/FORMAT-ZJS-M12W.md §4) ; le tramage et
//! l'encodeur JBIG, quand ils seront portés, consommeront ces structures sans rien recalculer.
//!
//! Frontière hostile : tout ce qui arrive ici vient d'un en-tête de page que le lecteur ([`crate::raster`]) a recopié tel quel,
//! donc d'un flux quelconque. Les plafonds sont testés AVANT tout calcul (aucune multiplication ne peut déborder), le
//! `cupsBytesPerLine` de l'en-tête est comparé à la largeur avant d'être utilisé pour quoi que ce soit, et aucune taille de
//! l'en-tête ne décide d'une allocation : une [`Page`] ne contient que des entiers.
//!
//! LA TUILE (ratification D9). Le C garde dans `m12w_page` un POINTEUR vers la table de tramage du mode (`m12w_seuils`). La
//! page Rust porte à la place l'IDENTIFIANT du mode, [`ModeTramage`] (401 ou 1) : c'est `halftone` (P3.3) qui résoudra l'id en
//! table, au même endroit où il possédera ces tables. Ainsi chaque table n'a qu'UNE source à tout instant (R7) : la recopier
//! ici pour la poser dans la page aurait fait deux copies des tables (432 octets chacune, 12 x 12 x 3, GÉNÉRÉES par
//! `tools/gen-tables.py`) à tenir égales à la main jusqu'à P3.3. Le
//! différentiel compare ce que le C a de comparable, le mode dont le pointeur est la table (`m12w_halftone_table(401)` ou `(1)`).
//!
//! Différences voulues avec le C, toutes de type : un pointeur nul n'existe pas ici, donc les `M12W_E_ARG` du C pour `h`, `p`
//! ou `g` nuls n'ont pas d'équivalent ; la raison du refus (`*why`) devient le champ [`Refus::pourquoi`], une chaîne `'static`
//! sans allocation, et le `why` facultatif du C n'a plus de raison d'être.

use crate::erreurs::Erreur;
use crate::raster::EnTete;

/// Largeur minimale en pixels (`M12W_MIN_WIDTH`).
///
/// POURQUOI un plancher de largeur : à 1 px de large, sur un pixel BLANC, le filtre HP écrit des points noirs parasites dans la
/// colonne de gauche des lignes 1 à 11 de la bande (jeu d'or : sondes/dim-1x1) ; des essais non gelés à 1, 2, 3 et 12 px en
/// montrent aussi. À 13 px (sondes/dim-13x7) et au-delà, le flux est celui du modèle, à l'octet. Ce n'est pas une règle de
/// tramage à imiter mais un défaut de HP sur des pages d'un demi-millimètre : on refuse (docs/FORMAT-ZJS-M12W.md : entrée non mesurée =
/// refus) au lieu de reproduire des parasites.
pub const LARGEUR_MIN: u32 = 13;
/// Largeur maximale en pixels (`M12W_MAX_WIDTH`).
pub const LARGEUR_MAX: u32 = 20_000;
/// Hauteur maximale en pixels (`M12W_MAX_HEIGHT`).
pub const HAUTEUR_MAX: u32 = 30_000;
/// Octets du bitmap 1 bit d'une page : 256 Mio (`M12W_MAX_BITMAP`, `(size_t)256u << 20`).
pub const BITMAP_MAX: usize = 268_435_456;
/// Lignes par bande JBIG (`M12W_JBIG_BAND`) : `XD` est un multiple de 128.
pub const BANDE_JBIG: u32 = 128;
/// `VIDEO_Y` est arrondi au multiple de 12, la hauteur de la tuile (`M12W_PAD_Y`).
pub const PAD_Y: u32 = 12;

/// Plus petit multiple de `m` supérieur ou égal à `v`. `None` si le calcul déborde (jamais après les plafonds ci-dessous).
fn arrondi_sup(v: u32, m: u32) -> Option<u32> {
    v.checked_add(m.checked_sub(1)?)?
        .checked_div(m)?
        .checked_mul(m)
}

/// Les dimensions dérivées d'une page (`m12w_geom`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Geometrie {
    /// `cupsWidth` : pixels gris d'entrée.
    pub largeur: u32,
    /// `cupsHeight`.
    pub hauteur: u32,
    /// `VIDEO_X`.
    pub video_x: u32,
    /// `VIDEO_Y`.
    pub video_y: u32,
    /// `RASTER_X` (= 2 x `VIDEO_X` : 2 bits par pixel).
    pub raster_x: u32,
    /// `RASTER_Y`.
    pub raster_y: u32,
    /// Largeur du bitmap JBIG en bits.
    pub xd: u32,
    /// Hauteur du bitmap JBIG en lignes.
    pub yd: u32,
    /// Octets d'une ligne du bitmap : `xd / 8`.
    pub octets_ligne_bitmap: u32,
    /// Octets du bitmap : `octets_ligne_bitmap x yd`.
    pub octets_bitmap: usize,
}

impl Geometrie {
    /// Calcule la géométrie de la page de `largeur` x `hauteur` pixels.
    ///
    /// # Errors
    /// [`Erreur::Range`] si la largeur est inférieure à [`LARGEUR_MIN`], si la hauteur est nulle, si une dimension dépasse
    /// son plafond, ou si le bitmap dépasse [`BITMAP_MAX`] (ce dernier cas est inatteignable avec les plafonds actuels : au
    /// pire 5 008 x 30 000 octets, soit 150 Mo ; la garde reste pour le jour où un plafond monte).
    pub fn calculer(largeur: u32, hauteur: u32) -> Result<Self, Erreur> {
        // Les plafonds sont testés AVANT tout calcul : aucune multiplication ne peut déborder.
        if largeur < LARGEUR_MIN || hauteur == 0 || largeur > LARGEUR_MAX || hauteur > HAUTEUR_MAX {
            return Err(Erreur::Range);
        }
        let raster_x = largeur.checked_mul(2).ok_or(Erreur::Range)?;
        let video_y = arrondi_sup(hauteur, PAD_Y).ok_or(Erreur::Range)?;
        let xd = arrondi_sup(raster_x, BANDE_JBIG).ok_or(Erreur::Range)?;
        let octets_ligne_bitmap = xd / 8;
        let octets_bitmap = usize::try_from(octets_ligne_bitmap)
            .ok()
            .zip(usize::try_from(video_y).ok())
            .and_then(|(l, y)| l.checked_mul(y))
            .ok_or(Erreur::Range)?;
        if octets_bitmap > BITMAP_MAX {
            return Err(Erreur::Range);
        }
        Ok(Self {
            largeur,
            hauteur,
            video_x: largeur,
            video_y,
            raster_x,
            raster_y: video_y,
            xd,
            yd: video_y,
            octets_ligne_bitmap,
            octets_bitmap,
        })
    }
}

/// Table DMPAPER, mesurée (docs/FORMAT-ZJS-M12W.md §5) : largeur, hauteur en points entiers, code. Les lignes « tourné » sont
/// les mêmes formats pivotés, quand HP leur donne un code. `cargo xtask verifier` recoupe cette table avec `PAPIERS[]` de
/// `src/page.c`, ligne par ligne.
pub const PAPIERS: [(u32, u32, u32); 23] = [
    (612, 792, 1),
    (792, 612, 75), // Letter
    (612, 1008, 5), // Legal
    (595, 842, 9),
    (842, 595, 77), // A4
    (522, 756, 7),  // Executive
    (612, 936, 41), // 8.5x13
    (420, 595, 11),
    (595, 420, 78), // A5
    (297, 420, 70),
    (420, 297, 83), // A6
    (516, 729, 13),
    (729, 516, 80), // B5 (JIS)
    (284, 419, 43),
    (419, 284, 81), // carte postale
    (567, 420, 69),
    (420, 567, 82), // carte postale double
    (297, 684, 20), // enveloppe #10
    (279, 540, 37), // Monarch
    (499, 709, 34), // enveloppe B5
    (459, 649, 28), // enveloppe C5
    (312, 624, 27),
    (624, 312, 113), // enveloppe DL
];

/// Code DMPAPER du format (docs/FORMAT-ZJS-M12W.md §5) : ÉGALITÉ EXACTE entre le `PageSize` entier de l'en-tête (points) et la
/// table, formats tournés compris ; 0 pour tout autre format (HP écrit 0 et l'imprimante décide).
#[must_use]
pub fn dmpaper(page_l: u32, page_h: u32) -> u32 {
    PAPIERS
        .iter()
        .find(|&&(l, h, _)| l == page_l && h == page_h)
        .map_or(0, |&(_, _, code)| code)
}

/// Le mode de résolution d'une page : la valeur de `cupsCompression`, champ propre à HP et non une compression.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModeTramage {
    /// `cupsCompression` = 401 : 600 x 400.
    Mode401,
    /// `cupsCompression` = 1 : 600 x 600.
    Mode1,
}

impl ModeTramage {
    /// L'identifiant du mode, la valeur de `cupsCompression` (401 ou 1).
    #[must_use]
    pub const fn id(self) -> u32 {
        match self {
            Self::Mode401 => 401,
            Self::Mode1 => 1,
        }
    }

    /// Le mode d'un `cupsCompression`, `None` pour toute autre valeur (`m12w_halftone_table` rend alors `NULL`).
    #[must_use]
    pub const fn depuis_id(id: u32) -> Option<Self> {
        match id {
            401 => Some(Self::Mode401),
            1 => Some(Self::Mode1),
            _ => None,
        }
    }
}

/// Tout ce que `START_PAGE` et le tramage tirent de l'en-tête d'une page (`m12w_page`), sans la table de tramage (voir D9).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Page {
    /// Les dimensions.
    pub geometrie: Geometrie,
    /// Le mode de tramage : la table que `halftone` résoudra.
    pub mode: ModeTramage,
    /// `DMPAPER`.
    pub dmpaper: u32,
    /// `DMCOPIES` = `NumCopies` de l'en-tête (l'argument `copies` d'argv est ignoré, comme chez HP).
    pub copies: u32,
    /// `DMDEFAULTSOURCE` = `MediaPosition`, 0 devenant 7.
    pub source: u32,
    /// `DMMEDIATYPE` = `cupsMediaType`.
    pub type_media: u32,
    /// `DMCOLLATE` (utilisé par `START_DOC`, pour la 1re page).
    pub assemblage: u32,
    /// `RESOLUTION_X` = `HWResolution[0]`.
    pub res_x: u32,
    /// `RESOLUTION_Y` : 400 en mode 401, `HWResolution[1]` en mode 1.
    pub res_y: u32,
}

/// Un en-tête refusé : le code d'erreur et la raison, pour le `ERROR:` de cupsd.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Refus {
    /// [`Erreur::Input`] (hors du périmètre mesuré) ou [`Erreur::Range`] (dimensions).
    pub erreur: Erreur,
    /// La raison, une chaîne statique.
    pub pourquoi: &'static str,
}

/// Les raisons de refus, mot pour mot celles de `src/page.c` (le différentiel les compare).
const POURQUOI_PAS_GRIS: &str = "le raster n'est pas du gris 8 bits (seul cas mesuré chez HP)";
const POURQUOI_LIGNE: &str = "cupsBytesPerLine différent de cupsWidth";
const POURQUOI_MODE: &str =
    "cupsCompression hors de {401, 1} : mode de résolution non offert par le PPD";
const POURQUOI_DIMENSIONS: &str = "dimensions de la page hors des limites";

impl Page {
    /// Valide l'en-tête et le traduit. Le périmètre accepté est celui qu'on a mesuré (§1) : gris 8 bits chunky, une ligne de
    /// `cupsWidth` octets, `cupsCompression` 401 ou 1. Les contrôles se font dans cet ordre, le premier qui échoue donne le
    /// refus : espace et profondeur, ligne, mode, dimensions.
    ///
    /// # Errors
    /// [`Refus`] avec [`Erreur::Input`] pour tout ce qui sort du périmètre, [`Erreur::Range`] pour les dimensions.
    pub fn depuis_en_tete(h: &EnTete) -> Result<Self, Refus> {
        // CUPS_CSPACE_W = 0 (gris), CUPS_ORDER_CHUNKED = 0 : valeurs fixes de l'ABI du raster CUPS.
        if h.espace_couleur != 0 || h.bits_couleur != 8 || h.bits_pixel != 8 || h.ordre_couleur != 0
        {
            return Err(Refus {
                erreur: Erreur::Input,
                pourquoi: POURQUOI_PAS_GRIS,
            });
        }
        if h.octets_par_ligne != h.largeur {
            return Err(Refus {
                erreur: Erreur::Input,
                pourquoi: POURQUOI_LIGNE,
            });
        }
        let Some(mode) = ModeTramage::depuis_id(h.compression) else {
            return Err(Refus {
                erreur: Erreur::Input,
                pourquoi: POURQUOI_MODE,
            });
        };
        let geometrie = Geometrie::calculer(h.largeur, h.hauteur).map_err(|erreur| Refus {
            erreur,
            pourquoi: POURQUOI_DIMENSIONS,
        })?;
        Ok(Self {
            geometrie,
            mode,
            dmpaper: dmpaper(h.page_l, h.page_h),
            copies: h.copies,
            source: if h.position_media == 0 {
                7
            } else {
                h.position_media
            },
            type_media: h.type_media,
            assemblage: h.assemblage,
            res_x: h.res_x,
            // Mesuré (sondes hwres-*) : en mode 401 HP écrit 400 quelle que soit HWResolution ; en mode 1 il recopie
            // HWResolution[1] tel quel (0 compris). Le PPD envoie 600, d'où l'ancienne lecture « 600 en mode 1 ».
            res_y: match mode {
                ModeTramage::Mode401 => 400,
                ModeTramage::Mode1 => h.res_y,
            },
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    type R = Result<(), Erreur>;

    /// L'en-tête valide de `test_page.c` (`good_hdr`) : A4, gris 8 bits, 600 dpi, mode 401.
    fn bon() -> EnTete {
        EnTete {
            largeur: 4758,
            hauteur: 6817,
            bits_couleur: 8,
            bits_pixel: 8,
            octets_par_ligne: 4758,
            ordre_couleur: 0,
            espace_couleur: 0,
            compression: 401,
            res_x: 600,
            res_y: 600,
            page_l: 595,
            page_h: 842,
            copies: 1,
            position_media: 0,
            type_media: 0,
            assemblage: 0,
        }
    }

    fn refus(h: &EnTete) -> Result<Refus, Erreur> {
        match Page::depuis_en_tete(h) {
            Err(r) => Ok(r),
            Ok(_) => Err(Erreur::Arg),
        }
    }

    // ---- la géométrie (main de test_page.c) ----

    #[test]
    fn a4_a_600_dpi_tel_que_cgpdftoraster_le_rend() -> R {
        let g = Geometrie::calculer(4758, 6817)?;
        assert_eq!(
            (
                g.video_x,
                g.raster_x,
                g.video_y,
                g.raster_y,
                g.xd,
                g.yd,
                g.octets_ligne_bitmap,
                g.octets_bitmap
            ),
            (4758, 9516, 6828, 6828, 9600, 6828, 1200, 8_193_600)
        );
        Ok(())
    }

    #[test]
    fn les_bornes_et_les_multiples() -> R {
        // plus petit possible : 13 px de large, 1 ligne
        let g = Geometrie::calculer(LARGEUR_MIN, 1)?;
        assert_eq!(
            (g.raster_x, g.xd, g.yd, g.octets_ligne_bitmap),
            (26, 128, 12, 16)
        );
        // pile sur un multiple : pas d'arrondi supplémentaire
        let g = Geometrie::calculer(64, 12)?;
        assert_eq!((g.xd, g.yd), (128, 12));
        let g = Geometrie::calculer(65, 13)?;
        assert_eq!((g.xd, g.yd), (256, 24));
        // pire cas autorisé : sous le plafond de 256 Mio
        let g = Geometrie::calculer(LARGEUR_MAX, HAUTEUR_MAX)?;
        assert_eq!(g.xd, 40064);
        assert_eq!(g.octets_bitmap, 150_240_000);
        assert!(g.octets_bitmap <= BITMAP_MAX);
        Ok(())
    }

    #[test]
    fn les_refus_de_geometrie_dont_hauteur_2_puissance_32_moins_1() {
        for (l, h) in [
            (0, 10),
            (1, 1),
            (12, 10),
            (10, 0),
            (20_001, 10),
            (10, 30_001),
            (u32::MAX, u32::MAX),
            (40, u32::MAX),
            (0x7FFF_FFFF, 10),
        ] {
            assert_eq!(Geometrie::calculer(l, h), Err(Erreur::Range), "{l}x{h}");
        }
    }

    #[test]
    fn les_invariants_sur_de_nombreuses_tailles() -> R {
        for l in (LARGEUR_MIN..=1500).step_by(7) {
            for h in (1..=200).step_by(5) {
                let g = Geometrie::calculer(l, h)?;
                assert_eq!(g.xd % 128, 0);
                assert!(g.xd >= g.raster_x && g.xd.saturating_sub(g.raster_x) < 128);
                assert_eq!(g.yd % 12, 0);
                assert!(g.yd >= h && g.yd.saturating_sub(h) < 12);
                assert_eq!(g.octets_ligne_bitmap.checked_mul(8), Some(g.xd));
                assert_eq!(Some(g.raster_x), l.checked_mul(2));
            }
        }
        Ok(())
    }

    // ---- DMPAPER (dmpaper_cases) ----

    #[test]
    fn la_table_dmpaper_est_a_egalite_exacte() {
        for &(l, h, code) in &PAPIERS {
            assert_eq!(dmpaper(l, h), code, "{l}x{h}");
            // tolérance NULLE : un point de plus ou de moins dans un sens ou l'autre donne 0
            assert_eq!(dmpaper(l.saturating_add(1), h), 0);
            assert_eq!(dmpaper(l, h.saturating_add(1)), 0);
            assert_eq!(dmpaper(l.saturating_sub(1), h), 0);
            assert_eq!(dmpaper(l, h.saturating_sub(1)), 0);
        }
        // formats tournés sans code chez HP, et rien du tout
        for (l, h) in [
            (1008, 612),
            (756, 522),
            (684, 297),
            (0, 0),
            (u32::MAX, u32::MAX),
        ] {
            assert_eq!(dmpaper(l, h), 0, "{l}x{h}");
        }
    }

    #[test]
    fn la_table_n_a_ni_taille_ni_code_en_double() {
        for (i, a) in PAPIERS.iter().enumerate() {
            for b in PAPIERS.iter().skip(i.saturating_add(1)) {
                assert_ne!((a.0, a.1), (b.0, b.1));
                assert_ne!(a.2, b.2);
            }
        }
    }

    // ---- l'en-tête (hdr_cases) ----

    #[test]
    fn un_en_tete_valide_est_traduit() -> R {
        let p = Page::depuis_en_tete(&bon()).map_err(|r| r.erreur)?;
        assert_eq!(p.geometrie, Geometrie::calculer(4758, 6817)?);
        assert_eq!(p.mode, ModeTramage::Mode401);
        assert_eq!(p.mode.id(), 401);
        assert_eq!(p.dmpaper, 9);
        assert_eq!(
            (p.copies, p.source, p.type_media, p.assemblage),
            (1, 7, 0, 0)
        );
        assert_eq!((p.res_x, p.res_y), (600, 400));
        Ok(())
    }

    #[test]
    fn la_resolution_verticale_depend_du_mode() -> R {
        let mut h = bon();
        h.res_y = 1234;
        assert_eq!(Page::depuis_en_tete(&h).map_err(|r| r.erreur)?.res_y, 400);
        h.compression = 1;
        let p = Page::depuis_en_tete(&h).map_err(|r| r.erreur)?;
        assert_eq!(
            (p.mode, p.mode.id(), p.res_y),
            (ModeTramage::Mode1, 1, 1234)
        );
        h.res_y = 0;
        assert_eq!(Page::depuis_en_tete(&h).map_err(|r| r.erreur)?.res_y, 0);
        Ok(())
    }

    #[test]
    fn la_source_zero_devient_sept_et_le_reste_est_recopie() -> R {
        let mut h = bon();
        h.position_media = 3;
        h.copies = u32::MAX;
        h.type_media = 5;
        h.assemblage = 1;
        let p = Page::depuis_en_tete(&h).map_err(|r| r.erreur)?;
        assert_eq!(
            (p.source, p.copies, p.type_media, p.assemblage),
            (3, u32::MAX, 5, 1)
        );
        Ok(())
    }

    #[test]
    fn chaque_refus_a_sa_raison_et_son_code() -> R {
        let gris = POURQUOI_PAS_GRIS;
        let cas: Vec<(&str, EnTete, Erreur, &str)> = {
            let mut v = Vec::new();
            let mut ajoute = |nom: &'static str, f: &dyn Fn(&mut EnTete), e, w| {
                let mut h = bon();
                f(&mut h);
                v.push((nom, h, e, w));
            };
            ajoute("rgb", &|h| h.espace_couleur = 1, Erreur::Input, gris);
            ajoute("cmyk", &|h| h.espace_couleur = 3, Erreur::Input, gris);
            ajoute(
                "bits couleur 1",
                &|h| h.bits_couleur = 1,
                Erreur::Input,
                gris,
            );
            ajoute(
                "bits couleur 16",
                &|h| h.bits_couleur = 16,
                Erreur::Input,
                gris,
            );
            ajoute("bits pixel 16", &|h| h.bits_pixel = 16, Erreur::Input, gris);
            ajoute("bits pixel 24", &|h| h.bits_pixel = 24, Erreur::Input, gris);
            ajoute("bandes", &|h| h.ordre_couleur = 1, Erreur::Input, gris);
            ajoute(
                "ligne +1",
                &|h| h.octets_par_ligne = h.largeur.saturating_add(1),
                Erreur::Input,
                POURQUOI_LIGNE,
            );
            ajoute(
                "ligne 0",
                &|h| h.octets_par_ligne = 0,
                Erreur::Input,
                POURQUOI_LIGNE,
            );
            // cupsBytesPerLine 0x7FFFFFFF avec une autre largeur : refusé par la comparaison, avant toute géométrie
            ajoute(
                "ligne 0x7FFFFFFF",
                &|h| h.octets_par_ligne = 0x7FFF_FFFF,
                Erreur::Input,
                POURQUOI_LIGNE,
            );
            for c in [0u32, 2, 400, 402, 999, u32::MAX] {
                ajoute(
                    "mode",
                    &move |h| h.compression = c,
                    Erreur::Input,
                    POURQUOI_MODE,
                );
            }
            ajoute(
                "largeur 12",
                &|h| (h.largeur, h.octets_par_ligne) = (12, 12),
                Erreur::Range,
                POURQUOI_DIMENSIONS,
            );
            ajoute(
                "largeur 0",
                &|h| (h.largeur, h.octets_par_ligne) = (0, 0),
                Erreur::Range,
                POURQUOI_DIMENSIONS,
            );
            ajoute(
                "hauteur 0",
                &|h| h.hauteur = 0,
                Erreur::Range,
                POURQUOI_DIMENSIONS,
            );
            ajoute(
                "largeur 20001",
                &|h| (h.largeur, h.octets_par_ligne) = (20_001, 20_001),
                Erreur::Range,
                POURQUOI_DIMENSIONS,
            );
            ajoute(
                "hauteur 30001",
                &|h| h.hauteur = 30_001,
                Erreur::Range,
                POURQUOI_DIMENSIONS,
            );
            // les deux valeurs extrêmes de la mission : hauteur 2^32 - 1, largeur = cupsBytesPerLine = 0x7FFFFFFF
            ajoute(
                "hauteur 2^32-1",
                &|h| h.hauteur = u32::MAX,
                Erreur::Range,
                POURQUOI_DIMENSIONS,
            );
            ajoute(
                "ligne = largeur = 0x7FFFFFFF",
                &|h| (h.largeur, h.octets_par_ligne) = (0x7FFF_FFFF, 0x7FFF_FFFF),
                Erreur::Range,
                POURQUOI_DIMENSIONS,
            );
            ajoute(
                "tout à 2^32-1",
                &|h| (h.largeur, h.octets_par_ligne, h.hauteur) = (u32::MAX, u32::MAX, u32::MAX),
                Erreur::Range,
                POURQUOI_DIMENSIONS,
            );
            v
        };
        for (nom, h, e, w) in cas {
            let r = refus(&h)?;
            assert_eq!((r.erreur, r.pourquoi), (e, w), "{nom}");
            assert!(!r.pourquoi.is_empty());
        }
        Ok(())
    }

    #[test]
    fn l_ordre_des_refus_est_celui_du_c() -> R {
        // gris avant ligne avant mode avant dimensions : un en-tête qui échoue partout rend le premier
        let mut h = bon();
        h.espace_couleur = 1;
        h.octets_par_ligne = 0;
        h.compression = 999;
        h.hauteur = 0;
        assert_eq!(refus(&h)?.pourquoi, POURQUOI_PAS_GRIS);
        h.espace_couleur = 0;
        assert_eq!(refus(&h)?.pourquoi, POURQUOI_LIGNE);
        h.octets_par_ligne = h.largeur;
        assert_eq!(refus(&h)?.pourquoi, POURQUOI_MODE);
        h.compression = 401;
        assert_eq!(refus(&h)?.pourquoi, POURQUOI_DIMENSIONS);
        Ok(())
    }

    #[test]
    fn les_identifiants_de_mode_font_l_aller_retour() {
        for m in [ModeTramage::Mode401, ModeTramage::Mode1] {
            assert_eq!(ModeTramage::depuis_id(m.id()), Some(m));
        }
        for id in [0, 2, 400, 402, u32::MAX] {
            assert_eq!(ModeTramage::depuis_id(id), None);
        }
    }
}
