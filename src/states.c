#include "states.h"

#include <stddef.h>

/* Tableau `static const` trié par plages, recherche linéaire : ~25 lignes, un hachage généré n'apporterait rien. Les plages ne
 * se recouvrent pas (test_states le vérifie sur la table exposée). Les textes sont les nôtres : ils disent quoi FAIRE, sans
 * nommer un bouton non vérifié sur la M12w (le guide M11-M13 parle de la porte de la cartouche, pas d'un « Go »). */

static const m12w_state_entry TABLE[] = {
    /* prêt : aucune raison */
    {10001, 10001, NULL, M12W_STATE_INFO, "Imprimante prête", "Printer ready"},
    {10003, 10003, NULL, M12W_STATE_INFO, "Imprimante prête", "Printer ready"},
    {10023, 10023, NULL, M12W_STATE_INFO, "Imprimante prête", "Printer ready"},
    /* capot */
    {40021, 40021, "cover-open", M12W_STATE_RECOVERABLE, "Le capot de l'imprimante est ouvert : refermez-le.",
     "The printer cover is open: close it."},
    /* four et moteur (TRM 40050 à 40072) : rien à attendre */
    {40050, 40072, "other", M12W_STATE_FATAL, "Défaut matériel de l'imprimante (fusion ou moteur) : éteignez-la puis rallumez-la.",
     "Printer hardware fault (fuser or engine): turn it off, then on again."},
    /* recto-verso manuel : l'imprimante annonce elle-même qu'elle attend la pile retournée */
    {40120, 40121, "media-needed", M12W_STATE_RECOVERABLE,
     "Recto-verso manuel : retournez la pile imprimée et rechargez-la dans le bac d'alimentation manuelle.",
     "Manual duplex: flip the printed stack and load it again in the manual feed tray."},
    {40131, 40131, "media-needed", M12W_STATE_RECOVERABLE,
     "Recto-verso manuel : retournez la pile imprimée et rechargez-la dans le bac d'alimentation manuelle.",
     "Manual duplex: flip the printed stack and load it again in the manual feed tray."},
    {40600, 40600, "toner-empty", M12W_STATE_RECOVERABLE, "Cartouche de toner absente ou à remplacer : vérifiez la cartouche.",
     "Toner cartridge missing or needs replacing: check the cartridge."},
    /* plus de papier */
    {41002, 41004, "media-empty", M12W_STATE_RECOVERABLE, "Plus de papier : chargez du papier dans le bac.",
     "Out of paper: load paper in the tray."},
    /* alimentation manuelle : x = bac (1 = manuel), yy = taille ; HP couvre tout 411yy */
    {41100, 41199, "media-needed", M12W_STATE_RECOVERABLE,
     "L'imprimante attend une feuille dans le bac d'alimentation manuelle : chargez-la.",
     "The printer is waiting for a sheet in the manual feed tray: load one."},
    /* bourrages : 42000/2/4 à l'entrée, 42001/3 à la sortie, 42005 porte */
    {42000, 42000, "media-jam", M12W_STATE_RECOVERABLE, "Bourrage papier à l'entrée : retirez la feuille coincée.",
     "Paper jam at the input: remove the jammed sheet."},
    {42001, 42001, "media-jam", M12W_STATE_RECOVERABLE, "Bourrage papier à la sortie : retirez la feuille coincée.",
     "Paper jam at the output: remove the jammed sheet."},
    {42002, 42002, "media-jam", M12W_STATE_RECOVERABLE, "Bourrage papier à l'entrée : retirez la feuille coincée.",
     "Paper jam at the input: remove the jammed sheet."},
    {42003, 42003, "media-jam", M12W_STATE_RECOVERABLE, "Bourrage papier à la sortie : retirez la feuille coincée.",
     "Paper jam at the output: remove the jammed sheet."},
    {42004, 42004, "media-jam", M12W_STATE_RECOVERABLE, "Bourrage papier à l'entrée : retirez la feuille coincée.",
     "Paper jam at the input: remove the jammed sheet."},
    {42005, 42005, "cover-open", M12W_STATE_RECOVERABLE, "Une porte de l'imprimante est ouverte : refermez-la.",
     "A printer door is open: close it."},
    /* moteur, balayeur, communication interne */
    {50003, 50003, "connecting-to-device", M12W_STATE_FATAL, "Erreur interne de l'imprimante : éteignez-la puis rallumez-la.",
     "Internal printer error: turn it off, then on again."},
    {50005, 50005, "connecting-to-device", M12W_STATE_FATAL, "Erreur interne de l'imprimante : éteignez-la puis rallumez-la.",
     "Internal printer error: turn it off, then on again."},
    {50007, 50007, "connecting-to-device", M12W_STATE_FATAL, "Erreur interne de l'imprimante : éteignez-la puis rallumez-la.",
     "Internal printer error: turn it off, then on again."},
};

