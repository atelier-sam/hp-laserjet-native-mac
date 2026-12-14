//! Différentiel `jbig` : `m12w_core::jbig` (et, derrière lui, le seul `unsafe` du dépôt, dans `m12w-sys`) contre `m12w_jbig_encode`
//! du vrai C (`src/jbigw.c`, qui appelle le JBIG-KIT de `third_party/jbig`). L'aide est `tests/diff/diff_jbig.c`, dont l'en-tête
//! décrit le format ; en résumé :
//!
//! Entrée : `u32` xd (largeur en bits), `u32` yd (hauteur en lignes), champ bitmap. Quand l'appel est valide (xd > 0, yd > 0, xd
//! multiple de 128), le champ fait EXACTEMENT `(xd / 8) x yd` octets : l'aide refuse l'entrée sinon, parce que le C lirait au-delà
//! de ce qu'on lui donne (un comportement indéfini que le banc ne rejoue jamais). Pour un appel invalide le champ est quelconque :
//! le C rend `M12W_E_ARG` sans le lire, le Rust aussi.
//! Sortie : `u32` code ; si 0, champ BIH (20 octets) puis champ BID (le reste du flux, concaténé).
//!
//! Le Rust et le C sont deux appels au MÊME JBIG-KIT (le Rust le lie par `m12w-sys`, compilé par `build.rs` de la même source
//! `third_party/jbig/`) : le différentiel prouve donc la LIAISON (réglages HP, rappel de sortie, assemblage BIH + BID, plafond,
//! refus), pas JBIG1 lui-même.
//!
//! Le corpus réel : des bitmaps tramés de VRAIES pages du jeu d'or (lignes lues et tramées par le Rust, que les différentiels
//! `raster` et `tramage` valident contre le C), à partir de la première ligne qui porte du contenu.

use super::{CorpusReel, Module, enreg};
use m12w_core::erreurs::Erreur;
use m12w_core::jbig;
use m12w_core::page::Page;
use m12w_core::raster::{Raster, SourceMemoire};
use m12w_core::tramage;
use std::path::Path;

pub const MODULE: Module = Module {
    nom: "jbig",
    rust,
    decrire_entree,
    decrire_sortie,
    corpus_reel,
};

/// Plafond de l'aide (`BITMAP_MAX`) : au-delà, l'entrée est mal formée.
const BITMAP_MAX: u64 = 48 << 20;
/// Octets de tête lus par flux du jeu d'or.
const TETE_JEU_D_OR: usize = 4 << 20;
/// Lignes retenues par bitmap réel (à partir de la première ligne qui porte du contenu).
const LIGNES_RETENUES: usize = 256;

fn rust(entree: &[u8]) -> Result<Vec<u8>, String> {
    let mut l = enreg::Lecteur::nouveau(entree);
    let (xd, yd) = (l.u32()?, l.u32()?);
    let bitmap = l.champ()?;
    l.fin()?;
    let valide = xd != 0 && yd != 0 && xd % 128 == 0;
    if valide {
        let besoin = u64::from(xd / 8).saturating_mul(u64::from(yd));
        if besoin > BITMAP_MAX || usize::try_from(besoin).ok() != Some(bitmap.len()) {
            return Err("bitmap : longueur différente de (xd / 8) x yd".into());
        }
    }
    let mut e = enreg::Ecrivain::default();
    match jbig::encoder(bitmap, xd, yd) {
        Ok(flux) => {
            e.u32(0).champ(&flux.bih())?.champ(flux.bid())?;
        }
        Err(code) => {
            e.u32(u32::from(code.code()));
        }
    }
    Ok(e.octets())
}

fn decrire_entree(entree: &[u8]) -> String {
    let mut l = enreg::Lecteur::nouveau(entree);
    match (l.u32(), l.u32(), l.champ()) {
        (Ok(xd), Ok(yd), Ok(b)) => format!(
            "xd {xd} yd {yd} (xd mod 128 = {}), bitmap de {} octet(s) {}",
            xd % 128,
            b.len(),
            super::hexa(b)
        ),
        _ => "(illisible)".into(),
    }
}

fn decrire_sortie(sortie: &[u8]) -> String {
    let mut l = enreg::Lecteur::nouveau(sortie);
    let Ok(code) = l.u32() else {
        return format!("(sortie mal formée) {}", super::hexa(sortie));
    };
    if code != 0 {
        return Erreur::depuis_code(code).map_or_else(
            || format!("code {code}"),
            |e| format!("{} ({code})", e.nom_c()),
        );
    }
    match (l.champ(), l.champ()) {
        (Ok(bih), Ok(bid)) => format!(
            "OK, BIH [{}], BID de {} octet(s) {}",
            super::hexa(bih),
            bid.len(),
            super::hexa(bid)
        ),
        _ => format!("OK (corps mal formé) {}", super::hexa(sortie)),
    }
}

/// Un bitmap réel : `(étiquette, xd, yd, bitmap)`.
pub struct BitmapReel {
    pub etiquette: String,
    pub xd: u32,
    pub yd: u32,
    pub octets: Vec<u8>,
}

