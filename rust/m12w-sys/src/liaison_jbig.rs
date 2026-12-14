//! LA LIAISON avec JBIG-KIT : le SEUL fichier du dépôt qui contient de l'`unsafe` (ratification D14 de `docs/dev/RUST-ARCHITECTURE.md`).
//!
//! Tout `unsafe` de `m12w-sys` est ici, et le reste du crate (donc tout `m12w-core`) n'y touche que par [`coder`], une fonction
//! SÛRE : elle prend un bitmap, rend les octets du flux JBIG1 ou un [`Echec`] typé, et ne laisse aucun pointeur sortir. Le `allow`
//! ci-dessous est le seul du dépôt ; `cargo xtask verifier` exige qu'il n'y en ait ni deux ni ailleurs, et que le mot-clé `unsafe`
//! n'apparaisse dans aucun autre fichier.
//!
//! La liste COMPLÈTE de l'`unsafe` (six blocs, quatre dans [`coder`] et deux dans [`recueillir`] ; plus le bloc `unsafe extern` qui
//! déclare les quatre fonctions de JBIG-KIT, et la fonction `unsafe extern "C" fn recueillir` elle-même) est dans
//! `docs/dev/RUST-ARCHITECTURE.md` ; chaque bloc porte son `// SAFETY:`, vérifié par `clippy::undocumented_unsafe_blocks`.
//!
//! CE QUE FAIT L'APPEL. Comme `src/jbigw.c` (l'oracle) : `jbg_enc_init`, `jbg_enc_options`, `jbg_enc_out`, `jbg_enc_free`, dans
//! cet ordre. JBIG-KIT ne sait rendre ses octets que par un RAPPEL (`data_out`) : [`recueillir`] les range dans un [`Contexte`].
#![allow(unsafe_code)]

use crate::jbig::{BIH_LEN, taille_bitmap};
use std::ffi::{c_int, c_ulong, c_void};
use std::mem::MaybeUninit;

/// Octets d'un `struct jbg_enc_state` (JBIG-KIT 2.1, `third_party/jbig/jbig.h`) sur les deux tranches de macOS 64 bits et sous Linux x86_64 glibc (même taille, mesurée par la sonde C sur chacun).
/// `tests/disposition.rs` recoupe cette taille ET l'alignement avec `sizeof` / `_Alignof` du compilateur C (`tests/diff/probe_sys.c`) :
/// une structure plus grande que son stockage Rust écrirait au-delà du bloc.
const TAILLE_ETAT: usize = 192;

/// Le stockage de `struct jbg_enc_state`, opaque : le Rust n'en lit ni n'en écrit aucun champ, il ne fait que l'offrir à JBIG-KIT.
#[repr(C, align(8))]
pub(crate) struct EtatEncodeur {
    _octets: [u8; TAILLE_ETAT],
}

/// Pourquoi un codage n'a pas rendu de flux. Les causes sont gardées DISTINCTES ici (un test peut en viser une) ; le C les
/// confond toutes en `M12W_E_JBIG`, et `m12w-core` fait de même.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Echec {
    /// Arguments hors du domaine : dimensions nulles, `xd` pas multiple de 8, bitmap de la mauvaise longueur, bande nulle.
    Arguments,
    /// Le flux aurait dépassé le plafond (le bitmap lui-même plus 1 Mio) : refusé plutôt qu'une mémoire sans fin.
    Plafond,
    /// Le codeur n'a pas rendu même les 20 octets de l'en-tête.
    SansEnTete,
    /// L'allocateur a refusé la mémoire du flux (la nôtre : JBIG-KIT abandonne le processus pour la sienne, voir `jbig.rs`).
    Memoire,
    /// JBIG-KIT a rappelé avec un bloc inutilisable (pointeur nul pour une longueur non nulle, longueur au-delà de `isize::MAX`).
    BlocInvalide,
}

unsafe extern "C" {
    // Les quatre fonctions de `jbig.h` que le filtre emploie. `unsigned long` = `c_ulong` (64 bits sur macOS), `size_t` = `usize`,
    // `unsigned char **` = `*mut *mut u8`.
    fn jbg_enc_init(
        s: *mut EtatEncodeur,
        x: c_ulong,
        y: c_ulong,
        planes: c_int,
        p: *mut *mut u8,
        data_out: Option<unsafe extern "C" fn(*mut u8, usize, *mut c_void)>,
        file: *mut c_void,
    );
    fn jbg_enc_options(
        s: *mut EtatEncodeur,
        order: c_int,
        options: c_int,
        l0: c_ulong,
        mx: c_int,
        my: c_int,
    );
    fn jbg_enc_out(s: *mut EtatEncodeur);
    fn jbg_enc_free(s: *mut EtatEncodeur);
}

