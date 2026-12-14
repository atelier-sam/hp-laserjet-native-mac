//! Différentiel `states` : la table des codes d'état de l'imprimante et le choix de la langue (`src/states.c`), fonctions pures jouées sur
//! le vrai C, contre `m12w_core::states`.
//!
//! Entrée (`tests/diff/diff_states.c`) : `u32` genre, puis selon le genre
//! - 0 LOOKUP : `u32` code, `u32` en-ligne (0 inconnu, 1 faux, 2 vrai), `u32` langue (0 en, 1 fr) ;
//! - 1 TABLE : rien ;
//! - 2 LANG : trois valeurs facultatives (`LC_ALL`, `LC_MESSAGES`, `LANG`), chacune `u32` présent (0 = absente) puis, si présent, un champ ;
//! - 3 BLOC : `u32` premier code, `u32` nombre de codes : chaque code × 3 valeurs de ONLINE × 2 langues, dans cet ordre.
//!
//! Sortie : LOOKUP = `u32` raison présente + son champ, `u32` classe, `u32` texte présent + son champ, `u32` connu, `u32` code ; TABLE =
//! `u32` nombre d'entrées puis, par entrée, `lo`, `hi`, la raison (présente + champ), la classe, le texte français, le texte anglais ;
//! LANG = `u32` langue ; BLOC = la suite des sorties LOOKUP, bout à bout.
//!
//! Corpus réel : les codes qui figurent DANS les captures de la M12w (relus des `*.bin`), sur les 6 combinaisons ; la table entière ; les
//! valeurs de locale d'un poste réel (`fr_FR.UTF-8`, `en_US.UTF-8`, `C.UTF-8`, `POSIX`, `fr`...) sur les trois variables.

use super::{CorpusReel, Module, echapper, enreg, retour_reel};
use m12w_core::states::{self, Langue};
use m12w_core::ustatus::EnLigne;
use std::path::Path;

pub const MODULE: Module = Module {
    nom: "states",
    rust,
    decrire_entree,
    decrire_sortie,
    corpus_reel,
};

const K_LOOKUP: u32 = 0;
const K_TABLE: u32 = 1;
const K_LANG: u32 = 2;
const K_BLOC: u32 = 3;

fn en_ligne(n: u32) -> Result<EnLigne, String> {
    match n {
        0 => Ok(EnLigne::Inconnu),
        1 => Ok(EnLigne::Faux),
        2 => Ok(EnLigne::Vrai),
        _ => Err(format!("ONLINE hors de l'énumération : {n}")),
    }
}

fn langue(n: u32) -> Result<Langue, String> {
    match n {
        0 => Ok(Langue::En),
        1 => Ok(Langue::Fr),
        _ => Err(format!("langue hors de l'énumération : {n}")),
    }
}

/// `u32` présent, puis le champ s'il y en a un (`put_opt` du C).
fn option(e: &mut enreg::Ecrivain, t: Option<&str>) -> Result<(), String> {
    match t {
        Some(t) => {
            e.u32(1).champ(t.as_bytes())?;
        }
        None => {
            e.u32(0);
        }
    }
    Ok(())
}

fn consultation(
    e: &mut enreg::Ecrivain,
    code: u32,
    ligne: EnLigne,
    l: Langue,
) -> Result<(), String> {
    let st = states::consulter(code, ligne, l);
    option(e, st.raison)?;
    e.u32(st.classe.numero());
    option(e, st.texte)?;
    e.u32(u32::from(st.connu)).u32(st.code);
    Ok(())
}

fn rust(entree: &[u8]) -> Result<Vec<u8>, String> {
    let mut l = enreg::Lecteur::nouveau(entree);
    let mut e = enreg::Ecrivain::default();
    match l.u32()? {
        K_LOOKUP => {
            let (code, ligne, lang) = (l.u32()?, l.u32()?, l.u32()?);
            l.fin()?;
            consultation(&mut e, code, en_ligne(ligne)?, langue(lang)?)?;
        }
        K_TABLE => {
            l.fin()?;
            let table = states::table();
            e.u32(u32::try_from(table.len()).map_err(|_| "table")?);
            for t in table {
                e.u32(t.lo).u32(t.hi);
                option(&mut e, t.raison)?;
                e.u32(t.classe.numero())
                    .champ(t.texte_fr.as_bytes())?
                    .champ(t.texte_en.as_bytes())?;
            }
        }
        K_LANG => {
            let mut valeurs: Vec<Option<&[u8]>> = Vec::new();
            for _ in 0..3 {
                valeurs.push(if l.u32()? == 0 {
                    None
                } else {
                    Some(l.champ()?)
                });
            }
            l.fin()?;
            let v = |i: usize| valeurs.get(i).copied().flatten();
            e.u32(states::choisir_langue(v(0), v(1), v(2)).numero());
        }
        K_BLOC => {
            let (premier, nombre) = (l.u32()?, l.u32()?);
            l.fin()?;
            for k in 0..nombre {
                let code = premier.wrapping_add(k);
                for o in 0..3 {
                    for lang in 0..2 {
                        consultation(&mut e, code, en_ligne(o)?, langue(lang)?)?;
                    }
                }
            }
        }
        autre => return Err(format!("genre d'appel inconnu : {autre}")),
    }
    Ok(e.octets())
}

