//! Codes d'erreur internes : le miroir de `src/errors.h`, même table, même ordre, mêmes textes.
//!
//! Chaque module renvoie `Ok` ou un de ces codes ; le binaire les traduit en message `ERROR:` et en code de sortie. Un
//! code, jamais un `errno` brut : le message dit CE QUI est refusé.
//!
//! La correspondance avec le C est tenue par DEUX gardes, pas une confiance : `cargo xtask verifier` compare cette table à
//! `src/errors.h` lu comme du texte (noms, ordre, valeurs, messages), et `cargo xtask differentiel erreurs` compare
//! `message_du_code` à `m12w_strerror` du vrai C, code par code.

use std::fmt;

/// Une erreur interne. Les discriminants sont ceux de l'énumération C `m12w_err` (`M12W_OK` vaut 0 et n'a pas de
/// variante ici : le succès est le `Ok` d'un `Result`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[repr(u8)]
pub enum Erreur {
    /// `M12W_E_ARG` : appel invalide, un bug de l'appelant et non une entrée hostile.
    Arg = 1,
    /// `M12W_E_RANGE` : dimension ou valeur hors des plafonds documentés.
    Range = 2,
    /// `M12W_E_NOMEM` : allocation refusée, ou tampon au-delà de son plafond.
    NoMem = 3,
    /// `M12W_E_IO` : lecture ou écriture impossible.
    Io = 4,
    /// `M12W_E_JBIG` : le codeur JBIG a échoué ou rendu un flux incohérent.
    Jbig = 5,
    /// `M12W_E_PPD` : PPD illisible, incohérent, ou gabarit `*cupsPJL` refusé.
    Ppd = 6,
    /// `M12W_E_INPUT` : entrée raster hors du périmètre mesuré.
    Input = 7,
    /// `M12W_E_TRUNC` : flux raster tronqué.
    Trunc = 8,
    /// `M12W_E_STOP` : arrêt demandé (SIGTERM de cupsd).
    Stop = 9,
    /// `M12W_E_TIMEOUT` : attente bornée arrivée à échéance.
    Timeout = 10,
}

/// Toutes les erreurs, dans l'ordre de `src/errors.h`.
pub const TOUTES: [Erreur; 10] = [
    Erreur::Arg,
    Erreur::Range,
    Erreur::NoMem,
    Erreur::Io,
    Erreur::Jbig,
    Erreur::Ppd,
    Erreur::Input,
    Erreur::Trunc,
    Erreur::Stop,
    Erreur::Timeout,
];

/// Le texte de `M12W_OK` (valeur 0) dans `m12w_strerror`.
pub const MESSAGE_OK: &str = "ok";
/// Le texte que `m12w_strerror` rend pour une valeur hors de l'énumération.
pub const MESSAGE_INCONNU: &str = "erreur inconnue";

impl Erreur {
    /// La valeur numérique du C (1 à 10).
    #[must_use]
    pub const fn code(self) -> u8 {
        // Un `match` plutôt que `self as u8` : la barre du dépôt interdit `as`, et le `match` se relit contre errors.h.
        match self {
            Self::Arg => 1,
            Self::Range => 2,
            Self::NoMem => 3,
            Self::Io => 4,
            Self::Jbig => 5,
            Self::Ppd => 6,
            Self::Input => 7,
            Self::Trunc => 8,
            Self::Stop => 9,
            Self::Timeout => 10,
        }
    }

    /// Le nom de l'énumérateur C (`M12W_E_ARG`…), pour que `xtask verifier` le recoupe avec `src/errors.h`.
    #[must_use]
    pub const fn nom_c(self) -> &'static str {
        match self {
            Self::Arg => "M12W_E_ARG",
            Self::Range => "M12W_E_RANGE",
            Self::NoMem => "M12W_E_NOMEM",
            Self::Io => "M12W_E_IO",
            Self::Jbig => "M12W_E_JBIG",
            Self::Ppd => "M12W_E_PPD",
            Self::Input => "M12W_E_INPUT",
            Self::Trunc => "M12W_E_TRUNC",
            Self::Stop => "M12W_E_STOP",
            Self::Timeout => "M12W_E_TIMEOUT",
        }
    }

    /// Le texte de `m12w_strerror`, octet pour octet.
    #[must_use]
    pub const fn message(self) -> &'static str {
        match self {
            Self::Arg => "appel invalide",
            Self::Range => "valeur hors des plafonds",
            Self::NoMem => "mémoire insuffisante",
            Self::Io => "erreur d'entrée-sortie",
            Self::Jbig => "échec de l'encodage JBIG",
            Self::Ppd => "PPD refusé",
            Self::Input => "entrée hors du périmètre mesuré",
            Self::Trunc => "flux raster tronqué",
            Self::Stop => "arrêt demandé",
            Self::Timeout => "délai dépassé",
        }
    }

    /// L'erreur qui porte ce code numérique, `None` pour 0 (succès) et pour toute valeur hors table.
    #[must_use]
    pub fn depuis_code(code: u32) -> Option<Self> {
        TOUTES.iter().copied().find(|e| u32::from(e.code()) == code)
    }
}

/// Le texte de `m12w_strerror` pour une valeur numérique quelconque : `ok` pour 0, le texte de l'erreur pour 1 à 10,
/// `erreur inconnue` pour tout le reste (la sortie du `switch` du C).
#[must_use]
pub fn message_du_code(code: u32) -> &'static str {
    if code == 0 {
        return MESSAGE_OK;
    }
    Erreur::depuis_code(code).map_or(MESSAGE_INCONNU, Erreur::message)
}

impl fmt::Display for Erreur {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.message())
    }
}

impl std::error::Error for Erreur {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn les_codes_sont_ceux_du_c_dans_l_ordre() {
        for (i, e) in TOUTES.iter().enumerate() {
            assert_eq!(usize::from(e.code()), i.saturating_add(1), "{e:?}");
        }
    }

    #[test]
    fn aucun_texte_ni_nom_en_double() {
        for (i, a) in TOUTES.iter().enumerate() {
            for b in TOUTES.iter().skip(i.saturating_add(1)) {
                assert_ne!(a.message(), b.message());
                assert_ne!(a.nom_c(), b.nom_c());
            }
        }
    }

    #[test]
    fn le_code_zero_et_les_inconnus_ont_leur_texte() {
        assert_eq!(message_du_code(0), "ok");
        assert_eq!(message_du_code(11), "erreur inconnue");
        assert_eq!(message_du_code(u32::MAX), "erreur inconnue");
        assert_eq!(message_du_code(3), "mémoire insuffisante");
    }

    #[test]
    fn depuis_code_est_la_reciproque_de_code() {
        for e in TOUTES {
            assert_eq!(Erreur::depuis_code(u32::from(e.code())), Some(e));
        }
        assert_eq!(Erreur::depuis_code(0), None);
        assert_eq!(Erreur::depuis_code(11), None);
    }

    #[test]
    fn display_est_le_texte_du_c() {
        assert_eq!(Erreur::Ppd.to_string(), "PPD refusé");
    }
}