/// Capacité de départ du flux (celle de `m12w_buf_append` dans le C).
const CAPACITE_INITIALE: usize = 4096;

/// Ce que `recueillir` reçoit comme `file` : le flux en cours de fabrication et la première cause d'échec.
///
/// PROPRIÉTÉ. Un `Contexte` naît dans [`coder`], sur SA pile, et y reste jusqu'à son retour : JBIG-KIT n'en reçoit qu'un pointeur
/// brut, le temps de `jbg_enc_init` à `jbg_enc_free`, et ne le possède pas. [`coder`] ne le touche pas entre ces deux appels.
pub(crate) struct Contexte {
    flux: Vec<u8>,
    plafond: usize,
    echec: Option<Echec>,
}

impl Contexte {
    fn nouveau(plafond: usize) -> Self {
        Self {
            flux: Vec::new(),
            plafond,
            echec: None,
        }
    }

    /// Range un bloc rendu par JBIG-KIT. NE PANIQUE JAMAIS et n'abandonne jamais le processus : cette méthode est appelée depuis
    /// `recueillir`, c'est-à-dire du milieu d'une fonction C, et un déroulement de pile à travers du C est un comportement non
    /// défini (depuis l'édition 2024, une panique y arrête le processus). Donc : aucun `unwrap`, aucune indexation, aucune
    /// allocation qui abandonne (la mémoire est RÉSERVÉE par `try_reserve_exact`, puis `extend_from_slice` n'alloue plus), aucune
    /// arithmétique qui déborde. Un échec est NOTÉ (`echec`), pas propagé : le rappel ne peut rien renvoyer à JBIG-KIT.
    ///
    /// Le refus du plafond est celui du C (`m12w_buf_append`) : un bloc qui dépasserait est refusé EN ENTIER, et tout bloc suivant
    /// l'est aussi (le C retient l'échec dans `sink.echec`).
    fn accepter(&mut self, bloc: &[u8]) {
        if self.echec.is_some() {
            return;
        }
        let n = bloc.len();
        if n == 0 {
            return;
        }
        // Invariant : flux.len() <= plafond, la soustraction ne descend jamais sous zéro.
        if n > self.plafond.saturating_sub(self.flux.len()) {
            self.echec = Some(Echec::Plafond);
            return;
        }
        let Some(besoin) = self.flux.len().checked_add(n) else {
            self.echec = Some(Echec::Plafond);
            return;
        };
        if besoin > self.flux.capacity() {
            // La croissance du C : 4 096 puis doublements, arrêtée pile au besoin quand doubler dépasserait le plafond. Jamais la
            // croissance automatique d'un `Vec`, qui irait jusqu'au double du plafond (512 Mo pour une page de 256 Mo).
            let mut cap = match self.flux.capacity() {
                0 => CAPACITE_INITIALE,
                c => c,
            };
            while cap < besoin {
                if cap > self.plafond / 2 {
                    cap = besoin;
                    break;
                }
                cap = cap.saturating_mul(2);
            }
            if self
                .flux
                .try_reserve_exact(cap.saturating_sub(self.flux.len()))
                .is_err()
            {
                self.echec = Some(Echec::Memoire);
                return;
            }
        }
        self.flux.extend_from_slice(bloc);
    }
}

