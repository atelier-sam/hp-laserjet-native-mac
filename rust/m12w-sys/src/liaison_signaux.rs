//! LA LIAISON des signaux : `sigaction`, et le drapeau d'arrêt que le gestionnaire de SIGTERM lève. Un fichier de liaison de plus
//! (ratification D14) : le mot-clé `unsafe` n'est permis que dans les fichiers de la liste de `cargo xtask verifier`.
//!
//! CE QUE FAIT [`installer_signaux`], comme `m12w_emit_install_signals` (`src/emit.c`) : SIGPIPE IGNORÉ (un backend mort : `write`
//! rend `EPIPE`, le filtre sort proprement au lieu de mourir), SIGTERM relevé par [`gestionnaire_sigterm`], SANS `SA_RESTART`
//! (`sa_flags` = 0) pour que `poll` et `write` rendent la main avec `EINTR` et que la boucle relise le drapeau. Le défaut du runtime
//! Rust (qui ignore SIGPIPE de lui-même au démarrage) n'est PAS une garantie du filtre : on pose la disposition nous-mêmes, et un
//! test la relit ([`disposition`]) après l'avoir remise à `SIG_DFL`.
//!
//! LE GESTIONNAIRE n'écrit qu'un `AtomicBool` : c'est tout ce qu'un gestionnaire de signal peut faire sans risque (pas d'allocation,
//! pas de verrou, pas d'E/S). Le drapeau est global au processus, comme `g_stop` du C, et ne redescend jamais.
//!
//! La liste de l'`unsafe` : deux blocs (`sigaction` pour poser, `sigaction` pour lire), et le bloc `unsafe extern` de la déclaration.
#![allow(unsafe_code)]

use crate::{CInt, ErreurSys, SIG_IGN, SIGPIPE, SIGTERM, SigAction};
use std::sync::atomic::{AtomicBool, Ordering};

unsafe extern "C" {
    // `int sigaction(int, const struct sigaction *, struct sigaction *)` de `<signal.h>`, la forme UTILISATEUR de macOS (gestionnaire, masque,
    // drapeaux) ou la forme de glibc x86_64 (les mêmes champs, plus `sa_restorer`) : celle de `SigAction` pour la cible, recoupée par
    // `tests/disposition.rs`.
    fn sigaction(signal: CInt, nouvelle: *const SigAction, ancienne: *mut SigAction) -> CInt;
}

/// SIGTERM reçu. Posé par le gestionnaire, lu par la boucle de transport (via `Systeme::arret_demande`).
static ARRET_DEMANDE: AtomicBool = AtomicBool::new(false);

/// Le gestionnaire de SIGTERM : lève le drapeau, rien d'autre (`on_sigterm` du C : `g_stop = 1`).
extern "C" fn gestionnaire_sigterm(_signal: CInt) {
    ARRET_DEMANDE.store(true, Ordering::SeqCst);
}

/// Un arrêt a-t-il été demandé (SIGTERM reçu depuis le lancement) ?
#[must_use]
pub fn arret_demande() -> bool {
    ARRET_DEMANDE.load(Ordering::SeqCst)
}

/// L'`errno` laissé par l'appel qui vient d'échouer.
fn dernier_errno() -> ErreurSys {
    ErreurSys::depuis_errno(std::io::Error::last_os_error().raw_os_error().unwrap_or(0))
}

/// L'adresse du gestionnaire, telle que `sigaction` la range dans l'union `__sigaction_u`.
// POURQUOI `as` : une fonction n'a pas de conversion vers `usize` sans `as` (et le compilateur refuse la conversion directe : il
// faut passer par `*const ()`). C'est l'unique endroit du dépôt qui en a besoin ; le lint reste actif partout ailleurs.
#[allow(clippy::as_conversions)]
fn adresse_du_gestionnaire() -> usize {
    gestionnaire_sigterm as *const () as usize
}

/// Pose la disposition `action` pour `signal`.
fn poser(signal: CInt, action: &SigAction) -> Result<(), ErreurSys> {
    // SAFETY: `action` est une référence valide vers une `SigAction` initialisée de la disposition de `struct sigaction` (recoupée
    // par `tests/disposition.rs`) ; l'ancienne disposition n'est pas demandée (pointeur nul, permis par POSIX). `sa_handler` est
    // soit 1 (`SIG_IGN`), soit l'adresse de `gestionnaire_sigterm`, une `extern "C" fn(c_int)` qui ne fait qu'un `store` atomique,
    // donc sûre dans un contexte de signal.
    let r = unsafe { sigaction(signal, action, std::ptr::null_mut()) };
    if r < 0 { Err(dernier_errno()) } else { Ok(()) }
}

