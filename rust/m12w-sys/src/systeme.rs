//! LE TRAIT `Systeme` : tout ce que la boucle de transport du filtre demande au système, et RIEN d'autre (ratification D22).
//!
//! POURQUOI un trait. Le transport de `m12w-core` (écrire une page sur un tuyau qui n'avale pas, surveiller le canal retour,
//! abandonner sur panne, tenir les bornes de durée) est la partie du filtre où se cachent les défauts, et le C ne la testait
//! qu'en DORMANT : ~18 bornes de durée jouées en temps réel dans `tests/unit/test_emit.c`. Avec ce trait, `m12w-core` (qui reste
//! `forbid(unsafe_code)`) écrit la boucle contre une interface sûre, et ses tests la jouent sur un faux système scripté dont
//! l'horloge est un simple compteur : une borne de 10 minutes se vérifie à la milliseconde près, sans dormir.
//!
//! LA PREUVE d'équivalence avec le système réel n'est donc pas faite ici mais par le banc de bout en bout (D23) : il compare le
//! binaire Rust au binaire C, octet pour octet, sur de vrais tuyaux.
//!
//! `&self` partout, jamais `&mut self` : le transport tient le système en lecture seule, ce qui laisse la pompe, l'horloge et le
//! drapeau d'arrêt le partager sans `Rc` ni `RefCell` (D19). Le système réel n'a d'état que le drapeau d'arrêt, qui est global.

use crate::{PollFd, liaison_descripteurs, liaison_horloge, liaison_signaux};
use std::fmt;

/// Un appel système qui a échoué : son `errno`, rien de plus. Le C ne regarde que quelques valeurs (`EINTR`, `EAGAIN`), toutes les
/// autres sont une panne d'E/S ; garder le numéro permet aux tests de viser la cause exacte et au message d'être celui du système.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ErreurSys {
    errno: i32,
}

impl ErreurSys {
    /// L'erreur de numéro `errno`.
    #[must_use]
    pub const fn depuis_errno(errno: i32) -> Self {
        Self { errno }
    }

    /// Le numéro `errno`.
    #[must_use]
    pub const fn errno(self) -> i32 {
        self.errno
    }

    /// `EINTR` : un signal a interrompu l'appel (SIGTERM : le drapeau d'arrêt est levé, la boucle le relit).
    #[must_use]
    pub const fn est_interruption(self) -> bool {
        self.errno == crate::EINTR
    }

    /// `EAGAIN` : réessayer plus tard.
    #[must_use]
    pub const fn est_a_reessayer(self) -> bool {
        self.errno == crate::EAGAIN
    }
}

impl fmt::Display for ErreurSys {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Le texte du système (`strerror`), par la bibliothèque standard : aucune liaison de plus.
        write!(f, "{}", std::io::Error::from_raw_os_error(self.errno))
    }
}

impl std::error::Error for ErreurSys {}

/// Ce que le transport demande au système. Chaque méthode est UN appel système (ou la lecture d'un drapeau), sans logique : toute la
/// politique (réessayer sur `EINTR`, borner, abandonner) est dans `m12w-core`, donc testable sans système.
pub trait Systeme {
    /// `read(fd, …)` : octets lus (`0` = fin du flux).
    ///
    /// # Errors
    /// L'`errno` de `read`.
    fn lire(&self, fd: i32, tampon: &mut [u8]) -> Result<usize, ErreurSys>;

    /// `write(fd, …)` : octets acceptés (peut être moins que `octets.len()`).
    ///
    /// # Errors
    /// L'`errno` de `write` (`EPIPE`, `EINTR`, `EAGAIN`…).
    fn ecrire(&self, fd: i32, octets: &[u8]) -> Result<usize, ErreurSys>;

    /// `poll(fds, …, delai_ms)` : le nombre de descripteurs prêts ; `revents` est rempli. `delai_ms` négatif = sans borne.
    ///
    /// # Errors
    /// L'`errno` de `poll` (`EINTR` surtout).
    fn sonder(&self, fds: &mut [PollFd], delai_ms: i32) -> Result<usize, ErreurSys>;

    /// `fcntl(fd, F_GETFD)` : les drapeaux du descripteur (la seule question posée : est-il ouvert ?).
    ///
    /// # Errors
    /// `EBADF` si `fd` n'est pas ouvert.
    fn drapeaux_descripteur(&self, fd: i32) -> Result<i32, ErreurSys>;

