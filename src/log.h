/* Messages vers cupsd, sur stderr, au format des filtres CUPS (filter(7)) : « ERROR: », « WARNING: », « INFO: »,
 * « DEBUG: », « STATE: », « PAGE: n copies ». cupsd lit ces lignes ; une valeur venue du travail (titre, option) ne doit
 * jamais y glisser un retour à la ligne qui fabriquerait une fausse ligne de journal : tout contrôle est remplacé par « ? ». */
#ifndef M12W_LOG_H
#define M12W_LOG_H

/* Longueur maximale d'une raison d'état (sans le suffixe `-error`, sans l'octet nul). La plus longue de la table,
 * `connecting-to-device`, en fait 20. */
#define M12W_REASON_MAX 47u

void m12w_log_error(const char *fmt, ...) __attribute__((format(printf, 1, 2)));
void m12w_log_warn(const char *fmt, ...) __attribute__((format(printf, 1, 2)));
void m12w_log_info(const char *fmt, ...) __attribute__((format(printf, 1, 2)));
/* « DEBUG: » : cupsd l'écrit au journal en niveau debug et ne le range JAMAIS dans printer-state-message. */
void m12w_log_debug(const char *fmt, ...) __attribute__((format(printf, 1, 2)));
/* « INFO: » sans texte : remet à vide le message d'état de la file (printer-state-message), comme le fait le filtre HP avant
 * chaque notification. Le texte vide est la lecture simple de filter(7) (« INFO: sets printer-state-message ») ; que cupsd
 * l'efface bien n'est pas prouvé sur le vrai cupsd (mesure de P5). */
void m12w_log_info_clear(void);
/* « PAGE: <numéro> <copies> » : comptage des pages pour cupsd. */
void m12w_log_page(unsigned number, unsigned copies);

/* 1 si `reason` est une raison acceptée par les deux fonctions ci-dessous (règle ci-dessous) : permet de valider AVANT d'écrire
 * la première ligne d'un changement qui en compte plusieurs, au lieu de le laisser à moitié fait. */
int m12w_log_reason_valid(const char *reason);
/* « STATE: +<raison>-error » et « STATE: -<raison>-error ». Les DEUX fonctions posent elles-mêmes le signe et le suffixe :
 * l'appelant ne passe que la raison, sans `-error`. Aucun autre appel ne doit écrire « STATE: » : jamais `STATE: none`, qui
 * effacerait aussi les raisons posées par le backend ; on ne retire que ce qu'on a posé.
 * La raison est une valeur qui pourrait venir d'ailleurs que d'une constante : elle est REFUSÉE (rien n'est écrit, rend -1)
 * si elle est vide, plus longue que M12W_REASON_MAX, commence par `-`, ou contient un caractère hors [a-z-]. Rend 0 si la
 * ligne est écrite. */
int m12w_log_state_set(const char *reason);
int m12w_log_state_clear(const char *reason);

#endif
