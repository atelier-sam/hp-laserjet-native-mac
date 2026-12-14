//! Génération de `rust/m12w-core/src/tuiles.rs` depuis `src/halftone_tables.c` (ratification D11 de `docs/dev/RUST-ARCHITECTURE.md`).
//!
//! POURQUOI générer. Les deux tuiles de tramage (12 x 12 x 3 octets chacune) sont la mesure du filtre de HP : un seul seuil faux
//! change l'octet d'une page entière, et le différentiel `tramage` ne le verrait que sur les cases que son tirage touche. Le C les
//! GÉNÈRE déjà (`tools/gen-tables.py`, depuis `data/seuils-fastres*.json`, gardé par `make check-generated`) : une seconde copie
//! tapée à la main, ou un `include_bytes!` d'un binaire sans trace, ferait deux sources à tenir égales à la main (R7). Ici le
//! fichier Rust est une SORTIE du fichier C, lu comme du texte (`c_source::lire_tuiles`), et `cargo xtask verifier` exige que le
//! fichier commité soit octet pour octet sa régénération, comme pour le PPD. La chaîne entière est donc : JSON -> C -> Rust, chaque
//! maillon gardé.
//!
//! Fonction PURE : mêmes tuiles, mêmes octets. Le fichier produit porte `#[rustfmt::skip]` sur ses deux constantes : `cargo fmt
//! --check` ne doit pas pouvoir le réécrire autrement que le générateur ne l'écrit, sinon la porte rougirait en boucle.

use crate::c_source::{COTE_TUILE, Tuile, TuilesLues};
use std::fmt::Write as _;

/// Chemin du fichier généré, relatif à la racine du dépôt.
pub const FICHIER_TUILES: &str = "rust/m12w-core/src/tuiles.rs";

fn constante(
    sortie: &mut String,
    nom: &str,
    doc: &str,
    tuile: &Tuile,
) -> Result<(), std::fmt::Error> {
    writeln!(sortie, "/// {doc}")?;
    writeln!(sortie, "#[rustfmt::skip]")?;
    writeln!(
        sortie,
        "pub const {nom}: [[[u8; 3]; {COTE_TUILE}]; {COTE_TUILE}] = ["
    )?;
    for (y, rangee) in tuile.iter().enumerate() {
        let cases: Vec<String> = rangee
            .iter()
            .map(|[a, b, c]| format!("[{a}, {b}, {c}]"))
            .collect();
        writeln!(sortie, "    [{}], // y = {y}", cases.join(", "))?;
    }
    writeln!(sortie, "];")
}

/// Le texte du fichier Rust des deux tuiles.
pub fn generer(t: &TuilesLues) -> Result<String, String> {
    let mut s = String::new();
    let fini = (|| {
        writeln!(
            s,
            "//! GÉNÉRÉ par `cargo xtask tuiles` depuis `src/halftone_tables.c` : NE PAS ÉDITER."
        )?;
        writeln!(s, "//!")?;
        writeln!(
            s,
            "//! `cargo xtask verifier` exige que ce fichier soit octet pour octet sa régénération (ratification D11 de"
        )?;
        writeln!(
            s,
            "//! `docs/dev/RUST-ARCHITECTURE.md`) : changer un seuil ici, ou dans le C sans régénérer, fait rougir `make portes`."
        )?;
        writeln!(s, "//!")?;
        writeln!(
            s,
            "//! Chaque tableau est `seuils[y][x][k]` : trois seuils par case de la tuile de {COTE_TUILE} x {COTE_TUILE}, dans l'ordre du C."
        )?;
        writeln!(s)?;
        constante(
            &mut s,
            "CC1",
            "Les seuils du mode `cupsCompression` = 1 (600 x 600) : `m12w_seuils_cc1`.",
            &t.cc1,
        )?;
        writeln!(s)?;
        constante(
            &mut s,
            "CC401",
            "Les seuils du mode `cupsCompression` = 401 (600 x 400) : `m12w_seuils_cc401`.",
            &t.cc401,
        )
    })();
    fini.map_err(|e| format!("écriture du texte généré impossible : {e}"))?;
    Ok(s)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::c_source::lire_tuiles;

    const TABLES_C: &str = include_str!("../../../src/halftone_tables.c");
    const TABLES_H: &str = include_str!("../../../src/halftone_tables.h");

    #[test]
    fn la_generation_est_deterministe_et_porte_les_deux_tableaux() -> Result<(), String> {
        let t = lire_tuiles(TABLES_C, TABLES_H)?;
        let a = generer(&t)?;
        assert_eq!(a, generer(&t)?);
        assert!(a.contains("pub const CC1: [[[u8; 3]; 12]; 12] = ["));
        assert!(a.contains("pub const CC401: [[[u8; 3]; 12]; 12] = ["));
        assert!(a.contains("[17, 14, 11], [46, 39, 31]"));
        assert_eq!(a.matches("#[rustfmt::skip]").count(), 2);
        assert_eq!(a.matches("// y = ").count(), 24);
        assert!(a.ends_with("];\n"));
        Ok(())
    }

    #[test]
    fn un_seuil_change_dans_le_c_change_le_fichier() -> Result<(), String> {
        let avant = generer(&lire_tuiles(TABLES_C, TABLES_H)?)?;
        let modifie = TABLES_C.replace("{17, 14, 11}", "{17, 14, 12}");
        assert_ne!(modifie, TABLES_C);
        let apres = generer(&lire_tuiles(&modifie, TABLES_H)?)?;
        assert_ne!(avant, apres);
        Ok(())
    }
}
