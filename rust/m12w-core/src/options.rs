//! La chaîne d'options de cupsd (`argv[5]`), analysée comme `cupsParseOptions` de libcups, et les trois seuls gestes que le
//! filtre fait avec : analyser, consulter une option par son nom (`cupsGetOption`), tout libérer (`cupsFreeOptions`, ici
//! le `Drop`). Ratification D6 de `docs/dev/RUST-ARCHITECTURE.md` : libcups sort du filtre, la grammaire est réécrite ici.
//!
//! L'ORACLE est la VRAIE libcups du système, jouée par `tests/diff/diff_options` (jamais liée au filtre Rust) : le
//! différentiel `cargo xtask differentiel options` compare, octet pour octet, la liste ordonnée `(nom, valeur)` et la
//! valeur de chaque option consultée. Ce qui n'est PAS reproduit, parce que le filtre ne l'exerce jamais : `cupsAddOption`
//! avec un tableau déjà rempli par l'appelant, `cupsRemoveOption` hors alias, `cupsGetIntegerOption`, les collections
//! imbriquées analysées une seconde fois. Ce qui est reproduit l'est à l'octet, y compris ses bizarreries (voir ci-dessous).
//!
//! # La grammaire (telle que le différentiel l'a mesurée)
//! - la chaîne est lue comme une chaîne C : un NUL la coupe ;
//! - `{…}` autour de TOUTE la chaîne est retiré (seulement si le dernier octet est `}` et que la chaîne a plus d'un octet) ;
//! - un nom s'arrête à une espace blanche (` \t\n\v\f\r`), à `=` ou à la fin ; un nom vide arrête TOUTE l'analyse ;
//! - sans `=` : option booléenne, `no<nom>` vaut `<nom>=false` (le préfixe `no` se lit sans égard à la casse), sinon
//!   `<nom>=true` ; `no` seul ne donne rien (nom vide refusé) ;
//! - avec `=` : la valeur va jusqu'à la prochaine espace blanche, avec trois formes de segment : `,` (gardée telle quelle),
//!   texte entre `'…'` ou `"…"` (guillemets retirés, `\` retiré devant l'octet suivant), `{…}` (accolades gardées, profondeur
//!   suivie, `\` retiré devant l'octet suivant) ; en dehors de ces segments, `\` est retiré devant l'octet suivant. Un guillemet
//!   au milieu d'un mot n'est pas un guillemet : seul un début de segment l'est.
//! - le tableau est trié sans égard à la casse (ASCII) ; une option répétée garde son premier nom (sa première casse) et
//!   prend la dernière valeur ; `cupsPrintQuality` et `print-quality` sont des alias qui s'excluent (la plus récente gagne) ;
//!   un nom vide est refusé.
//!
//! # Mémoire (R13)
//! Aucune taille n'est plafonnée artificiellement : le C ne le fait pas, et `argv` est déjà borné par `ARG_MAX` côté
//! système. Mais toute allocation dont la taille vient de la chaîne passe par `try_reserve` : une chaîne de plusieurs Mo
//! qui ne tient pas en mémoire donne `Erreur::NoMem` (un refus propre, journalisable), jamais un abort muet.

use crate::erreurs::Erreur;
use crate::jusqu_au_nul;
use std::cmp::Ordering;

/// Une option : son nom (la casse de sa première apparition) et sa valeur.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entree {
    /// Le nom, sans NUL ni espace blanche ni `=`, jamais vide.
    pub nom: Vec<u8>,
    /// La valeur, peut être vide (`a=`).
    pub valeur: Vec<u8>,
}

/// Les options d'un travail, dans l'ordre de libcups : triées sans égard à la casse.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Options {
    entrees: Vec<Entree>,
}

/// Les blancs de `_cups_isspace`.
const fn est_blanc(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r')
}

/// L'octet tel que `_cups_tolower` le replie : `A`-`Z` en minuscule, le reste inchangé.
const fn replie(b: u8) -> u8 {
    b.to_ascii_lowercase()
}

/// Comparaison des noms de `_cups_strcasecmp` : repli ASCII, puis ordre lexicographique, le plus court d'abord à préfixe
/// égal. Les octets sont comparés comme des `char` SIGNÉS (le `char` de l'ABI Apple), ce qui range les octets 0x80 et plus
/// AVANT les ASCII : l'ordre du tableau, donc de la liste rendue, en dépend. Le différentiel tranche si Apple fait autrement.
fn comparer_noms(a: &[u8], b: &[u8]) -> Ordering {
    let signe = |x: &u8| i8::from_ne_bytes([replie(*x)]);
    a.iter().map(signe).cmp(b.iter().map(signe))
}

