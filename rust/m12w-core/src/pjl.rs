//! PJL : le titre assaini, les gabarits `*cupsPJL` du PPD, le préambule et l'épilogue du flux. Miroir de `src/pjl.c`, octet pour
//! octet, mêmes refus dans le même ordre (docs/FORMAT-ZJS-M12W.md §2, §6, §8).
//!
//! POURQUOI ce module existe séparé du flux : tout ce que l'imprimante lit en PJL vient de TROIS sources hostiles ou
//! maladroites (le titre du document, le PPD, les options du travail), et c'est ici, et nulle part ailleurs, qu'elles deviennent
//! des octets. Le titre est assaini (un titre « `\r\n@PJL SET DENSITY = 5` » injecterait des commandes dans l'imprimante, HP
//! recopie le titre tel quel) ; un gabarit n'a droit qu'à trois spécificateurs ; ce qu'il a écrit n'a droit qu'à des lignes
//! `@PJL SET NOM = VALEUR` ([`verifier_reglages`]), même si chaque spécificateur est connu : `@PJL EOJ%n@PJL JOB NAME=X%n` n'en a
//! que de bons.
//!
//! Les chaînes C du filtre (titre, gabarit, choix) arrivent ici en octets et se lisent comme des chaînes C : un NUL les coupe
//! ([`crate::jusqu_au_nul`]). Les réglages développés, eux, portent leur longueur (la longueur fait foi, un NUL au milieu ne cache
//! rien derrière lui). Le module est PUR : il écrit dans un [`Tampon`] qu'on lui donne, il ne fait aucune entrée-sortie.
//!
//! Différence de type avec le C : `m12w_pjl_check_settings(NULL, n > 0)` rendait `M12W_E_ARG` ; une tranche n'est jamais nulle, ce
//! cas n'existe pas ici (`tests/unit/test_pjl.c` le garde côté C et `cargo xtask differentiel pjl` en vérifie le code sans appeler
//! le Rust).

use crate::erreurs::Erreur;
use crate::jusqu_au_nul;
use crate::tampon::Tampon;

/// Octets du titre dans `@PJL JOB NAME=` (`M12W_TITLE_MAX`).
pub const TITRE_MAX: usize = 255;

/// Le début du préambule, d'une seule pièce comme dans le C (`put_str(b, UEL "@PJL USTATUS JOB=ON\r\n" … "@PJL JOB NAME=")`) :
/// `<ESC>%-12345X` (Universal Exit Language), les trois USTATUS, `INFO STATUS`, `JOB NAME=`.
///
/// POURQUOI une seule pièce : un plafond de tampon refuse une pièce ENTIÈRE, et ce que le tampon contient après un refus est le
/// préfixe des pièces déjà passées. Scinder cette chaîne laisserait `<ESC>%-12345X` dans un tampon que le C laisse vide (trouvé par
/// le différentiel `pjl`, cas 5149).
const PREAMBULE_TETE: &[u8] =
    b"\x1b%-12345X@PJL USTATUS JOB=ON\r\n@PJL USTATUS PAGE=ON\r\n@PJL USTATUS DEVICE=ON\r\n\
@PJL INFO STATUS\r\n@PJL JOB NAME=";

/// L'épilogue d'une seule pièce (`put_str(b, UEL "@PJL EOJ\r\n" UEL)`) : voir [`PREAMBULE_TETE`].
const EPILOGUE: &[u8] = b"\x1b%-12345X@PJL EOJ\r\n\x1b%-12345X";

