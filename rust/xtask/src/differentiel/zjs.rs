//! Différentiel `zjs` : `m12w_core::zjs` (et le tampon plafonné qu'il remplit) contre `zjs_put_*` / `m12w_buf_*` du vrai C
//! (`src/zjs.c`, `src/buf.c`). L'aide est `tests/diff/diff_zjs.c`, dont l'en-tête décrit le format ; en résumé :
//!
//! Entrée : `u32` op, `u32` max (le PLAFOND du tampon), `u32` prefix (octets 0x5A écrits d'abord), puis selon l'op : 0 SIGNATURE ;
//! 1 CHUNK (type, nitems, nitems x (type d'item, valeur)) ; 2 PAYLOAD (type, champ) ; 3 BID (champ) ; 4 BUF (nops, puis nops x
//! (genre, champ ou entier)).
//! Sortie : `u32` code, `u32` rang de l'opération qui a échoué (BUF), champ : les octets du tampon APRÈS l'appel, c'est-à-dire ce
//! qui a été écrit avant un refus. Le plafond est une entrée parce que « refuser au même octet » est la promesse du tampon.
//!
//! Le corpus réel : les chunks que le filtre de HP a VRAIMENT écrits (`captures/hp-*/*.zjs`), rejoués un par un sous trois plafonds
//! (aucun, exactement leur taille, un octet de moins).

use super::{CorpusReel, Module, enreg, hp_zjs};
use m12w_core::erreurs::Erreur;
use m12w_core::tampon::Tampon;
use m12w_core::zjs::{self, Item};
use std::collections::BTreeSet;
use std::path::Path;

pub const MODULE: Module = Module {
    nom: "zjs",
    rust,
    decrire_entree,
    decrire_sortie,
    corpus_reel,
};

const OP_SIG: u32 = 0;
const OP_CHUNK: u32 = 1;
const OP_PAYLOAD: u32 = 2;
const OP_BID: u32 = 3;
const OP_BUF: u32 = 4;
const K_APPEND: u32 = 0;
const K_U16: u32 = 1;
const K_U32: u32 = 2;
/// Plafonds de l'aide (`PREFIX_MAX`, `NITEMS_MAX`, `NOPS_MAX`) : au-delà, l'entrée est mal formée, pas un cas.
const PREFIX_MAX: u32 = 4096;
const NITEMS_MAX: u32 = 4096;
const NOPS_MAX: u32 = 65_536;
const SANS_PLAFOND: u32 = u32::MAX;
const OCTET_PREFIXE: u8 = 0x5A;

/// Le code numérique d'un résultat : 0 pour `Ok`, `Erreur::code` sinon.
fn code_de(r: &Result<(), Erreur>) -> u32 {
    r.as_ref().map_or_else(|e| u32::from(e.code()), |()| 0)
}

