"""Tests des analyseurs de verifier_universel.py, sur des sorties RÉELLES de lipo / otool / codesign collées ici.

Aucun outil Apple n'est lancé : le test ne dépend ni d'un binaire construit ni de Rosetta, et ne coûte que des millisecondes. Le
binaire universel lui-même est vérifié par `make universel`.
"""
import unittest

import verifier_universel as v

LIPO_INFO = "Architectures in the fat file: build/universel/rastertom12w are: x86_64 arm64 \n"
LIPO_THIN = "Non-fat file: rust/target/release/rastertom12w is architecture: arm64\n"
OTOOL_L = (
    "build/universel/rastertom12w (architecture arm64):\n"
    "\t/usr/lib/libSystem.B.dylib (compatibility version 1.0.0, current version 1359.40.3)\n"
)
OTOOL_L_TIERS = OTOOL_L + "\t/usr/lib/libc++.1.dylib (compatibility version 1.0.0, current version 2000.1.0)\n"
OTOOL_LM = (
    "Load command 9\n"
    "      cmd LC_BUILD_VERSION\n"
    "  cmdsize 32\n"
    " platform 1\n"
    "    minos 27.0\n"
    "      sdk 27.2\n"
    "   ntools 1\n"
    "     tool 3\n"
    "  version 1115.1\n"
)
CODESIGN_ADHOC = (
    "Executable=/x/rastertom12w\nIdentifier=rastertom12w\nFormat=Mach-O universal (x86_64 arm64)\n"
    "CodeDirectory v=20400 size=4632 flags=0x2(adhoc) hashes=141+0 location=embedded\n"
    "Signature=adhoc\nInfo.plist=not bound\nTeamIdentifier=not set\nSealed Resources=none\n"
)
CODESIGN_IDENTITE = CODESIGN_ADHOC.replace("Signature=adhoc\n", "Authority=Developer ID Application: X\n").replace(
    "TeamIdentifier=not set", "TeamIdentifier=ABCDE12345"
)


class Analyseurs(unittest.TestCase):
    def test_les_deux_tranches_sont_lues_dans_lipo(self):
        self.assertEqual(v.tranches_de(LIPO_INFO), ["arm64", "x86_64"])

    def test_un_binaire_mince_n_a_qu_une_tranche(self):
        self.assertEqual(v.tranches_de(LIPO_THIN), ["arm64"])

    def test_libsystem_seule(self):
        self.assertEqual(v.dylibs_de(OTOOL_L), [v.LIBSYSTEM])

    def test_une_bibliotheque_tierce_est_vue(self):
        self.assertEqual(v.dylibs_de(OTOOL_L_TIERS), [v.LIBSYSTEM, "/usr/lib/libc++.1.dylib"])

    def test_le_plancher_est_lu_dans_lc_build_version(self):
        self.assertEqual(v.build_version_de(OTOOL_LM), [("1", "27.0", "27.2")])

    def test_sans_lc_build_version_rien_n_est_lu(self):
        self.assertEqual(v.build_version_de("Load command 9\n      cmd LC_MAIN\n"), [])

    def test_signature_ad_hoc_sans_identite(self):
        self.assertEqual(v.signature_de(CODESIGN_ADHOC), (True, False))

    def test_une_identite_developer_id_est_refusee(self):
        adhoc, identite = v.signature_de(CODESIGN_IDENTITE)
        self.assertFalse(adhoc)
        self.assertTrue(identite)


if __name__ == "__main__":
    unittest.main()