/// Le titre tel qu'il part dans `@PJL JOB NAME=` : tout contrôle (inférieur à 0x20, 0x7f, donc retour à la ligne et ESC) devient une
/// espace ; [`TITRE_MAX`] octets au plus, coupés sur une frontière de caractère UTF-8.
///
/// Le C opère sur des octets et ne valide pas l'UTF-8 : un titre invalide sort tel quel, hors contrôles. Seule la coupe au plafond
/// regarde les suites : si l'octet qui SUIT la coupe est une suite UTF-8 (`10xxxxxx`), la coupe est tombée au milieu d'un
/// caractère ; on retire alors les suites qui terminent le titre, puis l'octet de tête qui les portait (`11xxxxxx`), plutôt que
/// d'envoyer des octets orphelins. Si le caractère commence juste après la coupe, il n'y a rien à retirer.
#[must_use]
pub fn assainir_titre(titre: &[u8]) -> Vec<u8> {
    let titre = jusqu_au_nul(titre);
    let mut sortie: Vec<u8> = titre
        .iter()
        .take(TITRE_MAX)
        .map(|&c| if controle(c) { b' ' } else { c })
        .collect();
    // La copie est 1 pour 1 : `sortie` suit `titre`, donc l'octet qui suit la coupe est `titre[TITRE_MAX]`.
    if titre.get(TITRE_MAX).is_some_and(|&c| est_suite(c)) {
        while sortie.last().is_some_and(|&c| est_suite(c)) {
            sortie.pop();
        }
        if sortie.last().is_some_and(|&c| c & 0xC0 == 0xC0) {
            sortie.pop();
        }
    }
    sortie
}

/// Un octet de suite UTF-8 : `10xxxxxx`.
const fn est_suite(c: u8) -> bool {
    c & 0xC0 == 0x80
}

/// Un contrôle ASCII : inférieur à 0x20, ou DEL.
const fn controle(c: u8) -> bool {
    c < 0x20 || c == 0x7f
}

/// Développe `gabarit` pour la valeur `choix` (un nom de choix déjà validé par [`crate::ppd`]) et ajoute le résultat à `sortie` :
/// - `%s` : la valeur ;
/// - `%?Nom:texte;` : « texte » si la valeur égale « Nom » (sans égard à la casse ASCII), rien sinon ;
/// - `%n` : CR LF.
///
/// TOUT autre spécificateur, un contrôle dans le gabarit ou un `%` dans un texte conditionnel : [`Erreur::Ppd`]. Un PPD trafiqué ne
/// doit pas faire passer du PJL arbitraire (HP recopierait un `%x` inconnu tel quel). Le nom d'un spécificateur conditionnel va
/// jusqu'au premier `:` qui suit, son texte jusqu'au premier `;` qui suit ce `:` : le nom n'est PAS contrôlé (il ne s'écrit nulle
/// part), seul son égalité avec la valeur compte, comme dans le C.
///
/// Les erreurs se rendent au premier octet fautif, dans l'ordre du C : un refus [`Erreur::Ppd`] n'est donc jamais masqué par un
/// plafond atteint plus loin, et inversement. `sortie` garde ce qui a été écrit avant l'erreur ; l'appelant le jette.
///
/// # Errors
/// [`Erreur::Ppd`] pour le gabarit refusé, [`Erreur::NoMem`] si `sortie` atteint son plafond.
pub fn developper(gabarit: &[u8], choix: &[u8], sortie: &mut Tampon) -> Result<(), Erreur> {
    let gabarit = jusqu_au_nul(gabarit);
    let choix = jusqu_au_nul(choix);
    let mut i = 0usize;
    while let Some(&c) = gabarit.get(i) {
        if controle(c) {
            return Err(Erreur::Ppd);
        }
        if c != b'%' {
            sortie.ajouter(&[c])?;
            i = i.saturating_add(1);
            continue;
        }
        // Le spécificateur : l'octet après le `%`. En fin de gabarit il n'y en a pas, et c'est un refus.
        let apres = i.saturating_add(1);
        match gabarit.get(apres) {
            Some(b's') => {
                sortie.ajouter(choix)?;
                i = apres.saturating_add(1);
            }
            Some(b'n') => {
                sortie.ajouter(b"\r\n")?;
                i = apres.saturating_add(1);
            }
            Some(b'?') => {
                i = conditionnel(gabarit, apres.saturating_add(1), choix, sortie)?;
            }
            _ => return Err(Erreur::Ppd),
        }
    }
    Ok(())
}

