#!/usr/bin/env python3
"""Faux CUPS pour tester install.sh / uninstall.sh sans privilège ni vraie file : lpstat, lpoptions, lpadmin, cancel (et lp,
cupsenable… qui ne font qu'enregistrer). Appelé par des lanceurs d'une ligne : `fakecups.py <commande> <argument…>`.

L'état vit dans $FAKECUPS_DIR/etat.json ; chaque appel est AJOUTÉ à $FAKECUPS_DIR/journal.log (« commande arg arg »), ce qui
permet aux tests d'affirmer qu'aucune commande qui MODIFIE CUPS n'a jamais visé la file HP. Les messages d'erreur sont en
anglais et ne servent à rien : les scripts ne lisent que les codes de retour (la vraie CUPS les traduit).

`lpinfo -v` rend le contenu du fichier FAKECUPS_LPINFO (une sortie figée de tests/fixtures/lpinfo/, ou rien si la variable manque), restreint
aux schémas de `--include-schemes a,b` quand il est donné ; `lpinfo` n'écrit rien dans CUPS, donc n'est pas dans la liste des commandes
qui MODIFIENT. Les autres options de lpinfo ne sont pas simulées (le script d'installation n'en emploie pas d'autres).

Pannes et dérives injectables par l'environnement (<cible> = « commande » ou « commande:premier-argument », ex. lpadmin:-x) :
  FAKECUPS_ECHEC=<cible>      cette commande échoue (code 1) ;
  FAKECUPS_IGNORE=<cible>     cette commande ne fait rien et rend 0 (un lpadmin -x qui ne retire pas la file) ;
  FAKECUPS_URI=<uri>          lpadmin -v enregistre cette URI au lieu de celle demandée (une file qui ne vise pas où on l'a dit) ;
  FAKECUPS_CORROMPT=<file>    lp vers cette file altère un octet du flux avant de l'envoyer au « backend » (le 100e ; le 1000e si le
                              filtre est armé : le préambule et l'écho de vie, qui précèdent, ne doivent pas être touchés) ;
  FAKECUPS_LP_TOUCHE=<file>   chaque lp change l'état de cette file (une file HP qui bougerait pendant les impressions) ;
  FAKECUPS_FILTRE_MUET=<file> lp vers cette file rend 0 mais le travail n'aboutit jamais : ni filtre ni envoi (comme cupsd,
                              asynchrone : lp répond « envoyé », et le travail échoue plus tard dans le bac à sable) ;
  FAKECUPS_MARQUEUR_BOUGE=1   lpoptions -p affiche un marker-change-time différent à chaque lecture (l'imprimante rafraîchit
                              ses niveaux d'encre seule : ce n'est pas un changement de la file) ;
  FAKECUPS_AJOUTE_JOB=<commande>:<file>  après chaque appel de <commande>, un travail de plus dans <file> (un autre programme
                              qui soumet des travaux à la file HP pendant l'épreuve) ;
  FAKECUPS_PERD_JOB=<commande>:<file>    après chaque appel de <commande>, le plus ancien travail de <file> disparaît (un
                              `cancel` mal visé) ;
Pour `lp` (mini-cupsd qui fait tourner le filtre du PPD de la file puis envoie sa sortie à l'URI socket://) :
  FAKECUPS_RASTERS=<dossier>  contient <nom du PDF sans extension>.ras, le raster que « cgpdftoraster » aurait produit ;
  FAKECUPS_SPOOL_TMP=<dossier> TMPDIR donné aux filtres, comme le fait cupsd.
  FAKECUPS_DERIVE=<file>      chaque lecture de lpoptions -p <file> rend un « printer-state-change-time » différent
                              (une file HP qui bougerait toute seule pendant l'installation).
Filtre ARMÉ comme sous le vrai cupsd (mesuré le 27/10 : cupsd + backend socket donnent au filtre DEVICE_URI et un canal retour sur
le descripteur 3, backendRunLoop use_bc=1) :
  FAKECUPS_ARME=1             `lp` lance le filtre avec DEVICE_URI = l'URI de la file et le descripteur 3 = canal retour, et fait
                              tenir au « backend » le rôle des deux sens EN CONTINU : sortie du filtre → socket, réponse de la
                              socket → descripteur 3. Il le faut : la sonde du filtre attend la réponse à `@PJL ECHO` AVANT
                              d'écrire la suite, ce qu'un envoi en un bloc après la fin du filtre (le mode synchrone par défaut)
                              ne peut pas donner. Sans cette variable, le filtre n'a ni URI ni canal retour : il n'est pas armé ;
  FAKECUPS_SANS_URI=1         (avec ARME) pas de DEVICE_URI : le filtre ne s'arme pas, comme si cupsd ne le posait pas ;
  FAKECUPS_SANS_FD3=1         (avec ARME) pas de descripteur 3 : le filtre ne s'arme pas, comme si le backend n'ouvrait aucun canal
                              retour."""