fn decrire_entree(entree: &[u8]) -> String {
    let mut l = enreg::Lecteur::nouveau(entree);
    match l.u32() {
        Ok(K_LOOKUP) => match (l.u32(), l.u32(), l.u32()) {
            (Ok(c), Ok(o), Ok(lang)) => format!("LOOKUP code {c}, ONLINE {o}, langue {lang}"),
            _ => "LOOKUP (illisible)".into(),
        },
        Ok(K_TABLE) => "TABLE".into(),
        Ok(K_LANG) => {
            let mut t = String::from("LANG");
            for nom in ["LC_ALL", "LC_MESSAGES", "LANG"] {
                match l.u32() {
                    Ok(0) => t.push_str(&format!(" {nom}=absente")),
                    Ok(_) => match l.champ() {
                        Ok(v) => t.push_str(&format!(" {nom}={}", echapper(v))),
                        Err(_) => return format!("{t} (illisible)"),
                    },
                    Err(_) => return format!("{t} (illisible)"),
                }
            }
            t
        }
        Ok(K_BLOC) => match (l.u32(), l.u32()) {
            (Ok(p), Ok(n)) => format!("BLOC {n} code(s) à partir de {p}"),
            _ => "BLOC (illisible)".into(),
        },
        Ok(k) => format!("genre inconnu {k}"),
        Err(_) => "(illisible)".into(),
    }
}

/// Un résumé de la sortie : son genre se lit à sa taille, la sortie d'un LOOKUP ayant toujours la même forme. Pour un BLOC, la suite
/// de ses consultations (raison/classe/connu) est trop longue pour être lue : on rend les premières et le total.
fn decrire_sortie(sortie: &[u8]) -> String {
    fn consultations(sortie: &[u8]) -> Result<String, String> {
        let mut l = enreg::Lecteur::nouveau(sortie);
        let mut t = String::new();
        let mut n = 0_u32;
        while l.fin().is_err() {
            let raison = if l.u32()? == 0 {
                None
            } else {
                Some(l.champ()?)
            };
            let classe = l.u32()?;
            let texte = if l.u32()? == 0 {
                None
            } else {
                Some(l.champ()?)
            };
            let (connu, code) = (l.u32()?, l.u32()?);
            if n < 12 {
                t.push_str(&format!(
                    "[code {code} connu {connu} classe {classe} raison {} texte {}]",
                    raison.map_or_else(|| "-".into(), echapper),
                    texte.map_or_else(|| "-".into(), echapper)
                ));
            }
            n = n.saturating_add(1);
        }
        Ok(format!("{n} consultation(s) {t}"))
    }
    match consultations(sortie) {
        Ok(t) => t,
        // Une table ou une langue ne se lit pas comme des consultations : on montre les octets.
        Err(_) => format!("{} octets {}", sortie.len(), super::hexa(sortie)),
    }
}

fn lookup(code: u32, o: u32, lang: u32) -> Result<Vec<u8>, String> {
    let mut e = enreg::Ecrivain::default();
    e.u32(K_LOOKUP).u32(code).u32(o).u32(lang);
    Ok(e.octets())
}

fn valeurs_de_langue(a: Option<&str>, b: Option<&str>, c: Option<&str>) -> Result<Vec<u8>, String> {
    let mut e = enreg::Ecrivain::default();
    e.u32(K_LANG);
    for v in [a, b, c] {
        match v {
            Some(t) => {
                e.u32(1).champ(t.as_bytes())?;
            }
            None => {
                e.u32(0);
            }
        }
    }
    Ok(e.octets())
}

/// Les codes `CODE=n` lus dans des octets bruts.
fn codes_de(octets: &[u8], dans: &mut std::collections::BTreeSet<u32>) {
    const CLE: &[u8] = b"CODE=";
    for (i, fenetre) in octets.windows(CLE.len()).enumerate() {
        if fenetre != CLE {
            continue;
        }
        let debut = i.saturating_add(CLE.len());
        let chiffres: Vec<u8> = octets
            .get(debut..)
            .unwrap_or_default()
            .iter()
            .copied()
            .take_while(u8::is_ascii_digit)
            .collect();
        if let Ok(texte) = std::str::from_utf8(&chiffres)
            && let Ok(code) = texte.parse::<u32>()
        {
            dans.insert(code);
        }
    }
}

