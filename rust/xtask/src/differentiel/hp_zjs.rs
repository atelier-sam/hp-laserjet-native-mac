//! Lecture d'un flux ZjStream produit par le filtre de HP (`captures/hp-<famille>/<cas>.zjs`), pour deux usages du différentiel :
//! le corpus réel de `zjs` (les vrais chunks de HP, ré-écrits par le C et par le Rust) et le jeu d'or triple (les octets d'une page de
//! HP contre ceux du C et du Rust).
//!
//! Le flux commence par un prologue PJL (`@PJL ... ENTER LANGUAGE=ZJS`), puis la signature `JZJZ`, puis des chunks jusqu'à `END_DOC`.
//! Un chunk est `u32 total, u32 genre, u32 nitems, u16 octets d'items, "ZZ"`, suivi de `nitems` items de 12 octets
//! (`u32 12, u16 genre, u16 0x0100, u32 valeur`) ou, sans item, de `total - 16` octets de charge. Ce lecteur ne fait confiance à
//! RIEN : une longueur qui sort du flux, un total incohérent avec les items, un « ZZ » absent sont une erreur, jamais une lecture
//! hors tranche.

/// `START_PAGE`, `END_PAGE`, `END_DOC` (`src/zjs.h`).
const START_PAGE: u32 = 2;
const END_PAGE: u32 = 3;
const END_DOC: u32 = 1;

/// Un chunk lu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chunk<'a> {
    /// Son genre (`ZJS_START_PAGE`…).
    pub genre: u32,
    /// Ses items `(genre, valeur)`, vide pour un chunk à charge.
    pub items: Vec<(u16, u32)>,
    /// Sa charge brute, vide pour un chunk à items.
    pub charge: &'a [u8],
    /// Tous ses octets, en-tête compris.
    pub brut: &'a [u8],
    /// Son décalage dans le flux.
    pub debut: usize,
}

fn u32be(o: &[u8], pos: usize) -> Result<u32, String> {
    let b: [u8; 4] = o
        .get(pos..pos.saturating_add(4))
        .and_then(|s| s.try_into().ok())
        .ok_or_else(|| format!("chunk tronqué à l'octet {pos}"))?;
    Ok(u32::from_be_bytes(b))
}

fn u16be(o: &[u8], pos: usize) -> Result<u16, String> {
    let b: [u8; 2] = o
        .get(pos..pos.saturating_add(2))
        .and_then(|s| s.try_into().ok())
        .ok_or_else(|| format!("chunk tronqué à l'octet {pos}"))?;
    Ok(u16::from_be_bytes(b))
}

/// Les chunks du flux, de la signature `JZJZ` à `END_DOC` compris (ou à la fin du flux s'il n'y a pas d'`END_DOC`).
pub fn chunks(octets: &[u8]) -> Result<Vec<Chunk<'_>>, String> {
    let debut = octets
        .windows(4)
        .position(|w| w == b"JZJZ")
        .ok_or("signature JZJZ absente")?
        .saturating_add(4);
    let mut pos = debut;
    let mut sortie = Vec::new();
    while pos < octets.len() {
        let total = usize::try_from(u32be(octets, pos)?).map_err(|_| "total hors limites")?;
        let genre = u32be(octets, pos.saturating_add(4))?;
        let nitems = usize::try_from(u32be(octets, pos.saturating_add(8))?)
            .map_err(|_| "nombre d'items hors limites")?;
        let octets_items = usize::from(u16be(octets, pos.saturating_add(12))?);
        if octets.get(pos.saturating_add(14)..pos.saturating_add(16)) != Some(b"ZZ") {
            return Err(format!(
                "« ZZ » absent de l'en-tête du chunk à l'octet {pos}"
            ));
        }
        let fin = pos
            .checked_add(total)
            .filter(|&f| total >= 16 && f <= octets.len())
            .ok_or_else(|| format!("chunk à l'octet {pos} : total {total} hors du flux"))?;
        let brut = octets.get(pos..fin).ok_or("chunk hors flux")?;
        let mut items = Vec::new();
        let charge;
        if nitems == 0 {
            charge = brut.get(16..).unwrap_or_default();
            if octets_items != 0 {
                return Err(format!(
                    "chunk à l'octet {pos} : 0 item mais {octets_items} octets d'items"
                ));
            }
        } else {
            charge = &[];
            let attendu = nitems.saturating_mul(12);
            if octets_items != attendu || total != attendu.saturating_add(16) {
                return Err(format!(
                    "chunk à l'octet {pos} : {nitems} items, {octets_items} octets d'items, total {total} : incohérent"
                ));
            }
            for k in 0..nitems {
                let p = 16_usize.saturating_add(k.saturating_mul(12));
                if u32be(brut, p)? != 12 || u16be(brut, p.saturating_add(6))? != 0x0100 {
                    return Err(format!(
                        "chunk à l'octet {pos}, item {k} : ni 12 ni drapeau 0x0100"
                    ));
                }
                items.push((
                    u16be(brut, p.saturating_add(4))?,
                    u32be(brut, p.saturating_add(8))?,
                ));
            }
        }
        sortie.push(Chunk {
            genre,
            items,
            charge,
            brut,
            debut: pos,
        });
        pos = fin;
        if genre == END_DOC {
            break;
        }
    }
    Ok(sortie)
}