/// `%?Nom:texte;` : `debut` est l'indice du premier octet du nom. Rend l'indice qui suit le `;`.
fn conditionnel(
    gabarit: &[u8],
    debut: usize,
    choix: &[u8],
    sortie: &mut Tampon,
) -> Result<usize, Erreur> {
    let reste = gabarit.get(debut..).ok_or(Erreur::Ppd)?;
    let deux_points = reste.iter().position(|&c| c == b':').ok_or(Erreur::Ppd)?;
    let apres_nom = reste.get(deux_points..).ok_or(Erreur::Ppd)?;
    // Le premier `;` à partir du `:` (le `:` lui-même n'en est pas un) : le texte va de l'octet qui suit le `:` jusqu'à lui.
    let point_virgule = apres_nom
        .iter()
        .position(|&c| c == b';')
        .ok_or(Erreur::Ppd)?;
    let nom = reste.get(..deux_points).ok_or(Erreur::Ppd)?;
    let texte = apres_nom.get(1..point_virgule).ok_or(Erreur::Ppd)?;
    if texte.iter().any(|&c| c == b'%' || controle(c)) {
        return Err(Erreur::Ppd);
    }
    if nom.eq_ignore_ascii_case(choix) {
        sortie.ajouter(texte)?;
    }
    // `deux_points` et `point_virgule` sont des indices dans `reste` et `apres_nom` : l'indice suivant le `;` dans `gabarit`.
    debut
        .checked_add(deux_points)
        .and_then(|i| i.checked_add(point_virgule))
        .and_then(|i| i.checked_add(1))
        .ok_or(Erreur::Ppd)
}

/// Un octet de nom de réglage : `[A-Z0-9_]`.
const fn octet_de_nom(c: u8) -> bool {
    c.is_ascii_uppercase() || c.is_ascii_digit() || c == b'_'
}

/// Un octet de valeur de réglage : `[A-Za-z0-9_]`.
const fn octet_de_valeur(c: u8) -> bool {
    octet_de_nom(c) || c.is_ascii_lowercase()
}

/// `@PJL SET NOM = VALEUR`, sans son CR LF.
fn ligne_de_reglage_valide(ligne: &[u8]) -> bool {
    let Some(reste) = ligne.strip_prefix(b"@PJL SET ") else {
        return false;
    };
    let nom = reste.iter().take_while(|&&c| octet_de_nom(c)).count();
    if nom == 0 {
        return false;
    }
    // Le gabarit est exact : ` = ` (une espace, le signe, une espace), puis au moins un octet de valeur.
    let Some(valeur) = reste.get(nom..).and_then(|r| r.strip_prefix(b" = ")) else {
        return false;
    };
    !valeur.is_empty() && valeur.iter().all(|&c| octet_de_valeur(c))
}

/// Ce qu'un gabarit développé a le droit d'avoir écrit : des lignes `@PJL SET NOM = VALEUR CR LF` (NOM en majuscules, chiffres et
/// `_` ; VALEUR non vide, lettres, chiffres et `_`), rien d'autre. `SET` ne vaut que pour CE travail ; tout le reste du PJL (EOJ,
/// JOB, ENTER, DEFAULT, INFO, FSDELETE…, ou un UEL) est refusé, même si le gabarit n'a que des spécificateurs connus. Le PPD
/// installé est celui de l'administrateur (même confiance que `*cupsFilter`), mais un fichier de réglages n'a pas à pouvoir ouvrir un
/// second travail dans l'imprimante. `reglages` vide est valide (un gabarit qui n'écrit rien). Une ligne sans CR LF final est
/// refusée : elle se prolongerait dans la suite du préambule.
///
/// # Errors
/// [`Erreur::Ppd`] à la première ligne qui ne respecte pas la forme.
pub fn verifier_reglages(reglages: &[u8]) -> Result<(), Erreur> {
    let mut reste = reglages;
    while !reste.is_empty() {
        let fin = reste
            .windows(2)
            .position(|w| w == b"\r\n")
            .ok_or(Erreur::Ppd)?;
        let ligne = reste.get(..fin).ok_or(Erreur::Ppd)?;
        if !ligne_de_reglage_valide(ligne) {
            return Err(Erreur::Ppd);
        }
        reste = fin
            .checked_add(2)
            .and_then(|n| reste.get(n..))
            .ok_or(Erreur::Ppd)?;
    }
    Ok(())
}