/// Réserve de la place pour `n` octets de plus, ou le refus propre de R13.
fn reserver(v: &mut Vec<u8>, n: usize) -> Result<(), Erreur> {
    v.try_reserve(n).map_err(|_| Erreur::NoMem)
}

fn pousser(v: &mut Vec<u8>, b: u8) -> Result<(), Erreur> {
    reserver(v, 1)?;
    v.push(b);
    Ok(())
}

fn copier(octets: &[u8]) -> Result<Vec<u8>, Erreur> {
    let mut v = Vec::new();
    reserver(&mut v, octets.len())?;
    v.extend_from_slice(octets);
    Ok(v)
}

impl Options {
    /// Analyse la chaîne d'options de cupsd (`cupsParseOptions(chaine, 0, &opts)`).
    ///
    /// # Errors
    /// `Erreur::NoMem` si une allocation dont la taille vient de la chaîne est refusée.
    pub fn analyser(chaine: &[u8]) -> Result<Self, Erreur> {
        let mut options = Self::default();
        let mut lecteur = Lecteur::nouveau(jusqu_au_nul(chaine));
        lecteur.sauter_blancs();
        while !lecteur.fini() {
            let nom = lecteur.nom();
            if nom.is_empty() {
                break; // un nom vide arrête TOUTE l'analyse, comme `if (ptr == name) break;`
            }
            lecteur.sauter_blancs();
            if lecteur.pris(b'=') {
                let valeur = lecteur.valeur()?;
                options.ajouter(nom, valeur)?;
            } else if nom.len() >= 2 && nom.get(..2).is_some_and(|d| d.eq_ignore_ascii_case(b"no"))
            {
                options.ajouter(nom.get(2..).unwrap_or_default(), copier(b"false")?)?;
            } else {
                options.ajouter(nom, copier(b"true")?)?;
            }
        }
        Ok(options)
    }

    /// Les options, dans l'ordre de libcups.
    #[must_use]
    pub fn entrees(&self) -> &[Entree] {
        &self.entrees
    }

    /// La valeur de l'option `nom`, sans égard à la casse (`cupsGetOption`).
    #[must_use]
    pub fn valeur(&self, nom: &[u8]) -> Option<&[u8]> {
        let nom = jusqu_au_nul(nom);
        self.entrees
            .iter()
            .find(|e| e.nom.eq_ignore_ascii_case(nom))
            .map(|e| e.valeur.as_slice())
    }

    /// `cupsRemoveOption` : retire l'option de ce nom (sans égard à la casse), si elle y est.
    fn retirer(&mut self, nom: &[u8]) {
        if let Some(i) = self
            .entrees
            .iter()
            .position(|e| e.nom.eq_ignore_ascii_case(nom))
        {
            self.entrees.remove(i);
        }
    }

    /// `cupsAddOption` : insère en gardant le tableau trié, ou remplace la valeur d'une option de même nom (le nom de la
    /// première insertion est conservé). Un nom vide est ignoré. Les alias `cupsPrintQuality` / `print-quality` retirent
    /// l'autre avant d'insérer.
    fn ajouter(&mut self, nom: &[u8], valeur: Vec<u8>) -> Result<(), Erreur> {
        if nom.is_empty() {
            return Ok(());
        }
        if nom.eq_ignore_ascii_case(b"cupsPrintQuality") {
            self.retirer(b"print-quality");
        } else if nom.eq_ignore_ascii_case(b"print-quality") {
            self.retirer(b"cupsPrintQuality");
        }
        match self
            .entrees
            .binary_search_by(|e| comparer_noms(&e.nom, nom))
        {
            Ok(i) => {
                if let Some(e) = self.entrees.get_mut(i) {
                    e.valeur = valeur;
                }
            }
            Err(i) => {
                self.entrees.try_reserve(1).map_err(|_| Erreur::NoMem)?;
                self.entrees.insert(
                    i,
                    Entree {
                        nom: copier(nom)?,
                        valeur,
                    },
                );
            }
        }
        Ok(())
    }
}

