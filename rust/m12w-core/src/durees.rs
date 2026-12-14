//! Les sept DURÉES de la conversation avec l'imprimante, nommées, avec leur unité dans le type (D21). Miroir de la table `T_TABLE` de
//! `src/printer.c` et de `m12w_duration_parse` / `m12w_durations_load`.
//!
//! Une durée est une [`Duree`] : des MILLISECONDES, jamais un entier nu. La table ci-dessous est la source de vérité de la
//! documentation ; le test `la_table_de_la_documentation_est_celle_du_tableau` la relit dans ce fichier et la compare au tableau, et
//! `cargo xtask verifier` recoupe les défauts, le plancher et le plafond avec `src/printer.h` et `src/printer.c`.
//!
//! | Durée                      | Défaut (s) | Rôle |
//! |----------------------------|-----------:|------|
//! | `M12W_T_PROBE_SOFT_MS`     |          5 | sonde sans réponse : INFO « l'imprimante ne répond pas encore » |
//! | `M12W_T_PROBE_MS`          |         45 | sonde sans réponse : échec, aucun octet de travail parti |
//! | `M12W_T_ATTENTION_PRE_MS`  |        600 | intervention demandée AVANT le premier octet (papier, porte, bourrage) |
//! | `M12W_T_ATTENTION_MID_MS`  |        600 | intervention à une frontière ; aucun octet accepté pendant un tampon ; plafond du JOB END |
//! | `M12W_T_CLOSE_MS`          |          5 | écriture de END_DOC + épilogue |
//! | `M12W_T_JOBEND_MS`         |         60 | attente du JOB END après l'épilogue, sans état récupérable actif |
//! | `M12W_T_DEBOUNCE_MS`       |        0,5 | un changement d'état n'est pas écrit plus d'une fois dans ce délai |
//!
//! Une valeur lue de l'environnement (`M12W_T_<NOM>`, pour les bancs seulement) est PURE à lire ([`lire`]) : des chiffres décimaux
//! précédés d'un `-` éventuel, RIEN d'autre ; tout le reste est illisible et rend le défaut. Une valeur lisible est bornée à
//! [[`PLANCHER`], [`PLAFOND`]] : 0 et les négatives donnent le plancher (une durée à 0 ne SUPPRIME pas l'attente), une valeur qui
//! déborde donne le plafond (elle ne la rend pas infinie).
//!
//! Aucune fonction d'ici ne lit l'environnement : [`Durees::charger`] reçoit la fonction qui répond à « quelle est la valeur de
//! `M12W_T_X` ? ». Le processus lui donnera `std::env::var` (mission P3.5b) ; un banc, une table.

use crate::jusqu_au_nul;

/// Une durée en MILLISECONDES. Le champ est privé : on la construit par [`Duree::depuis_ms`], on la lit par [`Duree::ms`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Duree(u32);

impl Duree {
    #[must_use]
    pub const fn depuis_ms(ms: u32) -> Self {
        Self(ms)
    }

    /// Une durée en secondes entières.
    #[must_use]
    pub const fn depuis_s(s: u32) -> Self {
        Self(s.saturating_mul(1000))
    }

    #[must_use]
    pub const fn ms(self) -> u32 {
        self.0
    }
}

/// Plancher d'une valeur lue : 50 ms.
pub const PLANCHER: Duree = Duree::depuis_ms(50);
/// Plafond d'une valeur lue : une heure.
pub const PLAFOND: Duree = Duree::depuis_s(3600);

/// Les sept durées, dans l'ordre de `m12w_duration_id` du C.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Delai {
    SondeDouce,
    Sonde,
    AttenteAvant,
    AttenteMilieu,
    Fermeture,
    FinDeTravail,
    Rebond,
}

/// Les sept durées, dans l'ordre du C.
pub const DELAIS: [Delai; 7] = [
    Delai::SondeDouce,
    Delai::Sonde,
    Delai::AttenteAvant,
    Delai::AttenteMilieu,
    Delai::Fermeture,
    Delai::FinDeTravail,
    Delai::Rebond,
];