fn rust(entree: &[u8]) -> Result<Vec<u8>, String> {
    let mut l = enreg::Lecteur::nouveau(entree);
    let (op, max, prefix) = (l.u32()?, l.u32()?, l.u32()?);
    if prefix > PREFIX_MAX {
        return Err("préfixe démesuré".into());
    }
    let mut b = Tampon::new(usize::try_from(max).map_err(|_| "plafond hors limites")?);
    let mut e: Result<(), Erreur> = Ok(());
    let mut rang = 0_u32;
    if prefix != 0 {
        let pre =
            vec![OCTET_PREFIXE; usize::try_from(prefix).map_err(|_| "préfixe hors limites")?];
        e = b.ajouter(&pre);
    }
    match op {
        OP_SIG => {
            l.fin()?;
            if e.is_ok() {
                e = zjs::ecrire_signature(&mut b);
            }
        }
        OP_CHUNK => {
            let (genre, nitems) = (l.u32()?, l.u32()?);
            if nitems > NITEMS_MAX {
                return Err("trop d'items".into());
            }
            let mut items = Vec::new();
            for _ in 0..nitems {
                let t = l.u32()?;
                let valeur = l.u32()?;
                let genre_item = u16::try_from(t).map_err(|_| "type d'item hors de 16 bits")?;
                items.push(Item {
                    genre: genre_item,
                    valeur,
                });
            }
            l.fin()?;
            if e.is_ok() {
                e = zjs::ecrire_chunk(&mut b, genre, &items);
            }
        }
        OP_PAYLOAD => {
            let genre = l.u32()?;
            let donnees = l.champ()?;
            l.fin()?;
            if e.is_ok() {
                e = zjs::ecrire_chunk_charge(&mut b, genre, donnees);
            }
        }
        OP_BID => {
            let donnees = l.champ()?;
            l.fin()?;
            if e.is_ok() {
                e = zjs::ecrire_bid(&mut b, donnees);
            }
        }
        OP_BUF => {
            let nops = l.u32()?;
            if nops > NOPS_MAX {
                return Err("trop d'opérations".into());
            }
            rang = nops;
            for i in 0..nops {
                let genre = l.u32()?;
                let mut f: Result<(), Erreur> = Ok(());
                match genre {
                    K_APPEND => {
                        let donnees = l.champ()?;
                        if e.is_ok() {
                            f = b.ajouter(donnees);
                        }
                    }
                    K_U16 | K_U32 => {
                        let v = l.u32()?;
                        if genre == K_U16 {
                            let v16 =
                                u16::try_from(v).map_err(|_| "valeur de 16 bits hors limites")?;
                            if e.is_ok() {
                                f = b.ecrire_u16be(v16);
                            }
                        } else if e.is_ok() {
                            f = b.ecrire_u32be(v);
                        }
                    }
                    _ => return Err("genre d'opération de tampon inconnu".into()),
                }
                if e.is_ok() && f.is_err() {
                    e = f;
                    rang = i;
                }
            }
            l.fin()?;
        }
        _ => return Err(format!("op de zjs inconnue : {op}")),
    }
    let mut s = enreg::Ecrivain::default();
    s.u32(code_de(&e)).u32(rang).champ(b.octets())?;
    Ok(s.octets())
}

fn nom_code(code: u32) -> String {
    Erreur::depuis_code(code).map_or_else(
        || format!("code {code}"),
        |e| format!("{} ({code})", e.nom_c()),
    )
}

fn plafond_lisible(max: u32) -> String {
    if max == SANS_PLAFOND {
        "sans plafond".into()
    } else {
        format!("plafond {max}")
    }
}

fn decrire_entree(entree: &[u8]) -> String {
    let mut l = enreg::Lecteur::nouveau(entree);
    let (Ok(op), Ok(max), Ok(prefix)) = (l.u32(), l.u32(), l.u32()) else {
        return "(illisible)".into();
    };
    let tete = format!("{}, préfixe {prefix}", plafond_lisible(max));
    let detail = match op {
        OP_SIG => "SIGNATURE".to_string(),
        OP_CHUNK => match (l.u32(), l.u32()) {
            (Ok(genre), Ok(n)) => {
                let mut items = String::new();
                for _ in 0..n.min(16) {
                    if let (Ok(t), Ok(v)) = (l.u32(), l.u32()) {
                        items.push_str(&format!(" {t}={v}"));
                    }
                }
                let suite = if n > 16 { " …" } else { "" };
                format!("CHUNK genre {genre}, {n} item(s){items}{suite}")
            }
            _ => "CHUNK (illisible)".into(),
        },
        OP_PAYLOAD => match (l.u32(), l.champ()) {
            (Ok(genre), Ok(d)) => format!(
                "PAYLOAD genre {genre}, {} octet(s) {}",
                d.len(),
                super::hexa(d)
            ),
            _ => "PAYLOAD (illisible)".into(),
        },
        OP_BID => match l.champ() {
            Ok(d) => format!("BID {} octet(s) {}", d.len(), super::hexa(d)),
            Err(_) => "BID (illisible)".into(),
        },
        OP_BUF => match l.u32() {
            Ok(n) => format!("BUF {n} opération(s)"),
            Err(_) => "BUF (illisible)".into(),
        },
        autre => format!("op inconnue {autre}"),
    };
    format!("{detail}, {tete}")
}

fn decrire_sortie(sortie: &[u8]) -> String {
    let mut l = enreg::Lecteur::nouveau(sortie);
    let (Ok(code), Ok(rang), Ok(octets)) = (l.u32(), l.u32(), l.champ()) else {
        // Une sortie altérée (octet retiré) n'est plus un champ valide : on montre les octets tels quels.
        return format!("(sortie mal formée) {}", super::hexa(sortie));
    };
    format!(
        "{} rang {rang}, {} octet(s) écrit(s) : {}",
        nom_code(code),
        octets.len(),
        super::hexa(octets)
    )
}

