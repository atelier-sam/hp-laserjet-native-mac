# Captures réelles du canal retour de la M12w (fd 3 du backend usb), 26/10/2026

Octets bruts reçus de la HP LaserJet Pro M12w (USB), tels que le backend usb les rend sur le descripteur 3. Aucun titre de document
n'y figure (le préambule du filtre n'envoie pas NAME= dans ces trames). Source : `essais/journal.md` de la session, outils `sonde.py`
(lecture seule) et `envoi.py` (flux réel, stdin gardé ouvert).

| fichier | contenu | trames |
|---|---|---|
| essai-A-manuel-JOB-START-41102.bin | job réel de 2 pages, alimentation manuelle (défaut de la file) | INFO STATUS 10209 TRUE ; USTATUS DEVICE 10023 TRUE ; USTATUS JOB avec ligne `START` seule ; USTATUS DEVICE 41102 "Normal" ONLINE=FALSE |
| essai-A-manuel-chronologie.jsonl | mêmes octets avec leur heure (t en s depuis le début du flux) | 41102 arrive 0,305 s après le début du flux |
| etat-41102-apres-travail.bin | réponse INFO STATUS après le job 586 | 41102 FALSE |
| repos-10209.bin | imprimante au repos | INFO STATUS 10209 TRUE |
| deux-INFO-STATUS-dont-une-perimee.bin | sonde à vide : la réponse de la session PRÉCÉDENTE arrive avant celle de la session | 2 × INFO STATUS 10209 |
| pagecount-seul-sans-trame-d-etat.bin | sonde à vide : INFO STATUS demandé, seule la réponse PAGECOUNT est arrivée | 0 trame d'état (la trame `@PJL INFO PAGECOUNT` n'est pas un état) |
| pagecount-puis-info-status.bin | réponses dans l'ordre inverse de la demande | PAGECOUNT puis INFO STATUS |
| echo-jeton-avec-pagecount-perime.bin | `@PJL ECHO m12w-jeton-0001` répond ; un PAGECOUNT périmé le précède | 0 trame d'état |
| travail-auto-1page.bin | 27/10 (P5) : travail RÉEL d'une page (40 lignes de README), `InputSlot=Auto` (MediaPosition 7), HEAD du filtre, backend usb, canal retour relayé. UNE feuille sortie du bac principal sans aucun geste | INFO STATUS 10209 TRUE (56 o) ; `@PJL ECHO <jeton>` (33 o) ; USTATUS DEVICE 10023 TRUE (59 o) ; USTATUS JOB `START` (26 o) ; USTATUS PAGE `1` (23 o) ; USTATUS JOB `END` `RESULT=OK` `PAGES=1` (44 o) ; USTATUS DEVICE 10209 TRUE (59 o, 90 ms APRÈS le JOB END : le filtre est déjà sorti, c'est une trame de la session suivante) |
| travail-auto-1page-chronologie.jsonl | mêmes octets avec leur heure (t en s depuis le lancement du backend) | PAGE à 6,913 s, JOB END à 6,933 s (le travail imprime en 6,6 s), 10209 à 7,023 s |
| travail-manuel-page-tenue-41104.bin | 27/10 (P5) : même document, `InputSlot=Manual` (MediaPosition 4). Le flux entier (83 927 octets) est livré en moins d'une seconde, l'imprimante TIENT la page | INFO STATUS 10209 TRUE ; `@PJL ECHO <jeton>` (34 o) ; USTATUS DEVICE 10023 TRUE ; USTATUS JOB `START` ; USTATUS DEVICE **41104** `"Normal"` ONLINE=FALSE (66 o), PUIS plus aucune trame pendant les 300 s observées (aucun rappel, aucun changement de code, pas de JOB END) |
| travail-manuel-page-tenue-41104-chronologie.jsonl | mêmes octets avec leur heure | 41104 à 0,337 s |

Forme réelle d'une trame JOB : `@PJL USTATUS JOB CR LF START CR LF FF` (la phase est sur sa propre ligne, pas sur l'en-tête).

Formes réelles vues le 27/10 (P5) : `@PJL USTATUS PAGE CR LF 1 CR LF FF` (le numéro de page est une ligne SEULE, pas `PAGES=1`) ;
`@PJL USTATUS JOB CR LF END CR LF RESULT=OK CR LF PAGES=1 CR LF FF` (la phase est sur sa propre ligne, dans l'ordre RESULT puis PAGES,
sans `NAME=` ni `ID=`). Le code d'une page tenue au bac manuel est 41104 (et non 41102, vu le 26/10) : les deux sont dans la plage 41100-41199.
Les ECHO de ces captures portent les jetons du filtre de CE jour-là : un jeton n'a de sens que dans sa session.

Jamais capturé (aucune capture ici) : le Go qui libère la page tenue (PAGE / JOB END après un Go), l'annulation par le bouton de
l'imprimante (forme de RESULT), un bac principal vide en `Auto`, la raison laissée par un SIGKILL du filtre.