/// Le préambule PJL : `<ESC>%-12345X`, les trois USTATUS, `INFO STATUS`, `JOB NAME=<titre assaini>`, `reglages` (lignes déjà
/// développées, chacune terminée par CR LF), `ENTER LANGUAGE=ZJS`. La signature `JZJZ` suit ([`crate::zjs::ecrire_signature`]).
///
/// `titre` se lit comme une chaîne C (un NUL le coupe). Les ajouts se font dans l'ordre du C, avec les MÊMES pièces (une pièce est
/// ajoutée en entier ou pas du tout) : un plafond atteint laisse en place les pièces qui précèdent, le contenu du tampon après une
/// erreur est celui du C.
///
/// # Errors
/// [`Erreur::NoMem`] si `b` atteint son plafond.
pub fn preambule(b: &mut Tampon, titre: &[u8], reglages: &[u8]) -> Result<(), Erreur> {
    b.ajouter(PREAMBULE_TETE)?;
    b.ajouter(jusqu_au_nul(titre))?;
    b.ajouter(b"\r\n")?;
    b.ajouter(reglages)?;
    b.ajouter(b"@PJL ENTER LANGUAGE=ZJS\r\n")
}

/// L'épilogue : `<ESC>%-12345X@PJL EOJ CR LF <ESC>%-12345X`, d'une seule pièce.
///
/// # Errors
/// [`Erreur::NoMem`] si `b` atteint son plafond.
pub fn epilogue(b: &mut Tampon) -> Result<(), Erreur> {
    b.ajouter(EPILOGUE)
}

#[cfg(test)]
mod tests {
    use super::*;

    const GRAND: usize = 1 << 20;

    fn developpe(gabarit: &[u8], choix: &[u8]) -> Result<Vec<u8>, Erreur> {
        let mut t = Tampon::new(1024);
        developper(gabarit, choix, &mut t)?;
        Ok(t.into_octets())
    }

    fn erreur_de(gabarit: &[u8], choix: &[u8]) -> Option<Erreur> {
        developpe(gabarit, choix).err()
    }

    #[test]
    fn un_titre_ordinaire_passe_tel_quel() {
        assert_eq!(assainir_titre(b"essai"), b"essai");
        assert_eq!(assainir_titre(b""), b"");
        // Le C lit une chaîne : un NUL coupe, ce qui suit n'existe pas.
        assert_eq!(assainir_titre(b"ab\0cd"), b"ab");
    }

    #[test]
    fn l_injection_par_le_titre_est_neutralisee() {
        // Retour à la ligne, ESC (UEL), tabulation, DEL : aucun ne passe, chacun devient une espace.
        assert_eq!(
            assainir_titre(b"a\r\n@PJL SET DENSITY = 5\r\n"),
            b"a  @PJL SET DENSITY = 5  "
        );
        let sortie = assainir_titre(b"x\x1b%-12345X@PJL EOJ\ty\x7f");
        assert!(sortie.iter().all(|&c| !controle(c)));
        assert_eq!(sortie, b"x %-12345X@PJL EOJ y ");
    }

    #[test]
    fn l_utf_8_qui_tient_reste_intact() {
        let t = "caf\u{e9} \u{20ac}".as_bytes();
        assert_eq!(assainir_titre(t), t);
    }

