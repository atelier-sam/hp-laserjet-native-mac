//! Lecteur PPD MINIMAL : on ne lit que ce que HP lit pour la M12w, et rien d'autre. Miroir de `src/ppdmin.c`, mêmes
//! acceptations, mêmes refus (mêmes codes, dans le même ordre), mêmes valeurs extraites.
//!
//! ```text
//! *cupsPJL <option>: "<gabarit>"        le gabarit PJL de l'option
//! *Default<option>: <choix>             le choix par défaut
//! *<option> <choix>[/texte]: "..."      un choix valide
//! ```
//!
//! POURQUOI pas l'API `ppd*` de libcups : dépréciée en CUPS 2.x, sortie de libcups en CUPS 3. Le fichier est une entrée à
//! borner même s'il vient du PPD de la file : un PPD abîmé ne doit ni boucler ni déborder. Deux passes, comme le C :
//! la première lit les `*cupsPJL` (dans l'ordre du fichier, c'est l'ordre des lignes du flux), la seconde relit tout le
//! texte pour CHAQUE option et lui attache son défaut et ses choix, dans l'ordre des options.
//!
//! Le C n'écrit aucun message de refus ici : `ppdmin.c` rend un code, et `main.c` écrit `PPD « chemin » : <texte du
//! code>`. Le « message » de ce module est donc le code et le texte de [`Erreur`], les mêmes que `m12w_strerror`.
//!
//! Mémoire (R13) : les seules allocations de ce module sont bornées par des constantes (ligne 4096 octets, gabarit 255,
//! 8 options, 16 choix), sauf la lecture du fichier ([`charger`]), dont le tampon de 1 Mio passe par `try_reserve`.

use crate::erreurs::Erreur;
use std::fs::File;
use std::io::Read;
use std::path::Path;

/// Taille maximale du fichier : 1 Mio (celui de HP fait 70 Ko).
pub const OCTETS_MAX: usize = 1 << 20;
/// Octets d'une ligne, terminateur compris : au-delà, la fin de la ligne est ignorée.
pub const LIGNE_MAX: usize = 4096;
/// Options à gabarit PJL.
pub const PJL_MAX: usize = 8;
/// Choix retenus par option.
pub const CHOIX_MAX: usize = 16;
/// Octets d'un nom d'option ou de choix, terminateur compris (47 caractères utiles).
pub const NOM_MAX: usize = 48;
/// Octets d'un gabarit, terminateur compris (255 caractères utiles).
pub const GABARIT_MAX: usize = 256;

/// Une option à gabarit PJL, avec son défaut et ses choix.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct OptionPjl {
    /// `pjlDensity` : `[A-Za-z0-9_.+-]`, 1 à 47 octets.
    pub nom: String,
    /// `@PJL SET DENSITY = %s%n` : les octets entre le premier et le dernier guillemet de la ligne `*cupsPJL`.
    pub gabarit: Vec<u8>,
    /// Le choix par défaut, dans l'orthographe du PPD.
    pub defaut: String,
    /// Les choix, dans l'ordre du fichier, dans l'orthographe du PPD.
    pub choix: Vec<String>,
}

/// Le sous-ensemble du PPD que le filtre lit.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Ppd {
    /// Dans l'ordre du PPD : c'est l'ordre des lignes dans le flux.
    pub pjl: Vec<OptionPjl>,
}

impl OptionPjl {
    /// Le choix dont le nom égale `valeur` (sans égard à la casse ASCII), dans l'orthographe du PPD ; `None` sinon.
    /// `valeur` se lit comme une chaîne C : un NUL la coupe.
    #[must_use]
    pub fn trouver_choix(&self, valeur: &[u8]) -> Option<&str> {
        let valeur = crate::jusqu_au_nul(valeur);
        self.choix
            .iter()
            .find(|c| c.as_bytes().eq_ignore_ascii_case(valeur))
            .map(String::as_str)
    }
}