import fcntl
import json
import os
import re
import shutil
import socket
import subprocess
import sys
import tempfile
import threading
import time

DIR = os.environ["FAKECUPS_DIR"]
ETAT = os.path.join(DIR, "etat.json")
PPD_DIR = os.environ["M12W_PPD_DIR"]


def charger():
    if not os.path.exists(ETAT):
        return {"files": {}, "lectures": 0}
    with open(ETAT) as fh:
        return json.load(fh)


def sauver(etat):
    with open(ETAT, "w") as fh:
        json.dump(etat, fh)


def echec(msg, code=1):
    sys.stderr.write(msg + "\n")
    sys.exit(code)


def lpstat(a, etat):
    a = [x for x in a if x != "-l"]  # le détail long n'ajoute rien à ce que les scripts lisent
    nom = a[1] if len(a) > 1 else None
    if a[0] == "-p":
        if nom not in etat["files"]:
            echec('lpstat: Invalid destination name in list "%s".' % nom)
        print("printer %s is idle." % nom)
    elif a[0] == "-o":
        for n in etat["files"].get(nom, {}).get("jobs", []):
            print("%s-%d user 1024 Fri Oct 23 12:00:00 2026" % (nom, n))
    elif a[0] == "-a":
        f = etat["files"].get(nom)
        print("%s %s requests" % (nom, "accepting" if f and f["accepte"] else "not accepting"))
    elif a[0] == "-v":
        f = etat["files"].get(nom)
        print("device for %s: %s" % (nom, f["uri"] if f else "?"))
    elif a[0] == "-d":
        print("no system default destination")
    else:
        echec("lpstat: option non simulée : %s" % a[0])


def lpoptions(a, etat):
    if a[0] != "-p" or len(a) < 2:
        echec("lpoptions: usage simulé : -p NOM [-l]")
    nom = a[1]
    f = etat["files"].get(nom)
    if "-l" in a[2:]:
        ppd = os.path.join(PPD_DIR, nom + ".ppd")
        if f is not None and os.path.exists(ppd):
            print("pjlDensity/Print Density: 1 2 *3 4 5")
            print("PageSize/Media Size: *Letter A4")
        return
    if f is None:
        return  # la vraie lpoptions imprime un déchet et rend 0 pour une file inconnue : on n'imprime rien
    change = f["changement"]
    if os.environ.get("FAKECUPS_DERIVE") == nom:
        etat["lectures"] += 1
        change += etat["lectures"]
    marqueur = 1700000000
    if os.environ.get("FAKECUPS_MARQUEUR_BOUGE"):
        etat["lectures"] += 1
        marqueur += etat["lectures"]
    print("copies=1 device-uri=%s marker-change-time=%d printer-info='%s' printer-is-accepting-jobs=%s printer-state=%d "
          "printer-state-change-time=%d printer-state-reasons=%s"
          % (f["uri"], marqueur, f["info"], "true" if f["accepte"] else "false", 3 if f["actif"] else 5, change,
             "none" if f["actif"] else "paused"))


