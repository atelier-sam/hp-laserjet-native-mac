//! Lecture, comme TEXTE, de constantes du filtre C (`src/page.c`, `src/ppdmin.[ch]`, `src/errors.h`, `src/log.[ch]`,
//! `src/halftone_tables.[ch]`).
//!
//! WHY du texte et pas un lien de compilation : le C est l'oracle figé (README.md) et le Rust ne doit pas dépendre de lui à la
//! compilation. En revanche une table copiée à la main dans deux langages finit par diverger en silence (A13) : on la RELIT, et
//! `cargo xtask verifier` échoue au premier écart. Si le C change de forme au point que cette lecture n'y comprend plus rien,
//! l'échec est le bon résultat : il oblige à relire la règle côté Rust.

/// Une ligne de la table `PAPIERS[]` de `src/page.c` : `{largeur, hauteur, DMPAPER}` en points.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct EntreePapier {
    pub largeur: u32,
    pub hauteur: u32,
    pub code: u32,
}

/// Retire les commentaires `/* ... */` et `// ...` (ils contiennent des accolades et des virgules en prose).
pub fn sans_commentaires(s: &str) -> String {
    let mut sortie = String::with_capacity(s.len());
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        match (c, it.peek()) {
            ('/', Some('*')) => {
                it.next();
                let mut precedent = ' ';
                for x in it.by_ref() {
                    if precedent == '*' && x == '/' {
                        break;
                    }
                    precedent = x;
                }
                sortie.push(' ');
            }
            ('/', Some('/')) => {
                for x in it.by_ref() {
                    if x == '\n' {
                        sortie.push('\n');
                        break;
                    }
                }
            }
            _ => sortie.push(c),
        }
    }
    sortie
}

/// La table `PAPIERS[]` : `static const struct { uint32_t w, h, code; } PAPIERS[] = { {612, 792, 1}, ... };`
pub fn lire_papiers(page_c: &str) -> Result<Vec<EntreePapier>, String> {
    let propre = sans_commentaires(page_c);
    let (_, apres_nom) = propre
        .split_once("PAPIERS[]")
        .ok_or("src/page.c : la table PAPIERS[] est introuvable")?;
    let (_, apres_egal) = apres_nom
        .split_once('=')
        .ok_or("src/page.c : pas de `=` après PAPIERS[]")?;
    let (corps, _) = apres_egal
        .split_once("};")
        .ok_or("src/page.c : la table PAPIERS[] ne finit pas par `};`")?;
    let corps = corps
        .trim_start()
        .strip_prefix('{')
        .ok_or("src/page.c : la table PAPIERS[] ne s'ouvre pas par `{`")?;
    let mut entrees = Vec::new();
    for fragment in corps.split('}') {
        let Some((_, triplet)) = fragment.rsplit_once('{') else {
            if fragment.trim().trim_matches(',').trim().is_empty() {
                continue;
            }
            return Err(format!(
                "src/page.c : PAPIERS[] : texte inattendu « {} »",
                fragment.trim()
            ));
        };
        let nombres: Result<Vec<u32>, _> = triplet
            .split(',')
            .map(|n| n.trim().parse::<u32>())
            .collect();
        let nombres = nombres.map_err(|_| {
            format!(
                "src/page.c : PAPIERS[] : entrée illisible « {{{}}} »",
                triplet.trim()
            )
        })?;
        match nombres.as_slice() {
            [largeur, hauteur, code] => entrees.push(EntreePapier {
                largeur: *largeur,
                hauteur: *hauteur,
                code: *code,
            }),
            _ => {
                return Err(format!(
                    "src/page.c : PAPIERS[] : trois nombres attendus par entrée, trouvé « {{{}}} »",
                    triplet.trim()
                ));
            }
        }
    }
    if entrees.is_empty() {
        return Err("src/page.c : PAPIERS[] est vide".into());
    }
    Ok(entrees)
}

/// Valeur d'un `#define NOM valeur` entier de `src/ppdmin.h` : `N`, `Nu`, `(Nu)`, `(Au << Bu)` ou `((type)Au << Bu)`.
pub fn lire_define(entete: &str, nom: &str) -> Result<u32, String> {
    lire_define_de("src/ppdmin.h", entete, nom)
}

