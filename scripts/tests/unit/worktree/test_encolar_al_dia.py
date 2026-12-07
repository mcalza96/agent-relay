"""Regresiones unitarias para sincronizar la línea al preparar un lanzamiento.

`entrega` solo delega en `sync_line` y propaga. El aborto del merge bajo el
`launch_lock` lo prueba crates/relay-request/tests/lineas_sync.rs (RUST-66 3).
"""
import unittest
from unittest import mock

from worktree import delivery as entrega; from worktree import delivery as lineas  # noqa: E402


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
        sync.assert_called_once_with(ROOT, "linea-x", abort_on_conflict=True)


if __name__ == "__main__":
    unittest.main()