/// Un enregistrement d'entrée : l'en-tête commun, puis ce que `corps` écrit.
fn enregistrement(
    op: u32,
    max: u32,
    corps: impl FnOnce(&mut enreg::Ecrivain) -> Result<(), String>,
) -> Result<Vec<u8>, String> {
    let mut e = enreg::Ecrivain::default();
    e.u32(op).u32(max).u32(0);
    corps(&mut e)?;
    Ok(e.octets())
}

/// Les rejeux d'un chunk réel de HP : l'op qui l'écrit, sous trois plafonds.
fn rejeux_du_chunk(c: &hp_zjs::Chunk<'_>) -> Result<Vec<(String, Vec<u8>)>, String> {
    const BID: u32 = zjs::chunk::JBIG_BID;
    let total = u32::try_from(c.brut.len()).map_err(|_| "chunk démesuré")?;
    let mut sortie = Vec::new();
    for (nom, max) in [
        ("sans plafond", SANS_PLAFOND),
        ("plafond exact", total),
        ("plafond - 1", total.saturating_sub(1)),
    ] {
        let rec = if c.genre == BID {
            enregistrement(OP_BID, max, |e| e.champ(c.charge).map(|_| ()))?
        } else if !c.items.is_empty() || c.charge.is_empty() {
            enregistrement(OP_CHUNK, max, |e| {
                e.u32(c.genre)
                    .u32(u32::try_from(c.items.len()).map_err(|_| "trop d'items")?);
                for &(t, v) in &c.items {
                    e.u32(u32::from(t)).u32(v);
                }
                Ok(())
            })?
        } else {
            enregistrement(OP_PAYLOAD, max, |e| {
                e.u32(c.genre).champ(c.charge).map(|_| ())
            })?
        };
        sortie.push((nom.to_string(), rec));
    }
    Ok(sortie)
}

/// Les fichiers `.zjs` de `captures/`, triés, avec leur étiquette `famille/nom`.
pub fn captures(racine: &Path) -> Result<Vec<(String, std::path::PathBuf)>, String> {
    let dossier = racine.join("captures");
    let mut v = Vec::new();
    for famille in
        std::fs::read_dir(&dossier).map_err(|e| format!("{} illisible : {e}", dossier.display()))?
    {
        let d = famille
            .map_err(|e| format!("{} : {e}", dossier.display()))?
            .path();
        let Some(nom_famille) = d
            .file_name()
            .and_then(|n| n.to_str())
            .and_then(|n| n.strip_prefix("hp-"))
            .map(str::to_string)
        else {
            continue;
        };
        if !d.is_dir() {
            continue;
        }
        for f in std::fs::read_dir(&d).map_err(|e| format!("{} : {e}", d.display()))? {
            let p = f.map_err(|e| format!("{} : {e}", d.display()))?.path();
            if p.extension().is_some_and(|x| x == "zjs")
                && let Some(court) = p.file_stem().and_then(|n| n.to_str())
            {
                v.push((format!("{nom_famille}/{court}"), p.clone()));
            }
        }
    }
    v.sort();
    if v.is_empty() {
        return Err(format!(
            "aucun .zjs sous {} : le corpus réel de HP est introuvable",
            dossier.display()
        ));
    }
    Ok(v)
}

