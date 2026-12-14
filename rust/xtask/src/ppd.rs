//! Génération du PPD à partir des données (`donnees::Donnees`). Fonction PURE : mêmes données, mêmes octets.
//!
//! WHY pas de modèle de fichier à trous : chaque ligne du PPD est écrite ici, avec la raison de sa présence (voir
//! `docs/PPD.md`, qui liste les exigences reprises de l'ancien `packaging/derive-ppd.py`, retiré). Aucun octet du PPD de HP n'est repris :
//! seuls des mots-clés standard Adobe/CUPS et des noms d'options y figurent, avec des libellés écrits pour ce dépôt.

use crate::donnees::{Donnees, GROUPES, Libelle, noms_de_choix};
use std::fmt::Write as _;

/// Champ `*PCFileName`. La spécification PPD (§5.3) l'exige au format 8.3 : `cupstestppd` le signale sinon. Ce n'est PAS le nom
/// du fichier commité (`packaging/m12w-natif.ppd`, voir `verifier::FICHIER_PPD`) : CUPS ne s'en sert pas pour le retrouver.
pub const PC_FILE_NAME: &str = "m12wnat.ppd";
/// Langues déclarées en plus de l'anglais (`*cupsLanguages`). Chacune demande un libellé par enregistrement du fichier de
/// données : ajouter une langue = ajouter une colonne partout, donc passer à `format|2` (voir `docs/PPD.md` §Langues).
pub const LANGUES: [&str; 1] = ["fr"];

/// Un choix prêt à écrire : nom, libellé, charge utile PostScript (peut être vide).
struct ChoixPpd {
    nom: String,
    libelle: Libelle,
    charge: String,
}

/// Une option prête à écrire.
struct OptionPpd<'a> {
    nom: &'a str,
    type_ui: &'a str,
    section: &'a str,
    choix: Vec<ChoixPpd>,
}

fn cherche<'a, T>(liste: &'a [T], ok: impl Fn(&T) -> bool, quoi: &str) -> Result<&'a T, String> {
    liste
        .iter()
        .find(|x| ok(x))
        .ok_or_else(|| format!("{quoi} introuvable"))
}

fn libelle_option<'a>(d: &'a Donnees, nom: &str) -> Result<&'a Libelle, String> {
    Ok(&cherche(
        &d.options,
        |o| o.nom == nom,
        &format!("libellé de l'option {nom}"),
    )?
    .libelle)
}

fn defaut<'a>(d: &'a Donnees, option: &str) -> Result<&'a str, String> {
    // PageRegion n'a pas de défaut propre : il suit PageSize (même liste de formats).
    let cle = if option == "PageRegion" {
        "PageSize"
    } else {
        option
    };
    Ok(&cherche(
        &d.defauts,
        |e| e.option == cle,
        &format!("défaut de {option}"),
    )?
    .choix)
}

fn charge_papier(largeur: u32, hauteur: u32) -> String {
    format!("<</PageSize[{largeur} {hauteur}]/ImagingBBox null>>setpagedevice")
}

fn charge_recto_verso(nom: &str) -> Result<String, String> {
    match nom {
        "None" => Ok("<</Duplex false>>setpagedevice".into()),
        "DuplexNoTumble" => Ok("<</Duplex true/Tumble false>>setpagedevice".into()),
        "DuplexTumble" => Ok("<</Duplex true/Tumble true>>setpagedevice".into()),
        autre => Err(format!(
            "recto-verso : choix « {autre} » sans charge utile connue"
        )),
    }
}