/// Les pages du flux : pour chacune, les octets de `START_PAGE` à `END_PAGE` compris.
pub fn pages(octets: &[u8]) -> Result<Vec<&[u8]>, String> {
    let mut pages = Vec::new();
    let mut debut: Option<usize> = None;
    for c in chunks(octets)? {
        if c.genre == START_PAGE {
            debut = Some(c.debut);
        }
        if c.genre == END_PAGE {
            let d = debut.take().ok_or("END_PAGE sans START_PAGE")?;
            let fin = c.debut.saturating_add(c.brut.len());
            pages.push(octets.get(d..fin).ok_or("page hors flux")?);
        }
    }
    Ok(pages)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Un chunk à items, construit à la main (indépendant de `m12w_core::zjs`).
    fn chunk_items(genre: u32, items: &[(u16, u32)]) -> Vec<u8> {
        let n = u32::try_from(items.len()).unwrap_or(0);
        let octets_items = n.saturating_mul(12);
        let mut v = Vec::new();
        v.extend(octets_items.saturating_add(16).to_be_bytes());
        v.extend(genre.to_be_bytes());
        v.extend(n.to_be_bytes());
        v.extend(u16::try_from(octets_items).unwrap_or(0).to_be_bytes());
        v.extend(b"ZZ");
        for &(g, val) in items {
            v.extend(12_u32.to_be_bytes());
            v.extend(g.to_be_bytes());
            v.extend(0x0100_u16.to_be_bytes());
            v.extend(val.to_be_bytes());
        }
        v
    }

    fn chunk_charge(genre: u32, charge: &[u8]) -> Vec<u8> {
        let mut v = Vec::new();
        v.extend(
            u32::try_from(charge.len())
                .unwrap_or(0)
                .saturating_add(16)
                .to_be_bytes(),
        );
        v.extend(genre.to_be_bytes());
        v.extend(0_u32.to_be_bytes());
        v.extend(0_u16.to_be_bytes());
        v.extend(b"ZZ");
        v.extend(charge);
        v
    }

    fn flux() -> Vec<u8> {
        let mut f = b"@PJL ENTER LANGUAGE=ZJS\r\nJZJZ".to_vec();
        f.extend(chunk_items(0, &[(1, 1)]));
        f.extend(chunk_items(START_PAGE, &[(3, 9), (4, 1)]));
        f.extend(chunk_charge(4, &[1, 2, 3, 4]));
        f.extend(chunk_charge(5, &[5, 6, 7, 8]));
        f.extend(chunk_items(6, &[]));
        f.extend(chunk_items(END_PAGE, &[]));
        f.extend(chunk_items(END_DOC, &[]));
        f.extend(b"@PJL EOJ\r\n");
        f
    }

    #[test]
    fn les_chunks_sont_lus_jusqu_a_end_doc() -> Result<(), String> {
        let f = flux();
        let c = chunks(&f)?;
        let genres: Vec<u32> = c.iter().map(|x| x.genre).collect();
        assert_eq!(genres, [0, 2, 4, 5, 6, 3, 1]);
        assert_eq!(
            c.get(1).map(|x| x.items.clone()),
            Some(vec![(3, 9), (4, 1)])
        );
        assert_eq!(c.get(2).map(|x| x.charge), Some(&[1_u8, 2, 3, 4][..]));
        Ok(())
    }

    #[test]
    fn une_page_va_de_start_page_a_end_page_compris() -> Result<(), String> {
        let f = flux();
        let p = pages(&f)?;
        assert_eq!(p.len(), 1);
        let page = p.first().ok_or("aucune page")?;
        let attendu: Vec<u8> = [
            chunk_items(START_PAGE, &[(3, 9), (4, 1)]),
            chunk_charge(4, &[1, 2, 3, 4]),
            chunk_charge(5, &[5, 6, 7, 8]),
            chunk_items(6, &[]),
            chunk_items(END_PAGE, &[]),
        ]
        .concat();
        assert_eq!(*page, attendu);
        Ok(())
    }

    #[test]
    fn un_flux_abime_est_une_erreur_jamais_une_lecture_hors_tranche() {
        assert!(chunks(b"pas de signature").is_err());
        let mut f = flux();
        f.truncate(f.len() - 14); // coupé dans END_DOC
        assert!(chunks(&f).is_err());
        let mut g = flux();
        let pos = g.windows(4).position(|w| w == b"JZJZ").unwrap_or(0);
        if let Some(o) = g.get_mut(pos + 4 + 14) {
            *o = b'Y'; // « ZZ » altéré
        }
        assert!(chunks(&g).is_err());
        let mut h = b"JZJZ".to_vec();
        h.extend(chunk_items(2, &[(1, 1)]));
        if let Some(o) = h.get_mut(4 + 3) {
            *o = 17; // total incohérent avec les items
        }
        assert!(chunks(&h).is_err());
    }
}
