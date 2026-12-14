//! `m12w-sys` : la frontière entre le filtre Rust et le système, et le SEUL crate du dépôt qui a de l'`unsafe`.
//!
//! Deux choses y vivent.
//!
//! 1. Les DÉCLARATIONS de ce que le filtre C manipule de la libc (P3.0), avec la preuve que leur disposition mémoire est celle du C :
//!    `tests/diff/probe_sys.c` imprime `sizeof`, `alignof` et `offsetof` de `struct pollfd`, `struct sigaction` et `struct timespec`,
//!    de `struct jbg_enc_state`, ainsi que la valeur des constantes que `src/` emploie ; `tests/disposition.rs` COMPILE la sonde et
//!    compare son texte à `size_of`, `align_of` et `offset_of` d'ici, sur chaque tranche (arm64, x86_64 sous Rosetta).
//!    POURQUOI avant d'écrire la moindre liaison : une structure déclarée avec un décalage faux ne casse pas à la compilation, elle
//!    lit ou écrit à côté (`events` pris pour `revents`). La ratification D5 (`docs/dev/RUST-ARCHITECTURE.md`) choisit de déclarer
//!    soi-même ces trois structures et les six fonctions que le filtre ne peut pas obtenir de la bibliothèque standard (`read`,
//!    `write`, `poll`, `fcntl`, `sigaction`, `clock_gettime`), sans crate tierce.
//! 2. Le codeur JBIG1 (P3.3, ratifications D12 à D14) : [`jbig::encoder`] est son interface SÛRE ; JBIG-KIT (`third_party/jbig`) est
//!    compilé par `build.rs` et appelé par `liaison_jbig`, le seul fichier du dépôt à contenir `unsafe`.
//!
//! 3. Les six fonctions système que le filtre ne peut pas obtenir de la bibliothèque standard (P3.5b, ratification D22) :
//!    `read`, `write`, `poll`, `fcntl` (descripteurs), `sigaction` (signaux) et `clock_gettime` (horloge). Chaque famille a son
//!    fichier de liaison (`liaison_descripteurs`, `liaison_signaux`, `liaison_horloge`), chacun avec son unique `allow` de tête et
//!    un `// SAFETY:` par bloc, tous sur la liste de `cargo xtask verifier`. Le reste du dépôt ne les voit que par le trait SÛR
//!    [`systeme::Systeme`] : `m12w-core` (`forbid(unsafe_code)`) écrit sa boucle de transport contre ce trait, et les tests la
//!    jouent sur un faux système scripté, sans dormir (D22).
//!
//! LE LINT. `unsafe_code = "deny"` pour tout le crate (table `[lints]` de son `Cargo.toml`, doublée ici) ; le seul `allow` est en tête
//! de chaque fichier de liaison. `forbid` n'est pas employé : il ne se lève nulle part, pas même dans un module.
#![deny(unsafe_code)]

// Les valeurs de ce crate sont celles de DEUX systèmes seulement, chacun recoupé par `probe_sys.c` avec le compilateur C de SA
// machine : Darwin (`<poll.h>`, `<signal.h>`, `<errno.h>`... ; arm64 et x86_64) et Linux x86_64 glibc (Debian 12, mesuré le
// 11/11/2026 : `nfds_t` y fait 64 bits, `sigset_t` 1024, `CLOCK_MONOTONIC` vaut 1, `EAGAIN` 11, `PIPE_BUF` 4096). Sur un autre
// système elles seraient fausses SANS que rien ne casse à la compilation : un `poll` aurait des événements aux mauvais bits,
// `SIGTERM` n'aurait pas le bon numéro. D'où ce refus explicite, plutôt qu'un silence. Linux arm64 et musl n'ont PAS de sonde
// jouée (aucune machine sous la main) : ils restent refusés tant que `probe_sys.c` n'y a pas répondu.
#[cfg(not(any(
    target_os = "macos",
    all(target_os = "linux", target_arch = "x86_64", target_env = "gnu")
)))]
compile_error!(
    "m12w-sys ne connaît que macOS (Darwin, arm64 et x86_64) et Linux x86_64 glibc : ses constantes et ses structures sont celles de ces systèmes, recoupées par tests/diff/probe_sys.c. Un autre système demande sa propre sonde (docs/dev/RUST-ARCHITECTURE.md)."
);

pub mod jbig;
mod liaison_descripteurs;
mod liaison_horloge;
mod liaison_jbig;
mod liaison_signaux;
pub mod systeme;

pub use liaison_signaux::{arret_demande, disposition, installer_signaux};
pub use systeme::{ErreurSys, Systeme, SystemeReel};

