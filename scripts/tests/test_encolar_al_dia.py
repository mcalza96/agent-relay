"""Regresiones unitarias para sincronizar la línea al preparar un lanzamiento."""
import sys
import unittest
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from dw import entrega, lineas  # noqa: E402


ROOT = "/gestion/inbox"
PROJECT = "/app"
MAIN = "m" * 40
TIP = "t" * 40
LINE = {"branch": "pm/linea-x", "directory": "/wt/linea-x"}
ENTRY = {"linea": "linea-x"}


class EncolarAlDiaTest(unittest.TestCase):
    def test_linea_al_dia_no_requiere_directory_ni_crea_merge(self):
        with mock.patch.object(entrega, "line", return_value={"branch": LINE["branch"]}), \
             mock.patch.object(entrega, "git", return_value=TIP), \
             mock.patch.object(entrega, "_ancestor", return_value=True), \
             mock.patch.object(lineas, "sync_line") as sync:
            self.assertIsNone(entrega._exigir_linea_al_dia(ROOT, ENTRY, PROJECT, MAIN))
        sync.assert_not_called()

    def test_linea_atrasada_sin_conflicto_sincroniza_y_continua(self):
        with mock.patch.object(entrega, "line", return_value=LINE), \
             mock.patch.object(entrega, "git", return_value=TIP), \
             mock.patch.object(entrega, "_ancestor", return_value=False), \
             mock.patch.object(lineas, "sync_line", return_value={"head": "n" * 40}) as sync:
            self.assertIsNone(entrega._exigir_linea_al_dia(ROOT, ENTRY, PROJECT, MAIN))
        sync.assert_called_once_with(ROOT, "linea-x")

    def test_conflicto_aborta_deja_sha_intacto_y_nombra_archivos(self):
        llamadas = []
        estado = {"sincronizado": False}

        def git_falso(repo, *args):
            llamadas.append((repo, args))
            if args[:2] == ("rev-parse", "MERGE_HEAD"):
                if not estado["sincronizado"]:
                    raise ValueError("sin MERGE_HEAD antes de sincronizar")
                return "merge-sha"
            if args[:1] == ("diff",):
                return "src/a.py\nsrc/b.py\n"
            if args[:1] == ("rev-parse",):
                return TIP
            return ""

        def sync_falso(root, name):
            estado["sincronizado"] = True
            raise ValueError("merge conflict")

        with mock.patch.object(entrega, "line", return_value=LINE), \
             mock.patch.object(entrega, "git", side_effect=git_falso), \
             mock.patch.object(entrega, "_ancestor", return_value=False), \
             mock.patch.object(lineas, "sync_line", side_effect=sync_falso):
            with self.assertRaisesRegex(ValueError, r"línea intacta.*src/a\.py, src/b\.py"):
                entrega._exigir_linea_al_dia(ROOT, ENTRY, PROJECT, MAIN)
        self.assertIn((LINE["directory"], ("merge", "--abort")), llamadas)

    def test_merge_preexistente_se_propaga_sin_abortar(self):
        llamadas = []

        def git_falso(repo, *args):
            llamadas.append((repo, args))
            if args[:2] == ("rev-parse", "MERGE_HEAD"):
                return "merge-ajeno"  # ya había merge antes de sincronizar
            if args[:1] == ("rev-parse",):
                return TIP
            return ""

        with mock.patch.object(entrega, "line", return_value=LINE), \
             mock.patch.object(entrega, "git", side_effect=git_falso), \
             mock.patch.object(entrega, "_ancestor", return_value=False), \
             mock.patch.object(lineas, "sync_line", side_effect=ValueError("merge en curso ajeno")):
            with self.assertRaisesRegex(ValueError, "merge en curso ajeno"):
                entrega._exigir_linea_al_dia(ROOT, ENTRY, PROJECT, MAIN)
        self.assertNotIn((LINE["directory"], ("merge", "--abort")), llamadas)


if __name__ == "__main__":
    unittest.main()