    #[test]
    fn le_titre_est_plafonne_a_255_octets() {
        assert_eq!(assainir_titre(&[b'a'; 600]).len(), TITRE_MAX);
        assert_eq!(assainir_titre(&[b'a'; 255]).len(), TITRE_MAX);
        assert_eq!(assainir_titre(&[b'a'; 254]).len(), 254);
    }

    #[test]
    fn une_coupe_au_milieu_d_un_caractere_retire_le_caractere_entier() {
        // U+00E9 sur 2 octets, a cheval sur le plafond : le caractere incomplet disparait.
        let mut t = vec![b'a'; 254];
        t.extend_from_slice(b"\xC3\xA9zz");
        assert_eq!(assainir_titre(&t).len(), 254);
        // Le caractere commence juste apres le plafond : il n'y a rien a retirer.
        let mut t = vec![b'a'; 255];
        t.extend_from_slice(b"\xC3\xA9");
        assert_eq!(assainir_titre(&t).len(), 255);
        // Un emoji sur 4 octets, coupe apres 2 octets : tete et suite partent ensemble.
        let mut t = vec![b'a'; 253];
        t.extend_from_slice(b"\xF0\x9F\x98\x80zz");
        assert_eq!(assainir_titre(&t).len(), 253);
        // Trois octets sur quatre sont dedans : les trois partent, la tete comprise.
        let mut t = vec![b'a'; 252];
        t.extend_from_slice(b"\xF0\x9F\x98\x80zz");
        assert_eq!(assainir_titre(&t).len(), 252);
    }

    #[test]
    fn un_titre_invalide_n_est_pas_valide_par_le_module() {
        // Des suites sans tete : le C n'y touche pas tant que la coupe ne tombe pas dessus, et le Rust non plus.
        assert_eq!(assainir_titre(b"\x80\x80\xBF"), b"\x80\x80\xBF");
        // Coupe sur une suite orpheline : les suites partent, et la tete n'existe pas (le dernier octet restant est ASCII).
        let mut t = vec![b'a'; 253];
        t.extend_from_slice(b"\x80\x80\x80\x80");
        assert_eq!(assainir_titre(&t).len(), 253);
        // Coupe sur une suite apres une suite, tout le titre est des suites : il se vide.
        assert_eq!(assainir_titre(&[0x80; 300]), b"");
    }

    #[test]
    fn les_trois_specificateurs_se_developpent() -> Result<(), Erreur> {
        assert_eq!(
            developpe(b"@PJL SET DENSITY = %s%n", b"3")?,
            b"@PJL SET DENSITY = 3\r\n"
        );
        let jam = b"@PJL SET JAMRECOVERY = %?False:OFF;%?True:AUTO;%n";
        assert_eq!(developpe(jam, b"False")?, b"@PJL SET JAMRECOVERY = OFF\r\n");
        assert_eq!(developpe(jam, b"True")?, b"@PJL SET JAMRECOVERY = AUTO\r\n");
        // Insensible a la casse ; aucun cas ne correspond : rien ; le nom doit etre egal, pas un prefixe.
        assert_eq!(developpe(b"%?False:OFF;%?True:AUTO;", b"true")?, b"AUTO");
        assert_eq!(developpe(b"%?False:OFF;", b"Other")?, b"");
        assert_eq!(developpe(b"%?Tr:X;", b"True")?, b"");
        assert_eq!(developpe(b"", b"x")?, b"");
        assert_eq!(
            developpe(b"sans specificateur", b"x")?,
            b"sans specificateur"
        );
        Ok(())
    }

    #[test]
    fn tout_le_reste_est_refuse() {
        for gabarit in [
            &b"%x"[..],
            b"abc%",
            b"%%",
            b"%?Nom",
            b"%?Nom:texte",
            b"a\rb",
            b"a\x1bb",
            b"%?A:x%sy;",
            b"%?A:x\ny;",
        ] {
            assert_eq!(erreur_de(gabarit, b"1"), Some(Erreur::Ppd), "{gabarit:?}");
        }
    }