/// Les options dans l'ordre de présentation du PPD.
fn options_ppd(d: &Donnees) -> Result<Vec<OptionPpd<'_>>, String> {
    let papiers = |nom: &'static str| OptionPpd {
        nom,
        type_ui: "PickOne",
        section: "AnySetup",
        choix: d
            .papiers
            .iter()
            .map(|p| ChoixPpd {
                nom: p.choix.clone(),
                libelle: p.libelle.clone(),
                charge: charge_papier(p.largeur, p.hauteur),
            })
            .collect(),
    };
    let simples = |option: &str| -> Vec<(String, Libelle)> {
        d.choix
            .iter()
            .filter(|c| c.option == option)
            .map(|c| (c.nom.clone(), c.libelle.clone()))
            .collect()
    };
    let sans_charge = |nom: &'static str, type_ui: &'static str, section: &'static str| OptionPpd {
        nom,
        type_ui,
        section,
        choix: simples(nom)
            .into_iter()
            .map(|(nom, libelle)| ChoixPpd {
                nom,
                libelle,
                charge: String::new(),
            })
            .collect(),
    };
    let mut recto_verso = Vec::new();
    for (nom, libelle) in simples("Duplex") {
        let charge = charge_recto_verso(&nom)?;
        recto_verso.push(ChoixPpd {
            nom,
            libelle,
            charge,
        });
    }
    Ok(vec![
        papiers("PageSize"),
        papiers("PageRegion"),
        OptionPpd {
            nom: "Duplex",
            type_ui: "PickOne",
            section: "AnySetup",
            choix: recto_verso,
        },
        OptionPpd {
            nom: "InputSlot",
            type_ui: "PickOne",
            section: "AnySetup",
            choix: d
                .bacs
                .iter()
                .map(|b| ChoixPpd {
                    nom: b.choix.clone(),
                    libelle: b.libelle.clone(),
                    charge: format!("<</MediaPosition {}>>setpagedevice", b.position),
                })
                .collect(),
        },
        OptionPpd {
            nom: "MediaType",
            type_ui: "PickOne",
            section: "AnySetup",
            choix: d
                .supports
                .iter()
                .map(|s| ChoixPpd {
                    nom: s.choix.clone(),
                    libelle: s.libelle.clone(),
                    charge: format!("<</MediaType({})/cupsMediaType {}>>setpagedevice", s.choix, s.type_cups),
                })
                .collect(),
        },
        sans_charge("pjlDensity", "PickOne", "AnySetup"),
        sans_charge("pjlJamRecovery", "Boolean", "AnySetup"),
        OptionPpd {
            nom: "Resolutions",
            type_ui: "PickOne",
            section: "AnySetup",
            choix: d
                .resolutions
                .iter()
                .map(|r| ChoixPpd {
                    nom: r.choix.clone(),
                    libelle: r.libelle.clone(),
                    // Gris 8 bits (cupsColorSpace 0 = W) : le seul raster que le filtre accepte (src/page.c).
                    charge: format!(
                        "<</HWResolution[{} {}]/cupsBitsPerColor 8/cupsColorSpace 0/cupsCompression {}>>setpagedevice",
                        r.res_x, r.res_y, r.compression
                    ),
                })
                .collect(),
        },
        // Lue par le filtre dans les options du travail, jamais dans le PPD : DocumentSetup, comme toute case de ce genre.
        sans_charge("EconoMode", "Boolean", "DocumentSetup"),
    ])
}

fn bloc(sortie: &mut String, d: &Donnees, o: &OptionPpd<'_>) -> Result<(), String> {
    let libelle = libelle_option(d, o.nom)?;
    let _ = writeln!(sortie, "*OpenUI *{}/{}: {}", o.nom, libelle.en, o.type_ui);
    let _ = writeln!(sortie, "*OrderDependency: 10 {} *{}", o.section, o.nom);
    let _ = writeln!(sortie, "*Default{}: {}", o.nom, defaut(d, o.nom)?);
    for c in &o.choix {
        let _ = writeln!(
            sortie,
            "*{} {}/{}: \"{}\"",
            o.nom, c.nom, c.libelle.en, c.charge
        );
    }
    let _ = writeln!(sortie, "*CloseUI: *{}", o.nom);
    Ok(())
}