/// Le rappel `data_out` de JBIG-KIT : `void (*)(unsigned char *start, size_t len, void *file)`.
///
/// LE CONTEXTE PASSÉ : `file` est le pointeur vers le [`Contexte`] de [`coder`], donné à `jbg_enc_init`. Il est valide, seul à
/// être utilisé (le codeur est monofil et ne rappelle pas depuis le rappel), de `jbg_enc_init` à `jbg_enc_free`.
///
/// QUI POSSÈDE QUOI : JBIG-KIT possède le bloc `start[..len]` et le reprend dès que le rappel rend la main (c'est un bloc de sa
/// liste tampon ou un tableau de sa pile) : le rappel le COPIE dans `Contexte::flux`, qui appartient à [`coder`].
///
/// SI JBIG-KIT RAPPELLE APRÈS UNE ERREUR : il le fait, il ne sait pas s'arrêter (le rappel n'a pas de valeur de retour). La première
/// cause est retenue dans `Contexte::echec` et tout appel suivant rend la main aussitôt, sans rien copier : le codeur finit son
/// travail à vide, la mémoire du flux reste bornée par le plafond, et [`coder`] lit `echec` après `jbg_enc_free`.
///
/// NE PANIQUE JAMAIS (voir `Contexte::accepter`) : pas d'`unwrap`, pas d'indexation, pas d'allocation qui abandonne.
///
/// # Safety
/// `contexte` doit être nul ou pointer vers un [`Contexte`] vivant sans autre référence en cours d'emploi ; si `longueur > 0`,
/// `debut` doit être nul ou pointer vers `longueur` octets initialisés lisibles pendant l'appel.
unsafe extern "C" fn recueillir(debut: *mut u8, longueur: usize, contexte: *mut c_void) {
    // SAFETY: par contrat de cette fonction, `contexte` est nul (alors `as_mut` rend `None` et on sort) ou pointe vers le `Contexte`
    // vivant de `coder`, que rien d'autre n'emploie pendant l'appel (voir « le contexte passé » ci-dessus).
    let Some(ctx) = (unsafe { contexte.cast::<Contexte>().as_mut() }) else {
        return;
    };
    if ctx.echec.is_some() || longueur == 0 {
        return;
    }
    if debut.is_null() || isize::try_from(longueur).is_err() {
        ctx.echec = Some(Echec::BlocInvalide);
        return;
    }
    // SAFETY: `debut` n'est pas nul et `longueur <= isize::MAX` (vérifiés ci-dessus) ; par contrat, `debut` pointe vers `longueur`
    // octets initialisés qui restent lisibles pendant l'appel, et un `u8` n'a pas d'exigence d'alignement. La tranche ne survit pas
    // à l'appel : `accepter` la copie.
    let bloc = unsafe { std::slice::from_raw_parts(debut, longueur) };
    ctx.accepter(bloc);
}