use std::ffi::{c_int, c_short};

/// `nfds_t` de `<poll.h>` : le nombre de descripteurs que `poll` examine (32 bits sur Darwin, recoupé par la sonde).
#[cfg(target_os = "macos")]
pub type NfdsT = u32;
/// `nfds_t` de `<poll.h>` : `unsigned long` sous glibc, donc 64 bits (recoupé par la sonde sur Linux x86_64).
#[cfg(target_os = "linux")]
pub type NfdsT = u64;
/// `clockid_t` de `<time.h>` (32 bits sur Darwin, où c'est une énumération, et sur Linux, où c'est un `int` : recoupé par la sonde).
pub type ClockId = u32;
/// `ssize_t` : ce que `read` et `write` rendent (64 bits).
pub type SsizeT = isize;
/// `sigset_t` : le masque de signaux (32 bits sur Darwin).
#[cfg(target_os = "macos")]
pub type SigsetT = u32;
/// `sigset_t` : 1024 bits sous glibc (16 mots de 64 bits), bien plus que les 64 signaux qu'un noyau Linux connaît.
#[cfg(target_os = "linux")]
pub type SigsetT = [u64; 16];
/// `int` du C.
pub type CInt = c_int;
/// `short` du C (les `events` et `revents` de `poll`).
pub type CShort = c_short;

/// `struct pollfd` de `<poll.h>` : un descripteur et les événements attendus / survenus.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[repr(C)]
pub struct PollFd {
    /// `int fd`
    pub fd: i32,
    /// `short events`
    pub events: i16,
    /// `short revents`
    pub revents: i16,
}

/// `struct timespec` de `<time.h>` (macOS 64 bits : `time_t` et `long` font 8 octets).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[repr(C)]
pub struct Timespec {
    /// `time_t tv_sec`
    pub tv_sec: i64,
    /// `long tv_nsec`
    pub tv_nsec: i64,
}

/// `struct sigaction` de `<signal.h>` côté utilisateur (macOS) : le gestionnaire (l'union `__sigaction_u`, de la taille d'un
/// pointeur de fonction, déclarée ici comme son adresse), le masque de signaux bloqués (`sigset_t`, 32 bits) et les drapeaux.
#[cfg(target_os = "macos")]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[repr(C)]
pub struct SigAction {
    /// `union __sigaction_u` : adresse du gestionnaire, ou `SIG_DFL` (0) / `SIG_IGN` (1).
    pub sa_handler: usize,
    /// `sigset_t sa_mask`
    pub sa_mask: SigsetT,
    /// `int sa_flags` : le filtre n'en pose AUCUN (surtout pas `SA_RESTART`, voir `src/emit.c`).
    pub sa_flags: i32,
}

/// `struct sigaction` de `<signal.h>` côté utilisateur (glibc, Linux x86_64) : le gestionnaire (l'union, de la taille d'un
/// pointeur), le masque (`sigset_t`, 128 octets), les drapeaux, puis `sa_restorer`. Les quatre octets de bourrage entre
/// `sa_flags` et `sa_restorer` sont ceux que `#[repr(C)]` ajoute pour l'alignement sur 8 (taille totale 152, recoupée par la sonde).
/// `sa_restorer` n'est jamais posé par le filtre : le `sigaction` de glibc range lui-même le sien avant l'appel système.
#[cfg(target_os = "linux")]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[repr(C)]
pub struct SigAction {
    /// Adresse du gestionnaire, ou `SIG_DFL` (0) / `SIG_IGN` (1).
    pub sa_handler: usize,
    /// `sigset_t sa_mask`
    pub sa_mask: SigsetT,
    /// `int sa_flags` : le filtre n'en pose AUCUN (surtout pas `SA_RESTART`, voir `src/emit.c`).
    pub sa_flags: i32,
    /// `void (*sa_restorer)(void)` : toujours 0 ici.
    pub sa_restorer: usize,
}