impl Delai {
    /// La position dans l'énumération du C (`M12W_T_PROBE_SOFT_MS` = 0...).
    #[must_use]
    pub const fn indice(self) -> usize {
        match self {
            Self::SondeDouce => 0,
            Self::Sonde => 1,
            Self::AttenteAvant => 2,
            Self::AttenteMilieu => 3,
            Self::Fermeture => 4,
            Self::FinDeTravail => 5,
            Self::Rebond => 6,
        }
    }

    /// Le nom de la variable d'environnement qui la surcharge.
    #[must_use]
    pub const fn nom_env(self) -> &'static str {
        match self {
            Self::SondeDouce => "M12W_T_PROBE_SOFT_MS",
            Self::Sonde => "M12W_T_PROBE_MS",
            Self::AttenteAvant => "M12W_T_ATTENTION_PRE_MS",
            Self::AttenteMilieu => "M12W_T_ATTENTION_MID_MS",
            Self::Fermeture => "M12W_T_CLOSE_MS",
            Self::FinDeTravail => "M12W_T_JOBEND_MS",
            Self::Rebond => "M12W_T_DEBOUNCE_MS",
        }
    }

    /// Le défaut du plan (valeurs de départ, mesurées en P5).
    #[must_use]
    pub const fn defaut(self) -> Duree {
        match self {
            Self::SondeDouce | Self::Fermeture => Duree::depuis_ms(5_000),
            Self::Sonde => Duree::depuis_ms(45_000),
            Self::AttenteAvant | Self::AttenteMilieu => Duree::depuis_ms(600_000),
            Self::FinDeTravail => Duree::depuis_ms(60_000),
            Self::Rebond => Duree::depuis_ms(500),
        }
    }
}

/// Lit une valeur de durée : des chiffres décimaux précédés d'un `-` éventuel, rien d'autre (ni espace, ni `+`, ni `0x`, ni `1e3`,
/// ni texte vide) ; tout le reste rend `defaut`. Une valeur lisible est bornée à [[`PLANCHER`], [`PLAFOND`]]. Une chaîne C : un NUL la
/// termine ([`jusqu_au_nul`]).
#[must_use]
pub fn lire(texte: &[u8], defaut: Duree) -> Duree {
    let texte = jusqu_au_nul(texte);
    let (negatif, chiffres) = match texte.strip_prefix(b"-") {
        Some(reste) => (true, reste),
        None => (false, texte),
    };
    if chiffres.is_empty() {
        return defaut; // « » et « - »
    }
    let plafond = i64::from(PLAFOND.ms());
    let mut v: i64 = 0;
    for &c in chiffres {
        if !c.is_ascii_digit() {
            return defaut;
        }
        // On cesse de grossir au-delà du plafond : la valeur reste énorme (donc plafonnée) sans jamais déborder, quel que soit le
        // nombre de chiffres.
        if v <= plafond.saturating_mul(10) {
            v = v
                .saturating_mul(10)
                .saturating_add(i64::from(c.saturating_sub(b'0')));
        }
    }
    if negatif {
        v = v.saturating_neg();
    }
    let borne = v.clamp(i64::from(PLANCHER.ms()), plafond);
    Duree::depuis_ms(u32::try_from(borne).unwrap_or(PLAFOND.ms()))
}

/// Les sept durées d'un travail.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Durees([Duree; 7]);

impl Default for Durees {
    fn default() -> Self {
        Self::defauts()
    }
}

impl Durees {
    /// Les défauts du plan.
    #[must_use]
    pub const fn defauts() -> Self {
        Self([
            Delai::SondeDouce.defaut(),
            Delai::Sonde.defaut(),
            Delai::AttenteAvant.defaut(),
            Delai::AttenteMilieu.defaut(),
            Delai::Fermeture.defaut(),
            Delai::FinDeTravail.defaut(),
            Delai::Rebond.defaut(),
        ])
    }

