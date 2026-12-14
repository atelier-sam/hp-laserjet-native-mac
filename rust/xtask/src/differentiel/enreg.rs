//! Le codec des enregistrements échangés avec les aides C de `tests/diff/` (format défini dans `tests/diff/diff.h`, décrit en
//! tête de `docs/dev/RUST-ARCHITECTURE.md`).
//!
//! Un enregistrement : un `u32` petit-boutiste N, puis N octets de charge utile. Dans la charge utile, un entier est un `u32`
//! petit-boutiste et un « champ » est un `u32` de longueur suivi de ces octets. Aucun séparateur : des octets quelconques (NUL
//! compris) passent sans ambiguïté. Un flux qui finit au milieu d'un enregistrement est une faute, jamais une fin normale.

use std::io::{Read, Write};

/// Au-delà, la longueur annoncée est une corruption du flux, pas un cas (même plafond que `DIFF_RECORD_MAX` du C : 64 Mio).
pub const ENREG_MAX: usize = 64 << 20;

/// Construit une charge utile.
#[derive(Debug, Default)]
pub struct Ecrivain {
    octets: Vec<u8>,
}

impl Ecrivain {
    pub fn u32(&mut self, v: u32) -> &mut Self {
        self.octets.extend_from_slice(&v.to_le_bytes());
        self
    }

    /// Un entier de 64 bits, comme l'écrit `dbuf_u64` du C : la moitié haute puis la moitié basse, chacune un `u32` petit-boutiste.
    pub fn u64(&mut self, v: u64) -> &mut Self {
        self.u32(u32::try_from(v >> 32).unwrap_or(u32::MAX));
        self.u32(u32::try_from(v & 0xFFFF_FFFF).unwrap_or(u32::MAX))
    }

    /// Un champ : sa longueur sur 32 bits puis ses octets. Refuse (au lieu de tronquer) un champ qui ne tient pas sur 32 bits.
    pub fn champ(&mut self, b: &[u8]) -> Result<&mut Self, String> {
        let n = u32::try_from(b.len()).map_err(|_| "champ de plus de 4 Gio".to_string())?;
        self.u32(n);
        self.octets.extend_from_slice(b);
        Ok(self)
    }

    /// Des octets SANS leur longueur : pour les sorties de l'aide `encode`, dont les blobs portent leur propre longueur en tête
    /// (`dbuf_put` du C).
    pub fn brut(&mut self, b: &[u8]) -> &mut Self {
        self.octets.extend_from_slice(b);
        self
    }

    pub fn octets(self) -> Vec<u8> {
        self.octets
    }
}

/// Lit une charge utile ; toute lecture hors des bornes est une faute du flux, jamais un débordement.
#[derive(Debug)]
pub struct Lecteur<'a> {
    p: &'a [u8],
    pos: usize,
}

impl<'a> Lecteur<'a> {
    pub const fn nouveau(p: &'a [u8]) -> Self {
        Self { p, pos: 0 }
    }

    pub fn u32(&mut self) -> Result<u32, String> {
        let fin = self.pos.checked_add(4).ok_or("position hors limites")?;
        let q = self
            .p
            .get(self.pos..fin)
            .ok_or("enregistrement tronqué (entier)")?;
        self.pos = fin;
        let mut a = [0_u8; 4];
        a.copy_from_slice(q);
        Ok(u32::from_le_bytes(a))
    }

    /// Un entier de 64 bits : la moitié haute puis la moitié basse (`dcur_u64` du C).
    pub fn u64(&mut self) -> Result<u64, String> {
        let haut = u64::from(self.u32()?);
        Ok((haut << 32) | u64::from(self.u32()?))
    }

    pub fn champ(&mut self) -> Result<&'a [u8], String> {
        let n = usize::try_from(self.u32()?).map_err(|_| "longueur de champ hors limites")?;
        let fin = self.pos.checked_add(n).ok_or("position hors limites")?;
        let q = self
            .p
            .get(self.pos..fin)
            .ok_or("enregistrement tronqué (champ)")?;
        self.pos = fin;
        Ok(q)
    }

    /// Tout a été lu : des octets en trop après le dernier champ sont une faute de format.
    pub fn fin(&self) -> Result<(), String> {
        if self.pos == self.p.len() {
            Ok(())
        } else {
            Err("enregistrement : octets en trop après le dernier champ".into())
        }
    }
}

