//! L'ordre d'émission du recto-verso MANUEL (`sides=two-sided-long-edge|short-edge`). Miroir de `src/duplex.c`, mesuré sur le filtre
//! HP (docs/FORMAT-ZJS-M12W.md §6, jeu d'or « duplex » et banc différentiel) :
//! - les pages PAIRES, de la dernière à la 2e ;
//! - un chunk PAUSE (l'utilisateur retourne la pile) ;
//! - les pages IMPAIRES, de la 1re à la dernière.
//!
//! Bord long et bord court donnent le même flux. Pour un nombre IMPAIR de pages le filtre HP plante (jeu d'or : non gelé) ; nous
//! complétons par une page blanche numérotée N+1, donc la PREMIÈRE émise (verso de la dernière feuille). Elle porte l'indice `pages`
//! dans le plan (les pages lues ont les indices 0 à `pages - 1`) ; sa construction est celle de `despool_duplex` de `main.c` et vit
//! avec la boucle de pages (`crate::traitement`).
//!
//! Fonction PURE, sans entrée-sortie : l'ordre se prouve à part de l'émission (`cargo xtask differentiel duplex`).
//!
//! Différences de type avec le C, toutes gardées par `tests/unit/test_duplex.c` côté C : `m12w_duplex_plan` écrivait dans un tableau
//! de l'appelant (`order`, `cap`, `count`) et rendait `M12W_E_ARG` pour un pointeur nul ; ici le plan est un vecteur, et `plafond`
//! garde le sens de `cap` (la taille que l'appelant offre) pour que l'ordre des refus reste celui du C. Un plafond qui suffit mais
//! dont le plan ne tiendrait pas en mémoire rend [`Erreur::NoMem`] (le C n'allouait rien, l'appelant l'avait déjà fait).

use crate::erreurs::Erreur;

/// Une étape de l'émission.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Etape {
    /// La page d'indice `i` (à partir de 0). L'indice `pages` désigne la page blanche, présente seulement quand `pages` est impair.
    Page(usize),
    /// Le chunk PAUSE entre les deux passes (`M12W_DUPLEX_PAUSE` dans le C).
    Pause,
}

/// Nombre d'étapes du plan pour `pages` pages lues : `pages` + 1 si impair (la blanche) + 1 (la PAUSE). 0 si `pages` vaut 0 ou si le
/// calcul déborderait.
#[must_use]
pub fn longueur_du_plan(pages: usize) -> usize {
    // La garde du C, telle quelle (`pages > SIZE_MAX - 2`) : elle refuse deux valeurs de plus que le simple débordement, et le
    // différentiel les joue (`usize::MAX - 1` donnerait `usize::MAX` sans elle, un plan que personne ne pourrait remplir).
    if pages == 0 || pages > usize::MAX.saturating_sub(2) {
        return 0;
    }
    pages
        .checked_add(pages & 1)
        .and_then(|n| n.checked_add(1))
        .unwrap_or(0)
}

/// L'ordre d'émission : indices de page à partir de 0, [`Etape::Pause`] entre les deux passes.
///
/// `plafond` est la taille du tableau que l'appelant offre (`cap` du C) : le plan doit y tenir.
///
/// # Errors
/// Dans l'ordre du C : [`Erreur::Arg`] si `pages` vaut 0 ; [`Erreur::Range`] si le plan déborderait (`pages` près de `usize::MAX`)
/// ou si `plafond` est plus petit que [`longueur_du_plan`] ; [`Erreur::NoMem`] si le plan ne tient pas en mémoire.
pub fn plan(pages: usize, plafond: usize) -> Result<Vec<Etape>, Erreur> {
    if pages == 0 {
        return Err(Erreur::Arg);
    }
    let longueur = longueur_du_plan(pages);
    if longueur == 0 || plafond < longueur {
        return Err(Erreur::Range);
    }
    // Nombre de pages après la blanche éventuelle : toujours pair. Il ne déborde pas, `longueur_du_plan` l'a déjà calculé.
    let pair = pages.checked_add(pages & 1).ok_or(Erreur::Range)?;
    let mut ordre: Vec<Etape> = Vec::new();
    ordre
        .try_reserve_exact(longueur)
        .map_err(|_| Erreur::NoMem)?;
    // Numéros de page (à partir de 1) `pair`, `pair - 2`, … 2, donc indices `pair - 1`, … 1.
    ordre.extend((1..pair).rev().step_by(2).map(Etape::Page));
    ordre.push(Etape::Pause);
    // Numéros 1, 3, … `pair - 1`, donc indices 0, 2, … `pair - 2`.
    ordre.extend((0..pair).step_by(2).map(Etape::Page));
    Ok(ordre)
}

#[cfg(test)]
mod tests {
    use super::*;
    use Etape::{Page, Pause};

