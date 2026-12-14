#!/usr/bin/env python3
"""ecouteur-m12w.py : l'écouteur local de verifier.sh (il remplace `nc -l`) et le contrôle de l'écho de vie.

  python3 -I ecouteur-m12w.py ecouter PORT FICHIER
      Écoute sur 127.0.0.1:PORT (et nulle part ailleurs), accepte UN client, écrit dans FICHIER tout ce qu'il envoie et s'arrête
      quand il ferme, comme `nc -l`. Il fait en plus ce que fait l'imprimante : à chaque ligne `@PJL ECHO <jeton>\\r\\n` reçue, il
      renvoie `@PJL ECHO <jeton>\\r\\n\\f` (forme MESURÉE sur la M12w, tests/unit/retour-reel/echo-jeton-avec-pagecount-perime.bin).
      À chaque ligne `@PJL EOJ\\r\\n` (l'épilogue du filtre) il renvoie, DELAI_FIN_DE_TRAVAIL plus tard, la fin de travail de la
      M12w : `@PJL USTATUS JOB\\r\\nEND\\r\\nRESULT=OK\\r\\nPAGES=1\\r\\n\\f` (forme MESURÉE le 27/10, tests/unit/retour-reel/
      travail-auto-1page.bin ; PAGES=1 parce qu'il ne compte pas les pages, le filtre n'en lit que le verdict). Il ne répond à rien
      d'autre : ni INFO STATUS, ni JOB START, ni PAGE.

  python3 -I ecouteur-m12w.py retirer-echo ENTREE SORTIE
      ENTREE = ce que l'écouteur a reçu. Exige UNE ligne `@PJL ECHO <jeton>\\r\\n`, placée JUSTE après la première ligne
      `@PJL INFO STATUS\\r\\n`, au jeton de la forme [0-9a-f-]{1,40} (celle de m12w_printer_arm, src/printer.c). Écrit dans SORTIE
      le flux sans cette ligne (c'est ce flux qui se compare au filtre rejoué hors cupsd, qui ne s'arme pas), le jeton sur la
      sortie standard. Code 1, et le motif sur la sortie d'erreur : aucune ligne (le filtre n'a pas été armé par cupsd), plusieurs,
      ou pas à sa place, ou un jeton invalide.

POURQUOI : sous le vrai cupsd, le backend socket ouvre un canal retour (use_bc=1) et donne au filtre DEVICE_URI : le filtre s'arme,
ajoute `@PJL ECHO <jeton>` après `@PJL INFO STATUS` et ATTEND la réponse avant d'écrire la suite. `nc -l` ne répond jamais : le
filtre attendait 45 s puis refusait le travail (mesuré le 27/10, verifier.sh rouge : 8 contrôles sur 52). Le même filtre, après son
épilogue, garde la sortie ouverte jusqu'à la fin de travail de l'imprimante (60 s sans elle, avec un avertissement dans le journal
de cupsd) : l'écouteur la donne, comme la vraie machine, pour que l'épreuve ne dure pas une minute de plus par travail.

Un petit programme Python plutôt que du Rust : même famille que les outils de test en Python (python3 est déjà exigé par le vérificateur lui-même), 150 lignes
sans dépendance, et il n'est jamais installé nulle part : il ne sert qu'à l'épreuve. À réécrire en Rust si le vérificateur l'est."""
import re
import socket
import sys
import time

MARQUEUR_INFO_STATUS = b"@PJL INFO STATUS\r\n"
PREFIXE_ECHO = b"@PJL ECHO "
# L'épilogue du filtre (src/pjl.c) : `UEL @PJL EOJ CR LF UEL`. C'est à cette ligne que la M12w finit d'imprimer puis dit JOB END.
LIGNE_EOJ = b"@PJL EOJ\r\n"
# La fin de travail RÉELLE de la M12w, octet pour octet (tests/unit/retour-reel/travail-auto-1page.bin, 27/10) : la phase sur sa
# propre ligne, RESULT avant PAGES, ni NAME= ni ID=.
FIN_DE_TRAVAIL = b"@PJL USTATUS JOB\r\nEND\r\nRESULT=OK\r\nPAGES=1\r\n\f"
# Une imprimante imprime avant de dire JOB END (6,9 s mesurées pour une page) : une réponse INSTANTANÉE à l'épilogue arriverait
# avant que le filtre ait posé la marque « épilogue écrit », et serait prise pour la fin d'un travail précédent (ignorée).
# 0,5 s : bien au-delà de ce délai de pose (quelques ms), bien en deçà de ce qu'on veut attendre dans l'épreuve.
DELAI_FIN_DE_TRAVAIL = 0.5
# Ce que le filtre accepte comme jeton (m12w_echo_token_valid : [0-9A-Za-z_-], 1..40) : l'écouteur répond à tout ce qui est valide,
# comme l'imprimante, y compris à un jeton que le CONTRÔLE ci-dessous refuserait ensuite.
DEMANDE_ECHO = re.compile(rb"@PJL ECHO ([0-9A-Za-z_-]{1,40})\r\n|@PJL EOJ\r\n")
# Ce que le filtre GÉNÈRE (src/printer.c : "%x-%llx-%x") : le contrôle est plus strict que l'écouteur.
ECHO_ATTENDU = re.compile(rb"@PJL ECHO ([0-9a-f-]{1,40})\r\n")
LONGUEUR_MAX_DEMANDE = len(PREFIXE_ECHO) + 40 + 2