fn trouve<'a, 'b>(options: &'a [OptionPpd<'b>], nom: &str) -> Result<&'a OptionPpd<'b>, String> {
    cherche(options, |o| o.nom == nom, &format!("option {nom}"))
}

/// Un groupe : ouverture, les options nommées (prises dans `options`), fermeture.
fn groupe(
    sortie: &mut String,
    d: &Donnees,
    nom: &str,
    options: &[OptionPpd<'_>],
    noms: &[&str],
) -> Result<(), String> {
    let g = cherche(
        &d.groupes,
        |g| g.nom == nom,
        &format!("libellé du groupe {nom}"),
    )?;
    let _ = writeln!(sortie, "*OpenGroup: {}/{}", g.nom, g.libelle.en);
    for n in noms {
        bloc(sortie, d, trouve(options, n)?)?;
    }
    let _ = writeln!(sortie, "*CloseGroup: {}", g.nom);
    Ok(())
}

/// Le PPD complet. Toute incohérence des données est une erreur (jamais un PPD à moitié écrit).
pub fn generer(d: &Donnees) -> Result<String, String> {
    let mut s = String::new();
    let mut ligne = |t: &str| {
        s.push_str(t);
        s.push('\n');
    };
    ligne("*PPD-Adobe: \"4.3\"");
    ligne(
        "*% GENERE par `cargo xtask ppd` depuis data/options-m12w.txt : ne pas modifier a la main.",
    );
    ligne(
        "*% `cargo xtask verifier` refuse tout ecart avec une regeneration. Exigences et sources : docs/PPD.md.",
    );
    ligne("*FormatVersion: \"4.3\"");
    ligne(&format!("*FileVersion: \"{}\"", d.version));
    ligne("*LanguageVersion: English");
    ligne("*LanguageEncoding: ISOLatin1");
    ligne(&format!("*PCFileName: \"{PC_FILE_NAME}\""));
    ligne(&format!("*Manufacturer: \"{}\"", d.modele.fabricant));
    ligne(&format!("*Product: \"({})\"", d.modele.nom));
    ligne(&format!("*ModelName: \"{}\"", d.modele.nom));
    // Le suffixe de nom de la marque est ce que `est_a_nous` (packaging/lib-m12w.sh) cherche pour reconnaître nos files.
    ligne(&format!(
        "*ShortNickName: \"{} {}\"",
        d.modele.nom_court, d.marque.courte
    ));
    ligne(&format!(
        "*NickName: \"{} {}, {}\"",
        d.modele.nom, d.marque.longue, d.version
    ));
    ligne("*PSVersion: \"(3010.000) 0\"");
    ligne("*LanguageLevel: \"3\"");
    ligne("*ColorDevice: False");
    ligne("*DefaultColorSpace: Gray");
    ligne("*FileSystem: False");
    ligne("*Throughput: \"20\"");
    ligne("*LandscapeOrientation: Plus90");
    ligne(&format!("*1284DeviceID: \"{}\"", d.modele.id1284));
    ligne("*cupsVersion: 1.6");
    // Les copies sont faites par le filtre (nombre de copies dans l'en-tête du raster), pas redoublées par CUPS.
    ligne("*cupsManualCopies: False");
    // Face arrière du recto-verso manuel : celle du moteur (feuille retournée par le haut, mesure du jeu d'or).
    ligne("*cupsBackSide: \"Rotated\"");
    ligne(&format!(
        "*cupsFilter: \"application/vnd.cups-raster 100 {}\"",
        d.filtre
    ));
    ligne(&format!("*cupsLanguages: \"{}\"", LANGUES.join(" ")));
    for p in &d.pjl {
        ligne(&format!("*cupsPJL {}: \"{}\"", p.option, p.gabarit));
    }
    // Contraintes de l'interface : chaque couple dans les deux sens, comme le veut la spécification.
    for i in &d.incompatibilites {
        for a in &i.choix_a {
            for b in &i.choix_b {
                ligne(&format!(
                    "*UIConstraints: *{} {} *{} {}",
                    i.option_b, b, i.option_a, a
                ));
                ligne(&format!(
                    "*UIConstraints: *{} {} *{} {}",
                    i.option_a, a, i.option_b, b
                ));
            }
        }
    }

    let options = options_ppd(d)?;
    for nom in ["PageSize", "PageRegion"] {
        bloc(&mut s, d, trouve(&options, nom)?)?;
    }
    // Géométrie des formats : ImageableArea puis PaperDimension, dans l'ordre des formats.
    let _ = writeln!(s, "*DefaultImageableArea: {}", defaut(d, "PageSize")?);
    for p in &d.papiers {
        let _ = writeln!(
            s,
            "*ImageableArea {}/{}: \"{}\"",
            p.choix, p.libelle.en, p.zone
        );
    }
    let _ = writeln!(s, "*DefaultPaperDimension: {}", defaut(d, "PageSize")?);
    for p in &d.papiers {
        let _ = writeln!(
            s,
            "*PaperDimension {}/{}: \"{}\"",
            p.choix, p.libelle.en, p.dimension
        );
    }
    let libre = d.papier_libre;
    let m = d.marges;
    let _ = writeln!(s, "*MaxMediaWidth: \"{}\"", libre.largeur_max);
    let _ = writeln!(s, "*MaxMediaHeight: \"{}\"", libre.hauteur_max);
    let _ = writeln!(
        s,
        "*HWMargins: {} {} {} {}",
        m.gauche, m.bas, m.droite, m.haut
    );
    // Taille libre : formules PostScript standard de la spécification PPD.
    let _ = writeln!(
        s,
        "*CustomPageSize True: \"pop pop pop <</PageSize[5 -2 roll]/ImagingBBox null>>setpagedevice\""
    );
    let _ = writeln!(
        s,
        "*ParamCustomPageSize Width: 1 points {} {}",
        libre.largeur_min, libre.largeur_max
    );
    let _ = writeln!(
        s,
        "*ParamCustomPageSize Height: 2 points {} {}",
        libre.hauteur_min, libre.hauteur_max
    );
    let _ = writeln!(s, "*ParamCustomPageSize WidthOffset: 3 points 0 0");
    let _ = writeln!(s, "*ParamCustomPageSize HeightOffset: 4 points 0 0");
    let _ = writeln!(s, "*ParamCustomPageSize Orientation: 5 int 0 0");

    for nom in ["Duplex", "InputSlot"] {
        bloc(&mut s, d, trouve(&options, nom)?)?;
    }
    // Groupes de l'interface : le contenu de chacun est fixé ici (le fichier de données ne porte que leurs libellés).
    groupe(&mut s, d, GROUPES[0], &options, &["MediaType"])?;
    groupe(
        &mut s,
        d,
        GROUPES[1],
        &options,
        &["pjlDensity", "pjlJamRecovery"],
    )?;
    groupe(
        &mut s,
        d,
        GROUPES[2],
        &options,
        &["Resolutions", "EconoMode"],
    )?;

    traductions(&mut s, d, &options)?;
    // Garde-fou : tout choix de chaque option est bien dans le PPD (aucune option oubliée par le générateur).
    for o in &options {
        let attendus = noms_de_choix(d, o.nom);
        let ecrits: Vec<String> = o.choix.iter().map(|c| c.nom.clone()).collect();
        if attendus != ecrits {
            return Err(format!(
                "{} : choix écrits {ecrits:?} différents des choix du fichier {attendus:?}",
                o.nom
            ));
        }
    }
    Ok(s)
}

/// Le libellé d'un enregistrement dans une langue déclarée (aujourd'hui `fr` seul : voir `LANGUES`).
fn dans_la_langue<'a>(l: &'a Libelle, langue: &str) -> Result<&'a str, String> {
    match langue {
        "fr" => Ok(&l.fr),
        autre => Err(format!(
            "langue « {autre} » sans colonne dans le fichier de données"
        )),
    }
}

