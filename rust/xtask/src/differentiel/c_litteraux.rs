//! Extraction, dans le C de `src/`, des textes que le filtre écrit réellement au journal : le CORPUS RÉEL du différentiel
//! `journal`. Lecture de texte tolérante (pas un analyseur C) : après le nom d'une fonction du journal et sa parenthèse, une suite
//! de littéraux de chaîne séparés par des blancs (la concaténation du C) ; tout autre premier argument (une variable, la
//! définition de la fonction) est ignoré.

/// Les fonctions du journal et l'op de l'aide `diff_journal` qui leur correspond.
const FONCTIONS: [(&str, u32); 6] = [
    ("m12w_log_error(", 0),
    ("m12w_log_warn(", 1),
    ("m12w_log_info(", 2),
    ("m12w_log_debug(", 3),
    ("m12w_log_state_set(", 6),
    ("m12w_log_state_clear(", 7),
];

fn blanc(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\n' | b'\r')
}

/// Décode un littéral de chaîne C dont `s` commence APRÈS le guillemet ouvrant. Rend le texte décodé et la position qui suit le
/// guillemet fermant, ou `None` si le littéral n'est pas fermé.
fn litteral(s: &[u8]) -> Option<(Vec<u8>, usize)> {
    let mut sortie = Vec::new();
    let mut i = 0_usize;
    loop {
        let b = *s.get(i)?;
        i = i.checked_add(1)?;
        match b {
            b'"' => return Some((sortie, i)),
            b'\\' => {
                let e = *s.get(i)?;
                i = i.checked_add(1)?;
                match e {
                    b'n' => sortie.push(b'\n'),
                    b't' => sortie.push(b'\t'),
                    b'r' => sortie.push(b'\r'),
                    b'a' => sortie.push(7),
                    b'b' => sortie.push(8),
                    b'f' => sortie.push(12),
                    b'v' => sortie.push(11),
                    b'x' => {
                        let mut v = 0_u32;
                        while let Some(d) = s.get(i).and_then(|&c| char::from(c).to_digit(16)) {
                            v = v.checked_mul(16)?.checked_add(d)?;
                            i = i.checked_add(1)?;
                        }
                        sortie.push(u8::try_from(v & 0xFF).ok()?);
                    }
                    b'0'..=b'7' => {
                        let mut v = u32::from(e.checked_sub(b'0')?);
                        let mut chiffres = 1_u8;
                        while chiffres < 3 {
                            match s.get(i).filter(|c| (b'0'..=b'7').contains(c)) {
                                Some(&c) => {
                                    v = v
                                        .checked_mul(8)?
                                        .checked_add(u32::from(c.checked_sub(b'0')?))?;
                                    i = i.checked_add(1)?;
                                    chiffres = chiffres.checked_add(1)?;
                                }
                                None => break,
                            }
                        }
                        sortie.push(u8::try_from(v & 0xFF).ok()?);
                    }
                    autre => sortie.push(autre), // \\ \" \' \?
                }
            }
            _ => sortie.push(b),
        }
    }
}

/// Les littéraux concaténés qui commencent à `s` (blancs avant et entre). `None` si `s` ne commence pas par un littéral.
fn concatenes(s: &[u8]) -> Option<Vec<u8>> {
    let mut i = 0_usize;
    let mut total: Option<Vec<u8>> = None;
    loop {
        while s.get(i).copied().is_some_and(blanc) {
            i = i.checked_add(1)?;
        }
        if s.get(i) != Some(&b'"') {
            return total;
        }
        let (morceau, fin) = litteral(s.get(i.checked_add(1)?..)?)?;
        total
            .get_or_insert_with(Vec::new)
            .extend_from_slice(&morceau);
        i = i.checked_add(1)?.checked_add(fin)?;
    }
}

/// Chaque appel d'une fonction du journal dont le premier argument est un littéral : `(op de l'aide, texte)`. Les textes qui
/// contiendraient un NUL (hors du domaine du C) sont écartés.
pub fn appels_journal(texte: &[u8]) -> Vec<(u32, Vec<u8>)> {
    let mut trouves = Vec::new();
    for (nom, op) in FONCTIONS {
        let aiguille = nom.as_bytes();
        let mut debut = 0_usize;
        while let Some(rel) = texte
            .get(debut..)
            .and_then(|r| r.windows(aiguille.len()).position(|w| w == aiguille))
        {
            let apres = debut.saturating_add(rel).saturating_add(aiguille.len());
            debut = apres;
            if let Some(m) = texte.get(apres..).and_then(concatenes)
                && !m.contains(&0)
            {
                trouves.push((op, m));
            }
        }
    }
    trouves
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn un_appel_a_litteral_est_extrait_une_variable_ou_une_definition_non() {
        let src = b"m12w_log_error(\"a %s b\", x);\nm12w_log_warn(msg);\nvoid m12w_log_info(const char *f);\n";
        assert_eq!(appels_journal(src), vec![(0, b"a %s b".to_vec())]);
    }

    #[test]
    fn la_concatenation_et_les_echappements_du_c_sont_suivis() {
        let src = b"m12w_log_info(\"un \"\n    \"deux\\n\\t\\\"q\\\"\\x41\\101\\\\\");";
        assert_eq!(
            appels_journal(src),
            vec![(2, b"un deux\n\t\"q\"AA\\".to_vec())]
        );
    }

    #[test]
    fn un_nul_ecarte_le_texte_et_un_litteral_non_ferme_ne_donne_rien() {
        assert!(appels_journal(b"m12w_log_error(\"a\\0b\");").is_empty());
        assert!(appels_journal(b"m12w_log_error(\"jamais ferme").is_empty());
    }

    #[test]
    fn les_etats_ont_leur_op() {
        let src = b"m12w_log_state_set(\"media-needed\"); m12w_log_state_clear(\"x\");";
        assert_eq!(
            appels_journal(src),
            vec![(6, b"media-needed".to_vec()), (7, b"x".to_vec())]
        );
    }
}
