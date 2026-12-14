//! LA LIAISON des descripteurs : `read`, `write`, `poll` et `fcntl`. Un fichier de liaison de plus (ratification D14) : le mot-clé
//! `unsafe` n'est permis que dans les fichiers de la liste de `cargo xtask verifier`, et celui-ci y est.
//!
//! Quatre fonctions SÛRES en sortent (`lire`, `ecrire`, `sonder`, et les deux lectures de drapeaux de `fcntl`), chacune UN appel
//! système et rien d'autre : aucune boucle, aucun `EINTR` rattrapé ici (la politique est dans `m12w-core`, où elle se teste sans
//! système). Les tampons sont des tranches Rust, donc leur longueur ne peut pas mentir à l'appel ; aucun pointeur ne sort.
//!
//! `errno` est lu par `std::io::Error::last_os_error()` JUSTE après l'appel, sans autre appel entre les deux : aucune déclaration
//! de `__error()`.
//!
//! La liste de l'`unsafe` : quatre blocs (`read`, `write`, `poll`, `fcntl`), et le bloc `unsafe extern` des déclarations.
#![allow(unsafe_code)]

use crate::{CInt, EINVAL, ErreurSys, F_GETFD, F_GETFL, NfdsT, PollFd, SsizeT};
use std::ffi::c_void;

unsafe extern "C" {
    // `ssize_t read(int, void *, size_t)` et `ssize_t write(int, const void *, size_t)` de `<unistd.h>`.
    fn read(fd: CInt, tampon: *mut c_void, n: usize) -> SsizeT;
    fn write(fd: CInt, tampon: *const c_void, n: usize) -> SsizeT;
    // `int poll(struct pollfd *, nfds_t, int)` de `<poll.h>`.
    fn poll(fds: *mut PollFd, n: NfdsT, delai_ms: CInt) -> CInt;
    // `int fcntl(int, int, ...)` de `<fcntl.h>` est VARIADIQUE ; F_GETFD et F_GETFL n'ont pas d'argument de plus.
    fn fcntl(fd: CInt, commande: CInt, ...) -> CInt;
}

/// L'`errno` laissé par l'appel qui vient d'échouer.
fn dernier_errno() -> ErreurSys {
    ErreurSys::depuis_errno(std::io::Error::last_os_error().raw_os_error().unwrap_or(0))
}

/// Un `ssize_t` rendu par `read`/`write` : négatif = erreur (l'`errno` est celui de l'appel), sinon le nombre d'octets.
fn octets(r: SsizeT) -> Result<usize, ErreurSys> {
    usize::try_from(r).map_err(|_| dernier_errno())
}

/// `read(fd, tampon, tampon.len())`.
pub(crate) fn lire(fd: i32, tampon: &mut [u8]) -> Result<usize, ErreurSys> {
    // SAFETY: `tampon` est une tranche exclusive et initialisée de `tampon.len()` octets, donc `as_mut_ptr()` désigne exactement
    // `tampon.len()` octets écrivables, et `read` n'en écrit pas davantage (son troisième argument) ; le pointeur n'est pas gardé
    // après l'appel. `fd` est un simple entier : un descripteur invalide donne `EBADF`, pas un comportement indéfini.
    let r = unsafe { read(fd, tampon.as_mut_ptr().cast::<c_void>(), tampon.len()) };
    octets(r)
}

/// `write(fd, octets, octets.len())`.
pub(crate) fn ecrire(fd: i32, octets_a_ecrire: &[u8]) -> Result<usize, ErreurSys> {
    // SAFETY: `octets_a_ecrire` est une tranche initialisée de `len()` octets lisibles, et `write` n'en lit pas davantage ni ne
    // les modifie ; le pointeur n'est pas gardé après l'appel. `fd` : voir `lire`.
    let r = unsafe {
        write(
            fd,
            octets_a_ecrire.as_ptr().cast::<c_void>(),
            octets_a_ecrire.len(),
        )
    };
    octets(r)
}

/// `poll(fds, fds.len(), delai_ms)` : le nombre de descripteurs prêts.
pub(crate) fn sonder(fds: &mut [PollFd], delai_ms: i32) -> Result<usize, ErreurSys> {
    let Ok(n) = NfdsT::try_from(fds.len()) else {
        // Plus de 2^32 descripteurs : le filtre en sonde deux. Un refus typé plutôt qu'une troncature.
        return Err(ErreurSys::depuis_errno(EINVAL));
    };
    // SAFETY: `fds` est une tranche exclusive de `n` `PollFd` initialisés, `#[repr(C)]` de la disposition de `struct pollfd`
    // (recoupée par `tests/disposition.rs`) : `poll` lit `n` éléments et n'écrit que leur champ `revents` ; le pointeur n'est pas
    // gardé après l'appel. Un `fd` négatif est ignoré par `poll`, un fd fermé rend `POLLNVAL` : rien d'indéfini.
    let r = unsafe { poll(fds.as_mut_ptr(), n, delai_ms) };
    usize::try_from(r).map_err(|_| dernier_errno())
}

/// `fcntl(fd, commande)` sans argument de plus.
fn fcntl_sans_argument(fd: i32, commande: CInt) -> Result<i32, ErreurSys> {
    // SAFETY: `F_GETFD` et `F_GETFL` (les deux seules commandes passées, par les deux fonctions ci-dessous) ne prennent AUCUN
    // argument variadique : l'appel `fcntl(fd, commande)` est donc complet. Elles ne touchent aucune mémoire du processus.
    let r = unsafe { fcntl(fd, commande) };
    if r < 0 { Err(dernier_errno()) } else { Ok(r) }
}

/// `fcntl(fd, F_GETFD)`.
pub(crate) fn drapeaux_descripteur(fd: i32) -> Result<i32, ErreurSys> {
    fcntl_sans_argument(fd, F_GETFD)
}

/// `fcntl(fd, F_GETFL)`.
pub(crate) fn drapeaux_ouverture(fd: i32) -> Result<i32, ErreurSys> {
    fcntl_sans_argument(fd, F_GETFL)
}