def lpinfo(a, etat):
    """lpinfo -v [--include-schemes usb[,…]] : la sortie figée de FAKECUPS_LPINFO, filtrée par schéma comme le fait le vrai lpinfo."""
    schemas = None
    voir_peripheriques = False
    i = 0
    while i < len(a):
        if a[i] == "-v":
            voir_peripheriques = True
        elif a[i] == "--include-schemes" and i + 1 < len(a):
            schemas = set(a[i + 1].split(","))
            i += 1
        else:
            echec("lpinfo: option non simulée : %s" % a[i])
        i += 1
    if not voir_peripheriques:
        echec("lpinfo: seule l'option -v est simulée")
    fichier = os.environ.get("FAKECUPS_LPINFO")
    if not fichier:
        return
    with open(fichier) as fh:
        for ligne in fh.read().splitlines():
            champs = ligne.split()
            if schemas is not None and (len(champs) < 2 or champs[1].partition("://")[0] not in schemas):
                continue
            print(ligne)


def lpadmin(a, etat):
    if a[0] == "-x":
        if a[1] not in etat["files"]:
            echec("lpadmin: The printer or class does not exist.")
        del etat["files"][a[1]]
        try:
            os.unlink(os.path.join(PPD_DIR, a[1] + ".ppd"))
        except FileNotFoundError:
            pass
        return
    if a[0] != "-p":
        echec("lpadmin: option non simulée : %s" % a[0])
    nom = a[1]
    f = etat["files"].setdefault(nom, {"uri": None, "info": nom, "accepte": False, "actif": False, "changement": 1000,
                                       "jobs": []})
    i = 2
    while i < len(a):
        o = a[i]
        if o == "-E":
            f["accepte"], f["actif"] = True, True
        elif o == "-v":
            f["uri"] = os.environ.get("FAKECUPS_URI") or a[i + 1]
            i += 1
        elif o == "-D":
            f["info"] = a[i + 1]
            i += 1
        elif o == "-P":
            cible = os.path.join(PPD_DIR, nom + ".ppd")
            if not (os.path.exists(cible) and os.path.samefile(a[i + 1], cible)):  # la vraie cupsd recopie son PPD chez elle
                shutil.copyfile(a[i + 1], cible)
            i += 1
        elif o == "-o":
            i += 1
        else:
            echec("lpadmin: option non simulée : %s" % o)
        i += 1
    if f["uri"] is None:
        del etat["files"][nom]
        echec("lpadmin: pas d'URI pour une file neuve")


def filtre_raster(ppd):
    """Le chemin du filtre que le PPD désigne pour application/vnd.cups-raster (comme la ligne *cupsFilter de cupsd)."""
    with open(ppd) as fh:
        for ligne in fh:
            m = re.match(r'\*cupsFilter:\s*"application/vnd\.cups-raster\s+\d+\s+(.*)"\s*$', ligne)
            if m:
                return m.group(1)
    echec("lp: pas de filtre raster dans %s" % ppd)


def envoyer_au_backend(uri, octets):
    """Le backend socket de CUPS : se connecte AVANT d'avoir des données, envoie, ferme. Réessaie 5 s (l'écouteur démarre)."""
    with connecter(uri) as s:
        s.sendall(octets)


def connecter(uri):
    """La connexion du backend socket à son écouteur : AVANT d'avoir des données, réessayée 5 s (l'écouteur démarre)."""
    m = re.match(r"socket://([^:/]+):(\d+)$", uri)
    if not m:
        echec("lp: backend non simulé pour %s" % uri)
    fin = time.time() + 5
    while True:
        try:
            s = socket.create_connection((m.group(1), int(m.group(2))), timeout=5)
            s.settimeout(None)  # le délai ne vaut que pour la connexion : une lecture qui attend l'écouteur ne doit pas se couper seule
            return s
        except OSError:
            if time.time() > fin:
                echec("lp: le backend n'a pas pu se connecter à %s" % uri)
            time.sleep(0.2)