    #[test]
    fn le_nom_d_un_conditionnel_n_est_pas_controle() -> Result<(), Erreur> {
        // Le nom ne s'ecrit nulle part : seule son egalite avec la valeur compte. Il peut donc porter un `;` ou un controle.
        assert_eq!(developpe(b"%?A;B:x;", b"A;B")?, b"x");
        assert_eq!(developpe(b"%?A\x01:x;", b"A\x01")?, b"x");
        // Le texte va jusqu'au PREMIER `;` apres le premier `:` ; un `:` de plus appartient au texte.
        assert_eq!(developpe(b"%?A:x:y;", b"A")?, b"x:y");
        Ok(())
    }

    #[test]
    fn le_gabarit_et_le_choix_se_lisent_comme_des_chaines_c() -> Result<(), Erreur> {
        assert_eq!(developpe(b"ab\0%x", b"1")?, b"ab");
        assert_eq!(developpe(b"%s", b"7\0junk")?, b"7");
        // Le choix est coupe au NUL : `True\0` vaut `True`.
        assert_eq!(developpe(b"%?True:X;", b"True\0")?, b"X");
        Ok(())
    }

    #[test]
    fn un_gabarit_refuse_n_est_pas_masque_par_le_plafond_et_inversement() {
        let mut petit = Tampon::new(4);
        assert_eq!(
            developper(b"0123456789", b"x", &mut petit),
            Err(Erreur::NoMem)
        );
        // Le plafond est atteint a l'octet 5 : la sortie garde les quatre premiers, l'appelant la jette.
        assert_eq!(petit.octets(), b"0123");
        // Le refus arrive avant le plafond : c'est lui qui est rendu.
        let mut petit = Tampon::new(4);
        assert_eq!(
            developper(b"01%x2345678", b"x", &mut petit),
            Err(Erreur::Ppd)
        );
        // Le plafond arrive avant le refus.
        let mut petit = Tampon::new(2);
        assert_eq!(developper(b"0123%x", b"x", &mut petit), Err(Erreur::NoMem));
    }

    fn reglages_ok(s: &[u8]) -> bool {
        verifier_reglages(s).is_ok()
    }

    #[test]
    fn des_lignes_set_bien_formees_passent() {
        assert!(reglages_ok(b""));
        assert!(reglages_ok(b"@PJL SET DENSITY = 3\r\n"));
        assert!(reglages_ok(
            b"@PJL SET DENSITY = 3\r\n@PJL SET JAMRECOVERY = AUTO\r\n"
        ));
        assert!(reglages_ok(b"@PJL SET A1_B = x_9\r\n"));
    }

    #[test]
    fn tout_ce_qui_n_est_pas_une_ligne_set_est_refuse() {
        let mauvais: &[&[u8]] = &[
            b"@PJL EOJ\r\n",
            b"@PJL EOJ\r\n@PJL JOB NAME=INJECTED\r\n",
            b"@PJL SET DENSITY = 3\r\n@PJL EOJ\r\n",
            b"@PJL DEFAULT DENSITY = 5\r\n",
            b"@PJL ENTER LANGUAGE=ZJS\r\n",
            b"@PJL FSDELETE NAME=\"0:/x\"\r\n",
            b"@PJL INFO STATUS\r\n",
            b"@pjl SET DENSITY = 3\r\n",
            b"@PJL  SET DENSITY = 3\r\n",
            b"@PJL SET density = 3\r\n",
            b"@PJL SET = 3\r\n",
            b"@PJL SET  = 3\r\n",
            b"@PJL SET DENSITY =3\r\n",
            b"@PJL SET DENSITY:=33\r\n",
            b"@PJL SET DENSITY  = 3\r\n",
            b"@PJL SET DENSITY = 33\n",
            b"@PJL SET DENSITY = \r\n",
            b"@PJL SET DENSITY = 3 4\r\n",
            b"@PJL SET DENSITY = 3;\r\n",
            b"@PJL SET DENSITY = 3\r",
            b"@PJL SET DENSITY = 3\n",
            b"@PJL SET DENSITY = 3",
            b"@PJL SET DENSITY = 3\r\n@PJL SET",
            b"\r\n",
            b"@PJL SET DENSITY = 3\r\n\r\n",
            b"x@PJL SET DENSITY = 3\r\n",
            b"@PJL SET DENSITY = 3\r\n\x1b%-12345X",
        ];
        for (i, m) in mauvais.iter().enumerate() {
            assert_eq!(verifier_reglages(m), Err(Erreur::Ppd), "cas {i}");
        }
        // Un NUL au milieu ne cache rien derriere lui : la longueur fait foi, pas la fin de chaine.
        assert_eq!(
            verifier_reglages(b"@PJL SET DENSITY = 3\r\n\0@PJL EOJ\r\n"),
            Err(Erreur::Ppd)
        );
    }

