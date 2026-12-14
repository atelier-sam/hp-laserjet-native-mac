//! Différentiel `raster` : `m12w_core::raster` contre le lecteur d'entrée du vrai C (`src/raster_in.c`), joué sur un FLUX et un
//! SCRIPT d'appels. L'aide est `tests/diff/diff_raster.c`, dont l'en-tête décrit le format ; en résumé :
//!
//! Entrée : champ flux, `u32` source (0 tampon d'un bloc, 1 tampon par morceaux de `param` octets, 2 fichier régulier lu par
//! descripteur dont la fonction `stop` rend non nul au `param`-ième remplissage, 3 descripteur de dossier), `u32` param, `u32`
//! nops, puis nops x (`u32` genre 0 NEXT / 1 ROW, `u32` argument). L'argument d'un ROW est la longueur demandée : `0xFFFFFFFF` =
//! `cupsBytesPerLine` de la dernière page annoncée (1 s'il n'y en a pas), `0xFFFFFFFE` = cette valeur + 1, `0xFFFFFFFD` = cette
//! valeur - 1 (1 s'il n'y en a pas), sinon elle-même.
//! Sortie : `u32` code de l'ouverture ; si 0, par appel : NEXT -> code, `have`, et si `have` les 16 champs de l'en-tête ; ROW ->
//! code, et si 0 un champ de `len` octets ; enfin le nombre d'appels de `stop` (le nombre de remplissages d'un fichier : il prouve
//! que le Rust fait exactement les mêmes lectures que le C).
//!
//! Le Rust joue le script sur une SOURCE (`Source`, ratification D8) : `SourceMemoire` pour les modes 0 et 1, `SourceEnPanne` pour
//! 2 et 3 (un fichier régulier lu par blocs de la taille du tampon, avec ou sans arrêt ; un descripteur qui échoue à lire).

use super::{CorpusReel, Module, enreg};
use m12w_core::erreurs::Erreur;
use m12w_core::raster::{Panne, Raster, Source, SourceEnPanne, SourceMemoire};
use std::path::Path;

pub const MODULE: Module = Module {
    nom: "raster",
    rust,
    decrire_entree,
    decrire_sortie,
    corpus_reel,
};

const OP_NEXT: u32 = 0;
const OP_ROW: u32 = 1;
const ROW_BPL: u32 = 0xFFFF_FFFF;
const ROW_BPL_PLUS: u32 = 0xFFFF_FFFE;
const ROW_BPL_MINUS: u32 = 0xFFFF_FFFD;
/// Plus longue ligne littérale d'un script (même plafond que `ROW_LIT_MAX` de l'aide C).
const ROW_LIT_MAX: u32 = 1 << 21;
/// Plus long script (même plafond que `NOPS_MAX` de l'aide C).
const NOPS_MAX: u32 = 1 << 20;

/// La longueur d'une ligne demandée par un ROW, comme l'aide C la résout.
fn longueur_demandee(arg: u32, cur_bpl: u32) -> Result<u32, String> {
    let len = match arg {
        ROW_BPL => {
            if cur_bpl == 0 {
                1
            } else {
                cur_bpl
            }
        }
        ROW_BPL_PLUS => cur_bpl.saturating_add(1),
        ROW_BPL_MINUS => {
            if cur_bpl == 0 {
                1
            } else {
                cur_bpl.saturating_sub(1)
            }
        }
        autre => autre,
    };
    if len > ROW_LIT_MAX && len != cur_bpl.saturating_add(1) {
        return Err("longueur de ligne démesurée dans un script".into());
    }
    Ok(len)
}