    #[test]
    fn les_vecteurs_mesures_chez_hp() -> Result<(), Erreur> {
        // captures/hp-duplex/recto-verso-{2,4}-long.zjs : 2 pages = 2, PAUSE, 1 ; 4 pages = 4, 2, PAUSE, 1, 3. Indices a partir de 0.
        assert_eq!(plan(2, 64)?, [Page(1), Pause, Page(0)]);
        assert_eq!(plan(4, 64)?, [Page(3), Page(1), Pause, Page(0), Page(2)]);
        assert_eq!(
            plan(6, 64)?,
            [Page(5), Page(3), Page(1), Pause, Page(0), Page(2), Page(4)]
        );
        Ok(())
    }

    #[test]
    fn un_nombre_impair_ajoute_la_blanche_en_tete() -> Result<(), Erreur> {
        // HP plante sur un nombre impair : la blanche porte l'indice `pages` et passe la premiere.
        assert_eq!(plan(1, 64)?, [Page(1), Pause, Page(0)]);
        assert_eq!(plan(3, 64)?, [Page(3), Page(1), Pause, Page(0), Page(2)]);
        assert_eq!(
            plan(5, 64)?,
            [Page(5), Page(3), Page(1), Pause, Page(0), Page(2), Page(4)]
        );
        Ok(())
    }

    #[test]
    fn la_longueur_annoncee_est_celle_du_plan() -> Result<(), Erreur> {
        for (pages, n) in [(1, 3), (2, 3), (3, 5), (4, 5), (6, 7)] {
            assert_eq!(longueur_du_plan(pages), n);
            assert_eq!(plan(pages, n)?.len(), n);
        }
        Ok(())
    }

    /// Les proprietes de toute taille de 1 a 3000 pages : chaque page lue y figure une fois, la blanche seulement si N est impair,
    /// une seule PAUSE, toutes les paires (numeros) avant elle en ordre decroissant, toutes les impaires apres en ordre croissant.
    #[test]
    fn les_proprietes_de_1_a_3000_pages() -> Result<(), Erreur> {
        for pages in 1..=3000usize {
            let ordre = plan(pages, 3010)?;
            let pair = pages + (pages & 1);
            assert_eq!(ordre.len(), pair + 1, "{pages} pages");
            let milieu = pair / 2;
            assert_eq!(ordre.get(milieu), Some(&Pause), "{pages} pages");
            let mut vus = vec![false; pair];
            let (mut precedent_pair, mut precedent_impair) = (usize::MAX, 0usize);
            for (k, etape) in ordre.iter().enumerate() {
                let Page(i) = *etape else {
                    assert_eq!(k, milieu, "une seule PAUSE, au milieu ({pages} pages)");
                    continue;
                };
                assert!(i < pair, "indice valide, blanche comprise ({pages} pages)");
                assert!(
                    i != pages || pages & 1 == 1,
                    "blanche seulement si N est impair"
                );
                let deja = vus.get_mut(i).ok_or(Erreur::Range)?;
                assert!(!*deja, "chaque page une seule fois ({pages} pages)");
                *deja = true;
                let numero = i + 1;
                if k < milieu {
                    assert!(
                        numero % 2 == 0 && numero < precedent_pair,
                        "paires a rebours ({pages} pages)"
                    );
                    precedent_pair = numero;
                } else {
                    assert!(
                        numero % 2 == 1 && numero > precedent_impair,
                        "impaires en ordre ({pages} pages)"
                    );
                    precedent_impair = numero;
                }
            }
            assert!(
                vus.iter().all(|&v| v),
                "toutes les pages y sont ({pages} pages)"
            );
        }
        Ok(())
    }

    #[test]
    fn les_refus_et_leur_ordre() {
        assert_eq!(plan(0, 8), Err(Erreur::Arg));
        // Le zero est vu avant tout : meme avec un plafond nul.
        assert_eq!(plan(0, 0), Err(Erreur::Arg));
        assert_eq!(plan(4, 4), Err(Erreur::Range), "il faut 5 etapes");
        assert!(plan(4, 5).is_ok());
        assert_eq!(longueur_du_plan(0), 0);
        assert_eq!(longueur_du_plan(usize::MAX), 0, "le calcul deborderait");
        assert_eq!(longueur_du_plan(usize::MAX - 1), 0);
        // Un plan qui deborde est vu avant le plafond.
        assert_eq!(plan(usize::MAX, 8), Err(Erreur::Range));
        assert_eq!(plan(usize::MAX, usize::MAX), Err(Erreur::Range));
    }

    #[test]
    fn la_frontiere_du_debordement_est_celle_du_c() {
        // `pages > SIZE_MAX - 2` : 0, y compris `SIZE_MAX - 1` dont la somme tiendrait ; juste en dessous le calcul tient (mais le plan
        // ne tiendrait pas en memoire : NoMem).
        assert_eq!(longueur_du_plan(usize::MAX - 2), usize::MAX);
        assert_eq!(longueur_du_plan(usize::MAX - 3), usize::MAX - 2);
        assert_eq!(longueur_du_plan(usize::MAX - 1), 0);
        assert_eq!(plan(usize::MAX - 3, usize::MAX), Err(Erreur::NoMem));
    }
}