/// Un nom d'option ou de choix : `[A-Za-z0-9_.+-]`, 1 à 47 octets. Ces valeurs finissent dans le flux PJL (`%s`) : tout autre
/// caractère (guillemet, retour à la ligne, ESC, `%`…) est refusé ici, une fois pour toutes. Rend le nom en `String` (tout
/// jeton accepté est de l'ASCII).
fn jeton(octets: &[u8]) -> Option<String> {
    let n = octets.len();
    if n == 0 || n >= NOM_MAX || !octets.iter().copied().all(octet_de_nom) {
        return None;
    }
    Some(octets.iter().map(|&b| char::from(b)).collect())
}

/// Un octet permis dans un nom d'option ou de choix : `[A-Za-z0-9_.+-]`. La règle est écrite ICI, une seule fois : l'outillage
/// (`cargo xtask`, qui fabrique le PPD et le recoupe avec le C) l'importe au lieu de la recopier (R7).
#[must_use]
pub const fn octet_de_nom(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'+' | b'-')
}

/// Les lignes du texte : fin de ligne LF, CRLF ou CR seul ; une ligne plus longue que [`LIGNE_MAX`] est tronquée (le reste est
/// lu et jeté) ; un NUL du fichier est rendu par une espace (une ligne = une chaîne C).
struct Lignes<'a> {
    texte: &'a [u8],
    pos: usize,
}

impl<'a> Lignes<'a> {
    const fn nouveau(texte: &'a [u8]) -> Self {
        Self { texte, pos: 0 }
    }

    /// Place la ligne suivante dans `ligne` ; `false` s'il n'y en a plus.
    fn suivante(&mut self, ligne: &mut Vec<u8>) -> bool {
        if self.pos >= self.texte.len() {
            return false;
        }
        ligne.clear();
        while let Some(&b) = self.texte.get(self.pos) {
            if b == b'\n' || b == b'\r' {
                break;
            }
            // `n + 1 < cap` du C : au plus LIGNE_MAX - 1 octets utiles, le dernier octet du tampon est le terminateur.
            if ligne.len() < LIGNE_MAX.saturating_sub(1) {
                ligne.push(if b == 0 { b' ' } else { b });
            }
            self.pos = self.pos.saturating_add(1);
        }
        if self.texte.get(self.pos) == Some(&b'\r') {
            self.pos = self.pos.saturating_add(1);
        }
        if self.texte.get(self.pos) == Some(&b'\n') {
            self.pos = self.pos.saturating_add(1);
        }
        true
    }
}

fn sauter_blancs(s: &[u8]) -> &[u8] {
    let n = s.iter().take_while(|&&b| b == b' ' || b == b'\t').count();
    s.get(n..).unwrap_or_default()
}

/// Longueur du mot qui commence en `s` : jusqu'à une espace, une tabulation, `/`, `:` ou la fin de ligne.
fn longueur_mot(s: &[u8]) -> usize {
    s.iter()
        .take_while(|&&b| !matches!(b, b' ' | b'\t' | b'/' | b':'))
        .count()
}