/// Code `bitmap` (`yd` lignes de `xd / 8` octets, bit de poids fort = pixel de gauche) en un flux JBIG1 d'une couche, d'un plan, avec
/// l'ordre `ordre`, les options `options` et des bandes de `bande` lignes. Rend les octets du flux, EN-TÊTE DE 20 OCTETS COMPRIS.
///
/// Le flux est borné par `plafond` octets ; au-delà : [`Echec::Plafond`]. Les préconditions qui rendent les blocs `unsafe` sains
/// sont vérifiées ICI, à vingt lignes d'eux, et non supposées de l'appelant.
///
/// # Errors
/// [`Echec`] : voir ses variantes.
pub(crate) fn coder(
    bitmap: &[u8],
    xd: u32,
    yd: u32,
    ordre: c_int,
    options: c_int,
    bande: u32,
    plafond: usize,
) -> Result<Vec<u8>, Echec> {
    // `xd % 8 == 0` n'est pas une politesse : c'est ce qui rend le bitmap EN LECTURE SEULE. JBIG-KIT n'écrit dans son entrée qu'à
    // `jbig.c:1827`, `if (s->xd & 7)` (mise à zéro des bits de bourrage du dernier octet de chaque ligne) ; avec `xd % 8 == 0` cette
    // branche n'est jamais prise, et le `*mut u8` fabriqué plus bas à partir d'une tranche partagée n'est jamais écrit.
    if xd == 0 || yd == 0 || bande == 0 || !xd.is_multiple_of(8) {
        return Err(Echec::Arguments);
    }
    // Longueur exacte : JBIG-KIT lit `yd * xd / 8` octets sans rien vérifier, une tranche plus courte serait une lecture hors bloc.
    if taille_bitmap(xd, yd) != Some(bitmap.len()) {
        return Err(Echec::Arguments);
    }

    let mut contexte = Contexte::nouveau(plafond);
    // `unsigned char **p` : un tableau d'un pointeur par plan (un seul plan). JBIG-KIT ne le modifie pas (voir plus haut).
    let mut plans: [*mut u8; 1] = [bitmap.as_ptr().cast_mut()];
    // Mis à zéro plutôt que laissé indéterminé (le C laisse la pile en l'état) : aucun champ que `jbg_enc_init` ne poserait ne peut
    // alors être lu avant d'être écrit.
    let mut etat = MaybeUninit::<EtatEncodeur>::zeroed();
    let e = etat.as_mut_ptr();
    // Un pointeur brut dérivé SANS passer par une référence : `contexte` n'est plus employé que par ce pointeur jusqu'à
    // `jbg_enc_free`, puis relu.
    let fichier = (&raw mut contexte).cast::<c_void>();

    // SAFETY: `e` pointe vers un stockage vivant, aligné sur 8 et de la taille de `struct jbg_enc_state` (192 octets, recoupés par la
    // sonde C) ; `plans` (un pointeur vers `bitmap`, de `yd * xd / 8` octets exactement, vérifiés) et `contexte` vivent jusqu'à la
    // fin de cette fonction, donc au-delà de `jbg_enc_free` ; `xd` et `yd` sont non nuls, ce que l'`assert` de `jbg_enc_init` exige ;
    // `recueillir` a la signature attendue et son contrat est tenu par `fichier`.
    unsafe {
        jbg_enc_init(
            e,
            c_ulong::from(xd),
            c_ulong::from(yd),
            1,
            plans.as_mut_ptr(),
            Some(recueillir),
            fichier,
        );
    }
    // SAFETY: `e` a été initialisé par `jbg_enc_init` juste au-dessus ; `bande` n'est pas nul (vérifié) ; mx = my = 0 comme dans le C.
    unsafe {
        jbg_enc_options(e, ordre, options, c_ulong::from(bande), 0, 0);
    }
    // SAFETY: `e` est initialisé et configuré ; l'entrée est lisible en entier (longueur vérifiée) et n'est pas écrite (`xd % 8 == 0`) ;
    // les rappels vont à `recueillir`, dont le contexte `fichier` est vivant et exclusif.
    unsafe {
        jbg_enc_out(e);
    }
    // SAFETY: `e` est initialisé et n'a pas été libéré ; `jbg_enc_free` ne rappelle pas `data_out` (il ne fait que libérer ses blocs).
    unsafe {
        jbg_enc_free(e);
    }

    if let Some(cause) = contexte.echec {
        return Err(cause);
    }
    if contexte.flux.len() < BIH_LEN {
        return Err(Echec::SansEnTete);
    }
    Ok(contexte.flux)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Un `Contexte` et le pointeur à donner au rappel.
    fn contexte(plafond: usize) -> Contexte {
        Contexte::nouveau(plafond)
    }

    fn appeler(ctx: &mut Contexte, bloc: &mut [u8]) {
        let fichier = (&raw mut *ctx).cast::<c_void>();
        // SAFETY: `fichier` pointe vers `ctx`, vivant et seul employé pendant l'appel ; `bloc` est lisible en entier.
        unsafe { recueillir(bloc.as_mut_ptr(), bloc.len(), fichier) };
    }

    #[test]
    fn un_bloc_qui_tient_est_copie_a_la_suite() {
        let mut ctx = contexte(10);
        appeler(&mut ctx, &mut [1, 2, 3]);
        appeler(&mut ctx, &mut [4, 5]);
        assert_eq!(ctx.flux, [1, 2, 3, 4, 5]);
        assert_eq!(ctx.echec, None);
    }

    #[test]
    fn le_plafond_est_atteint_pile_puis_depasse_refuse_en_entier() {
        let mut ctx = contexte(5);
        appeler(&mut ctx, &mut [1, 2, 3, 4, 5]);
        assert_eq!(ctx.echec, None);
        assert_eq!(ctx.flux.len(), 5);
        appeler(&mut ctx, &mut [6]);
        assert_eq!(ctx.echec, Some(Echec::Plafond));
        assert_eq!(ctx.flux, [1, 2, 3, 4, 5], "un bloc refusé n'écrit rien");
    }

    #[test]
    fn un_bloc_qui_depasse_n_est_pas_ecrit_meme_en_partie() {
        let mut ctx = contexte(4);
        appeler(&mut ctx, &mut [1, 2]);
        appeler(&mut ctx, &mut [3, 4, 5]);
        assert_eq!(ctx.echec, Some(Echec::Plafond));
        assert_eq!(ctx.flux, [1, 2]);
    }

    #[test]
    fn apres_un_echec_tout_rappel_est_ignore_meme_un_petit_bloc() {
        let mut ctx = contexte(4);
        appeler(&mut ctx, &mut [1, 2, 3, 4, 5]);
        assert_eq!(ctx.echec, Some(Echec::Plafond));
        appeler(&mut ctx, &mut [9]);
        assert!(ctx.flux.is_empty(), "rien n'est écrit après un échec");
        // la PREMIÈRE cause est gardée
        let mut c2 = contexte(4);
        let fichier = (&raw mut c2).cast::<c_void>();
        // SAFETY: pointeur nul pour une longueur non nulle : le contrat l'admet (« nul ou … »), le rappel doit refuser.
        unsafe { recueillir(std::ptr::null_mut(), 3, fichier) };
        assert_eq!(c2.echec, Some(Echec::BlocInvalide));
        appeler(&mut c2, &mut [1, 2, 3, 4, 5]);
        assert_eq!(c2.echec, Some(Echec::BlocInvalide));
    }

    #[test]
    fn un_bloc_de_longueur_nulle_est_accepte_meme_avec_un_pointeur_nul() {
        let mut ctx = contexte(0);
        let fichier = (&raw mut ctx).cast::<c_void>();
        // SAFETY: longueur nulle : `debut` n'est pas lu.
        unsafe { recueillir(std::ptr::null_mut(), 0, fichier) };
        assert_eq!(ctx.echec, None);
        assert!(ctx.flux.is_empty());
    }

    #[test]
    fn un_contexte_nul_ou_une_longueur_demesuree_ne_paniquent_pas() {
        // SAFETY: contexte nul, admis par le contrat : le rappel rend la main sans rien lire.
        unsafe { recueillir(std::ptr::null_mut(), 3, std::ptr::null_mut()) };
        let mut ctx = contexte(8);
        let fichier = (&raw mut ctx).cast::<c_void>();
        // SAFETY: la longueur dépasse `isize::MAX` ; le rappel doit refuser AVANT de fabriquer une tranche, donc ne lit pas `debut`.
        unsafe {
            recueillir(
                std::ptr::NonNull::<u8>::dangling().as_ptr(),
                usize::MAX,
                fichier,
            )
        };
        assert_eq!(ctx.echec, Some(Echec::BlocInvalide));
    }

    #[test]
    fn la_capacite_s_arrete_au_besoin_quand_doubler_depasserait_le_plafond() {
        // Même suite que `Tampon` de m12w-core et `m12w_buf_append` du C : 4 096, 8 192, puis le besoin exact.
        let mut ctx = contexte(10_000);
        ctx.accepter(&[1; 4096]);
        assert_eq!(ctx.flux.capacity(), 4096);
        ctx.accepter(&[2; 1]);
        assert_eq!(ctx.flux.capacity(), 8192);
        ctx.accepter(&[3; 4100]);
        assert_eq!(ctx.flux.capacity(), 8197);
        ctx.accepter(&[4; 803]);
        assert_eq!((ctx.flux.len(), ctx.flux.capacity()), (9000, 9000));
        assert_eq!(ctx.echec, None);
    }

    #[test]
    fn des_arguments_hors_domaine_sont_refuses_avant_tout_appel_c() {
        let b = vec![0_u8; 16 * 12];
        let hp = |xd, yd, bande, bitmap: &[u8]| coder(bitmap, xd, yd, 0x03, 0x5c, bande, 1 << 20);
        assert_eq!(hp(0, 12, 128, &b), Err(Echec::Arguments));
        assert_eq!(hp(128, 0, 128, &b), Err(Echec::Arguments));
        assert_eq!(hp(128, 12, 0, &b), Err(Echec::Arguments));
        assert_eq!(hp(130, 12, 128, &b), Err(Echec::Arguments));
        // longueur du bitmap : un octet de moins, un octet de trop
        assert_eq!(
            hp(128, 12, 128, b.get(1..).unwrap_or_default()),
            Err(Echec::Arguments)
        );
        let long = vec![0_u8; 16 * 12 + 1];
        assert_eq!(hp(128, 12, 128, &long), Err(Echec::Arguments));
        assert!(hp(128, 12, 128, &b).is_ok());
    }

    #[test]
    fn le_plafond_du_flux_est_atteint_pile_par_le_vrai_codeur() -> Result<(), String> {
        // Un bitmap de bruit : le flux dépasse le plafond d'un octet près. On mesure d'abord la taille réelle, puis on pose le
        // plafond à cette taille (passe) et à cette taille moins un (refus).
        let mut bruit = vec![0_u8; 16 * 128];
        let mut etat = 0x9E37_79B9_7F4A_7C15_u64;
        for o in &mut bruit {
            etat = etat
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            *o = u8::try_from(etat >> 56).map_err(|e| e.to_string())?;
        }
        let libre =
            coder(&bruit, 128, 128, 0x03, 0x5c, 128, 1 << 20).map_err(|e| format!("{e:?}"))?;
        let n = libre.len();
        assert!(n > 20, "{n}");
        assert_eq!(
            coder(&bruit, 128, 128, 0x03, 0x5c, 128, n).map(|f| f.len()),
            Ok(n)
        );
        assert_eq!(
            coder(&bruit, 128, 128, 0x03, 0x5c, 128, n.saturating_sub(1)),
            Err(Echec::Plafond)
        );
        Ok(())
    }

    #[test]
    fn un_plafond_sous_la_taille_de_l_en_tete_donne_plafond_pas_sans_en_tete() {
        // L'en-tête (20 octets) est le premier bloc rendu : avec un plafond de 10 il est refusé.
        let b = vec![0_u8; 16 * 12];
        assert_eq!(coder(&b, 128, 12, 0x03, 0x5c, 128, 10), Err(Echec::Plafond));
    }
}
