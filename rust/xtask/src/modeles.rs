//! Le tableau des modèles que lit le SHELL (`packaging/lib-m12w.sh`), dérivé du même fichier de données que les PPD.
//!
//! WHY généré et non recopié : l'installeur, le désinstalleur et le diagnostic doivent reconnaître exactement les modèles dont le PPD
//! parle (`*Product`), sinon un modèle serait annoncé au système sans que l'installeur sache le brancher, ou l'inverse. Le fichier de
//! données reste l'UNIQUE source ; `cargo xtask ppd` écrit ce bloc entre deux repères de `lib-m12w.sh` et `cargo xtask verifier`
//! refuse tout écart avec la régénération (même schéma que les PPD).
//!
//! Le bloc est une variable shell à lignes `MDL|famille|nom|VID:PID|PPD du dépôt|PPD de Réglages|état`, lisible en bash 3.2
//! (`IFS='|' read`). Les noms n'ont ni `'` ni `|` (le lecteur de données les borne), donc la citation simple est sûre.

use crate::donnees::Donnees;
use std::fmt::Write as _;

/// Première ligne du bloc, et son repère de début dans `lib-m12w.sh`.
pub const DEBUT: &str = "# >>> TABLEAU DES MODELES";
/// Dernière ligne du bloc.
pub const FIN: &str = "# <<< FIN DU TABLEAU DES MODELES";
/// Fichier qui porte le bloc, relatif à la racine du dépôt.
pub const FICHIER: &str = "packaging/lib-m12w.sh";

/// Le bloc, repères compris, sans fin de ligne finale.
pub fn bloc_shell(d: &Donnees) -> Result<String, String> {
    let mut s = String::new();
    let _ = writeln!(
        s,
        "{DEBUT} : GENERE par `cargo xtask ppd` depuis data/options-m12w.txt, ne pas modifier a la main (`cargo xtask verifier` le refait)."
    );
    let _ = writeln!(
        s,
        "# MDL|famille|nom du modele|VID:PID USB|PPD du depot (dans packaging/)|PPD pose pour Reglages > Imprimantes|etat (tested ou untested)"
    );
    let mut lignes: Vec<String> = Vec::new();
    for m in &d.modeles {
        let f = d
            .familles
            .iter()
            .find(|f| f.cle == m.famille)
            .ok_or_else(|| format!("modele {} : famille {} absente", m.nom, m.famille))?;
        let ppd_depot = f
            .fichier
            .strip_prefix("packaging/")
            .ok_or_else(|| format!("famille {} : PPD commité hors de packaging/", f.cle))?;
        lignes.push(format!(
            "{}|{}|{}|{}|{}|{}|{}",
            m.mdl(),
            f.cle,
            m.nom,
            f.usb,
            ppd_depot,
            f.fichier_systeme,
            if m.teste { "tested" } else { "untested" }
        ));
    }
    let _ = write!(s, "M12W_MODELES='{}'\n{FIN}", lignes.join("\n"));
    Ok(s)
}