/// Passe 1 : `*cupsPJL <option>: "<gabarit>"` → une entrée de `ppd.pjl`, dans l'ordre du fichier.
fn lire_cups_pjl(ligne: &[u8], ppd: &mut Ppd) -> Result<(), Erreur> {
    let apres = ligne.get(b"*cupsPJL".len()..).unwrap_or_default();
    let debut_nom = sauter_blancs(apres);
    let nlen = longueur_mot(debut_nom);
    let nom_octets = debut_nom.get(..nlen).unwrap_or_default();
    let nom = jeton(nom_octets).ok_or(Erreur::Ppd)?;
    if ppd.pjl.iter().any(|o| o.nom.as_bytes() == nom_octets) {
        return Err(Erreur::Ppd); // deux gabarits pour la même option
    }
    if ppd.pjl.len() >= PJL_MAX {
        return Err(Erreur::Range);
    }
    let p = sauter_blancs(debut_nom.get(nlen..).unwrap_or_default());
    let Some((&b':', apres_deux_points)) = p.split_first() else {
        return Err(Erreur::Ppd);
    };
    let p = sauter_blancs(apres_deux_points);
    let dernier = p.iter().rposition(|&b| b == b'"');
    let (Some(&b'"'), Some(dernier)) = (p.first(), dernier) else {
        return Err(Erreur::Ppd);
    };
    if dernier == 0 {
        return Err(Erreur::Ppd); // un seul guillemet : le gabarit n'est pas refermé
    }
    // Entre le premier et le dernier guillemet ; `dernier >= 1` ici.
    let gabarit = p.get(1..dernier).unwrap_or_default();
    if gabarit.len() >= GABARIT_MAX {
        return Err(Erreur::Range);
    }
    ppd.pjl.push(OptionPjl {
        nom,
        gabarit: gabarit.to_vec(),
        defaut: String::new(),
        choix: Vec::new(),
    });
    Ok(())
}

/// Passe 2, pour l'option `o` : `*Default<option>: <choix>` et `*<option> <choix>[/texte]: "..."`.
fn lire_ligne_option(ligne: &[u8], o: &mut OptionPjl) -> Result<(), Erreur> {
    let nom = o.nom.as_bytes();
    if let Some(reste) = ligne
        .strip_prefix(b"*Default")
        .and_then(|r| r.strip_prefix(nom))
        .and_then(|r| r.strip_prefix(b":"))
    {
        let v = sauter_blancs(reste);
        let vlen = longueur_mot(v);
        o.defaut = jeton(v.get(..vlen).unwrap_or_default()).ok_or(Erreur::Ppd)?;
        return Ok(());
    }
    if let Some(reste) = ligne.strip_prefix(b"*").and_then(|r| r.strip_prefix(nom))
        && matches!(reste.first(), Some(b' ' | b'\t'))
    {
        let c = sauter_blancs(reste);
        let clen = longueur_mot(c);
        let choix = jeton(c.get(..clen).unwrap_or_default()).ok_or(Erreur::Ppd)?;
        if o.choix.len() >= CHOIX_MAX {
            return Err(Erreur::Range);
        }
        o.choix.push(choix);
    }
    Ok(())
}

/// Lit un PPD en mémoire (`m12w_ppd_parse`).
///
/// # Errors
/// - `Erreur::Range` : fichier de plus de [`OCTETS_MAX`], plus de [`PJL_MAX`] options ou de [`CHOIX_MAX`] choix, gabarit trop long ;
/// - `Erreur::Ppd` : nom ou choix hors `[A-Za-z0-9_.+-]`, option en double, sans choix ou sans défaut valide, gabarit mal formé.
pub fn analyser(texte: &[u8]) -> Result<Ppd, Erreur> {
    if texte.len() > OCTETS_MAX {
        return Err(Erreur::Range);
    }
    let mut ppd = Ppd::default();
    let mut ligne = Vec::with_capacity(LIGNE_MAX);
    let mut lignes = Lignes::nouveau(texte);
    while lignes.suivante(&mut ligne) {
        let est_gabarit =
            ligne.starts_with(b"*cupsPJL") && matches!(ligne.get(8), Some(b' ' | b'\t'));
        if est_gabarit {
            lire_cups_pjl(&ligne, &mut ppd)?;
        }
    }
    for o in &mut ppd.pjl {
        let mut lignes = Lignes::nouveau(texte);
        while lignes.suivante(&mut ligne) {
            lire_ligne_option(&ligne, o)?;
        }
        // Un défaut absent des choix, ou une option sans choix, ferait écrire au hasard : refus plutôt que deviner.
        if o.choix.is_empty()
            || o.defaut.is_empty()
            || o.trouver_choix(o.defaut.as_bytes()).is_none()
        {
            return Err(Erreur::Ppd);
        }
    }
    Ok(ppd)
}