def lancer_arme(argv, env, entree, uri, corrompt):
    """Le filtre ARMÉ, avec un backend qui travaille dans les deux sens en continu (voir FAKECUPS_ARME). Rend (code, stderr).

    Fidèle à backendRunLoop de CUPS : connexion d'abord ; ce que le filtre écrit part à la socket au fur et à mesure ; ce que la
    socket renvoie est écrit sur le descripteur 3 du filtre ; à la fin du filtre, le backend ferme son sens d'écriture (shutdown),
    attend que l'imprimante ferme à son tour (5 s au plus ici), puis ferme le canal retour."""
    sans_fd3 = bool(os.environ.get("FAKECUPS_SANS_FD3"))
    r = w = None
    pass_fds = ()
    if not sans_fd3:
        try:
            os.fstat(3)
        except OSError:
            pass
        else:
            echec("lp: le descripteur 3 du faux cupsd est déjà pris")
        # Les deux bouts loin de 3 (os.pipe() rendrait 3 et 4 : dup2(3, 3) ne ferait rien et le close(3) d'après fermerait le tuyau)
        bas = os.pipe()
        r, w = (fcntl.fcntl(fd, fcntl.F_DUPFD_CLOEXEC, 10) for fd in bas)
        for fd in bas:
            os.close(fd)
        os.dup2(r, 3)  # le filtre doit le recevoir SOUS LE NUMÉRO 3 : pass_fds ne renumérote pas
        pass_fds = (3,)
    s = connecter(uri)  # APRÈS l'occupation du descripteur 3 : une socket neuve prendrait le premier numéro libre, le 3
    err = tempfile.TemporaryFile()
    try:
        p = subprocess.Popen(argv, stdin=entree, stdout=subprocess.PIPE, stderr=err, env=env, pass_fds=pass_fds)
    finally:
        if r is not None:
            os.close(3)
            os.close(r)

    def retour():  # socket → descripteur 3 du filtre
        try:
            while True:
                d = s.recv(65536)
                if not d:
                    break
                if w is not None:
                    os.write(w, d)
        except OSError:
            pass

    lecteur = threading.Thread(target=retour, daemon=True)
    lecteur.start()
    envoye = 0
    try:
        while True:
            d = os.read(p.stdout.fileno(), 65536)
            if not d:
                break
            # L'octet 1000, pas le 100 du mode synchrone : le préambule et la ligne d'écho tiennent dans les ~250 premiers octets, et
            # y toucher ferait échouer la SONDE (l'écouteur ne reconnaîtrait plus l'écho) au lieu d'altérer le flux du travail.
            if corrompt and envoye <= 1000 < envoye + len(d):
                d = bytearray(d)
                d[1000 - envoye] ^= 0xFF
                d = bytes(d)
            envoye += len(d)
            s.sendall(d)
    except OSError:
        p.stdout.close()  # l'écouteur a fermé avant la fin : comme le backend qui sort, on lâche le filtre, dont l'écriture échoue
    code = p.wait()
    try:
        s.shutdown(socket.SHUT_WR)
    except OSError:
        pass
    lecteur.join(5)
    muet = lecteur.is_alive()  # l'écouteur n'a pas fermé après le shutdown : il aurait dû, comme nc -l (le vrai backend attend aussi)
    s.close()
    if w is not None:
        os.close(w)
    if muet:
        echec("lp: l'écouteur n'a pas fermé dans les 5 s qui ont suivi la fin du filtre (le backend a-t-il fait shutdown ?)")
    err.seek(0)
    return code, err.read()