    #[test]
    fn le_preambule_a_les_octets_du_c() -> Result<(), Erreur> {
        let mut b = Tampon::new(4096);
        let reglages = b"@PJL SET DENSITY = 3\r\n@PJL SET JAMRECOVERY = OFF\r\n";
        preambule(&mut b, b"essai", reglages)?;
        let attendu: &[u8] = b"\x1b%-12345X@PJL USTATUS JOB=ON\r\n@PJL USTATUS PAGE=ON\r\n@PJL USTATUS DEVICE=ON\r\n\
@PJL INFO STATUS\r\n@PJL JOB NAME=essai\r\n@PJL SET DENSITY = 3\r\n\
@PJL SET JAMRECOVERY = OFF\r\n@PJL ENTER LANGUAGE=ZJS\r\n";
        assert_eq!(b.octets(), attendu);

        let mut b = Tampon::new(4096);
        epilogue(&mut b)?;
        assert_eq!(b.octets(), b"\x1b%-12345X@PJL EOJ\r\n\x1b%-12345X");

        // Sans reglage.
        let mut b = Tampon::new(4096);
        preambule(&mut b, b"", b"")?;
        let fin: &[u8] = b"JOB NAME=\r\n@PJL ENTER LANGUAGE=ZJS\r\n";
        assert!(b.octets().ends_with(fin));
        Ok(())
    }

    #[test]
    fn un_plafond_laisse_un_prefixe_de_pieces_entieres() -> Result<(), Erreur> {
        let mut complet = Tampon::new(GRAND);
        preambule(&mut complet, b"t", b"@PJL SET A = 1\r\n")?;
        let longueur = complet.len();
        // A chaque plafond sous la taille complete, le tampon contient un prefixe d'ajouts ENTIERS, jamais une piece coupee.
        let mut vus = std::collections::BTreeSet::new();
        for plafond in 0..longueur {
            let mut b = Tampon::new(plafond);
            assert_eq!(
                preambule(&mut b, b"t", b"@PJL SET A = 1\r\n"),
                Err(Erreur::NoMem)
            );
            assert!(complet.octets().starts_with(b.octets()));
            vus.insert(b.len());
        }
        // Les pieces du C : la tete (108 octets), le titre (1), CR LF (2), les reglages (16), ENTER (reste). Un refus laisse donc 0, 108, 109,
        // 111 ou 127 octets, jamais un morceau de la tete.
        let tete = PREAMBULE_TETE.len();
        let reglages = b"@PJL SET A = 1\r\n".len();
        let permis: std::collections::BTreeSet<usize> = [
            0,
            tete,
            tete.saturating_add(1),
            tete.saturating_add(3),
            tete.saturating_add(3).saturating_add(reglages),
        ]
        .into_iter()
        .collect();
        assert!(vus.is_subset(&permis), "{vus:?} hors de {permis:?}");
        assert_eq!(vus, permis, "chaque prefixe de pieces est atteint");
        Ok(())
    }
}