/// `lib` avec le bloc entre les repères remplacé par `bloc`. Les repères doivent exister, une fois chacun, dans cet ordre.
pub fn remplacer_bloc(lib: &str, bloc: &str) -> Result<String, String> {
    let debut = lib
        .find(DEBUT)
        .ok_or_else(|| format!("{FICHIER} : repère « {DEBUT} » absent"))?;
    if lib.matches(DEBUT).count() != 1 || lib.matches(FIN).count() != 1 {
        return Err(format!(
            "{FICHIER} : les repères du tableau des modèles doivent figurer une fois chacun"
        ));
    }
    let fin = lib
        .find(FIN)
        .ok_or_else(|| format!("{FICHIER} : repère « {FIN} » absent"))?;
    if fin < debut {
        return Err(format!(
            "{FICHIER} : le repère de fin précède celui de début"
        ));
    }
    let apres = fin.saturating_add(FIN.len());
    let (Some(avant_bloc), Some(reste)) = (lib.get(..debut), lib.get(apres..)) else {
        return Err(format!("{FICHIER} : repères hors du texte"));
    };
    Ok(format!("{avant_bloc}{bloc}{reste}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::donnees;

    const FICHIER_DONNEES: &str = include_str!("../../../data/options-m12w.txt");

    #[test]
    fn le_bloc_porte_une_ligne_par_modele_dans_l_ordre_du_fichier() -> Result<(), String> {
        let bloc = bloc_shell(&donnees::lire(FICHIER_DONNEES)?)?;
        let lignes: Vec<&str> = bloc
            .lines()
            .filter(|l| !l.starts_with('#'))
            .map(|l| {
                l.trim_start_matches("M12W_MODELES='")
                    .trim_end_matches('\'')
            })
            .collect();
        assert_eq!(lignes.len(), 35);
        assert_eq!(
            lignes.get(..6),
            Some(
                &[
                    "M12w|m12w|HP LaserJet Pro M12w|03f0:952a|m12w-natif.ppd|HP_LaserJet_Pro_M12w_natif.ppd|tested",
                    "M11w|m11w|HP LaserJet Pro M11w|03f0:952a|m11w-natif.ppd|HP_LaserJet_Pro_M11w_natif.ppd|untested",
                    "M13cw|m13cw|HP LaserJet Pro M13cw|03f0:952a|m13cw-natif.ppd|HP_LaserJet_Pro_M13cw_natif.ppd|untested",
                    "M12a|m12a|HP LaserJet Pro M12a|03f0:942a|m12a-natif.ppd|HP_LaserJet_Pro_M12a_natif.ppd|untested",
                    "M11a|m11a|HP LaserJet Pro M11a|03f0:942a|m11a-natif.ppd|HP_LaserJet_Pro_M11a_natif.ppd|untested",
                    "M13c|m13c|HP LaserJet Pro M13c|03f0:942a|m13c-natif.ppd|HP_LaserJet_Pro_M13c_natif.ppd|untested",
                ][..]
            )
        );
        // La v0.3.0 : un identifiant USB établi (usb.ids), un identifiant inconnu (« - »), et un multifonction dont le MDL n'est pas le dernier mot.
        assert!(lignes.contains(
            &"P1102|p1102|HP LaserJet Professional P1102|03f0:002a|p1102-natif.ppd|HP_LaserJet_Professional_P1102_natif.ppd|untested"
        ));
        assert!(lignes.contains(
            &"P1104w|p1104w|HP LaserJet Professional P1104w|-|p1104w-natif.ppd|HP_LaserJet_Professional_P1104w_natif.ppd|untested"
        ));
        assert!(lignes.contains(
            &"M1132|m1132|HP LaserJet Professional M1132 MFP|03f0:042a|m1132-natif.ppd|HP_LaserJet_Professional_M1132_MFP_natif.ppd|untested"
        ));
        assert!(bloc.starts_with(DEBUT) && bloc.ends_with(FIN));
        Ok(())
    }

    #[test]
    fn le_remplacement_ne_touche_que_l_interieur_des_reperes() -> Result<(), String> {
        let lib = format!("avant\n{DEBUT} : vieux\nancien\n{FIN}\naprès\n");
        let neuf = remplacer_bloc(&lib, &format!("{DEBUT} : neuf\nX\n{FIN}"))?;
        assert_eq!(neuf, format!("avant\n{DEBUT} : neuf\nX\n{FIN}\naprès\n"));
        Ok(())
    }

    #[test]
    fn des_reperes_absents_ou_doubles_sont_refuses() {
        assert!(remplacer_bloc("rien\n", "x").is_err());
        let double = format!("{DEBUT}\n{FIN}\n{DEBUT}\n{FIN}\n");
        assert!(remplacer_bloc(&double, "x").is_err());
        let inverse = format!("{FIN}\n{DEBUT}\n");
        assert!(remplacer_bloc(&inverse, "x").is_err());
    }
}