    /// `fcntl(fd, F_GETFL)` : les drapeaux d'ouverture (`O_ACCMODE` donne le sens du descripteur).
    ///
    /// # Errors
    /// `EBADF` si `fd` n'est pas ouvert.
    fn drapeaux_ouverture(&self, fd: i32) -> Result<i32, ErreurSys>;

    /// `clock_gettime(CLOCK_MONOTONIC)`, en nanosecondes. Un échec rend `0` : le C ignore l'erreur de `clock_gettime` et lit une
    /// structure non initialisée ; `CLOCK_MONOTONIC` ne peut pas échouer sur Darwin, et `0` est une valeur définie.
    fn maintenant_ns(&self) -> u64;

    /// Le drapeau « SIGTERM reçu », levé par le gestionnaire de signal et jamais baissé (comme `g_stop` du C).
    fn arret_demande(&self) -> bool;

    /// L'horloge monotone en millisecondes entières (`m12w_now_ms` du C : `sec * 1000 + nsec / 1e6`).
    fn maintenant_ms(&self) -> u64 {
        self.maintenant_ns() / 1_000_000
    }
}

/// Le système réel : les liaisons de `m12w-sys`, sans état propre.
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemeReel;

impl Systeme for SystemeReel {
    fn lire(&self, fd: i32, tampon: &mut [u8]) -> Result<usize, ErreurSys> {
        liaison_descripteurs::lire(fd, tampon)
    }

    fn ecrire(&self, fd: i32, octets: &[u8]) -> Result<usize, ErreurSys> {
        liaison_descripteurs::ecrire(fd, octets)
    }

    fn sonder(&self, fds: &mut [PollFd], delai_ms: i32) -> Result<usize, ErreurSys> {
        liaison_descripteurs::sonder(fds, delai_ms)
    }

    fn drapeaux_descripteur(&self, fd: i32) -> Result<i32, ErreurSys> {
        liaison_descripteurs::drapeaux_descripteur(fd)
    }

    fn drapeaux_ouverture(&self, fd: i32) -> Result<i32, ErreurSys> {
        liaison_descripteurs::drapeaux_ouverture(fd)
    }

    fn maintenant_ns(&self) -> u64 {
        liaison_horloge::maintenant_ns()
    }

    fn arret_demande(&self) -> bool {
        liaison_signaux::arret_demande()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn une_erreur_garde_son_numero_et_se_classe() {
        let e = ErreurSys::depuis_errno(crate::EINTR);
        assert_eq!(e.errno(), 4);
        assert!(e.est_interruption());
        assert!(!e.est_a_reessayer());
        let a = ErreurSys::depuis_errno(crate::EAGAIN);
        assert!(a.est_a_reessayer());
        assert!(!a.est_interruption());
        // Le message est celui du système, pas un nombre nu.
        assert!(!ErreurSys::depuis_errno(crate::EPIPE).to_string().is_empty());
    }

    /// Un `Systeme` qui ne fournit que l'horloge en nanosecondes : la méthode par défaut doit tronquer comme `m12w_now_ms`.
    struct Seule(u64);
    impl Systeme for Seule {
        fn lire(&self, _: i32, _: &mut [u8]) -> Result<usize, ErreurSys> {
            Err(ErreurSys::depuis_errno(crate::EBADF))
        }
        fn ecrire(&self, _: i32, _: &[u8]) -> Result<usize, ErreurSys> {
            Err(ErreurSys::depuis_errno(crate::EBADF))
        }
        fn sonder(&self, _: &mut [PollFd], _: i32) -> Result<usize, ErreurSys> {
            Err(ErreurSys::depuis_errno(crate::EBADF))
        }
        fn drapeaux_descripteur(&self, _: i32) -> Result<i32, ErreurSys> {
            Err(ErreurSys::depuis_errno(crate::EBADF))
        }
        fn drapeaux_ouverture(&self, _: i32) -> Result<i32, ErreurSys> {
            Err(ErreurSys::depuis_errno(crate::EBADF))
        }
        fn maintenant_ns(&self) -> u64 {
            self.0
        }
        fn arret_demande(&self) -> bool {
            false
        }
    }

    #[test]
    fn les_millisecondes_se_tronquent_comme_le_c() {
        assert_eq!(Seule(0).maintenant_ms(), 0);
        assert_eq!(Seule(999_999).maintenant_ms(), 0);
        assert_eq!(Seule(1_000_000).maintenant_ms(), 1);
        assert_eq!(Seule(1_999_999_999).maintenant_ms(), 1_999);
    }
}
