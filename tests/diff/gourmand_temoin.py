"""Faux processus gourmand : le TÉMOIN des tests du garde mémoire (D26).

    python3 -I tests/diff/gourmand_temoin.py [PLAFOND_DUR_MO=256] [PAS_MO=4] [PAUSE_S=0.02] [DOSSIER NOM]

Il grossit de PAS_MO Mo (pages réellement écrites, donc résidentes) toutes les PAUSE_S secondes. Il a son PROPRE plafond dur :
arrivé à PLAFOND_DUR_MO sans avoir été tué, il sort avec 3. Un garde cassé ne le laisse donc jamais grossir sans borne, et un
test qui le lance voit un code 3 (« garde cassé ») au lieu d'un Mac qui swape. Avec DOSSIER et NOM, il écrit `NOM.pid` au départ
et `NOM.mo` (mémoire tenue) à chaque pas, pour que le test mesure à quelle taille il a été tué.
"""

import os
import sys
import time

CODE_NON_TUE = 3


def main(argv: list[str]) -> int:
    plafond_dur = int(argv[0]) if len(argv) > 0 else 256
    pas = int(argv[1]) if len(argv) > 1 else 4
    pause = float(argv[2]) if len(argv) > 2 else 0.02
    dossier = argv[3] if len(argv) > 4 else None
    nom = argv[4] if len(argv) > 4 else "gourmand"
    if not 0 < pas <= plafond_dur <= 1024:
        print("gourmand_temoin: 0 < PAS <= PLAFOND_DUR <= 1024 Mo", file=sys.stderr)
        return 2
    if dossier:
        with open(os.path.join(dossier, nom + ".pid"), "w", encoding="utf-8") as f:
            f.write(str(os.getpid()))
    blocs = []
    tenu = 0
    while tenu < plafond_dur:
        blocs.append(bytearray(b"\xa5") * (pas << 20))
        tenu += pas
        if dossier:
            with open(os.path.join(dossier, nom + ".mo"), "w", encoding="utf-8") as f:
                f.write(str(tenu))
        time.sleep(pause)
    return CODE_NON_TUE


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
