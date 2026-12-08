"""Candados LANZAR-BASE-AL-DIA (CUELLOS.md 2026-11-21, ticket M-1582).

1. `prepare` rechaza un pedido en línea atrás de origin/main, con el comando
   que la actualiza (`dev_worktree.py linea sincronizar`).
2. `abort` pre-entrega detiene el dev y libera el pedido sin entrega: sin
   recibo, la línea queda reutilizable.

Unitarios con dobles (protocolo M-231/M-233): ningún git real; la ascendencia
se inyecta con `_ancestor` y el retiro con `_retirar_worktree`.
"""
import json
import os
import shutil
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

AQUI = Path(__file__).resolve().parents[2]

from worktree import delivery as dw_entrega  # noqa: E402
from worktree import close as _lc_cierre; from worktree import delivery as _lc_entrega; from core import records as _lc_records  # noqa: E402
from worktree import state as dw_nucleo  # noqa: E402
from dist import install  # noqa: E402
from core import installation  # noqa: E402 -- CORTE-CAPAS-ENTRADAS

MAIN = "m" * 40
TIP_LINEA = "t" * 40


class LineaAlDiaTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.root = os.path.join(self.tmp.name, "inbox")
        os.makedirs(os.path.join(self.root, ".lanzar"), exist_ok=True)
        self.entry = {"id": "T-9--PM-test--001", "project": os.path.join(self.tmp.name, "app"),
                      "ticket": "T-9", "pm": "PM-test", "session": "ses_x", "linea": "linea-x",
                      "gestion": self.tmp.name, "directory": os.path.join(self.tmp.name, "wt"),
                      "branch": "dev/T-9--PM-test--001", "base": "b" * 40}

    def tearDown(self):
        self.tmp.cleanup()

    def test_exigir_linea_al_dia_sincroniza_linea_atrasada(self):
        with mock.patch.object(dw_entrega, "line", return_value={"branch": "pm/linea-x", "directory": "/wt/linea-x"}), \
             mock.patch.object(dw_entrega, "git", return_value=TIP_LINEA) as git_mock, \
             mock.patch.object(dw_entrega, "_ancestor", return_value=False), \
             mock.patch.object(_lc_entrega, "sync_line") as sync:
            self.assertIsNone(dw_entrega._exigir_linea_al_dia(self.root, self.entry, self.entry["project"], MAIN))
        # Solo se consulta el SHA de la línea: la prelectura de MERGE_HEAD se retiró
        # porque el aborto vive en sync_line, bajo el launch_lock que inició el merge.
        git_mock.assert_called_once_with(self.entry["project"], "rev-parse", "refs/heads/pm/linea-x^{commit}")
        sync.assert_called_once_with(self.root, "linea-x", abort_on_conflict=True)

    def test_exigir_linea_al_dia_acepta_linea_que_contiene_main(self):
        with mock.patch.object(dw_entrega, "line", return_value={"branch": "pm/linea-x"}), \
             mock.patch.object(dw_entrega, "git", return_value=TIP_LINEA), \
             mock.patch.object(dw_entrega, "_ancestor", return_value=True):
            self.assertIsNone(dw_entrega._exigir_linea_al_dia(self.root, self.entry, self.entry["project"], MAIN))

    def test_exigir_linea_al_dia_sin_linea_no_mira_git(self):
        entry = dict(self.entry)
        del entry["linea"]
        with mock.patch.object(dw_entrega, "git") as git_mock:
            self.assertIsNone(dw_entrega._exigir_linea_al_dia(self.root, entry, entry["project"], MAIN))
        git_mock.assert_not_called()

    def test_linea_atrasada_no_bloquea_preparacion_por_estar_atrasada(self):
        ln = {"branch": "pm/linea-x", "directory": "/wt/linea-x",
              "project": self.entry["project"], "pm": self.entry["pm"]}
        gitdir = Path(self.tmp.name) / "gitdir"
        gitdir.mkdir()
        with mock.patch.object(dw_entrega, "_binding", return_value=self.entry["project"]), \
             mock.patch.object(installation, "instalar", return_value=[]), \
             mock.patch.object(installation, "modo_auto_hospedado", return_value=False), \
             mock.patch.object(dw_entrega, "_main_fresco", return_value=MAIN), \
             mock.patch.object(dw_entrega, "_validar_base_consumidor", return_value=None), \
             mock.patch.object(dw_entrega, "_exigir_lanzable", return_value=None), \
             mock.patch.object(dw_entrega, "_location", return_value=(self.entry["directory"], self.entry["branch"])), \
             mock.patch.object(dw_entrega, "line", return_value=ln), \
             mock.patch.object(dw_entrega, "git", return_value=TIP_LINEA), \
             mock.patch.object(dw_entrega, "_ancestor", return_value=False), \
             mock.patch.object(_lc_entrega, "sync_line") as sync, \
             mock.patch.object(dw_entrega, "_gitdir", return_value=gitdir):
            resultado = dw_entrega.prepare(self.root, dict(self.entry))
        self.assertEqual(resultado["base"], TIP_LINEA)
        sync.assert_called_once_with(self.root, "linea-x", abort_on_conflict=True)

    def test_linea_de_otro_pm_o_proyecto_se_rechaza_antes_de_sincronizar(self):
        for campo, valor in (("pm", "PM-otro"), ("project", "/otro/app")):
            with self.subTest(campo=campo):
                ln = {"branch": "pm/linea-x", "directory": "/wt/linea-x",
                      "project": self.entry["project"], "pm": self.entry["pm"]}
                ln[campo] = valor
                with mock.patch.object(dw_entrega, "_binding", return_value=self.entry["project"]), \
                     mock.patch.object(installation, "instalar", return_value=[]), \
                     mock.patch.object(installation, "modo_auto_hospedado", return_value=False), \
                     mock.patch.object(dw_entrega, "_main_fresco", return_value=MAIN), \
                     mock.patch.object(dw_entrega, "_validar_base_consumidor", return_value=None), \
             mock.patch.object(dw_entrega, "_exigir_lanzable", return_value=None), \
                     mock.patch.object(dw_entrega, "_location", return_value=(self.entry["directory"], self.entry["branch"])), \
                     mock.patch.object(dw_entrega, "line", return_value=ln), \
                     mock.patch.object(dw_entrega, "git") as git_mock, \
                     mock.patch.object(dw_entrega, "_ancestor", return_value=False), \
                     mock.patch.object(_lc_entrega, "sync_line") as sync, \
                     mock.patch.object(dw_entrega, "_gitdir", return_value=Path(self.tmp.name)):
                    with self.assertRaisesRegex(ValueError, "es de otro PM o proyecto"):
                        dw_entrega.prepare(self.root, dict(self.entry))
                sync.assert_not_called()
                git_mock.assert_not_called()  # ni se lee ni se muta la rama de la línea


class AbortarPreEntregaTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.root = os.path.join(self.tmp.name, "inbox")
        os.makedirs(os.path.join(self.root, ".lanzar"), exist_ok=True)
        # Unit test: the line lookups are the binary's; no registered line or PR here.
        for nombre, valor in (("_registro_activo", False), ("_pr_abierta_de_linea", None)):
            doble = mock.patch.object(_lc_cierre, nombre, return_value=valor)
            doble.start()
            self.addCleanup(doble.stop)
        self.workdir = os.path.join(self.tmp.name, "wt")
        os.makedirs(self.workdir, exist_ok=True)
        self.entry = {"id": "T-9--PM-test--001", "project": os.path.join(self.tmp.name, "app"),
                      "ticket": "T-9", "pm": "PM-test", "session": "ses_x", "linea": "linea-x",
                      "gestion": self.tmp.name, "directory": self.workdir,
                      "branch": "dev/T-9--PM-test--001", "base": "b" * 40}
        self.meta = {k: self.entry[k] for k in ("id", "project", "branch", "base", "gestion", "directory")}
        self.receipt_path = Path(self.root) / ".lanzar" / f"{self.entry['id']}.delivery"

    def tearDown(self):
        self.tmp.cleanup()

    def test_abortar_pre_entrega_retira_worktree_y_rama(self):
        retirados = []

        def git_falso(repo, *args):
            if args[:2] == ("rev-parse", f"refs/heads/{self.entry['branch']}^{{commit}}"):
                return TIP_LINEA
            return ""

        def retirar_falso(project, directory, forzado=False):
            retirados.append((project, directory, forzado))
            shutil.rmtree(directory, ignore_errors=True)

        with mock.patch.object(dw_entrega, "_entry", return_value=self.entry), \
             mock.patch.object(dw_entrega, "receipt", return_value=self.receipt_path), \
             mock.patch.object(dw_entrega, "_idle", return_value=None), \
             mock.patch.object(dw_entrega, "pedido_vivo", return_value=self.entry), \
             mock.patch.object(dw_entrega, "_retirar_worktree", side_effect=retirar_falso), \
             mock.patch.object(dw_entrega, "git", side_effect=git_falso), \
             mock.patch.object(dw_entrega.branch_guard, "delete_branch_if_free") as borrar:
            resultado = dw_entrega.abort(self.root, self.entry["id"], "base vieja, relanzar", "db")
        self.assertEqual(resultado["status"], "abortado")
        self.assertEqual(resultado["motivo"], "base vieja, relanzar")
        self.assertEqual(retirados, [(self.entry["project"], self.workdir, True)])
        borrar.assert_called_once_with(self.entry["project"], f"refs/heads/{self.entry['branch']}",
                                       TIP_LINEA, excluir=self.workdir, git=mock.ANY)
        self.assertFalse(os.path.exists(self.workdir))
        self.assertFalse(self.receipt_path.exists())

    def test_abortar_deja_la_linea_reutilizable(self):
        with mock.patch.object(dw_entrega, "_entry", return_value=self.entry), \
             mock.patch.object(dw_entrega, "receipt", return_value=self.receipt_path), \
             mock.patch.object(dw_entrega, "_idle", return_value=None), \
             mock.patch.object(dw_entrega, "pedido_vivo", return_value=self.entry), \
             mock.patch.object(dw_entrega, "_retirar_worktree",
                               side_effect=lambda p, d, forzado=False: shutil.rmtree(d, ignore_errors=True)), \
             mock.patch.object(dw_entrega, "git", return_value=TIP_LINEA), \
             mock.patch.object(dw_entrega.branch_guard, "delete_branch_if_free"):
            dw_entrega.abort(self.root, self.entry["id"], "base vieja, relanzar", "db")
        # Sin recibo, la línea no retiene nada pendiente del pedido.
        self.assertEqual(_lc_records.line_requests(self.root, "linea-x"), [])
        # Sin worktree ni metadata, un relanzamiento toma el camino de creación.
        self.assertIsNone(dw_nucleo.metadata(self.workdir))

    def test_abortar_con_entrega_rechaza_y_conserva(self):
        self.receipt_path.write_text(json.dumps(dict(self.meta, commit="c" * 40, status="delivered")))
        with mock.patch.object(dw_entrega, "_entry", return_value=self.entry), \
             mock.patch.object(dw_entrega, "receipt", return_value=self.receipt_path), \
             mock.patch.object(dw_entrega, "_retirar_worktree") as retirar_mock:
            with self.assertRaisesRegex(ValueError, "descartar o cerrar"):
                dw_entrega.abort(self.root, self.entry["id"], "tarde", "db")
        retirar_mock.assert_not_called()
        self.assertTrue(os.path.exists(self.workdir))

    def test_abortar_con_dev_activo_rechaza_sin_retirar(self):
        with mock.patch.object(dw_entrega, "_entry", return_value=self.entry), \
             mock.patch.object(dw_entrega, "receipt", return_value=self.receipt_path), \
             mock.patch.object(dw_entrega, "_idle", side_effect=ValueError("la sesión no está")), \
             mock.patch.object(dw_entrega, "_retirar_worktree") as retirar_mock:
            with self.assertRaisesRegex(ValueError, "la sesión no está"):
                dw_entrega.abort(self.root, self.entry["id"], "prisa", "db")
        retirar_mock.assert_not_called()
        self.assertTrue(os.path.exists(self.workdir))

    def test_abortar_sin_motivo_rechaza(self):
        with self.assertRaisesRegex(ValueError, "--motivo"):
            dw_entrega.abort(self.root, self.entry["id"], "  ", "db")

    def test_abortar_sin_worktree_rechaza(self):
        shutil.rmtree(self.workdir)
        with mock.patch.object(dw_entrega, "_entry", return_value=self.entry), \
             mock.patch.object(dw_entrega, "receipt", return_value=self.receipt_path), \
             mock.patch.object(dw_entrega, "_idle", return_value=None), \
             mock.patch.object(dw_entrega, "_retirar_worktree") as retirar_mock:
            with self.assertRaisesRegex(ValueError, "nada que abortar"):
                dw_entrega.abort(self.root, self.entry["id"], "base vieja", "db")
        retirar_mock.assert_not_called()


if __name__ == "__main__":
    unittest.main()