def reponse_echo(jeton):
    """La réponse de la M12w à `@PJL ECHO <jeton>` : la ligne rendue telle quelle, puis un saut de page."""
    return PREFIXE_ECHO + jeton + b"\r\n\f"


def ecouter(port, fichier, delai_fin=DELAI_FIN_DE_TRAVAIL):
    srv = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
    srv.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
    try:
        srv.bind(("127.0.0.1", port))
        srv.listen(1)
    except OSError as e:  # port pris : le vérificateur le voit au premier contrôle (flux vide), la raison est dans FICHIER.err
        sys.stderr.write("ecouteur: impossible d'écouter sur 127.0.0.1:%d : %s\n" % (port, e))
        return 74
    with open(fichier, "wb", buffering=0) as sortie:
        conn, pair = srv.accept()
        srv.close()  # un seul client : le suivant serait refusé, comme avec nc -l
        sys.stderr.write("ecouteur: client %s:%d\n" % pair)
        total = 0
        fenetre = b""  # la fin de ce qui n'a pas encore été examiné : une demande peut être coupée entre deux lectures
        with conn:
            while True:
                try:
                    d = conn.recv(65536)
                except ConnectionResetError:
                    sys.stderr.write("ecouteur: connexion réinitialisée par le client\n")
                    break
                if not d:
                    break
                sortie.write(d)
                total += len(d)
                fenetre += d
                fin = 0
                for m in DEMANDE_ECHO.finditer(fenetre):
                    fin = m.end()
                    if m.group(1) is None:  # @PJL EOJ : la page est imprimée, l'imprimante dit sa fin de travail
                        time.sleep(delai_fin)
                        try:
                            conn.sendall(FIN_DE_TRAVAIL)
                            sys.stderr.write("ecouteur: fin de travail répondue\n")
                        except OSError:
                            sys.stderr.write("ecouteur: fin de travail NON répondue (client parti)\n")
                        continue
                    try:
                        conn.sendall(reponse_echo(m.group(1)))
                        sys.stderr.write("ecouteur: écho %s répondu\n" % m.group(1).decode())
                    except OSError:
                        sys.stderr.write("ecouteur: écho %s NON répondu (client parti)\n" % m.group(1).decode())
                fenetre = fenetre[fin:][-LONGUEUR_MAX_DEMANDE:]
        sys.stderr.write("ecouteur: %d octets reçus, connexion fermée\n" % total)
    return 0


class Refus(Exception):
    pass


def analyser(donnees):
    """(jeton, flux sans la ligne d'écho) ou Refus. Voir la docstring du module pour ce qui est exigé."""
    debut = donnees.find(MARQUEUR_INFO_STATUS)
    if debut < 0:
        raise Refus("le flux ne contient pas la ligne @PJL INFO STATUS")
    debut += len(MARQUEUR_INFO_STATUS)
    n = donnees.count(PREFIXE_ECHO)
    if n == 0:
        raise Refus("aucune ligne @PJL ECHO : le filtre n'a pas été armé par cupsd (pas de DEVICE_URI ou pas de canal retour)")
    if n > 1:
        raise Refus("%d lignes @PJL ECHO au lieu d'une" % n)
    m = ECHO_ATTENDU.match(donnees, debut)
    if m is None:
        raise Refus("la ligne @PJL ECHO n'est pas juste après @PJL INFO STATUS, ou son jeton n'est pas [0-9a-f-]{1,40}")
    return m.group(1).decode(), donnees[:debut] + donnees[m.end():]


def retirer_echo(entree, sortie):
    with open(entree, "rb") as fh:
        donnees = fh.read()
    try:
        jeton, reste = analyser(donnees)
    except Refus as e:
        sys.stderr.write("retirer-echo: %s\n" % e)
        return 1
    with open(sortie, "wb") as fh:
        fh.write(reste)
    sys.stdout.write(jeton + "\n")
    return 0


def main(argv):
    if len(argv) == 4 and argv[1] == "ecouter" and argv[2].isdigit():
        return ecouter(int(argv[2]), argv[3])
    if len(argv) == 4 and argv[1] == "retirer-echo":
        return retirer_echo(argv[2], argv[3])
    sys.stderr.write(__doc__.split("POURQUOI")[0])
    return 64


if __name__ == "__main__":
    sys.exit(main(sys.argv))