fn corpus_reel(racine: &Path) -> Result<CorpusReel, String> {
    let mut sortie = Vec::new();
    let mut vus: BTreeSet<Vec<u8>> = BTreeSet::new();
    for (etiquette, chemin) in captures(racine)? {
        let octets = std::fs::read(&chemin).map_err(|e| format!("{} : {e}", chemin.display()))?;
        // Un cas refusé par le filtre natif peut avoir un flux de HP sans chunk lisible : il n'a pas de chunk à rejouer.
        let Ok(chunks) = hp_zjs::chunks(&octets) else {
            continue;
        };
        for (k, c) in chunks.iter().enumerate() {
            // Un BID de plus de 64 Kio n'existe pas chez HP : au-delà, le C le découperait, ce n'est plus « le chunk de HP ».
            for (nom, rec) in rejeux_du_chunk(c)? {
                if vus.insert(rec.clone()) {
                    sortie.push((
                        format!("capture {etiquette} chunk {k} (genre {}), {nom}", c.genre),
                        rec,
                    ));
                }
            }
        }
    }
    Ok(sortie)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entree(op: u32, max: u32, prefix: u32, corps: impl FnOnce(&mut enreg::Ecrivain)) -> Vec<u8> {
        let mut e = enreg::Ecrivain::default();
        e.u32(op).u32(max).u32(prefix);
        corps(&mut e);
        e.octets()
    }

    fn lire(sortie: &[u8]) -> Result<(u32, u32, Vec<u8>), String> {
        let mut l = enreg::Lecteur::nouveau(sortie);
        let (code, rang) = (l.u32()?, l.u32()?);
        let octets = l.champ()?.to_vec();
        l.fin()?;
        Ok((code, rang, octets))
    }

    #[test]
    fn la_signature_est_ecrite_et_le_prefixe_la_precede() -> Result<(), String> {
        let s = rust(&entree(OP_SIG, SANS_PLAFOND, 2, |_| {}))?;
        assert_eq!(lire(&s)?, (0, 0, b"\x5A\x5AJZJZ".to_vec()));
        Ok(())
    }

    #[test]
    fn un_plafond_trop_bas_laisse_les_octets_deja_ecrits_et_rend_nomem() -> Result<(), String> {
        // START_PAGE vide : 16 octets d'en-tête ; le plafond 10 coupe après les deux premiers mots de 4 octets.
        let s = rust(&entree(OP_CHUNK, 10, 0, |e| {
            e.u32(2).u32(0);
        }))?;
        let (code, rang, octets) = lire(&s)?;
        assert_eq!(code, u32::from(Erreur::NoMem.code()));
        assert_eq!(rang, 0);
        assert_eq!(octets, [0, 0, 0, 16, 0, 0, 0, 2]);
        Ok(())
    }

    #[test]
    fn le_script_buf_rend_le_rang_de_l_operation_qui_echoue() -> Result<(), String> {
        let s = rust(&entree(OP_BUF, 5, 0, |e| {
            e.u32(3).u32(K_APPEND).champ(b"abc").ok();
            e.u32(K_U16).u32(0x1234);
            e.u32(K_U32).u32(7);
        }))?;
        let (code, rang, octets) = lire(&s)?;
        assert_eq!(code, u32::from(Erreur::NoMem.code()));
        assert_eq!(rang, 2, "le U32 est la troisième opération");
        assert_eq!(octets, b"abc\x12\x34");
        Ok(())
    }

    #[test]
    fn une_entree_hors_du_domaine_de_l_aide_est_une_faute() {
        assert!(rust(&entree(OP_SIG, 0, PREFIX_MAX + 1, |_| {})).is_err());
        assert!(rust(&entree(9, 0, 0, |_| {})).is_err());
        assert!(
            rust(&entree(OP_CHUNK, 0, 0, |e| {
                e.u32(2).u32(1).u32(0x1_0000).u32(0);
            }))
            .is_err()
        );
        assert!(
            rust(&entree(OP_SIG, 0, 0, |e| {
                e.u32(1);
            }))
            .is_err()
        );
    }

    #[test]
    fn un_chunk_de_hp_est_rejoue_sous_trois_plafonds() -> Result<(), String> {
        // un END_PAGE de HP : 16 octets, aucun item
        let mut brut = Vec::new();
        brut.extend(16_u32.to_be_bytes());
        brut.extend(3_u32.to_be_bytes());
        brut.extend(0_u32.to_be_bytes());
        brut.extend(0_u16.to_be_bytes());
        brut.extend(b"ZZ");
        let c = hp_zjs::Chunk {
            genre: 3,
            items: Vec::new(),
            charge: &[],
            brut: &brut,
            debut: 0,
        };
        let r = rejeux_du_chunk(&c)?;
        assert_eq!(r.len(), 3);
        // les trois rejeux écrivent le chunk de HP octet pour octet, ou un préfixe de lui sous le plafond de moins un
        let [(_, sans), (_, exact), (_, moins_un)] = &r[..] else {
            return Err("trois rejeux attendus".into());
        };
        for rejeu in [sans, exact] {
            let (code, _, octets) = lire(&rust(rejeu)?)?;
            assert_eq!((code, octets), (0, brut.clone()));
        }
        let (code, _, octets) = lire(&rust(moins_un)?)?;
        assert_eq!(code, u32::from(Erreur::NoMem.code()));
        assert_eq!(
            octets.len(),
            14,
            "ZZ (2 octets) refusé d'un bloc : 14 octets déjà écrits"
        );
        Ok(())
    }
}