/// Les bitmaps tramés de la tête de chaque flux du jeu d'or : au plus `LIGNES_RETENUES` lignes, à partir de la première qui porte du
/// contenu (sinon les premières lignes, du papier blanc). Une page que `page` refuse n'a pas de bitmap.
pub fn bitmaps_reels(racine: &Path) -> Result<Vec<BitmapReel>, String> {
    let mut sortie = Vec::new();
    for (etiquette, octets) in super::jeu_d_or::flux_tronques(racine, TETE_JEU_D_OR)? {
        let mut r = Raster::ouvrir(SourceMemoire::new(&octets))
            .map_err(|e| format!("{etiquette} : ouverture refusée ({e:?})"))?;
        let Some(h) = r
            .suivante()
            .map_err(|e| format!("{etiquette} : en-tête refusé ({e:?})"))?
        else {
            return Err(format!("{etiquette} : aucune page dans le flux"));
        };
        let Ok(page) = Page::depuis_en_tete(&h) else {
            continue;
        };
        let largeur = usize::try_from(h.octets_par_ligne).map_err(|_| "largeur hors limites")?;
        let octets_ligne = usize::try_from(page.geometrie.octets_ligne_bitmap)
            .map_err(|_| "ligne de bitmap hors limites")?;
        let tuile = tramage::table(page.mode);
        let mut gris = vec![0_u8; largeur];
        // Les lignes lues avant la coupure de la tête, tramées à leur vrai rang `y`.
        let mut lignes: Vec<(u32, Vec<u8>, bool)> = Vec::new();
        for y in 0..h.hauteur {
            if r.ligne(&mut gris).is_err() {
                break;
            }
            let mut ligne = vec![0_u8; octets_ligne];
            tramage::ligne(tuile, y, &gris, &mut ligne)
                .map_err(|e| format!("{etiquette} : ligne {y} refusée ({e:?})"))?;
            let contenu = gris.iter().any(|&g| g != u8::MAX);
            lignes.push((y, ligne, contenu));
        }
        let debut = lignes.iter().position(|l| l.2).unwrap_or(0);
        let retenues: Vec<&(u32, Vec<u8>, bool)> =
            lignes.iter().skip(debut).take(LIGNES_RETENUES).collect();
        if retenues.is_empty() {
            continue;
        }
        let mut bitmap = Vec::new();
        for l in &retenues {
            bitmap.extend_from_slice(&l.1);
        }
        sortie.push(BitmapReel {
            etiquette,
            xd: page.geometrie.xd,
            yd: u32::try_from(retenues.len()).map_err(|_| "trop de lignes")?,
            octets: bitmap,
        });
    }
    Ok(sortie)
}

fn corpus_reel(racine: &Path) -> Result<CorpusReel, String> {
    let mut sortie = Vec::new();
    for b in bitmaps_reels(racine)? {
        let mut e = enreg::Ecrivain::default();
        e.u32(b.xd).u32(b.yd).champ(&b.octets)?;
        sortie.push((
            format!("jeu d'or {} ({} lignes tramées)", b.etiquette, b.yd),
            e.octets(),
        ));
    }
    Ok(sortie)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entree(xd: u32, yd: u32, bitmap: &[u8]) -> Result<Vec<u8>, String> {
        let mut e = enreg::Ecrivain::default();
        e.u32(xd).u32(yd).champ(bitmap)?;
        Ok(e.octets())
    }

    fn code_de(sortie: &[u8]) -> Result<u32, String> {
        enreg::Lecteur::nouveau(sortie).u32()
    }

    #[test]
    fn un_bitmap_blanc_donne_le_bih_mesure_et_un_bid() -> Result<(), String> {
        let s = rust(&entree(128, 12, &[0; 16 * 12])?)?;
        let mut l = enreg::Lecteur::nouveau(&s);
        assert_eq!(l.u32()?, 0);
        let bih = l.champ()?;
        assert_eq!(bih.len(), 20);
        // DL=0, D=0, P=1 (un plan) puis XD = 128 et YD = 12 en gros-boutiste (docs/FORMAT-ZJS-M12W.md §4)
        assert_eq!(bih.get(..3), Some(&[0, 0, 1][..]));
        assert_eq!(bih.get(4..8), Some(&128_u32.to_be_bytes()[..]));
        assert_eq!(bih.get(8..12), Some(&12_u32.to_be_bytes()[..]));
        assert!(!l.champ()?.is_empty());
        l.fin()
    }

    #[test]
    fn les_appels_invalides_rendent_arg_sans_lire_le_bitmap() -> Result<(), String> {
        let arg = u32::from(Erreur::Arg.code());
        for (xd, yd) in [(0, 12), (128, 0), (127, 12), (129, 12), (255, 3)] {
            assert_eq!(
                code_de(&rust(&entree(xd, yd, &[1, 2, 3])?)?)?,
                arg,
                "{xd} x {yd}"
            );
        }
        Ok(())
    }

    #[test]
    fn un_bitmap_de_la_mauvaise_taille_est_une_faute_de_flux_pas_un_cas() {
        assert!(entree(128, 12, &[0; 191]).and_then(|e| rust(&e)).is_err());
        assert!(entree(128, 12, &[0; 193]).and_then(|e| rust(&e)).is_err());
    }
}