/// Déclare chaque constante UNE fois, avec son type : le nom typé pour le code, et la ligne `(nom, valeur)` de [`CONSTANTES`] pour
/// la preuve. Deux listes séparées pourraient s'écarter ; ici il n'y en a qu'une.
macro_rules! constantes {
    (
        $($(#[$doc:meta])* $nom:ident : $type:ty = $valeur:expr;)*
        @ deja_declarees: $($autre:ident),* $(,)?
    ) => {
        $($(#[$doc])* pub const $nom: $type = $valeur;)*

        /// Les constantes que `src/` emploie et que le Rust emploie à son tour, avec leur valeur Darwin, DANS L'ORDRE où
        /// `tests/diff/probe_sys.c` les imprime. Chacune est recoupée par la sonde (le test de disposition échoue si le
        /// compilateur C du système en donne une autre).
        // POURQUOI `as` ici : `usize` -> `i64` n'a pas de `From`, et c'est une constante évaluée à la compilation (aucune
        // valeur ne peut déborder : la plus grande est 0x40). Le lint reste actif partout ailleurs.
        #[allow(clippy::as_conversions)]
        pub const CONSTANTES: &[(&str, i64)] = &[$((stringify!($nom), $valeur as i64),)* $((stringify!($autre), $autre as i64)),*];
    };
}

use jbig::{JBG_DPON, JBG_ILEAVE, JBG_LRLTWO, JBG_SMID, JBG_TPBON, JBG_TPDON};

constantes! {
    /// `POLLIN` : des octets à lire.
    POLLIN: CShort = 0x0001;
    /// `POLLOUT` : de la place pour écrire.
    POLLOUT: CShort = 0x0004;
    /// `POLLERR` : erreur sur le descripteur.
    POLLERR: CShort = 0x0008;
    /// `POLLHUP` : l'autre bout est fermé.
    POLLHUP: CShort = 0x0010;
    /// `POLLNVAL` : le descripteur n'est pas ouvert.
    POLLNVAL: CShort = 0x0020;
    /// `SIGPIPE` : écriture sur un tuyau sans lecteur.
    SIGPIPE: CInt = 13;
    /// `SIGTERM` : l'arrêt demandé par cupsd.
    SIGTERM: CInt = 15;
    /// `SIG_IGN` : disposition « ignorer » (l'adresse 1 dans l'union du gestionnaire).
    SIG_IGN: usize = 1;
    /// `CLOCK_MONOTONIC` : 6 sous Darwin, 1 sous Linux. Les constantes qui DIFFÈRENT entre les deux systèmes (celle-ci, `EAGAIN`,
    /// `SA_RESTART`, `PIPE_BUF`) s'écrivent côte à côte, `if cfg!`, pour qu'on voie d'un coup d'œil ce qui change ; la sonde C de la
    /// machine qui joue le test dit laquelle est vraie.
    CLOCK_MONOTONIC: ClockId = if cfg!(target_os = "macos") { 6 } else { 1 };
    /// `F_GETFD`
    F_GETFD: CInt = 1;
    /// `F_GETFL`
    F_GETFL: CInt = 3;
    /// `O_RDONLY`
    O_RDONLY: CInt = 0;
    /// `O_WRONLY`
    O_WRONLY: CInt = 1;
    /// `O_ACCMODE` : le masque du mode d'accès dans les drapeaux de `F_GETFL`.
    O_ACCMODE: CInt = 3;
    /// `EINTR` : appel interrompu par un signal.
    EINTR: CInt = 4;
    /// `EAGAIN` : réessayer (descripteur non bloquant sans donnée ni place). 35 sous Darwin, 11 sous Linux.
    EAGAIN: CInt = if cfg!(target_os = "macos") { 35 } else { 11 };
    /// `EPIPE` : le lecteur du tuyau a disparu.
    EPIPE: CInt = 32;
    /// `EBADF` : descripteur invalide.
    EBADF: CInt = 9;
    /// `EINVAL` : argument invalide.
    EINVAL: CInt = 22;
    /// `SIG_DFL` : disposition « par défaut » (l'adresse 0).
    SIG_DFL: usize = 0;
    /// `SA_RESTART` : que le filtre ne pose JAMAIS (un `poll`/`write` relancé en silence ne rendrait pas la main à SIGTERM).
    /// 2 sous Darwin, `0x1000_0000` sous Linux.
    SA_RESTART: CInt = if cfg!(target_os = "macos") { 2 } else { 0x1000_0000 };
    /// `O_RDWR`
    O_RDWR: CInt = 2;
    /// `PIPE_BUF` : la plus grande écriture que POSIX garantit atomique sur un tuyau (512 sous macOS, 4096 sous Linux).
    PIPE_BUF: usize = if cfg!(target_os = "macos") { 512 } else { 4096 };
    // JBIG-KIT (`jbig.h`) : l'ordre et les options du réglage HP (0x03 et 0x5c), déclarées dans `jbig.rs` où elles servent.
    @ deja_declarees: JBG_SMID, JBG_ILEAVE, JBG_DPON, JBG_TPBON, JBG_TPDON, JBG_LRLTWO
}