/// Lit un enregistrement. `Ok(None)` = fin propre du flux (aucun octet) ; un flux coupé au milieu est une erreur.
pub fn lire<R: Read>(r: &mut R) -> Result<Option<Vec<u8>>, String> {
    let mut h = [0_u8; 4];
    let mut lus = 0_usize;
    while lus < h.len() {
        let reste = h.get_mut(lus..).ok_or("tampon d'en-tête")?;
        match r.read(reste) {
            Ok(0) if lus == 0 => return Ok(None),
            Ok(0) => return Err("flux coupé dans un en-tête d'enregistrement".into()),
            Ok(k) => lus = lus.checked_add(k).ok_or("compteur hors limites")?,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => return Err(format!("lecture du flux : {e}")),
        }
    }
    let n = usize::try_from(u32::from_le_bytes(h)).map_err(|_| "longueur hors limites")?;
    if n > ENREG_MAX {
        return Err(format!(
            "enregistrement démesuré ({n} octets) : longueur corrompue ?"
        ));
    }
    let mut charge = Vec::new();
    charge
        .try_reserve_exact(n)
        .map_err(|_| format!("mémoire refusée pour un enregistrement de {n} octets"))?;
    charge.resize(n, 0);
    r.read_exact(&mut charge)
        .map_err(|e| format!("flux coupé dans une charge utile de {n} octets : {e}"))?;
    Ok(Some(charge))
}

/// Écrit un enregistrement (en-tête puis charge utile).
pub fn ecrire<W: Write>(w: &mut W, charge: &[u8]) -> Result<(), String> {
    let n = u32::try_from(charge.len()).map_err(|_| "enregistrement de plus de 4 Gio")?;
    w.write_all(&n.to_le_bytes())
        .and_then(|()| w.write_all(charge))
        .map_err(|e| format!("écriture du flux : {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn un_enregistrement_fait_l_aller_retour() -> Result<(), String> {
        let mut e = Ecrivain::default();
        e.u32(7).champ(b"ab\0c")?.champ(b"")?;
        let charge = e.octets();
        let mut flux = Vec::new();
        ecrire(&mut flux, &charge)?;
        let longueur = u8::try_from(charge.len()).map_err(|e| e.to_string())?;
        assert_eq!(flux.get(..4), Some(&[longueur, 0, 0, 0][..]));
        let relu = lire(&mut flux.as_slice())?.ok_or("fin inattendue")?;
        assert_eq!(relu, charge);
        let mut l = Lecteur::nouveau(&relu);
        assert_eq!(l.u32()?, 7);
        assert_eq!(l.champ()?, b"ab\0c");
        assert_eq!(l.champ()?, b"");
        l.fin()
    }

    #[test]
    fn un_u64_s_ecrit_haut_puis_bas_et_se_relit() -> Result<(), String> {
        let mut e = Ecrivain::default();
        e.u64(0x0123_4567_89AB_CDEF).u64(u64::MAX).u64(1);
        let charge = e.octets();
        // La moitié haute (0x01234567) d'abord, puis la basse (0x89ABCDEF), chacune petit-boutiste.
        assert_eq!(
            charge.get(..8),
            Some(&[0x67, 0x45, 0x23, 0x01, 0xEF, 0xCD, 0xAB, 0x89][..])
        );
        let mut l = Lecteur::nouveau(&charge);
        assert_eq!(l.u64()?, 0x0123_4567_89AB_CDEF);
        assert_eq!(l.u64()?, u64::MAX);
        assert_eq!(l.u64()?, 1);
        l.fin()
    }

    #[test]
    fn les_octets_bruts_n_ont_pas_de_longueur() {
        let mut e = Ecrivain::default();
        e.u32(1).brut(b"ab").brut(b"");
        assert_eq!(e.octets(), [1, 0, 0, 0, b'a', b'b']);
    }

    #[test]
    fn un_flux_vide_finit_proprement_un_flux_coupe_est_une_faute() {
        assert_eq!(lire(&mut [].as_slice()), Ok(None));
        assert!(lire(&mut [1_u8, 0].as_slice()).is_err()); // en-tête coupé
        assert!(lire(&mut [4_u8, 0, 0, 0, 1].as_slice()).is_err()); // charge coupée
        assert!(lire(&mut [0xFF_u8, 0xFF, 0xFF, 0x7F].as_slice()).is_err()); // longueur démesurée
    }

    #[test]
    fn le_lecteur_refuse_de_sortir_de_ses_bornes() {
        assert!(Lecteur::nouveau(&[1, 2, 3]).u32().is_err());
        assert!(Lecteur::nouveau(&[9, 0, 0, 0, 1]).champ().is_err());
        let mut l = Lecteur::nouveau(&[0, 0, 0, 0, 1]);
        assert_eq!(l.champ(), Ok(&b""[..]));
        assert!(l.fin().is_err()); // un octet en trop
    }
}
