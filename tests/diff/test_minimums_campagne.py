"""Le minimum exigé par `make differentiel-bilan` pour la reproductibilité des travaux hostiles doit être atteignable.

`xtask differentiel hostiles --reproductibilite` ne joue que `min(cas, REPRO_MAX)` travaux (deux passes sur les deux binaires). Si le
Makefile exigeait plus (`DIFF_HOSTILES_REPRO_N`), le bilan de la campagne échouerait toujours, après plus d'une heure de calcul : c'est
ce qui est arrivé une fois (100 000 exigés, 2 000 joués). Ce test lit les deux valeurs dans les sources et exige leur égalité.
"""
import re
import unittest
from pathlib import Path

RACINE = Path(__file__).resolve().parents[2]


def valeur(chemin, motif):
    m = re.search(motif, (RACINE / chemin).read_text(encoding="utf-8"), re.M)
    if m is None:
        raise AssertionError(f"{chemin} : motif {motif!r} introuvable")
    return int(m.group(1).replace("_", ""))


class MinimumsDeCampagne(unittest.TestCase):
    def test_le_minimum_de_reproductibilite_hostile_est_ce_que_le_banc_joue(self):
        make = valeur("Makefile", r"^DIFF_HOSTILES_REPRO_N\s*\?=\s*([0-9_]+)")
        banc = valeur("rust/xtask/src/differentiel/hostiles.rs", r"^const REPRO_MAX: u64 = ([0-9_]+);")
        self.assertEqual(make, banc, "DIFF_HOSTILES_REPRO_N (Makefile) et REPRO_MAX (hostiles.rs) doivent être égaux")


if __name__ == "__main__":
    unittest.main()