/// Retire la conversion C qui précède un nombre (`(size_t)256u`, ou `size_t)256u` une fois les parenthèses extérieures du
/// `#define` retirées). Un texte sans conversion est rendu tel quel ; une parenthèse fermante précédée d'autre chose qu'un nom de
/// type (lettres, chiffres, `_`, espaces) n'est pas une conversion : on la laisse, la lecture du nombre échouera bruyamment.
fn sans_conversion(t: &str) -> &str {
    match t.split_once(')') {
        Some((type_c, reste))
            if !type_c.trim().is_empty()
                && type_c
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == ' ' || c == '(') =>
        {
            reste
        }
        _ => t,
    }
}

/// Comme [`lire_define`], pour n'importe quel en-tête (`fichier` ne sert qu'aux messages).
pub fn lire_define_de(fichier: &str, entete: &str, nom: &str) -> Result<u32, String> {
    let ligne = entete
        .lines()
        .find_map(|l| {
            let reste = l.trim_start().strip_prefix("#define")?;
            let reste = reste.trim_start().strip_prefix(nom)?;
            reste.starts_with([' ', '\t']).then_some(reste)
        })
        .ok_or_else(|| format!("{fichier} : `#define {nom}` introuvable"))?;
    let valeur = sans_commentaires(ligne);
    let valeur = valeur
        .trim()
        .trim_start_matches('(')
        .trim_end_matches(')')
        .trim();
    let nombre = |t: &str| -> Result<u32, String> {
        sans_conversion(t.trim())
            .trim()
            .trim_end_matches(['u', 'U'])
            .parse::<u32>()
            .map_err(|_| format!("{fichier} : `{nom}` : valeur illisible « {valeur} »"))
    };
    match valeur.split_once("<<") {
        Some((a, b)) => nombre(a)?
            .checked_shl(nombre(b)?)
            .ok_or_else(|| format!("{fichier} : `{nom}` : décalage hors limites « {valeur} »")),
        None => nombre(valeur),
    }
}

/// Ce que `src/errors.h` déclare : les noms de l'énumération `m12w_err` (dans l'ordre, `M12W_OK` en tête, valeurs implicites
/// 0, 1, 2…), le texte de chaque `case` de `m12w_strerror`, et le texte rendu pour une valeur hors table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LectureErreurs {
    pub noms: Vec<String>,
    pub messages: Vec<(String, String)>,
    pub inconnu: String,
}

/// Lit `src/errors.h` comme du texte. Une forme qu'elle ne comprend pas (valeur explicite, `case` sans `return "…"`) est une
/// erreur : mieux vaut un échec bruyant qu'un recoupement qui ne vérifie plus rien.
pub fn lire_erreurs(errors_h: &str) -> Result<LectureErreurs, String> {
    let propre = sans_commentaires(errors_h);
    let (_, apres) = propre
        .split_once("typedef enum {")
        .ok_or("src/errors.h : `typedef enum {` introuvable")?;
    let (corps, _) = apres
        .split_once("} m12w_err;")
        .ok_or("src/errors.h : `} m12w_err;` introuvable")?;
    let mut noms = Vec::new();
    for m in corps.split(',') {
        let nom = m.trim();
        if nom.is_empty() {
            continue;
        }
        // Seule valeur explicite admise : `M12W_OK = 0` en tête. Toute autre rendrait faux « position = valeur ».
        let nom = if noms.is_empty() {
            nom.strip_suffix("= 0").map_or(nom, str::trim_end)
        } else {
            nom
        };
        if nom.contains('=') {
            return Err(format!(
                "src/errors.h : le membre « {nom} » a une valeur explicite : la lecture suppose 0, 1, 2… implicites"
            ));
        }
        noms.push(nom.to_string());
    }
    let (_, fonction) = propre
        .split_once("m12w_strerror(")
        .ok_or("src/errors.h : m12w_strerror introuvable")?;
    let (fonction, _) = fonction
        .split_once("\n}\n")
        .ok_or("src/errors.h : le corps de m12w_strerror n'est pas reconnu")?;
    let litteral = |t: &str| -> Result<String, String> {
        let (_, apres) = t
            .split_once("return \"")
            .ok_or_else(|| format!("src/errors.h : pas de `return \"…\"` dans « {} »", t.trim()))?;
        let (texte, _) = apres
            .split_once('"')
            .ok_or("src/errors.h : littéral de chaîne non fermé")?;
        Ok(texte.to_string())
    };
    let mut messages = Vec::new();
    let mut inconnu = None;
    for instruction in fonction.split(';') {
        if let Some((_, reste)) = instruction.split_once("case ") {
            let (nom, retour) = reste
                .split_once(':')
                .ok_or("src/errors.h : `case` sans `:`")?;
            messages.push((nom.trim().to_string(), litteral(retour)?));
        } else if instruction.contains("return \"") {
            inconnu = Some(litteral(instruction)?);
        }
    }
    Ok(LectureErreurs {
        noms,
        messages,
        inconnu: inconnu.ok_or("src/errors.h : pas de texte pour une valeur hors table")?,
    })
}