fn corpus_reel(racine: &Path) -> Result<CorpusReel, String> {
    let mut codes = std::collections::BTreeSet::new();
    for b in retour_reel::brutes(racine)? {
        codes_de(&b.octets, &mut codes);
    }
    if codes.is_empty() {
        return Err("aucun CODE= dans les captures réelles : l'extraction est cassée".into());
    }
    let mut sortie: CorpusReel = Vec::new();
    for code in &codes {
        for o in 0..3 {
            for lang in 0..2 {
                sortie.push((
                    format!("code {code} des captures, ONLINE {o}, langue {lang}"),
                    lookup(*code, o, lang)?,
                ));
            }
        }
    }
    let mut table = enreg::Ecrivain::default();
    table.u32(K_TABLE);
    sortie.push(("la table entière".into(), table.octets()));
    // Des valeurs de locale d'un poste réel, sur les trois variables : la première non vide décide.
    let reelles = [
        None,
        Some(""),
        Some("fr_FR.UTF-8"),
        Some("fr_FR"),
        Some("fr"),
        Some("en_US.UTF-8"),
        Some("en_GB"),
        Some("C"),
        Some("C.UTF-8"),
        Some("POSIX"),
        Some("de_DE.UTF-8"),
    ];
    for a in reelles {
        for b in reelles {
            for c in reelles {
                sortie.push((
                    format!("LC_ALL={a:?} LC_MESSAGES={b:?} LANG={c:?}"),
                    valeurs_de_langue(a, b, c)?,
                ));
            }
        }
    }
    Ok(sortie)
}

#[cfg(test)]
mod tests {
    use super::*;
    use m12w_core::states::Classe;

    fn racine() -> std::path::PathBuf {
        std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
    }

    #[test]
    fn un_lookup_rend_la_raison_la_classe_et_le_texte() -> Result<(), String> {
        let sortie = rust(&lookup(41102, 1, 1)?)?;
        let mut l = enreg::Lecteur::nouveau(&sortie);
        assert_eq!(l.u32()?, 1);
        assert_eq!(l.champ()?, b"media-needed");
        assert_eq!(l.u32()?, Classe::Recuperable.numero());
        assert_eq!(l.u32()?, 1);
        assert!(!l.champ()?.is_empty());
        assert_eq!((l.u32()?, l.u32()?), (1, 41102));
        l.fin()
    }

    #[test]
    fn la_langue_vient_de_la_premiere_variable_non_vide() -> Result<(), String> {
        let de = |a, b, c| -> Result<u32, String> {
            let sortie = rust(&valeurs_de_langue(a, b, c)?)?;
            enreg::Lecteur::nouveau(&sortie).u32()
        };
        assert_eq!(de(Some("C"), None, Some("fr_FR"))?, 0); // LC_ALL=C l'emporte
        assert_eq!(de(Some(""), Some(""), Some("fr_FR.UTF-8"))?, 1);
        assert_eq!(de(None, None, None)?, 0);
        Ok(())
    }

    #[test]
    fn un_bloc_enchaine_ses_consultations() -> Result<(), String> {
        let mut e = enreg::Ecrivain::default();
        e.u32(K_BLOC).u32(41100).u32(2);
        let bloc = rust(&e.octets())?;
        let mut attendu = Vec::new();
        for code in [41100_u32, 41101] {
            for o in 0..3 {
                for lang in 0..2 {
                    attendu.extend(rust(&lookup(code, o, lang)?)?);
                }
            }
        }
        assert_eq!(bloc, attendu);
        Ok(())
    }

    #[test]
    fn une_entree_hors_de_l_enumeration_est_une_faute() -> Result<(), String> {
        assert!(rust(&lookup(1, 3, 0)?).is_err());
        assert!(rust(&lookup(1, 0, 2)?).is_err());
        assert!(rust(&[9, 0, 0, 0]).is_err());
        Ok(())
    }

    #[test]
    fn le_corpus_reel_a_les_codes_des_captures() -> Result<(), String> {
        let mut codes = std::collections::BTreeSet::new();
        for b in retour_reel::brutes(&racine())? {
            codes_de(&b.octets, &mut codes);
        }
        for attendu in [10209, 10023, 41102, 41104] {
            assert!(codes.contains(&attendu), "{attendu} absent de {codes:?}");
        }
        assert!(corpus_reel(&racine())?.len() > codes.len().saturating_mul(6));
        Ok(())
    }

    #[test]
    fn la_description_ne_panique_pas_sur_n_importe_quoi() {
        for octets in [
            &b""[..],
            b"\x01",
            b"\xff\xff\xff\xff",
            &[2, 0, 0, 0, 1, 0, 0, 0],
        ] {
            let _ = decrire_entree(octets);
            let _ = decrire_sortie(octets);
        }
    }
}
