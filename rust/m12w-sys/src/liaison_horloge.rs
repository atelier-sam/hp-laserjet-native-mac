//! LA LIAISON de l'horloge : `clock_gettime(CLOCK_MONOTONIC)`. Un fichier de liaison de plus (ratification D14) : le mot-clé
//! `unsafe` n'est permis que dans les fichiers de la liste de `cargo xtask verifier`, et celui-ci y est.
//!
//! UN bloc `unsafe` (l'appel), plus le bloc `unsafe extern` qui déclare la fonction. Rien ne sort d'ici que des entiers.
#![allow(unsafe_code)]

use crate::{CLOCK_MONOTONIC, ClockId, ErreurSys, Timespec};
use std::ffi::c_int;

unsafe extern "C" {
    // `int clock_gettime(clockid_t, struct timespec *)` de `<time.h>`. `clockid_t` fait 32 bits sur Darwin comme sous Linux et
    // `struct timespec` 16 octets sur les deux : tout est recoupé par `tests/diff/probe_sys.c`.
    fn clock_gettime(horloge: ClockId, ts: *mut Timespec) -> c_int;
}

/// L'`errno` laissé par l'appel qui vient d'échouer.
fn dernier_errno() -> ErreurSys {
    ErreurSys::depuis_errno(std::io::Error::last_os_error().raw_os_error().unwrap_or(0))
}

/// L'instant `CLOCK_MONOTONIC` brut.
pub(crate) fn monotone() -> Result<Timespec, ErreurSys> {
    let mut ts = Timespec::default();
    // SAFETY: `ts` est une `Timespec` initialisée, `#[repr(C)]`, de la disposition de `struct timespec` (taille, alignement et
    // décalages recoupés avec le compilateur C par `tests/disposition.rs`) ; le pointeur est valide, aligné et exclusif le temps de
    // l'appel, qui n'écrit que ses 16 octets et ne le conserve pas.
    let r = unsafe { clock_gettime(CLOCK_MONOTONIC, &raw mut ts) };
    if r < 0 { Err(dernier_errno()) } else { Ok(ts) }
}

/// L'horloge monotone en nanosecondes ; `0` si l'appel échoue (voir `Systeme::maintenant_ns`). Les calculs saturent : un instant
/// qui sortirait de `u64` (584 ans) ne doit pas faire paniquer un filtre.
pub(crate) fn maintenant_ns() -> u64 {
    let Ok(ts) = monotone() else { return 0 };
    let secondes = u64::try_from(ts.tv_sec).unwrap_or(0);
    let nanos = u64::try_from(ts.tv_nsec).unwrap_or(0);
    secondes.saturating_mul(1_000_000_000).saturating_add(nanos)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn l_horloge_monotone_ne_recule_pas_et_a_une_fraction_valide() -> Result<(), ErreurSys> {
        let a = monotone()?;
        let b = monotone()?;
        assert!((0..1_000_000_000).contains(&a.tv_nsec), "{a:?}");
        assert!((a.tv_sec, a.tv_nsec) <= (b.tv_sec, b.tv_nsec));
        assert!(maintenant_ns() > 0);
        Ok(())
    }
}