/// La taille du tableau `char <nom>[N];` du fichier C `source` (ici `msg[1024]` de `src/log.c`).
pub fn lire_tableau_char(fichier: &str, source: &str, nom: &str) -> Result<usize, String> {
    let propre = sans_commentaires(source);
    let motif = format!("char {nom}[");
    let (_, apres) = propre
        .split_once(&motif)
        .ok_or_else(|| format!("{fichier} : `{motif}…]` introuvable"))?;
    let (taille, _) = apres
        .split_once(']')
        .ok_or_else(|| format!("{fichier} : `{motif}` sans `]`"))?;
    taille.trim().parse::<usize>().map_err(|_| {
        format!(
            "{fichier} : taille illisible « {} » pour {nom}",
            taille.trim()
        )
    })
}

/// Les limites du lecteur de PPD du filtre, lues dans `src/ppdmin.h`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LimitesPpd {
    pub octets_max: u32,
    pub ligne_max: u32,
    pub pjl_max: u32,
    pub choix_max: u32,
    /// Octets d'un nom, NUL compris.
    pub nom_max: u32,
    /// Octets d'un gabarit, NUL compris.
    pub gabarit_max: u32,
}

pub fn lire_limites(ppdmin_h: &str) -> Result<LimitesPpd, String> {
    Ok(LimitesPpd {
        octets_max: lire_define(ppdmin_h, "M12W_PPD_MAX_BYTES")?,
        ligne_max: lire_define(ppdmin_h, "M12W_PPD_LINE_MAX")?,
        pjl_max: lire_define(ppdmin_h, "M12W_PPD_MAX_PJL")?,
        choix_max: lire_define(ppdmin_h, "M12W_PPD_MAX_CHOICES")?,
        nom_max: lire_define(ppdmin_h, "M12W_PPD_NAME_MAX")?,
        gabarit_max: lire_define(ppdmin_h, "M12W_PPD_TMPL_MAX")?,
    })
}

/// Garde-fou de dérive : la règle `token_ok` de `src/ppdmin.c` a TOUJOURS la forme que `donnees::octet_de_nom` reproduit
/// (trois intervalles et quatre caractères isolés, longueur bornée par `M12W_PPD_NAME_MAX`). Toute autre forme est refusée :
/// il faut alors relire les deux règles ensemble.
pub fn controler_token_ok(ppdmin_c: &str) -> Result<(), String> {
    let propre = sans_commentaires(ppdmin_c);
    let (_, depuis) = propre
        .split_once("static int token_ok(")
        .ok_or("src/ppdmin.c : la fonction token_ok est introuvable")?;
    let (corps, _) = depuis
        .split_once("\n}\n")
        .ok_or("src/ppdmin.c : le corps de token_ok n'est pas reconnu")?;
    let attendus = [
        "c >= 'a' && c <= 'z'",
        "c >= 'A' && c <= 'Z'",
        "c >= '0' && c <= '9'",
        "c == '_'",
        "c == '.'",
        "c == '+'",
        "c == '-'",
        "n >= M12W_PPD_NAME_MAX",
    ];
    for a in attendus {
        if !corps.contains(a) {
            return Err(format!(
                "src/ppdmin.c : token_ok ne contient plus « {a} » : relire donnees::octet_de_nom"
            ));
        }
    }
    let n_egalites = corps.matches("c == '").count();
    let n_intervalles = corps.matches("c >= '").count();
    if n_egalites != 4 || n_intervalles != 3 {
        return Err(format!(
            "src/ppdmin.c : token_ok a {n_intervalles} intervalle(s) et {n_egalites} caractère(s) isolé(s) (3 et 4 attendus) : \
             relire donnees::octet_de_nom"
        ));
    }
    Ok(())
}

