//! Le travail : ce que dit la ligne de commande de cupsd (titre, options) combiné au PPD, avant toute page. Miroir de `src/job.c`.
//! C'est ici, et nulle part ailleurs, que les options du travail deviennent des octets PJL (docs/FORMAT-ZJS-M12W.md §6).
//!
//! Trois choses sortent d'un travail : le titre assaini ([`crate::pjl::assainir_titre`]), les lignes de réglage PJL (une par option
//! du PPD, dans l'ordre du PPD, chacune développée puis RE-vérifiée : un gabarit à spécificateurs tous connus peut quand même écrire
//! du PJL qui n'est pas un réglage de ce travail, `@PJL EOJ%n@PJL JOB NAME=X%n` passait avant la revue du 23/10), et deux
//! drapeaux lus dans les options (`EconoMode`, `sides`).
//!
//! Une valeur d'option qui n'est pas un choix du PPD n'est pas un échec : un AVERTISSEMENT et le choix par défaut du PPD (le travail
//! est imprimable, docs §6). Un gabarit refusé, ou des réglages qui dépassent [`REGLAGES_PJL_MAX`], refusent le travail ENTIER, avec
//! une ligne `ERROR:` qui dit quelle option.
//!
//! Les lignes de journal (`WARNING:`, `ERROR:`) que le C écrit sur stderr sont ici RENDUES à l'appelant, une par appel de `journal`,
//! complètes (préfixe, texte assaini, `\n`) : le différentiel les compare octet pour octet, et le binaire les écrira sur stderr. Ce
//! module n'écrit nulle part.
//!
//! Différence de type avec le C : `m12w_job_make(…, NULL, …)` et `m12w_job_make(…, &ppd, NULL)` rendaient `M12W_E_ARG` ; une
//! référence n'est jamais nulle, ces cas n'existent pas ici (`tests/unit/test_job.c` les garde côté C). Il n'y a pas de
//! `m12w_job_free` : un refus ne laisse rien à libérer (le [`Result`] ne porte pas de travail), un succès libère en sortant de portée.

use crate::erreurs::Erreur;
use crate::journal::{Niveau, ligne};
use crate::options::Options;
use crate::pjl;
use crate::ppd::Ppd;
use crate::tampon::Tampon;

/// Octets des lignes `@PJL SET …` développées, toutes options ensemble (`M12W_PJL_SETTINGS_MAX`).
pub const REGLAGES_PJL_MAX: usize = 4096;

/// Un travail prêt à être émis.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Travail {
    /// Le titre assaini (255 octets au plus, aucun contrôle).
    pub titre: Vec<u8>,
    /// Les lignes de réglage PJL, chacune terminée par CR LF, dans l'ordre du PPD.
    pub reglages_pjl: Vec<u8>,
    /// Valeur d'`ECONOMODE` : vrai si l'option `EconoMode` est présente et différente de `false` (sans égard à la casse). Mesuré :
    /// indépendant du PPD.
    pub econo: bool,
    /// `sides=two-sided-long-edge|short-edge` : recto-verso MANUEL (la PAUSE du flux, docs §6). Bord long et bord court donnent le
    /// même flux.
    pub duplex_manuel: bool,
}