def lp(a, etat):
    """Mini-cupsd : lp -d FILE [-t TITRE] [-o OPTION]... FICHIER → raster prêt (FAKECUPS_RASTERS) → filtre du PPD de la file
    (mêmes arguments et variables que cupsd) → sortie envoyée à l'URI socket de la file. Synchrone, contrairement à la vraie."""
    nom = titre = fichier = None
    options = []
    i = 0
    while i < len(a):
        if a[i] == "-d":
            nom, i = a[i + 1], i + 2
        elif a[i] == "-t":
            titre, i = a[i + 1], i + 2
        elif a[i] == "-o":
            options.append(a[i + 1])
            i += 2
        else:
            fichier, i = a[i], i + 1
    f = etat["files"].get(nom)
    if f is None or not f["accepte"]:
        echec("lp: destination « %s » inconnue ou n'acceptant pas de travaux" % nom)
    etat["compteur"] = etat.get("compteur", 100) + 1
    job = etat["compteur"]
    touche = os.environ.get("FAKECUPS_LP_TOUCHE")
    if touche in etat["files"]:
        etat["files"][touche]["changement"] += 1
    sauver(etat)  # le travail existe même si le filtre échoue
    ppd = os.path.join(PPD_DIR, nom + ".ppd")
    raster = os.path.join(os.environ["FAKECUPS_RASTERS"], os.path.splitext(os.path.basename(fichier))[0] + ".ras")
    env = dict(os.environ, PPD=ppd, FINAL_CONTENT_TYPE="application/vnd.cups-raster", TMPDIR=os.environ["FAKECUPS_SPOOL_TMP"])
    argv = [filtre_raster(ppd), str(job), os.environ.get("SUDO_USER", "sam"), titre or os.path.basename(fichier), "1",
            " ".join(["copies=1"] + options)]
    if os.environ.get("FAKECUPS_FILTRE_MUET") == nom:
        print("request id is %s-%d (1 file(s))" % (nom, job))
        return
    if os.environ.get("FAKECUPS_ARME"):
        if not os.environ.get("FAKECUPS_SANS_URI"):
            env["DEVICE_URI"] = f["uri"]
        # Le raster loin du descripteur 3 : ouvert d'abord, il le prendrait (c'est le premier libre) et le filtre n'aurait pas son canal.
        bas = os.open(raster, os.O_RDONLY)
        haut = fcntl.fcntl(bas, fcntl.F_DUPFD_CLOEXEC, 10)
        os.close(bas)
        with os.fdopen(haut, "rb") as entree:
            code, stderr = lancer_arme(argv, env, entree, f["uri"], os.environ.get("FAKECUPS_CORROMPT") == nom)
        if code != 0:
            echec("lp: le filtre a échoué (code %d) : %s" % (code, stderr.decode(errors="replace")[-300:]), 1)
        print("request id is %s-%d (1 file(s))" % (nom, job))
        return
    with open(raster, "rb") as entree:
        r = subprocess.run(argv, stdin=entree, capture_output=True, env=env)
    if r.returncode != 0:
        echec("lp: le filtre a échoué (code %d) : %s" % (r.returncode, r.stderr.decode(errors="replace")[-300:]), 1)
    sortie = bytearray(r.stdout)
    if os.environ.get("FAKECUPS_CORROMPT") == nom and len(sortie) > 100:
        sortie[100] ^= 0xFF
    envoyer_au_backend(f["uri"], bytes(sortie))
    print("request id is %s-%d (1 file(s))" % (nom, job))


def cancel(a, etat):
    if a[0] == "-a" and len(a) > 1 and a[1] in etat["files"]:
        etat["files"][a[1]]["jobs"] = []


COMMANDES = {"lpstat": lpstat, "lpoptions": lpoptions, "lpinfo": lpinfo, "lpadmin": lpadmin, "cancel": cancel, "lp": lp}


def cible(variable, cmd, args):
    """Vrai si la variable d'environnement désigne cet appel (« commande » ou « commande:premier-argument »)."""
    spec = os.environ.get(variable)
    if not spec:
        return False
    nom, _, arg = spec.partition(":")
    return nom == cmd and (not arg or (args and args[0] == arg))


def travaux_injectes(cmd, etat):
    """FAKECUPS_AJOUTE_JOB / FAKECUPS_PERD_JOB : des travaux qui apparaissent ou disparaissent dans une file à l'insu des scripts."""
    spec = os.environ.get("FAKECUPS_AJOUTE_JOB", "")
    quand, _, nom = spec.partition(":")
    if quand == cmd and nom in etat["files"]:
        etat["compteur_injecte"] = etat.get("compteur_injecte", 900) + 1
        etat["files"][nom]["jobs"].append(etat["compteur_injecte"])
    spec = os.environ.get("FAKECUPS_PERD_JOB", "")
    quand, _, nom = spec.partition(":")
    if quand == cmd and nom in etat["files"] and etat["files"][nom]["jobs"]:
        etat["files"][nom]["jobs"].pop(0)


def main():
    cmd, args = sys.argv[1], sys.argv[2:]
    with open(os.path.join(DIR, "journal.log"), "a") as fh:
        fh.write(" ".join([cmd] + args) + "\n")
    if cible("FAKECUPS_ECHEC", cmd, args):
        echec("%s: échec injecté" % cmd)
    if cible("FAKECUPS_IGNORE", cmd, args):
        return
    etat = charger()
    if cmd in COMMANDES and args:
        COMMANDES[cmd](args, etat)
    travaux_injectes(cmd, etat)
    sauver(etat)


if __name__ == "__main__":
    main()
