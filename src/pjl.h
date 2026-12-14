/* PJL : préambule, épilogue, titre assaini, gabarits `*cupsPJL` du PPD (docs/FORMAT-ZJS-M12W.md §2, §6, §8). */
#ifndef M12W_PJL_H
#define M12W_PJL_H

#include <stddef.h>

#include "buf.h"
#include "errors.h"

#define M12W_TITLE_MAX 255u /* octets du titre dans `@PJL JOB NAME=` */

/* Recopie `in` dans `out` (M12W_TITLE_MAX + 1 octets) : tout contrôle (< 0x20, 0x7f, donc retour à la ligne et ESC)
 * devient une espace ; 255 octets au plus, coupés sur une frontière de caractère UTF-8. HP recopie le titre tel quel :
 * un titre de document contenant « \r\n@PJL SET … » ou « <ESC>%-12345X » injecterait des commandes dans l'imprimante. */
void m12w_pjl_sanitize_title(const char *in, char *out);

/* Développe un gabarit du PPD pour la valeur `choice` (un nom de choix déjà validé par ppdmin) :
 *   %s            -> la valeur
 *   %?Nom:texte;  -> « texte » si la valeur égale « Nom » (insensible à la casse), rien sinon
 *   %n            -> CR LF
 * TOUT autre spécificateur, un contrôle dans le gabarit ou un « % » dans un texte conditionnel : M12W_E_PPD. Un PPD
 * trafiqué ne doit pas faire passer du PJL arbitraire (HP recopierait un « %x » inconnu tel quel). */
m12w_err m12w_pjl_expand(const char *tmpl, const char *choice, m12w_buf *out);

/* Ce qu'un gabarit développé a le droit d'avoir écrit : des lignes « @PJL SET NOM = VALEUR CR LF » (NOM en majuscules,
 * chiffres et _ ; VALEUR non vide, lettres, chiffres et _), rien d'autre. `SET` ne vaut que pour CE travail ; tout le reste
 * du PJL (EOJ, JOB, ENTER, DEFAULT, INFO, FSDELETE…, ou un UEL) est refusé avec M12W_E_PPD, même si le gabarit n'a que des
 * spécificateurs connus : « @PJL EOJ%n@PJL JOB NAME=X%n » n'en a que de bons. Le PPD installé est celui de l'administrateur
 * (même confiance que *cupsFilter), mais un fichier de réglages n'a pas à pouvoir ouvrir un second travail dans l'imprimante.
 * `n` = 0 est valide (un gabarit qui n'écrit rien). */
m12w_err m12w_pjl_check_settings(const char *s, size_t n);

/* <ESC>%-12345X, les trois USTATUS, INFO STATUS, JOB NAME=<titre assaini>, `settings` (lignes déjà développées, chacune
 * terminée par CR LF), ENTER LANGUAGE=ZJS. La signature « JZJZ » suit (zjs_put_signature). */
m12w_err m12w_pjl_preamble(m12w_buf *b, const char *title, const char *settings, size_t settings_len);
/* <ESC>%-12345X@PJL EOJ CR LF <ESC>%-12345X */
m12w_err m12w_pjl_epilogue(m12w_buf *b);

#endif
