//! Différentiel `erreurs` : `message_du_code` contre `m12w_strerror` du vrai C, pour un code numérique quelconque.
//! Entrée : `u32` code. Sortie : champ (le texte).

use super::{CorpusReel, Module, enreg};
use m12w_core::erreurs::message_du_code;
use std::path::Path;

pub const MODULE: Module = Module {
    nom: "erreurs",
    rust,
    decrire_entree,
    decrire_sortie,
    corpus_reel,
};

fn rust(entree: &[u8]) -> Result<Vec<u8>, String> {
    let mut l = enreg::Lecteur::nouveau(entree);
    let code = l.u32()?;
    l.fin()?;
    let mut e = enreg::Ecrivain::default();
    e.champ(message_du_code(code).as_bytes())?;
    Ok(e.octets())
}

fn decrire_entree(entree: &[u8]) -> String {
    let mut l = enreg::Lecteur::nouveau(entree);
    match l.u32() {
        Ok(code) => format!("code {code}"),
        Err(e) => format!("(illisible : {e})"),
    }
}

fn decrire_sortie(sortie: &[u8]) -> String {
    let mut l = enreg::Lecteur::nouveau(sortie);
    match l.champ() {
        Ok(t) => super::echapper(t),
        Err(e) => format!("(illisible : {e})"),
    }
}

/// Pas de corpus externe : les codes sont une énumération de 10 valeurs, que l'aide C joue TOUS (0 à 299) puis aux bornes.
fn corpus_reel(_racine: &Path) -> Result<CorpusReel, String> {
    Ok(Vec::new())
}