    /// Lit les sept durées par `env(nom)`. Une variable absente laisse le défaut ; une variable illisible aussi ([`lire`]).
    pub fn charger<S: AsRef<[u8]>>(env: impl Fn(&str) -> Option<S>) -> Self {
        let mut d = Self::defauts();
        for (case, delai) in d.0.iter_mut().zip(DELAIS) {
            if let Some(v) = env(delai.nom_env()) {
                *case = lire(v.as_ref(), delai.defaut());
            }
        }
        d
    }

    /// La durée `delai`.
    #[must_use]
    pub fn get(&self, delai: Delai) -> Duree {
        self.0
            .get(delai.indice())
            .copied()
            .unwrap_or_else(|| delai.defaut())
    }

    /// Les mêmes durées, `delai` remplacée par `valeur` SANS borne : les bancs imposent des durées courtes (le plancher de 50 ms est
    /// celui de la LECTURE de l'environnement, pas une contrainte de l'imprimante, qui prend ce qu'on lui donne).
    #[must_use]
    pub fn avec(mut self, delai: Delai, valeur: Duree) -> Self {
        if let Some(case) = self.0.get_mut(delai.indice()) {
            *case = valeur;
        }
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    // ---- test_printer.c : durations ----

    #[test]
    fn les_noms_et_les_defauts() {
        let noms = [
            "M12W_T_PROBE_SOFT_MS",
            "M12W_T_PROBE_MS",
            "M12W_T_ATTENTION_PRE_MS",
            "M12W_T_ATTENTION_MID_MS",
            "M12W_T_CLOSE_MS",
            "M12W_T_JOBEND_MS",
            "M12W_T_DEBOUNCE_MS",
        ];
        let defauts = [5000, 45000, 600_000, 600_000, 5000, 60000, 500];
        for (i, delai) in DELAIS.into_iter().enumerate() {
            assert_eq!(delai.indice(), i);
            assert_eq!(Some(&delai.nom_env()), noms.get(i));
            assert_eq!(Some(&delai.defaut().ms()), defauts.get(i));
        }
        assert_eq!(PLANCHER.ms(), 50);
        assert_eq!(PLAFOND.ms(), 3_600_000);
    }

    #[test]
    fn la_table_de_la_documentation_est_celle_du_tableau() -> Result<(), String> {
        // La table du commentaire de ce fichier, lue dans ce fichier : une durée dont le défaut change d'un côté seul rougit.
        let source = include_str!("durees.rs");
        let mut doc: BTreeMap<&str, f64> = BTreeMap::new();
        for ligne in source
            .lines()
            .filter_map(|l| l.strip_prefix("//! | `M12W_T_"))
        {
            let colonnes: Vec<&str> = ligne.split('|').map(str::trim).collect();
            let nom = colonnes
                .first()
                .ok_or("colonne du nom")?
                .trim_end_matches('`');
            let secondes = colonnes
                .get(1)
                .ok_or("colonne des secondes")?
                .replace(',', ".");
            let secondes: f64 = secondes.parse().map_err(|e| format!("{nom} : {e}"))?;
            doc.insert(nom, secondes);
        }
        assert_eq!(doc.len(), DELAIS.len(), "{doc:?}");
        for delai in DELAIS {
            let nom = delai.nom_env().trim_start_matches("M12W_T_");
            let s = doc
                .get(nom)
                .ok_or_else(|| format!("{nom} absent de la table"))?;
            let ms = f64::from(delai.defaut().ms());
            assert!(
                (s * 1000.0 - ms).abs() < 0.5,
                "{nom} : {s} s dans la doc, {ms} ms dans le tableau"
            );
        }
        Ok(())
    }

    #[test]
    fn lire_borne_ou_rend_le_defaut() {
        let defaut = Duree::depuis_ms(777);
        let cas: [(&[u8], u32); 33] = [
            (b"0", 50),
            (b"1", 50),
            (b"49", 50),
            (b"50", 50),
            (b"51", 51),
            (b"500", 500),
            (b"600000", 600_000),
            (b"3600000", 3_600_000),
            (b"3600001", 3_600_000),
            (b"99999999", 3_600_000),
            (b"99999999999999999999999999999999999999", 3_600_000), // déborde tout entier : plafond, pas de panique
            (b"-0", 50),
            (b"-1", 50),
            (b"-500", 50),
            (b"-99999999999999999999999999", 50),
            (b"007", 50),
            (b"000000000000000000000000600", 600),
            // illisible
            (b"", 777),
            (b"-", 777),
            (b"abc", 777),
            (b"12x", 777),
            (b"x12", 777),
            (b" 12", 777),
            (b"12 ", 777),
            (b"+5", 777),
            (b"1e3", 777),
            (b"0x10", 777),
            (b"1.5", 777),
            (b"1,5", 777),
            (b"--5", 777),
            (b"5-", 777),
            (b"\n500", 777),
            (b"500\n", 777),
        ];
        for (texte, attendu) in cas {
            assert_eq!(
                lire(texte, defaut).ms(),
                attendu,
                "{}",
                String::from_utf8_lossy(texte)
            );
        }
        assert_eq!(lire("５".as_bytes(), defaut).ms(), 777); // « ５ » pleine largeur
        // une chaîne C : un NUL la termine
        assert_eq!(lire(b"500\0abc", defaut).ms(), 500);
        assert_eq!(lire(b"\x00500", defaut).ms(), 777);
        // quoi qu'on lui donne, le résultat est le défaut OU dans [plancher, plafond]
        let mut v: i64 = -70;
        while v <= 3_600_100 {
            let d = lire(v.to_string().as_bytes(), defaut).ms();
            assert!((PLANCHER.ms()..=PLAFOND.ms()).contains(&d), "{v} -> {d}");
            v += 977;
        }
    }

    #[test]
    fn charger_ne_demande_que_les_sept_variables() {
        use std::cell::RefCell;
        let demandes: RefCell<Vec<String>> = RefCell::new(Vec::new());
        let table: RefCell<BTreeMap<&'static str, &'static str>> = RefCell::new(BTreeMap::new());
        let env = |nom: &str| -> Option<&'static str> {
            demandes.borrow_mut().push(nom.to_owned());
            table.borrow().get(nom).copied()
        };
        let d = Durees::charger(env);
        let noms: Vec<String> = DELAIS.iter().map(|x| x.nom_env().to_owned()).collect();
        assert_eq!(*demandes.borrow(), noms); // dans l'ordre, une fois chacune
        for delai in DELAIS {
            assert_eq!(d.get(delai), delai.defaut());
        }
        assert_eq!(d, Durees::defauts());
        for delai in DELAIS {
            table.borrow_mut().insert(delai.nom_env(), "1234");
        }
        let d = Durees::charger(env);
        for delai in DELAIS {
            assert_eq!(d.get(delai).ms(), 1234);
        }
        table.borrow_mut().insert("M12W_T_CLOSE_MS", "0");
        table.borrow_mut().insert("M12W_T_JOBEND_MS", "illisible");
        table.borrow_mut().insert("M12W_T_PROBE_MS", "99999999999");
        let d = Durees::charger(env);
        assert_eq!(d.get(Delai::Fermeture), PLANCHER);
        assert_eq!(d.get(Delai::FinDeTravail).ms(), 60_000);
        assert_eq!(d.get(Delai::Sonde), PLAFOND);
        assert_eq!(d.get(Delai::Rebond).ms(), 1234);
    }

    #[test]
    fn avec_ne_borne_pas() {
        let d = Durees::defauts().avec(Delai::Rebond, Duree::depuis_ms(0));
        assert_eq!(d.get(Delai::Rebond).ms(), 0);
        assert_eq!(d.get(Delai::Sonde), Delai::Sonde.defaut());
    }
}