/// Installe les dispositions du filtre, UNE fois au démarrage : SIGPIPE ignoré, SIGTERM relevé, sans `SA_RESTART`.
///
/// # Errors
/// L'`errno` du premier `sigaction` qui échoue. Le C ignore ces échecs (`(void)sigaction`) ; l'appelant Rust fait de même pour
/// garder le même comportement, mais il les VOIT.
pub fn installer_signaux() -> Result<(), ErreurSys> {
    // `sa_mask` vide (`sigemptyset` : tous les bits à 0, quelle que soit la largeur de `sigset_t`, 32 bits sous Darwin et 1024 sous
    // glibc), `sa_flags` = 0 : aucun `SA_RESTART`. Le reste vient de `Default` (sous Linux, `sa_restorer` = 0 : glibc range le sien).
    let ignorer = SigAction {
        sa_handler: SIG_IGN,
        ..SigAction::default()
    };
    let relever = SigAction {
        sa_handler: adresse_du_gestionnaire(),
        ..SigAction::default()
    };
    // Les deux sont tentés même si le premier échoue (comme le C), l'erreur rendue est la première.
    let premiere = poser(SIGPIPE, &ignorer);
    let seconde = poser(SIGTERM, &relever);
    premiere.and(seconde)
}

/// La disposition actuelle de `signal` (`sigaction(signal, NULL, &ancienne)`).
///
/// # Errors
/// L'`errno` de `sigaction` (`EINVAL` pour un numéro de signal invalide).
pub fn disposition(signal: i32) -> Result<SigAction, ErreurSys> {
    let mut ancienne = SigAction::default();
    // SAFETY: la nouvelle disposition est nulle (on ne fait que LIRE) ; `ancienne` est une `SigAction` initialisée, exclusive, de
    // la disposition de `struct sigaction`, que l'appel remplit sans la conserver.
    let r = unsafe { sigaction(signal, std::ptr::null(), &raw mut ancienne) };
    if r < 0 {
        Err(dernier_errno())
    } else {
        Ok(ancienne)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{EINVAL, SA_RESTART, SIG_DFL};

    /// Remet `signal` à sa disposition par défaut : l'état de départ d'où `installer_signaux` doit faire son travail, au lieu de
    /// s'appuyer sur ce que le runtime Rust a déjà fait (il ignore SIGPIPE de lui-même au démarrage).
    fn remettre_par_defaut(signal: CInt) -> Result<(), ErreurSys> {
        poser(signal, &SigAction::default())
    }

    /// `SA_RESTORER` (0x0400_0000) : sous Linux, glibc pose elle-même ce drapeau avec l'adresse de retour de signal (`sa_restorer`) et le
    /// noyau le rend à la relecture ; ce n'est pas un drapeau que `installer_signaux` demande. Sous macOS il n'existe pas.
    const SA_RESTORER_LINUX: i32 = 0x0400_0000;

    /// Les drapeaux relus, moins ce que l'implémentation du système ajoute d'elle-même : c'est sur le reste que le test juge.
    fn drapeaux_demandes(relus: i32) -> i32 {
        if cfg!(target_os = "linux") {
            relus & !SA_RESTORER_LINUX
        } else {
            relus
        }
    }

    /// UN seul test pour tout ce qui touche aux dispositions du processus : les dispositions sont globales, et deux tests qui les
    /// remettent à zéro en parallèle se marcheraient dessus.
    #[test]
    fn l_installation_pose_sigpipe_ignore_et_sigterm_sans_restart() -> Result<(), ErreurSys> {
        remettre_par_defaut(SIGPIPE)?;
        remettre_par_defaut(SIGTERM)?;
        assert_eq!(disposition(SIGPIPE)?.sa_handler, SIG_DFL, "point de départ");
        assert_eq!(disposition(SIGTERM)?.sa_handler, SIG_DFL, "point de départ");

        installer_signaux()?;

        let sigpipe = disposition(SIGPIPE)?;
        assert_eq!(sigpipe.sa_handler, SIG_IGN, "SIGPIPE doit être ignoré");
        let sigterm = disposition(SIGTERM)?;
        assert_eq!(
            sigterm.sa_handler,
            adresse_du_gestionnaire(),
            "SIGTERM doit mener à notre gestionnaire"
        );
        assert_ne!(sigterm.sa_handler, SIG_DFL);
        assert_ne!(sigterm.sa_handler, SIG_IGN);
        // Aucun SA_RESTART : sans quoi `poll` et `write` se relanceraient sans rendre la main, et un filtre devant un tuyau plein
        // ne verrait jamais le drapeau d'arrêt.
        assert_eq!(sigterm.sa_flags & SA_RESTART, 0, "{sigterm:?}");
        assert_eq!(drapeaux_demandes(sigterm.sa_flags), 0, "{sigterm:?}");
        assert_eq!(sigpipe.sa_flags & SA_RESTART, 0, "{sigpipe:?}");
        Ok(())
    }

    #[test]
    fn un_numero_de_signal_invalide_est_une_erreur_typee() {
        assert_eq!(disposition(100_000).map_err(ErreurSys::errno), Err(EINVAL));
    }

    #[test]
    fn le_gestionnaire_leve_le_drapeau() {
        // Appelé directement (pas par un signal : il est global au processus et les tests tournent en parallèle) ; la livraison
        // d'un vrai SIGTERM est dans `tests/signaux.rs`, un processus à part.
        gestionnaire_sigterm(SIGTERM);
        assert!(arret_demande());
    }
}