/// Joue le script sur la source : le code de l'ouverture, puis un résultat par appel.
fn jouer<S: Source>(source: S, ops: &[(u32, u32)], e: &mut enreg::Ecrivain) -> Result<(), String> {
    match Raster::ouvrir(source) {
        Err(code) => {
            e.u32(u32::from(code.code()));
        }
        Ok(mut r) => {
            e.u32(0);
            let mut cur_bpl = 0_u32;
            let mut ligne: Vec<u8> = Vec::new();
            for &(genre, arg) in ops {
                match genre {
                    OP_NEXT => match r.suivante() {
                        Ok(None) => {
                            e.u32(0).u32(0);
                        }
                        Ok(Some(h)) => {
                            e.u32(0).u32(1);
                            for c in super::jeu_d_or::champs(&h) {
                                e.u32(c);
                            }
                            cur_bpl = h.octets_par_ligne;
                        }
                        Err(code) => {
                            // Le C écrit `have` même sur une erreur : toujours 0.
                            e.u32(u32::from(code.code())).u32(0);
                        }
                    },
                    OP_ROW => {
                        let len = usize::try_from(longueur_demandee(arg, cur_bpl)?)
                            .map_err(|_| "longueur hors limites")?;
                        ligne.clear();
                        ligne.resize(len, 0xA5);
                        match r.ligne(&mut ligne) {
                            Ok(()) => {
                                e.u32(0).champ(&ligne)?;
                            }
                            Err(code) => {
                                e.u32(u32::from(code.code()));
                            }
                        }
                    }
                    _ => return Err("genre d'appel inconnu".into()),
                }
            }
        }
    }
    Ok(())
}

fn rust(entree: &[u8]) -> Result<Vec<u8>, String> {
    let mut l = enreg::Lecteur::nouveau(entree);
    let flux = l.champ()?;
    let (mode, param, nops) = (l.u32()?, l.u32()?, l.u32()?);
    if nops > NOPS_MAX {
        return Err("trop d'appels dans un script".into());
    }
    let mut ops = Vec::new();
    for _ in 0..nops {
        ops.push((l.u32()?, l.u32()?));
    }
    l.fin()?;
    let mut e = enreg::Ecrivain::default();
    let appels = match mode {
        0 => {
            jouer(SourceMemoire::new(flux), &ops, &mut e)?;
            0
        }
        1 => {
            let morceau = usize::try_from(param).map_err(|_| "morceau hors limites")?;
            jouer(SourceMemoire::par_morceaux(flux, morceau), &ops, &mut e)?;
            0
        }
        2 | 3 => {
            let panne = match (mode, param) {
                (3, _) => Panne::Es,
                (_, 0) => Panne::Aucune,
                (_, rang) => Panne::StopAuRemplissage(rang),
            };
            let mut source = SourceEnPanne::new(flux, panne);
            jouer(&mut source, &ops, &mut e)?;
            source.appels()
        }
        _ => return Err(format!("source de raster inconnue : {mode}")),
    };
    e.u32(appels);
    Ok(e.octets())
}

fn nom_source(mode: u32, param: u32) -> String {
    match mode {
        0 => "tampon d'un bloc".into(),
        1 => format!("tampon par morceaux de {param} octets"),
        2 if param == 0 => "descripteur de fichier, sans arrêt".into(),
        2 => format!("descripteur de fichier, arrêt au remplissage {param}"),
        3 => "descripteur de dossier".into(),
        _ => format!("source inconnue {mode}"),
    }
}

fn nom_appel(genre: u32, arg: u32) -> String {
    match (genre, arg) {
        (OP_NEXT, _) => "NEXT".into(),
        (OP_ROW, ROW_BPL) => "ROW(bpl)".into(),
        (OP_ROW, ROW_BPL_PLUS) => "ROW(bpl+1)".into(),
        (OP_ROW, ROW_BPL_MINUS) => "ROW(bpl-1)".into(),
        (OP_ROW, n) => format!("ROW({n})"),
        (g, a) => format!("?{g}({a})"),
    }
}