/// Le curseur de lecture de la chaîne. Il tient la position `lu` dans `source` ; les retraits de `\` et de guillemets que le C
/// fait en place (`_cups_strcpy`) deviennent ici une copie dans la valeur : ce qui suit le curseur est toujours la fin
/// intacte de la chaîne d'origine, c'est ce que le C voit aussi.
struct Lecteur<'a> {
    source: &'a [u8],
    lu: usize,
}

impl<'a> Lecteur<'a> {
    fn nouveau(source: &'a [u8]) -> Self {
        // `{…}` autour de toute la chaîne : retiré seulement si la chaîne a plus d'un octet et finit par `}`.
        let source = match source {
            [b'{', reste @ .., b'}'] => reste,
            _ => source,
        };
        Self { source, lu: 0 }
    }

    fn courant(&self) -> Option<u8> {
        self.source.get(self.lu).copied()
    }

    fn suivant(&self) -> Option<u8> {
        self.source.get(self.lu.saturating_add(1)).copied()
    }

    fn avancer(&mut self) {
        self.lu = self.lu.saturating_add(1).min(self.source.len());
    }

    const fn fini(&self) -> bool {
        self.lu >= self.source.len()
    }

    fn pris(&mut self, attendu: u8) -> bool {
        let oui = self.courant() == Some(attendu);
        if oui {
            self.avancer();
        }
        oui
    }

    fn sauter_blancs(&mut self) {
        while self.courant().is_some_and(est_blanc) {
            self.avancer();
        }
    }