#define TABLE_N (sizeof TABLE / sizeof TABLE[0])

const m12w_state_entry *m12w_states_table(size_t *count)
{
    if (count != NULL)
        *count = TABLE_N;
    return TABLE;
}

/* Règles de famille et fourre-tout : un code que la table ne connaît pas ne passe jamais en silence (BRIEF décision 3). */
static const char FAMILY_41_FR[] = "L'imprimante attend du papier : vérifiez le bac d'alimentation.";
static const char FAMILY_41_EN[] = "The printer is waiting for paper: check the paper tray.";
static const char FAMILY_40_FR[] = "L'imprimante signale une erreur qui demande une intervention : éteignez-la puis rallumez-la.";
static const char FAMILY_40_EN[] = "The printer reports an error that needs attention: turn it off, then on again.";
static const char FAMILY_50_FR[] = "Défaut matériel de l'imprimante : éteignez-la puis rallumez-la.";
static const char FAMILY_50_EN[] = "Printer hardware fault: turn it off, then on again.";
static const char OFFLINE_FR[] = "Imprimante hors ligne";
static const char OFFLINE_EN[] = "Printer offline";

static m12w_state make(unsigned code, const char *reason, m12w_state_class cls, const char *text, int known)
{
    m12w_state s;
    s.reason = reason;
    s.cls = cls;
    s.text = text;
    s.known = known;
    s.code = code;
    return s;
}

m12w_state m12w_state_lookup(unsigned code, m12w_ustatus_online online, m12w_lang lang)
{
    const int fr = lang == M12W_LANG_FR;

    for (size_t i = 0; i < TABLE_N; i++) {
        const m12w_state_entry *e = &TABLE[i];
        if (code < e->lo)
            break; /* trié : plus rien en dessous */
        if (code <= e->hi)
            return make(code, e->reason, e->cls, fr ? e->text_fr : e->text_en, 1);
    }

    /* Imprimante en ligne et code inconnu : rien de fabriqué. Un FATAL qui ferait sortir le filtre en erreur sur un code que
     * personne n'a mesuré, alors que l'imprimante se dit en ligne, serait pire que l'ignorer (l'appelant écrit un DEBUG:). */
    if (online == M12W_USTATUS_ONLINE_TRUE)
        return make(code, NULL, M12W_STATE_INFO, NULL, 0);

    switch (code / 1000u) {
    case 41:
        return make(code, "media-needed", M12W_STATE_RECOVERABLE, fr ? FAMILY_41_FR : FAMILY_41_EN, 0);
    case 40:
        return make(code, "other", M12W_STATE_FATAL, fr ? FAMILY_40_FR : FAMILY_40_EN, 0);
    case 50:
        return make(code, "other", M12W_STATE_FATAL, fr ? FAMILY_50_FR : FAMILY_50_EN, 0);
    default:
        break;
    }

    if (online == M12W_USTATUS_ONLINE_FALSE)
        return make(code, "other", M12W_STATE_RECOVERABLE, fr ? OFFLINE_FR : OFFLINE_EN, 0);
    return make(code, NULL, M12W_STATE_INFO, NULL, 0); /* ONLINE absent : on ne sait pas qu'elle est hors ligne */
}

/* « fr » seul ou suivi d'un séparateur de locale (_ . @ -) : « frr_DE » ou « fro » ne sont pas du français. */
static int is_french(const char *v)
{
    if (v[0] != 'f' || v[1] != 'r')
        return 0;
    const char c = v[2];
    return c == '\0' || c == '_' || c == '.' || c == '@' || c == '-';
}

m12w_lang m12w_lang_choose(const char *lc_all, const char *lc_messages, const char *lang)
{
    const char *const candidates[3] = {lc_all, lc_messages, lang};
    for (size_t i = 0; i < 3; i++)
        if (candidates[i] != NULL && candidates[i][0] != '\0')
            return is_french(candidates[i]) ? M12W_LANG_FR : M12W_LANG_EN;
    return M12W_LANG_EN;
}