/// Côté d'une tuile de tramage : `M12W_TUILE` de `src/halftone_tables.h`.
pub const COTE_TUILE: usize = 12;
/// Une tuile de tramage : `seuils[y][x][k]`, trois seuils par case (`src/halftone.h`).
pub type Tuile = [[[u8; 3]; COTE_TUILE]; COTE_TUILE];

/// Les deux tuiles de `src/halftone_tables.c` : une par valeur de `cupsCompression` (1 puis 401).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TuilesLues {
    pub cc1: Tuile,
    pub cc401: Tuile,
}

/// Les entiers d'un initialiseur C imbriqué `{{{a, b, c}, …}, …}` : trois niveaux d'accolades, des entiers de 0 à 255. Toute autre
/// forme (un niveau de plus ou de moins, un nombre trop grand, deux nombres sans virgule, un caractère étranger) est une erreur.
fn lire_trois_niveaux(corps: &str) -> Result<Vec<Vec<Vec<u8>>>, String> {
    let mut rangees: Vec<Vec<Vec<u8>>> = Vec::new();
    let mut profondeur = 0_u32;
    let mut nombre = String::new();
    let mut nombre_clos = false;
    let vide = || "initialiseur : liste vide inattendue".to_string();
    // Un nombre en cours est terminé : on le range dans la case courante (niveau 3 seulement).
    let ranger = |rangees: &mut Vec<Vec<Vec<u8>>>, nombre: &mut String, profondeur: u32| {
        if nombre.is_empty() {
            return Ok(());
        }
        let v = nombre
            .parse::<u8>()
            .map_err(|_| format!("initialiseur : « {nombre} » n'est pas un entier de 0 à 255"))?;
        nombre.clear();
        if profondeur != 3 {
            return Err("initialiseur : un entier hors d'une case {a, b, c}".to_string());
        }
        rangees
            .last_mut()
            .and_then(|r| r.last_mut())
            .ok_or_else(vide)?
            .push(v);
        Ok(())
    };
    for c in corps.chars() {
        match c {
            '{' => {
                ranger(&mut rangees, &mut nombre, profondeur)?;
                nombre_clos = false;
                profondeur = profondeur.saturating_add(1);
                match profondeur {
                    1 => {}
                    2 => rangees.push(Vec::new()),
                    3 => rangees.last_mut().ok_or_else(vide)?.push(Vec::new()),
                    _ => return Err("initialiseur : plus de trois niveaux d'accolades".into()),
                }
            }
            '}' | ',' => {
                ranger(&mut rangees, &mut nombre, profondeur)?;
                nombre_clos = false;
                if c == '}' {
                    profondeur = profondeur
                        .checked_sub(1)
                        .ok_or("initialiseur : accolade fermante en trop")?;
                }
            }
            d if d.is_ascii_digit() => {
                if nombre_clos {
                    return Err("initialiseur : deux entiers sans virgule entre eux".into());
                }
                nombre.push(d);
            }
            s if s.is_whitespace() => nombre_clos = !nombre.is_empty(),
            autre => return Err(format!("initialiseur : caractère « {autre} » inattendu")),
        }
    }
    ranger(&mut rangees, &mut nombre, profondeur)?;
    if profondeur != 0 {
        return Err("initialiseur : accolade non fermée".into());
    }
    Ok(rangees)
}

/// La tuile du tableau `const uint8_t <nom>[M12W_TUILE][M12W_TUILE][3] = {…};` de `source`.
fn lire_une_tuile(source: &str, nom: &str) -> Result<Tuile, String> {
    let motif = format!("const uint8_t {nom}[");
    let (_, apres) = source
        .split_once(&motif)
        .ok_or_else(|| format!("src/halftone_tables.c : `{motif}…` introuvable"))?;
    let (_, apres_egal) = apres
        .split_once('=')
        .ok_or_else(|| format!("src/halftone_tables.c : pas de `=` après {nom}"))?;
    let (corps, _) = apres_egal
        .split_once(';')
        .ok_or_else(|| format!("src/halftone_tables.c : {nom} ne finit pas par `;`"))?;
    let lu =
        lire_trois_niveaux(corps).map_err(|e| format!("src/halftone_tables.c : {nom} : {e}"))?;
    let forme = |m: &str| format!("src/halftone_tables.c : {nom} : {m}");
    let mut tuile: Tuile = [[[0; 3]; COTE_TUILE]; COTE_TUILE];
    if lu.len() != COTE_TUILE {
        return Err(forme(&format!(
            "{} rangées, {COTE_TUILE} attendues",
            lu.len()
        )));
    }
    for (y, (dest, rangee)) in tuile.iter_mut().zip(&lu).enumerate() {
        if rangee.len() != COTE_TUILE {
            return Err(forme(&format!(
                "la rangée {y} a {} cases, {COTE_TUILE} attendues",
                rangee.len()
            )));
        }
        for (x, (case_dest, case)) in dest.iter_mut().zip(rangee).enumerate() {
            *case_dest = <[u8; 3]>::try_from(case.as_slice()).map_err(|_| {
                forme(&format!(
                    "la case ({y}, {x}) a {} seuils, 3 attendus",
                    case.len()
                ))
            })?;
        }
    }
    Ok(tuile)
}