/// Lit le PPD d'un fichier (`m12w_ppd_load`) : au plus [`OCTETS_MAX`] + 1 octets sont lus, un fichier plus gros est refusé
/// par [`analyser`] (`Range`).
///
/// # Errors
/// `Erreur::Io` (fichier illisible), `Erreur::NoMem` (tampon refusé, R13), puis les erreurs de [`analyser`].
pub fn charger(chemin: &Path) -> Result<Ppd, Erreur> {
    let fichier = File::open(chemin).map_err(|_| Erreur::Io)?;
    let plafond = OCTETS_MAX.saturating_add(1);
    let mut texte: Vec<u8> = Vec::new();
    texte
        .try_reserve_exact(plafond)
        .map_err(|_| Erreur::NoMem)?;
    let limite = u64::try_from(plafond).map_err(|_| Erreur::Range)?;
    fichier
        .take(limite)
        .read_to_end(&mut texte)
        .map_err(|_| Erreur::Io)?;
    analyser(&texte)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Le sous-ensemble du PPD de la M12w que le filtre lit : la copie exacte de `tests/unit/hp_ppd.h`.
    const HP: &str = "*PPD-Adobe: \"4.3\"\n\
*cupsPJL pjlDensity: \"@PJL SET DENSITY = %s%n\"\n\
*cupsPJL pjlJamRecovery: \"@PJL SET JAMRECOVERY = %?False:OFF;%?True:AUTO;%n\"\n\
*OpenUI *pjlDensity/Print Density: PickOne\n\
*OrderDependency: 10 AnySetup *pjlDensity\n\
*DefaultpjlDensity: 3\n\
*pjlDensity 1/1: \"\"\n*pjlDensity 2/2: \"\"\n*pjlDensity 3/3: \"\"\n*pjlDensity 4/4: \"\"\n*pjlDensity 5/5: \"\"\n\
*CloseUI: *pjlDensity\n\
*OpenUI *pjlJamRecovery/Jam Recovery: Boolean\n\
*DefaultpjlJamRecovery: False\n\
*pjlJamRecovery True/Yes: \"\"\n*pjlJamRecovery False/No: \"\"\n\
*CloseUI: *pjlJamRecovery\n";

    fn lire(s: &str) -> Result<Ppd, Erreur> {
        analyser(s.as_bytes())
    }

    /// La `i`-ième option, sans indexer (la barre du dépôt interdit `[]`, même dans un test).
    fn option(p: &Ppd, i: usize) -> Result<&OptionPjl, Erreur> {
        p.pjl.get(i).ok_or(Erreur::Arg)
    }

    #[test]
    fn le_sous_ensemble_hp_se_lit() -> Result<(), Erreur> {
        let p = lire(HP)?;
        assert_eq!(p.pjl.len(), 2);
        let (d, j) = (option(&p, 0)?, option(&p, 1)?);
        assert_eq!(d.nom, "pjlDensity");
        assert_eq!(d.gabarit, b"@PJL SET DENSITY = %s%n");
        assert_eq!(d.defaut, "3");
        assert_eq!(d.choix, ["1", "2", "3", "4", "5"]);
        assert_eq!(j.nom, "pjlJamRecovery");
        assert_eq!(j.defaut, "False");
        assert_eq!(j.choix, ["True", "False"]);
        assert_eq!(
            j.gabarit,
            b"@PJL SET JAMRECOVERY = %?False:OFF;%?True:AUTO;%n"
        );
        // l'orthographe du PPD est rendue, la casse de la demande est ignorée
        assert_eq!(j.trouver_choix(b"true"), Some("True"));
        assert_eq!(d.trouver_choix(b"6"), None);
        assert_eq!(d.trouver_choix(b""), None);
        Ok(())
    }

    #[test]
    fn les_fins_de_ligne_crlf_et_cr_seul() -> Result<(), Erreur> {
        let crlf = HP.replace('\n', "\r\n");
        assert_eq!(lire(&crlf)?.pjl.len(), 2);
        let cr = HP.replace('\n', "\r");
        let p = lire(&cr)?;
        assert_eq!(p.pjl.len(), 2);
        assert_eq!(option(&p, 0)?.choix.len(), 5);
        Ok(())
    }

    #[test]
    fn sans_gabarit_pjl_le_ppd_est_valide_et_vide() -> Result<(), Erreur> {
        assert_eq!(
            lire("*PPD-Adobe: \"4.3\"\n*DefaultPageSize: A4\n")?
                .pjl
                .len(),
            0
        );
        assert_eq!(lire("")?.pjl.len(), 0);
        Ok(())
    }

    #[test]
    fn l_ordre_du_fichier_ne_change_pas_le_resultat() -> Result<(), Erreur> {
        let p = lire(
            "*DefaultpjlDensity: 2\n*pjlDensity 1/1: \"\"\n*pjlDensity 2/2: \"\"\n\
             *cupsPJL pjlDensity: \"@PJL SET DENSITY = %s%n\"\n",
        )?;
        let o = option(&p, 0)?;
        assert_eq!((o.defaut.as_str(), o.choix.len()), ("2", 2));
        Ok(())
    }

    #[test]
    fn un_nom_plus_long_qui_commence_pareil_n_est_pas_confondu() -> Result<(), Erreur> {
        let p =
            lire("*cupsPJL pjl: \"x%s\"\n*Defaultpjl: a\n*pjl a/a: \"\"\n*pjlDensity 9/9: \"\"\n")?;
        assert_eq!(option(&p, 0)?.choix.len(), 1);
        Ok(())
    }

    #[test]
    fn une_ligne_demesuree_est_ignoree_sans_deborder() -> Result<(), Erreur> {
        let mut t = String::from("*Junk: ");
        t.push_str(&"x".repeat(99_999));
        t.push('\n');
        t.push_str(HP);
        assert_eq!(lire(&t)?.pjl.len(), 2);
        Ok(())
    }

    #[test]
    fn une_ligne_tronquee_a_4095_octets_perd_sa_fin() {
        // le guillemet fermant est au-delà de l'octet 4095 : la ligne tronquée n'a plus de guillemet de fin
        let mut t = String::from("*cupsPJL a: \"");
        t.push_str(&"b".repeat(5000));
        t.push_str("\"\n*Defaulta: 1\n*a 1/1: \"\"\n");
        // tronquée : le seul guillemet restant est l'ouvrant -> refus PPD (et non Range : 4095 > 255 mais le dernier guillemet manque)
        assert_eq!(lire(&t), Err(Erreur::Ppd));
    }

    #[test]
    fn les_refus_ont_le_code_du_c() {
        let cas: [(&str, Erreur); 8] = [
            ("*cupsPJL a: \"%s\"\n*a 1/1: \"\"\n", Erreur::Ppd),
            (
                "*cupsPJL a: \"%s\"\n*Defaulta: 9\n*a 1/1: \"\"\n",
                Erreur::Ppd,
            ),
            ("*cupsPJL a: \"%s\"\n*Defaulta: 1\n", Erreur::Ppd),
            ("*cupsPJL a: \"x\"\n*cupsPJL a: \"y\"\n", Erreur::Ppd),
            ("*cupsPJL a\"b: \"x\"\n", Erreur::Ppd),
            ("*cupsPJL a: x\n", Erreur::Ppd),
            (
                "*cupsPJL a: \"%s\"\n*Defaulta: 1\n*a 1%x/1: \"\"\n",
                Erreur::Ppd,
            ),
            ("*cupsPJL : \"x\"\n", Erreur::Ppd),
        ];
        for (texte, attendu) in cas {
            assert_eq!(lire(texte), Err(attendu), "{texte:?}");
        }
    }

    #[test]
    fn les_plafonds_donnent_range() {
        let gabarit_long = format!("*cupsPJL a: \"{}\"\n", "a".repeat(399));
        assert_eq!(lire(&gabarit_long), Err(Erreur::Range));
        let mut neuf = String::new();
        for i in 0..9 {
            neuf.push_str(&format!("*cupsPJL o{i}: \"x\"\n"));
        }
        assert_eq!(lire(&neuf), Err(Erreur::Range));
        let mut dix_sept = String::from("*cupsPJL a: \"%s\"\n*Defaulta: c0\n");
        for i in 0..17 {
            dix_sept.push_str(&format!("*a c{i}/c: \"\"\n"));
        }
        assert_eq!(lire(&dix_sept), Err(Erreur::Range));
        assert_eq!(analyser(&vec![b'x'; OCTETS_MAX + 1]), Err(Erreur::Range));
    }

    #[test]
    fn le_gabarit_de_255_octets_passe_celui_de_256_non() {
        let ok = format!(
            "*cupsPJL a: \"{}\"\n*Defaulta: 1\n*a 1/1: \"\"\n",
            "a".repeat(255)
        );
        assert!(lire(&ok).is_ok());
        let trop = format!(
            "*cupsPJL a: \"{}\"\n*Defaulta: 1\n*a 1/1: \"\"\n",
            "a".repeat(256)
        );
        assert_eq!(lire(&trop), Err(Erreur::Range));
    }

    #[test]
    fn les_jetons_de_47_octets_passent_ceux_de_48_non() {
        let ok = "n".repeat(47);
        let ppd = format!("*cupsPJL {ok}: \"x\"\n*Default{ok}: 1\n*{ok} 1/1: \"\"\n");
        assert!(lire(&ppd).is_ok());
        let trop = "n".repeat(48);
        assert_eq!(lire(&format!("*cupsPJL {trop}: \"x\"\n")), Err(Erreur::Ppd));
    }

    #[test]
    fn un_nul_du_fichier_devient_une_espace() -> Result<(), Erreur> {
        // « *cupsPJL\0a: ... » : le NUL devient une espace, donc l'en-tête est reconnu
        let mut t = b"*cupsPJL\0a: \"x\"\n*Defaulta: 1\n*a 1/1: \"\"\n".to_vec();
        assert_eq!(analyser(&t)?.pjl.len(), 1);
        // un NUL en tête de ligne devient une espace : la ligne ne commence plus par « *cupsPJL », elle n'est pas lue
        t.insert(0, 0);
        assert_eq!(analyser(&t)?.pjl.len(), 0);
        Ok(())
    }

    #[test]
    fn le_texte_apres_le_dernier_guillemet_est_ignore() -> Result<(), Erreur> {
        let p = lire("*cupsPJL a: \"abc\" ignore \"\n*Defaulta: 1\n*a 1/1: \"\"\n")?;
        assert_eq!(option(&p, 0)?.gabarit, b"abc\" ignore ");
        Ok(())
    }

    #[test]
    fn un_fichier_absent_donne_io_un_dossier_aussi() {
        assert_eq!(charger(Path::new("/nonexistent/x.ppd")), Err(Erreur::Io));
        assert_eq!(charger(Path::new("")), Err(Erreur::Io));
        assert_eq!(charger(Path::new("/")), Err(Erreur::Io));
    }

    #[test]
    fn un_fichier_trop_gros_donne_range() -> Result<(), std::io::Error> {
        let dossier = std::env::temp_dir().join(format!("m12w-core-ppd-{}", std::process::id()));
        std::fs::create_dir_all(&dossier)?;
        let chemin = dossier.join("gros.ppd");
        std::fs::write(&chemin, vec![b'x'; OCTETS_MAX + 10])?;
        let r = charger(&chemin);
        let _ = std::fs::remove_dir_all(&dossier);
        assert_eq!(r, Err(Erreur::Range));
        Ok(())
    }
}