    /// Le nom : jusqu'à une espace blanche, `=` ou la fin. Vide si la chaîne restante commence par `=`.
    fn nom(&mut self) -> &'a [u8] {
        let debut = self.lu;
        while self.courant().is_some_and(|b| !est_blanc(b) && b != b'=') {
            self.avancer();
        }
        self.source.get(debut..self.lu).unwrap_or_default()
    }

    /// La valeur qui suit un `=` déjà consommé : une suite de segments jusqu'à la prochaine espace blanche, que l'on consomme
    /// avec les blancs qui la suivent.
    fn valeur(&mut self) -> Result<Vec<u8>, Erreur> {
        let mut valeur = Vec::new();
        while let Some(c) = self.courant() {
            if est_blanc(c) {
                break;
            }
            match c {
                b',' => {
                    pousser(&mut valeur, c)?;
                    self.avancer();
                }
                b'\'' | b'"' => self.segment_cite(c, &mut valeur)?,
                b'{' => self.segment_collection(&mut valeur)?,
                _ => self.segment_simple(&mut valeur)?,
            }
        }
        if !self.fini() {
            self.avancer(); // l'espace blanche qui termine la valeur
        }
        self.sauter_blancs();
        Ok(valeur)
    }

    /// `\x` devient `x` quand un octet suit le `\` : renvoie l'octet à garder tel quel, curseur placé APRÈS lui.
    fn octet_echappe(&mut self, c: u8) -> u8 {
        if c == b'\\' && self.suivant().is_some() {
            self.avancer();
            let suivant = self.courant().unwrap_or(c);
            self.avancer();
            suivant
        } else {
            self.avancer();
            c
        }
    }

    /// Texte entre guillemets : le guillemet d'ouverture et celui de fermeture sont retirés, `\x` devient `x`.
    fn segment_cite(&mut self, guillemet: u8, valeur: &mut Vec<u8>) -> Result<(), Erreur> {
        self.avancer(); // le guillemet d'ouverture
        while let Some(c) = self.courant() {
            if c == guillemet {
                break;
            }
            let garde = self.octet_echappe(c);
            pousser(valeur, garde)?;
        }
        if !self.fini() {
            self.avancer(); // le guillemet de fermeture
        }
        Ok(())
    }

    /// Collection `{…}` : les accolades sont gardées, la profondeur suivie, `\x` devient `x` ; un `{` jamais refermé va
    /// jusqu'à la fin de la chaîne.
    fn segment_collection(&mut self, valeur: &mut Vec<u8>) -> Result<(), Erreur> {
        let mut profondeur = 0_usize;
        while let Some(c) = self.courant() {
            if c == b'{' {
                profondeur = profondeur.saturating_add(1);
                pousser(valeur, c)?;
                self.avancer();
            } else if c == b'}' {
                profondeur = profondeur.saturating_sub(1);
                pousser(valeur, c)?;
                self.avancer();
                if profondeur == 0 {
                    break;
                }
            } else {
                let garde = self.octet_echappe(c);
                pousser(valeur, garde)?;
            }
        }
        Ok(())
    }

    /// Mot ordinaire : jusqu'à la prochaine espace blanche, `\x` devient `x` (donc `\ ` garde l'espace dans la valeur).
    fn segment_simple(&mut self, valeur: &mut Vec<u8>) -> Result<(), Erreur> {
        while let Some(c) = self.courant() {
            if est_blanc(c) {
                break;
            }
            let garde = self.octet_echappe(c);
            pousser(valeur, garde)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paires(chaine: &[u8]) -> Result<Vec<(String, String)>, Erreur> {
        Ok(Options::analyser(chaine)?
            .entrees()
            .iter()
            .map(|e| {
                (
                    String::from_utf8_lossy(&e.nom).into_owned(),
                    String::from_utf8_lossy(&e.valeur).into_owned(),
                )
            })
            .collect())
    }

    fn p(liste: &[(&str, &str)]) -> Vec<(String, String)> {
        liste
            .iter()
            .map(|(n, v)| ((*n).to_string(), (*v).to_string()))
            .collect()
    }

    #[test]
    fn une_chaine_vide_ne_donne_rien() -> Result<(), Erreur> {
        assert_eq!(paires(b"")?, p(&[]));
        assert_eq!(paires(b"   \t\n\x0b\x0c\r")?, p(&[]));
        Ok(())
    }

    #[test]
    fn des_paires_simples_sont_triees_sans_egard_a_la_casse() -> Result<(), Erreur> {
        assert_eq!(
            paires(b"pjlJamRecovery=True pjlDensity=1 EconoMode=on")?,
            p(&[
                ("EconoMode", "on"),
                ("pjlDensity", "1"),
                ("pjlJamRecovery", "True")
            ])
        );
        Ok(())
    }

    #[test]
    fn un_booleen_se_lit_true_et_son_contraire_no_false() -> Result<(), Erreur> {
        assert_eq!(
            paires(b"a noc NOd N")?,
            p(&[("a", "true"), ("c", "false"), ("d", "false"), ("N", "true")])
        );
        // « no » seul : nom vide après le préfixe, rien n'est ajouté
        assert_eq!(paires(b"no")?, p(&[]));
        assert_eq!(paires(b"no a")?, p(&[("a", "true")]));
        Ok(())
    }

    #[test]
    fn un_egal_entoure_d_espaces_donne_une_valeur_vide_puis_un_booleen() -> Result<(), Erreur> {
        assert_eq!(paires(b"a = b")?, p(&[("a", ""), ("b", "true")]));
        assert_eq!(paires(b"a= b")?, p(&[("a", ""), ("b", "true")]));
        assert_eq!(paires(b"a=")?, p(&[("a", "")]));
        assert_eq!(paires(b"a =b")?, p(&[("a", "b")]));
        Ok(())
    }

    #[test]
    fn un_nom_vide_arrete_toute_l_analyse() -> Result<(), Erreur> {
        assert_eq!(paires(b"a=1 =x b=2")?, p(&[("a", "1")]));
        assert_eq!(paires(b"=x a=1")?, p(&[]));
        Ok(())
    }

    #[test]
    fn les_guillemets_et_les_echappements() -> Result<(), Erreur> {
        assert_eq!(
            paires(b"pjlDensity='4' foo='a b c'")?,
            p(&[("foo", "a b c"), ("pjlDensity", "4")])
        );
        assert_eq!(paires(b"x=\"a b\"")?, p(&[("x", "a b")]));
        assert_eq!(paires(b"x=a\\ b")?, p(&[("x", "a b")]));
        assert_eq!(paires(b"x='it\\'s'")?, p(&[("x", "it's")]));
        // la virgule garde la valeur ouverte : un guillemet qui la suit EN DÉBUT DE SEGMENT est un guillemet...
        assert_eq!(paires(b"x=,'b c'")?, p(&[("x", ",b c")]));
        assert_eq!(paires(b"x='a','b c'")?, p(&[("x", "a,b c")]));
        // ...mais au milieu d'un mot (« a,'b »), tout ce qui suit le premier octet ordinaire est lu comme un mot
        assert_eq!(paires(b"x=a,'b c'")?, p(&[("c'", "true"), ("x", "a,'b")]));
        // un guillemet au MILIEU d'un mot n'est pas un guillemet
        assert_eq!(paires(b"x=ab'c d'")?, p(&[("d'", "true"), ("x", "ab'c")]));
        // guillemet jamais refermé : jusqu'à la fin
        assert_eq!(paires(b"a='b c")?, p(&[("a", "b c")]));
        // barre inverse en fin de chaîne : gardée
        assert_eq!(paires(b"a=b\\")?, p(&[("a", "b\\")]));
        // injection par la valeur : seule la valeur change, jamais la structure
        assert_eq!(
            paires(b"pjlDensity=3\\ \\@PJL\\ JOB\\ NAME=pirate")?,
            p(&[("pjlDensity", "3 @PJL JOB NAME=pirate")])
        );
        Ok(())
    }

    #[test]
    fn les_collections_gardent_leurs_accolades() -> Result<(), Erreur> {
        assert_eq!(
            paires(b"x={a=1 b={c=2}} y=3")?,
            p(&[("x", "{a=1 b={c=2}}"), ("y", "3")])
        );
        assert_eq!(paires(b"x={a=1 y=3")?, p(&[("x", "{a=1 y=3")]));
        assert_eq!(paires(b"x={a\\}b} y")?, p(&[("x", "{a}b}"), ("y", "true")]));
        Ok(())
    }

    #[test]
    fn les_accolades_autour_de_toute_la_chaine_sont_retirees() -> Result<(), Erreur> {
        assert_eq!(paires(b"{a=1 b=2}")?, p(&[("a", "1"), ("b", "2")]));
        assert_eq!(paires(b"{}")?, p(&[]));
        assert_eq!(paires(b"{a=1")?, p(&[("{a", "1")]));
        assert_eq!(paires(b"{")?, p(&[("{", "true")]));
        Ok(())
    }

    #[test]
    fn une_option_repetee_garde_son_premier_nom_et_sa_derniere_valeur() -> Result<(), Erreur> {
        assert_eq!(paires(b"A=1 a=2")?, p(&[("A", "2")]));
        assert_eq!(paires(b"a=1 A=2 a=3")?, p(&[("a", "3")]));
        Ok(())
    }

    #[test]
    fn les_alias_de_qualite_s_excluent_la_plus_recente_gagne() -> Result<(), Erreur> {
        assert_eq!(
            paires(b"cupsPrintQuality=5 print-quality=3")?,
            p(&[("print-quality", "3")])
        );
        assert_eq!(
            paires(b"print-quality=3 CUPSPRINTQUALITY=5")?,
            p(&[("CUPSPRINTQUALITY", "5")])
        );
        Ok(())
    }

    #[test]
    fn une_chaine_c_s_arrete_au_nul() -> Result<(), Erreur> {
        assert_eq!(paires(b"a=1\0b=2")?, p(&[("a", "1")]));
        Ok(())
    }

    #[test]
    fn la_consultation_ignore_la_casse() -> Result<(), Erreur> {
        let o = Options::analyser(b"EconoMode=true sides=one-sided")?;
        assert_eq!(o.valeur(b"econoMode"), Some(&b"true"[..]));
        assert_eq!(o.valeur(b"SIDES"), Some(&b"one-sided"[..]));
        assert_eq!(o.valeur(b"absente"), None);
        assert_eq!(o.valeur(b""), None);
        Ok(())
    }

    #[test]
    fn une_longue_chaine_s_analyse_en_temps_lineaire() -> Result<(), Erreur> {
        let mut chaine = b"a=".to_vec();
        chaine.extend(std::iter::repeat_n(b'x', 2_000_000));
        chaine.extend(std::iter::repeat_n(b'\\', 2_000_000));
        let o = Options::analyser(&chaine)?;
        assert_eq!(o.entrees().len(), 1);
        assert_eq!(o.entrees().first().map(|e| e.valeur.len()), Some(3_000_000));
        Ok(())
    }

    /// R13 : une taille que l'allocateur ne peut pas honorer est un refus propre, pas un abort.
    #[test]
    fn une_reservation_impossible_est_un_refus_propre() {
        let mut v: Vec<u8> = Vec::new();
        assert_eq!(reserver(&mut v, usize::MAX), Err(Erreur::NoMem));
        assert!(v.is_empty());
        assert_eq!(reserver(&mut v, 16), Ok(()));
    }
}