/// Traductions de chaque langue de `LANGUES` : libellés d'options, de groupes et de choix. Complètes par construction
/// (le fichier de données exige les deux langues sur chaque enregistrement) ; `cupstestppd` le recoupe.
fn traductions(s: &mut String, d: &Donnees, options: &[OptionPpd<'_>]) -> Result<(), String> {
    for langue in LANGUES {
        for g in &d.groupes {
            let _ = writeln!(
                s,
                "*{langue}.Translation {}/{}: \"\"",
                g.nom,
                dans_la_langue(&g.libelle, langue)?
            );
        }
        for o in options {
            let libelle = libelle_option(d, o.nom)?;
            let _ = writeln!(
                s,
                "*{langue}.Translation {}/{}: \"\"",
                o.nom,
                dans_la_langue(libelle, langue)?
            );
            for c in &o.choix {
                let _ = writeln!(
                    s,
                    "*{langue}.{} {}/{}: \"\"",
                    o.nom,
                    c.nom,
                    dans_la_langue(&c.libelle, langue)?
                );
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::donnees;

    const FICHIER: &str = include_str!("../../../data/options-m12w.txt");

    #[test]
    fn la_generation_est_deterministe() -> Result<(), String> {
        let d = donnees::lire(FICHIER)?;
        assert_eq!(generer(&d)?, generer(&d)?);
        Ok(())
    }

    #[test]
    fn le_ppd_porte_la_marque_le_filtre_et_le_bac_auto_par_defaut() -> Result<(), String> {
        let ppd = generer(&donnees::lire(FICHIER)?)?;
        assert!(ppd.contains("*NickName: \"HP LaserJet Pro M12w (natif arm64), 1.0\"\n"));
        assert!(ppd.contains("*cupsFilter: \"application/vnd.cups-raster 100 /Library/Printers/pilote-hp-m12w/rastertom12w\"\n"));
        assert!(ppd.contains("*DefaultInputSlot: Auto\n"));
        assert!(ppd.contains("*InputSlot Auto/Automatic: \"<</MediaPosition 7>>setpagedevice\"\n"));
        assert!(
            ppd.contains("*InputSlot Manual/Manual feed: \"<</MediaPosition 4>>setpagedevice\"\n")
        );
        assert!(ppd.contains("*DefaultResolutions: 600x400dpi\n"));
        assert!(ppd.contains("cupsCompression 401>>setpagedevice"));
        Ok(())
    }

    #[test]
    fn le_ppd_n_a_ni_usbink_ni_commandes() -> Result<(), String> {
        let ppd = generer(&donnees::lire(FICHIER)?)?;
        assert!(!ppd.contains("usbink"));
        assert!(!ppd.contains("cupsCommands"));
        assert!(!ppd.contains("vnd.cups-command"));
        Ok(())
    }

    #[test]
    fn les_seize_contraintes_sont_ecrites_dans_les_deux_sens() -> Result<(), String> {
        let ppd = generer(&donnees::lire(FICHIER)?)?;
        let n = ppd
            .lines()
            .filter(|l| l.starts_with("*UIConstraints:"))
            .count();
        assert_eq!(n, 16);
        assert!(ppd.contains("*UIConstraints: *MediaType LabelsPaper *Duplex DuplexTumble\n"));
        assert!(ppd.contains("*UIConstraints: *Duplex DuplexTumble *MediaType LabelsPaper\n"));
        Ok(())
    }

    #[test]
    fn le_ppd_ne_contient_que_de_l_ascii_hors_traductions() -> Result<(), String> {
        let ppd = generer(&donnees::lire(FICHIER)?)?;
        // LanguageEncoding est ISOLatin1 : le texte de base reste ASCII, seules les lignes `*fr.` portent des accents.
        let fautif = ppd
            .lines()
            .find(|l| !l.is_ascii() && !l.starts_with("*fr."));
        assert_eq!(fautif, None);
        Ok(())
    }
}
