//! `rastertom12w` : le filtre CUPS de l'HP LaserJet Pro M12w, en Rust (P3.5b).
//!
//! Ce fichier ne fait que le branchement du PROCESSUS, tout le reste est ailleurs :
//! - le travail, du raster au flux PJL, la conversation avec l'imprimante et le transport sont dans `m12w-core` (`hote::principal`) ;
//! - les appels système (`poll`, `read`, `write`, `fcntl`, `sigaction`, `clock_gettime`) sont dans `m12w-sys`, seul crate du dépôt à
//!   porter de l'`unsafe` (D12, D22) : ce binaire est `forbid(unsafe_code)` ;
//! - la garde contre les paniques (D24) est dans [`garde`].
//!
//! Ce que `main` décide, et pourquoi (`src/main.c` est l'oracle) :
//! - `argv` et l'environnement sont lus en OCTETS (`args_os`, `var_os`) : un chemin `PPD` ou un titre non UTF-8 est légal pour cupsd et le
//!   C l'accepte ; `std::env::args()` paniquerait dessus ;
//! - les signaux sont installés UNE fois, ici, avant tout travail : SIGPIPE ignoré (un backend mort donne `EPIPE`, pas la mort du filtre),
//!   SIGTERM relevé sans `SA_RESTART` (le `poll` doit rendre `EINTR` pour que l'arrêt soit vu). `m12w-core` n'y touche jamais ;
//! - le code de sortie est celui de `main.c` : 0 le travail a réussi, 1 sinon (et 1 aussi pour une panique, D24).
#![forbid(unsafe_code)]

mod garde;

use std::ffi::OsString;
use std::io;
use std::os::unix::ffi::OsStringExt;
use std::process::ExitCode;

use m12w_core::hote::{self, JournalFlux};
use m12w_sys::SystemeReel;

fn main() -> ExitCode {
    // Le C ignore l'échec de ces deux `sigaction` (`(void)sigaction`) : `sigaction` ne rate que pour un numéro de signal invalide ou
    // SIGKILL/SIGSTOP, aucun des deux ici. On fait de même pour que les octets de stderr restent ceux du C.
    let _ = m12w_sys::installer_signaux();
    garde::installer_le_crochet_de_panique();

    let args: Vec<Vec<u8>> = std::env::args_os().map(OsString::into_vec).collect();
    let env = |nom: &str| std::env::var_os(nom).map(OsString::into_vec);
    let sys = SystemeReel;
    let mut journal = JournalFlux(io::stderr());
    // La garde écrit sur son PROPRE descripteur de stderr : `journal` est prêté au travail, que la panique a pu laisser au milieu d'une ligne.
    let code = garde::proteger(
        || hote::principal(&sys, &args, &env, &mut journal),
        &mut io::stderr(),
    );
    ExitCode::from(u8::try_from(code).unwrap_or(garde::CODE_ECHEC_U8))
}