/// Construit le travail de `titre` et `options` (la chaîne de cupsd, `argv[5]`, analysée comme `cupsParseOptions` : citations,
/// `no<option>`) pour `ppd`. `titre` et `options` se lisent comme des chaînes C (un NUL les coupe).
///
/// `journal` reçoit chaque ligne que le C aurait écrite sur stderr, complète, dans l'ordre. Elle est appelée avant le retour, y
/// compris pour un travail refusé.
///
/// # Errors
/// [`Erreur::Ppd`] si un gabarit est refusé (spécificateur inconnu, contrôle, ou ce qu'il écrit n'est pas une ligne `@PJL SET`) ;
/// [`Erreur::NoMem`] si les réglages dépassent [`REGLAGES_PJL_MAX`] ou si une allocation est refusée. Dans tous les cas la ligne
/// `ERROR:` qui nomme l'option est partie avant, et rien n'est rendu.
pub fn creer(
    titre: &[u8],
    options: &[u8],
    ppd: &Ppd,
    journal: &mut impl FnMut(&[u8]),
) -> Result<Travail, Erreur> {
    let titre = pjl::assainir_titre(titre);
    let options = Options::analyser(options)?;
    let mut reglages = Tampon::new(REGLAGES_PJL_MAX);
    for o in &ppd.pjl {
        let nom = o.nom.as_bytes();
        let voulu = options.valeur(nom);
        let choix = voulu.and_then(|v| o.trouver_choix(v));
        if let (Some(v), None) = (voulu, choix) {
            let message = [
                nom,
                ": valeur « ".as_bytes(),
                v,
                " » inconnue du PPD, choix par défaut « ".as_bytes(),
                o.defaut.as_bytes(),
                " »".as_bytes(),
            ]
            .concat();
            journal(&ligne(Niveau::Avertissement, &message));
        }
        let avant = reglages.len();
        let resultat = pjl::developper(
            &o.gabarit,
            choix.unwrap_or(o.defaut.as_str()).as_bytes(),
            &mut reglages,
        )
        .and_then(|()| pjl::verifier_reglages(reglages.octets().get(avant..).unwrap_or_default()));
        match resultat {
            Ok(()) => {}
            Err(Erreur::Ppd) => {
                let message = [nom, ": gabarit *cupsPJL refusé".as_bytes()].concat();
                journal(&ligne(Niveau::Erreur, &message));
                return Err(Erreur::Ppd);
            }
            Err(Erreur::NoMem) => {
                let message = [
                    nom,
                    ": les réglages PJL dépassent ".as_bytes(),
                    REGLAGES_PJL_MAX.to_string().as_bytes(),
                    " octets".as_bytes(),
                ]
                .concat();
                journal(&ligne(Niveau::Erreur, &message));
                return Err(Erreur::NoMem);
            }
            Err(autre) => return Err(autre),
        }
    }
    let econo = options
        .valeur(b"EconoMode")
        .is_some_and(|v| !v.eq_ignore_ascii_case(b"false"));
    let duplex_manuel = options.valeur(b"sides").is_some_and(|v| {
        v.eq_ignore_ascii_case(b"two-sided-long-edge")
            || v.eq_ignore_ascii_case(b"two-sided-short-edge")
    });
    Ok(Travail {
        titre,
        reglages_pjl: reglages.into_octets(),
        econo,
        duplex_manuel,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ppd;

    const HP: &str = "\
*cupsPJL pjlDensity: \"@PJL SET DENSITY = %s%n\"\n\
*cupsPJL pjlJamRecovery: \"@PJL SET JAMRECOVERY = %?False:OFF;%?True:AUTO;%n\"\n\
*OpenUI *pjlDensity/Print Density: PickOne\n\
*DefaultpjlDensity: 3\n\
*pjlDensity 1/1: \"\"\n*pjlDensity 2/2: \"\"\n*pjlDensity 3/3: \"\"\n*pjlDensity 4/4: \"\"\n*pjlDensity 5/5: \"\"\n\
*CloseUI: *pjlDensity\n\
*OpenUI *pjlJamRecovery/Jam Recovery: Boolean\n\
*DefaultpjlJamRecovery: False\n\
*pjlJamRecovery True/Yes: \"\"\n*pjlJamRecovery False/No: \"\"\n\
*CloseUI: *pjlJamRecovery\n";

    const DEFAUTS: &[u8] = b"@PJL SET DENSITY = 3\r\n@PJL SET JAMRECOVERY = OFF\r\n";

    fn hp() -> Result<Ppd, Erreur> {
        ppd::analyser(HP.as_bytes())
    }

    /// Le travail de ces options pour le PPD de HP, et les lignes de journal écrites.
    fn travail(titre: &[u8], options: &[u8]) -> Result<(Travail, Vec<Vec<u8>>), Erreur> {
        let mut lignes = Vec::new();
        let t = creer(titre, options, &hp()?, &mut |l: &[u8]| {
            lignes.push(l.to_vec())
        })?;
        Ok((t, lignes))
    }

    fn reglages(options: &[u8]) -> Result<Vec<u8>, Erreur> {
        Ok(travail(b"t", options)?.0.reglages_pjl)
    }

    #[test]
    fn les_valeurs_par_defaut_du_ppd() -> Result<(), Erreur> {
        let (t, lignes) = travail(b"titre", b"")?;
        assert_eq!(t.reglages_pjl, DEFAUTS);
        assert_eq!(t.titre, b"titre");
        assert!(!t.econo && !t.duplex_manuel);
        assert!(lignes.is_empty());
        // Un titre vide, des options vides : les memes valeurs par defaut.
        assert_eq!(travail(b"", b"")?.0.titre, b"");
        Ok(())
    }

    #[test]
    fn les_options_pjl_choisissent_parmi_les_choix_du_ppd() -> Result<(), Erreur> {
        assert_eq!(
            reglages(b"pjlDensity=5")?,
            b"@PJL SET DENSITY = 5\r\n@PJL SET JAMRECOVERY = OFF\r\n"
        );
        assert_eq!(
            reglages(b"pjlJamRecovery=True pjlDensity=1")?,
            b"@PJL SET DENSITY = 1\r\n@PJL SET JAMRECOVERY = AUTO\r\n"
        );
        // Le choix est insensible a la casse.
        assert_eq!(
            reglages(b"pjlJamRecovery=true")?,
            b"@PJL SET DENSITY = 3\r\n@PJL SET JAMRECOVERY = AUTO\r\n"
        );
        // `no<option>` : la valeur `false`, qui n'est pas un choix de pjlDensity, et qui est `False` de pjlJamRecovery.
        assert_eq!(reglages(b"nopjlJamRecovery")?, DEFAUTS);
        // Citations.
        assert_eq!(
            reglages(b"pjlDensity='4' foo='a b c'")?,
            b"@PJL SET DENSITY = 4\r\n@PJL SET JAMRECOVERY = OFF\r\n"
        );
        Ok(())
    }

    #[test]
    fn une_valeur_inconnue_du_ppd_est_un_avertissement_pas_un_echec() -> Result<(), Erreur> {
        let (t, lignes) = travail(b"t", b"pjlDensity=9")?;
        assert_eq!(t.reglages_pjl, DEFAUTS);
        assert_eq!(
            lignes,
            [
                "WARNING: pjlDensity: valeur « 9 » inconnue du PPD, choix par défaut « 3 »\n"
                    .as_bytes()
                    .to_vec()
            ]
        );
        // Une valeur vide n'est pas un choix non plus.
        let (t, lignes) = travail(b"t", b"pjlDensity=")?;
        assert_eq!(t.reglages_pjl, DEFAUTS);
        assert_eq!(lignes.len(), 1);
        Ok(())
    }

    #[test]
    fn l_injection_par_la_valeur_n_ecrit_jamais_le_texte_recu() -> Result<(), Erreur> {
        // Seul un choix du PPD est ecrit.
        let (t, lignes) = travail(b"t", b"pjlDensity=3\\ \\@PJL\\ JOB\\ NAME=pirate")?;
        assert_eq!(t.reglages_pjl, DEFAUTS);
        assert_eq!(lignes.len(), 1, "la valeur inconnue est signalee");
        // Le message du journal est assaini aussi : aucune ligne de journal ne s'est fabriquee dans la valeur.
        assert!(
            lignes
                .iter()
                .all(|l| l.iter().filter(|&&c| c == b'\n').count() == 1)
        );
        Ok(())
    }

    #[test]
    fn econo_est_present_et_different_de_false() -> Result<(), Erreur> {
        for o in [
            &b"EconoMode"[..],
            b"EconoMode=true",
            b"EconoMode=True",
            b"EconoMode=1",
            b"EconoMode=on",
            b"EconoMode=oui",
            b"EconoMode=",
            b"EconoMode=FALSEE",
            // Le nom d'option ne compte pas la casse.
            b"econoMode=true",
        ] {
            assert!(travail(b"t", o)?.0.econo, "{}", String::from_utf8_lossy(o));
        }
        for o in [
            &b"EconoMode=false"[..],
            b"EconoMode=False",
            b"EconoMode=FALSE",
            b"noEconoMode",
            b"",
        ] {
            assert!(!travail(b"t", o)?.0.econo, "{}", String::from_utf8_lossy(o));
        }
        Ok(())
    }

    #[test]
    fn le_recto_verso_manuel_vient_de_sides_seulement() -> Result<(), Erreur> {
        for o in [
            &b"sides=two-sided-long-edge"[..],
            b"sides=two-sided-short-edge",
            b"sides=TWO-SIDED-LONG-EDGE",
        ] {
            assert!(travail(b"t", o)?.0.duplex_manuel);
        }
        assert!(!travail(b"t", b"sides=one-sided")?.0.duplex_manuel);
        // `Duplex=` du PPD n'a aucun effet sur le flux (docs §6) : ce n'est pas un recto-verso manuel.
        assert!(!travail(b"t", b"Duplex=DuplexNoTumble")?.0.duplex_manuel);
        Ok(())
    }

    #[test]
    fn le_titre_est_assaini() -> Result<(), Erreur> {
        let (t, _) = travail(b"a\r\n@PJL SET DENSITY = 5\r\n", b"")?;
        assert!(!t.titre.contains(&b'\r') && !t.titre.contains(&b'\n'));
        Ok(())
    }

    /// Un PPD d'une seule option `a`, dont le gabarit est `gabarit`.
    fn ppd_a(gabarit: &str) -> Result<Ppd, Erreur> {
        ppd::analyser(format!("*cupsPJL a: \"{gabarit}\"\n*Defaulta: 1\n*a 1/1: \"\"\n").as_bytes())
    }

    #[test]
    fn un_gabarit_qui_n_ecrit_pas_un_reglage_refuse_le_travail_entier() -> Result<(), Erreur> {
        // Revue Codex du 23/10 : `@PJL EOJ%n@PJL JOB NAME=INJECTED%n` n'a que des specificateurs connus et passait.
        for g in [
            "@PJL EOJ%n@PJL JOB NAME=INJECTED%n",
            "@PJL SET A = %s%n@PJL EOJ%n",
            "@PJL DEFAULT A = %s%n",
            // Sans fin de ligne, il se collerait au ENTER LANGUAGE du preambule.
            "@PJL SET A = %s",
            "@PJL SET A = %s%n%n",
            "%n",
        ] {
            let mut lignes = Vec::new();
            let e = creer(b"t", b"", &ppd_a(g)?, &mut |l: &[u8]| {
                lignes.push(l.to_vec())
            });
            assert_eq!(e, Err(Erreur::Ppd), "{g}");
            assert_eq!(
                lignes,
                [b"ERROR: a: gabarit *cupsPJL refus\xc3\xa9\n".to_vec()]
            );
        }
        // Un specificateur inconnu.
        assert_eq!(
            creer(b"t", b"", &ppd_a("@PJL SET A = %z")?, &mut |_: &[u8]| {}),
            Err(Erreur::Ppd)
        );
        Ok(())
    }

    #[test]
    fn des_reglages_trop_longs_refusent_le_travail() -> Result<(), Erreur> {
        // 127 `%s` avec un choix de 47 caracteres : 6 Kio, plus que le plafond.
        let choix = "c".repeat(47);
        let gabarit = "%s".repeat(127);
        let ppd = ppd::analyser(
            format!("*cupsPJL a: \"{gabarit}\"\n*Defaulta: {choix}\n*a {choix}/x: \"\"\n")
                .as_bytes(),
        )?;
        let mut lignes = Vec::new();
        let e = creer(b"t", b"", &ppd, &mut |l: &[u8]| lignes.push(l.to_vec()));
        assert_eq!(e, Err(Erreur::NoMem));
        assert_eq!(
            lignes,
            [b"ERROR: a: les r\xc3\xa9glages PJL d\xc3\xa9passent 4096 octets\n".to_vec()]
        );
        Ok(())
    }

    #[test]
    fn un_ppd_sans_gabarit_donne_des_reglages_vides() -> Result<(), Erreur> {
        let t = creer(b"t", b"EconoMode", &ppd::analyser(b"")?, &mut |_: &[u8]| {})?;
        assert!(t.reglages_pjl.is_empty());
        assert!(t.econo);
        Ok(())
    }

    #[test]
    fn les_chaines_c_sont_coupees_au_nul() -> Result<(), Erreur> {
        let (t, _) = travail(b"ab\0cd", b"EconoMode\0sides=two-sided-long-edge")?;
        assert_eq!(t.titre, b"ab");
        assert!(t.econo && !t.duplex_manuel);
        Ok(())
    }
}