/// Les deux tuiles de tramage de `src/halftone_tables.c`, et la garde que leur côté est bien celui que `src/halftone_tables.h`
/// déclare (`M12W_TUILE`).
pub fn lire_tuiles(tables_c: &str, tables_h: &str) -> Result<TuilesLues, String> {
    let cote = lire_define_de("src/halftone_tables.h", tables_h, "M12W_TUILE")?;
    if usize::try_from(cote) != Ok(COTE_TUILE) {
        return Err(format!(
            "src/halftone_tables.h : M12W_TUILE vaut {cote}, la lecture et le tramage Rust supposent {COTE_TUILE}"
        ));
    }
    let propre = sans_commentaires(tables_c);
    Ok(TuilesLues {
        cc1: lire_une_tuile(&propre, "m12w_seuils_cc1")?,
        cc401: lire_une_tuile(&propre, "m12w_seuils_cc401")?,
    })
}

/// Une des sept durées du C : son identifiant d'énumération (`M12W_T_PROBE_MS`), le nom de la variable d'environnement qui la
/// surcharge et son défaut en millisecondes, telle que `T_TABLE[]` de `src/printer.c` les écrit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntreeDuree {
    pub identifiant: String,
    pub env: String,
    pub defaut_ms: u32,
}

/// Les durées du C, dans l'ordre de `m12w_duration_id` (`src/printer.h`), avec la ligne que `T_TABLE[]` (`src/printer.c`) leur donne.
///
/// WHY lire l'énumération ET la table : le Rust (`durees::Delai`) numérote ses durées dans l'ordre du C et le différentiel envoie
/// ces sept entiers dans cet ordre ; une durée insérée au milieu du C décalerait tout sans qu'aucun test d'un côté seul le voie.
/// Une ligne `[ID] = {"ENV", N}` dont l'`ID` n'est pas dans l'énumération, ou une durée sans ligne, est une erreur.
pub fn lire_durees(printer_h: &str, printer_c: &str) -> Result<Vec<EntreeDuree>, String> {
    let entete = sans_commentaires(printer_h);
    let (_, apres) = entete
        .split_once("typedef enum {")
        .ok_or("src/printer.h : `typedef enum {` introuvable")?;
    let (corps, nom) = apres
        .split_once('}')
        .ok_or("src/printer.h : l'énumération des durées n'est pas fermée")?;
    if !nom.trim_start().starts_with("m12w_duration_id;") {
        return Err("src/printer.h : la première énumération n'est pas `m12w_duration_id`".into());
    }
    let mut identifiants: Vec<&str> = corps
        .split(',')
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .collect();
    if identifiants.pop() != Some("M12W_T_COUNT") {
        return Err("src/printer.h : `M12W_T_COUNT` ne ferme pas l'énumération des durées".into());
    }
    if identifiants.iter().any(|t| t.contains('=')) {
        return Err(
            "src/printer.h : une durée a une valeur explicite, la lecture suppose 0, 1, 2…".into(),
        );
    }
    if identifiants.is_empty() {
        return Err("src/printer.h : l'énumération des durées est vide".into());
    }
    let source = sans_commentaires(printer_c);
    let (_, table) = source
        .split_once("T_TABLE[M12W_T_COUNT] = {")
        .ok_or("src/printer.c : `T_TABLE[M12W_T_COUNT] = {` introuvable")?;
    let (table, _) = table
        .split_once("};")
        .ok_or("src/printer.c : T_TABLE[] n'est pas fermée")?;
    let mut lues: Vec<EntreeDuree> = Vec::new();
    for ligne in table.split("},").map(str::trim).filter(|l| !l.is_empty()) {
        let ligne = ligne.trim_end_matches('}').trim();
        let (cle, valeur) = ligne
            .split_once('=')
            .ok_or_else(|| format!("src/printer.c : T_TABLE[] : ligne sans `=` « {ligne} »"))?;
        let cle = cle
            .trim()
            .strip_prefix('[')
            .and_then(|c| c.strip_suffix(']'))
            .ok_or_else(|| {
                format!(
                    "src/printer.c : T_TABLE[] : clé illisible « {} »",
                    cle.trim()
                )
            })?
            .trim();
        let valeur = valeur.trim().strip_prefix('{').ok_or_else(|| {
            format!("src/printer.c : T_TABLE[{cle}] : pas d'accolade « {valeur} »")
        })?;
        let (env, defaut) = valeur.split_once(',').ok_or_else(|| {
            format!("src/printer.c : T_TABLE[{cle}] : pas de virgule « {valeur} »")
        })?;
        let env = env
            .trim()
            .strip_prefix('"')
            .and_then(|e| e.strip_suffix('"'))
            .ok_or_else(|| {
                format!(
                    "src/printer.c : T_TABLE[{cle}] : nom d'environnement illisible « {} »",
                    env.trim()
                )
            })?;
        let defaut_ms = defaut.trim().parse::<u32>().map_err(|_| {
            format!(
                "src/printer.c : T_TABLE[{cle}] : défaut illisible « {} »",
                defaut.trim()
            )
        })?;
        lues.push(EntreeDuree {
            identifiant: cle.to_string(),
            env: env.to_string(),
            defaut_ms,
        });
    }
    let mut sortie = Vec::new();
    for id in &identifiants {
        let mut trouvees = lues.iter().filter(|e| e.identifiant == *id);
        let entree = trouvees
            .next()
            .ok_or_else(|| format!("src/printer.c : T_TABLE[] n'a pas de ligne pour {id}"))?;
        if trouvees.next().is_some() {
            return Err(format!("src/printer.c : T_TABLE[] a deux lignes pour {id}"));
        }
        sortie.push(entree.clone());
    }
    if let Some(e) = lues
        .iter()
        .find(|e| !identifiants.contains(&e.identifiant.as_str()))
    {
        return Err(format!(
            "src/printer.c : T_TABLE[{}] n'est pas dans m12w_duration_id de src/printer.h",
            e.identifiant
        ));
    }
    Ok(sortie)
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAGE_C: &str = include_str!("../../../src/page.c");
    const PPDMIN_C: &str = include_str!("../../../src/ppdmin.c");
    const PPDMIN_H: &str = include_str!("../../../src/ppdmin.h");

    #[test]
    fn la_table_du_depot_se_lit() -> Result<(), String> {
        let t = lire_papiers(PAGE_C)?;
        assert_eq!(t.len(), 23);
        assert_eq!(
            t.first(),
            Some(&EntreePapier {
                largeur: 612,
                hauteur: 792,
                code: 1
            })
        );
        assert_eq!(
            t.last(),
            Some(&EntreePapier {
                largeur: 624,
                hauteur: 312,
                code: 113
            })
        );
        Ok(())
    }

    #[test]
    fn les_commentaires_ne_polluent_pas_la_table() -> Result<(), String> {
        let c = "static const struct { uint32_t w, h, code; } PAPIERS[] = {\n {1, 2, 3}, /* {9, 9, 9} */\n {4, 5, 6}, // {7, 7, 7}\n};";
        assert_eq!(
            lire_papiers(c)?,
            vec![
                EntreePapier {
                    largeur: 1,
                    hauteur: 2,
                    code: 3
                },
                EntreePapier {
                    largeur: 4,
                    hauteur: 5,
                    code: 6
                }
            ]
        );
        Ok(())
    }

    #[test]
    fn une_entree_a_deux_nombres_est_refusee() {
        assert!(lire_papiers("PAPIERS[] = { {1, 2}, };").is_err());
    }

    #[test]
    fn les_limites_du_filtre_se_lisent() -> Result<(), String> {
        let l = lire_limites(PPDMIN_H)?;
        assert_eq!(
            l,
            LimitesPpd {
                octets_max: 1 << 20,
                ligne_max: 4096,
                pjl_max: 8,
                choix_max: 16,
                nom_max: 48,
                gabarit_max: 256
            }
        );
        Ok(())
    }

    const PAGE_H: &str = include_str!("../../../src/page.h");
    const RASTER_IN_H: &str = include_str!("../../../src/raster_in.h");

    #[test]
    fn les_plafonds_de_page_h_et_de_raster_in_h_se_lisent() -> Result<(), String> {
        let page = |n: &str| lire_define_de("src/page.h", PAGE_H, n);
        assert_eq!(page("M12W_MIN_WIDTH")?, 13);
        assert_eq!(page("M12W_MAX_WIDTH")?, 20_000);
        assert_eq!(page("M12W_MAX_HEIGHT")?, 30_000);
        // `((size_t)256u << 20)` : une conversion et un décalage.
        assert_eq!(page("M12W_MAX_BITMAP")?, 256 << 20);
        assert_eq!(page("M12W_JBIG_BAND")?, 128);
        assert_eq!(page("M12W_PAD_Y")?, 12);
        assert_eq!(
            lire_define_de("src/raster_in.h", RASTER_IN_H, "M12W_RASTER_LINE_MAX")?,
            1 << 20
        );
        Ok(())
    }

    #[test]
    fn une_conversion_se_retire_une_parenthese_inattendue_non() {
        assert_eq!(
            lire_define_de("x.h", "#define A ((size_t)3u << 4)", "A"),
            Ok(48)
        );
        assert_eq!(lire_define_de("x.h", "#define A (7u)", "A"), Ok(7));
        assert!(lire_define_de("x.h", "#define A (f(3u))", "A").is_err());
        assert!(lire_define_de("x.h", "#define A ((size_t)3u + 4)", "A").is_err());
    }

    const PRINTER_H: &str = include_str!("../../../src/printer.h");
    const PRINTER_C: &str = include_str!("../../../src/printer.c");

    fn nom_et_defaut(e: &EntreeDuree) -> (&str, u32) {
        (e.env.as_str(), e.defaut_ms)
    }

    #[test]
    fn les_durees_du_depot_se_lisent_dans_l_ordre_de_l_enumeration() -> Result<(), String> {
        let l = lire_durees(PRINTER_H, PRINTER_C)?;
        assert_eq!(
            l.iter().map(nom_et_defaut).collect::<Vec<_>>(),
            vec![
                ("M12W_T_PROBE_SOFT_MS", 5000),
                ("M12W_T_PROBE_MS", 45000),
                ("M12W_T_ATTENTION_PRE_MS", 600_000),
                ("M12W_T_ATTENTION_MID_MS", 600_000),
                ("M12W_T_CLOSE_MS", 5000),
                ("M12W_T_JOBEND_MS", 60000),
                ("M12W_T_DEBOUNCE_MS", 500),
            ]
        );
        // L'identifiant d'énumération et le nom de variable sont le même texte dans le C ; le Rust ne porte que le second.
        assert!(l.iter().all(|e| e.identifiant == e.env));
        Ok(())
    }

    #[test]
    fn une_table_des_durees_qui_ne_colle_plus_a_l_enumeration_est_refusee() {
        let refus = |h: String, c: String, attendu: &str| match lire_durees(&h, &c) {
            Err(e) => assert!(e.contains(attendu), "« {e} » ne contient pas « {attendu} »"),
            Ok(_) => panic!("la lecture aurait dû échouer ({attendu})"),
        };
        // Une durée de plus dans l'énumération, sans ligne dans la table.
        refus(
            PRINTER_H.replace(
                "M12W_T_COUNT\n}",
                "M12W_T_NOUVELLE_MS,\n    M12W_T_COUNT\n}",
            ),
            PRINTER_C.to_string(),
            "n'a pas de ligne pour M12W_T_NOUVELLE_MS",
        );
        // Une ligne de la table pour une durée qui n'existe pas.
        refus(
            PRINTER_H.to_string(),
            PRINTER_C.replace(
                "    [M12W_T_DEBOUNCE_MS] =",
                "    [M12W_T_AUTRE_MS] = {\"M12W_T_AUTRE_MS\", 1},\n    [M12W_T_DEBOUNCE_MS] =",
            ),
            "n'est pas dans m12w_duration_id",
        );
        // Un défaut illisible.
        refus(
            PRINTER_H.to_string(),
            PRINTER_C.replace("45000", "45s"),
            "défaut illisible",
        );
        // Une valeur explicite dans l'énumération : les indices ne seraient plus 0, 1, 2…
        refus(
            PRINTER_H.replace("M12W_T_PROBE_MS,", "M12W_T_PROBE_MS = 9,"),
            PRINTER_C.to_string(),
            "valeur explicite",
        );
        // Deux lignes pour la même durée.
        refus(
            PRINTER_H.to_string(),
            PRINTER_C.replace(
                "[M12W_T_PROBE_MS] = {\"M12W_T_PROBE_MS\", 45000},",
                "[M12W_T_PROBE_MS] = {\"M12W_T_PROBE_MS\", 45000},\n    [M12W_T_PROBE_MS] = {\"M12W_T_PROBE_MS\", 1},",
            ),
            "deux lignes",
        );
    }

    #[test]
    fn token_ok_du_depot_est_reconnu() -> Result<(), String> {
        controler_token_ok(PPDMIN_C)
    }

    #[test]
    fn un_caractere_de_plus_dans_token_ok_est_refuse() {
        let modifie = PPDMIN_C.replace("c == '-'", "c == '-' || c == '#'");
        assert!(controler_token_ok(&modifie).is_err());
    }

    const TABLES_C: &str = include_str!("../../../src/halftone_tables.c");
    const TABLES_H: &str = include_str!("../../../src/halftone_tables.h");

    #[test]
    fn les_tuiles_du_depot_se_lisent() -> Result<(), String> {
        let t = lire_tuiles(TABLES_C, TABLES_H)?;
        // Première et dernière case de chaque tableau, relues dans le fichier.
        let case = |tuile: &Tuile, y: usize, x: usize| tuile.get(y).and_then(|r| r.get(x)).copied();
        assert_eq!(case(&t.cc1, 0, 0), Some([17, 14, 11]));
        assert_eq!(case(&t.cc1, 11, 11), Some([78, 62, 23]));
        assert_eq!(case(&t.cc401, 0, 0), Some([11, 10, 8]));
        assert_eq!(case(&t.cc401, 11, 11), Some([59, 45, 14]));
        assert_eq!(case(&t.cc401, 2, 3), Some([36, 25, 19]));
        Ok(())
    }

    #[test]
    fn une_tuile_mal_formee_est_refusee_avec_sa_raison() {
        let refus = |c: String, h: &str, attendu: &str| match lire_tuiles(&c, h) {
            Err(e) => assert!(e.contains(attendu), "« {e} » ne contient pas « {attendu} »"),
            Ok(_) => panic!("la lecture aurait dû échouer ({attendu})"),
        };
        refus(
            TABLES_C.replace("{255, 252, 245}", "{255, 252}"),
            TABLES_H,
            "a 2 seuils",
        );
        refus(
            TABLES_C.replace("{17, 14, 11}", "{17, 14, 256}"),
            TABLES_H,
            "pas un entier de 0 à 255",
        );
        refus(
            TABLES_C.replace("{17, 14, 11}", "{17 14, 11}"),
            TABLES_H,
            "deux entiers sans virgule",
        );
        refus(
            TABLES_C.replace("{17, 14, 11}", "{{17, 14, 11}}"),
            TABLES_H,
            "plus de trois niveaux",
        );
        refus(
            TABLES_C.replace("{17, 14, 11}", "{17, 14, 11}, {1, 2, 3}"),
            TABLES_H,
            "a 13 cases",
        );
        refus(
            TABLES_C.replace("m12w_seuils_cc401", "m12w_seuils_autre"),
            TABLES_H,
            "introuvable",
        );
        refus(
            TABLES_C.replace("{17, 14, 11}", "{17, 14, x}"),
            TABLES_H,
            "inattendu",
        );
        refus(
            TABLES_C.to_string(),
            &TABLES_H.replace("M12W_TUILE 12", "M12W_TUILE 13"),
            "M12W_TUILE vaut 13",
        );
    }

    #[test]
    fn un_commentaire_dans_les_tables_ne_les_pollue_pas() -> Result<(), String> {
        let avec_prose = TABLES_C.replace("{17, 14, 11}", "{17, 14, 11} /* {9, 9, 9} */");
        assert_eq!(
            lire_tuiles(&avec_prose, TABLES_H)?,
            lire_tuiles(TABLES_C, TABLES_H)?
        );
        Ok(())
    }
}