fn decrire_entree(entree: &[u8]) -> String {
    let mut l = enreg::Lecteur::nouveau(entree);
    let Ok(flux) = l.champ() else {
        return "(illisible)".into();
    };
    let (Ok(mode), Ok(param), Ok(nops)) = (l.u32(), l.u32(), l.u32()) else {
        return "(illisible)".into();
    };
    let mut t = format!(
        "flux de {} octets, source : {}, {nops} appel(s) :",
        flux.len(),
        nom_source(mode, param)
    );
    const MAX: u32 = 24;
    for _ in 0..nops.min(MAX) {
        match (l.u32(), l.u32()) {
            (Ok(g), Ok(a)) => {
                t.push(' ');
                t.push_str(&nom_appel(g, a));
            }
            _ => {
                t.push_str(" (illisible)");
                return t;
            }
        }
    }
    if nops > MAX {
        t.push_str(" …");
    }
    t
}

fn decrire_sortie(sortie: &[u8]) -> String {
    // La structure d'une sortie dépend du script (NEXT et ROW n'ont pas la même forme) : seule l'entrée la décode. Ici ce qui se
    // lit sans elle : le code de l'ouverture, le dernier entier (nombre d'appels de `stop`), la taille.
    let mut l = enreg::Lecteur::nouveau(sortie);
    let Ok(ouverture) = l.u32() else {
        return "(illisible)".into();
    };
    let code = Erreur::depuis_code(ouverture).map_or_else(
        || format!("code {ouverture}"),
        |e| format!("{} ({ouverture})", e.nom_c()),
    );
    let appels = sortie
        .len()
        .checked_sub(4)
        .and_then(|d| sortie.get(d..))
        .and_then(|q| <[u8; 4]>::try_from(q).ok())
        .map_or_else(|| "?".to_string(), |a| u32::from_le_bytes(a).to_string());
    format!(
        "{} octets, ouverture {code}, appels de stop {appels}, début [{}]",
        sortie.len(),
        super::hexa(sortie.get(..32).unwrap_or(sortie))
    )
}

/// Octets lus dans chaque flux du jeu d'or : l'en-tête, puis une vingtaine de lignes de 4 758 octets, sur deux remplissages de
/// fichier (le tampon du lecteur fait 64 Kio).
const TETE_RASTER: usize = 96 * 1024;
/// Lignes lues d'une page du jeu d'or avant de passer à la suivante.
const LIGNES_LUES: usize = 16;

fn enregistrement(
    flux: &[u8],
    mode: u32,
    param: u32,
    ops: &[(u32, u32)],
) -> Result<Vec<u8>, String> {
    let mut e = enreg::Ecrivain::default();
    e.champ(flux)?.u32(mode).u32(param);
    e.u32(u32::try_from(ops.len()).map_err(|_| "trop d'appels")?);
    for &(g, a) in ops {
        e.u32(g).u32(a);
    }
    Ok(e.octets())
}

/// Le corpus réel : la tête de chacun des flux du jeu d'or (les entrées que cupsd a données au filtre HP), lue de deux façons : un
/// seul bloc mémoire, puis un descripteur de fichier (donc par blocs de 64 Kio, fin de flux comprise). Le script : la page, seize
/// lignes, la page suivante (qui saute le reste de la page jusqu'à la fin de la tête : l'échec « flux tronqué » est attendu), puis
/// une ligne trop longue d'un octet sans page courante valable.
fn corpus_reel(racine: &Path) -> Result<CorpusReel, String> {
    let mut script = vec![(OP_NEXT, 0)];
    script.extend(std::iter::repeat_n((OP_ROW, ROW_BPL), LIGNES_LUES));
    script.extend([(OP_NEXT, 0), (OP_ROW, ROW_BPL_PLUS), (OP_NEXT, 0)]);
    let mut sortie = Vec::new();
    for (nom, flux) in super::jeu_d_or::flux_tronques(racine, TETE_RASTER)? {
        sortie.push((
            format!("jeu d'or {nom}, un bloc"),
            enregistrement(&flux, 0, 0, &script)?,
        ));
        sortie.push((
            format!("jeu d'or {nom}, descripteur"),
            enregistrement(&flux, 2, 0, &script)?,
        ));
    }
    Ok(sortie)
}
