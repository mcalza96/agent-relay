"""Candados RETIRAR-SIN-ENTREGA (R1): `descartar` sin recibo delega en `entrega.abort`.

1. Pedido lanzado, sesión idle y sin `.delivery`: `descartar` lo retira
   (worktree y rama fuera) y deja el recibo descartado.
2. Con la sesión ocupada, se rechaza sin tocar nada.
3. DESCARTAR-PENDIENTE: pedido nunca lanzado (pending/blocked en `.lanzar`,
   sin registro de lanzamiento) pasa a `.discarded` con su motivo, y la cola
   ya no lo lanza.
4. Con commits integrados en una línea, se revierte (o se rechaza) como hoy:
   `abort` no corre sin el revert previo.
5. Idempotente en los tres caminos.

Unitarios con dobles mínimos + un camino real con git local (protocolo
M-231/M-233): ningún gate, red ni origen remoto; solo `git worktree`. La clase
que toca git real lleva `@integracion` (protocolo-tests, dueño 2026-11-20).
"""
import json
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

AQUI = Path(__file__).resolve().parent

from worktree import close as dw_cierre  # noqa: E402
from worktree import delivery as dw_entrega  # noqa: E402
from worktree import state as dw_nucleo  # noqa: E402
import repo_base  # noqa: E402
import harness  # noqa: E402
import launcher.launch as lanzar  # noqa: E402
from integracion import integracion  # noqa: E402
from worktree_fixture import lento  # noqa: E402


def _ejecutar(repo, *args):
    return repo_base.ejecutar(repo, *args)


class _BaseTemporal(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.base = Path(self.tmp.name).resolve()
        self.root = str(self.base / "inbox")
        os.makedirs(os.path.join(self.root, ".lanzar"))

    def tearDown(self):
        self.tmp.cleanup()


@integracion  # GATE-QUEUE-IO-NATIVE: the queue file is written by the relay binary
@lento("the gate queue file is written by the relay binary")
class DescartarPendienteTest(_BaseTemporal):
    """DESCARTAR-PENDIENTE: sin registro de lanzamiento, la cola se descarta."""

    ID = "T-9--PM-test--001"

    def _encolar(self, estado="pending", nombre=None):
        datos = {"id": self.ID, "pm": "PM-test", "ticket": "T-9",
                 "prompt": "/tmp/prompt.md", "from": "PM-test",
                 "created": "x", "status": estado, "retry": False,
                 "project": "/tmp/app"}
        path = os.path.join(self.root, ".lanzar", nombre or f"{self.ID}.json")
        with open(path, "w", encoding="utf-8") as f:
            json.dump(datos, f)
        return path

    def test_pedido_pending_pasa_a_discarded_y_la_cola_ya_no_lo_lanza(self):
        self._encolar("pending")
        resultado = dw_cierre.descartar(self.root, self.ID, "ya no va", "db")
        self.assertEqual(resultado["status"], "discarded")
        self.assertEqual(resultado["motivo"], "ya no va")
        self.assertTrue(resultado["fecha"])
        self.assertFalse(os.path.exists(os.path.join(self.root, ".lanzar", f"{self.ID}.json")))
        hecho = os.path.join(self.root, ".lanzar", f"{self.ID}.json.discarded")
        self.assertTrue(os.path.isfile(hecho))
        self.assertEqual(json.loads(Path(hecho).read_text())["status"], "discarded")
        self.assertEqual([d["_path"] for d in lanzar._load_queue(self.root)], [])

    def test_pedido_blocked_pasa_a_discarded(self):
        self._encolar("blocked", f"{self.ID}.json.blocked")
        resultado = dw_cierre.descartar(self.root, self.ID, "sin puerto", "db")
        self.assertEqual((resultado["status"], resultado["motivo"]), ("discarded", "sin puerto"))
        self.assertFalse(os.path.exists(os.path.join(self.root, ".lanzar", f"{self.ID}.json.blocked")))
        self.assertTrue(os.path.isfile(os.path.join(self.root, ".lanzar", f"{self.ID}.json.discarded")))
        self.assertEqual([d["_path"] for d in lanzar._load_queue(self.root)], [])

    def test_descartar_pendiente_es_idempotente(self):
        self._encolar("pending")
        primero = dw_cierre.descartar(self.root, self.ID, "motivo uno", "db")
        segundo = dw_cierre.descartar(self.root, self.ID, "motivo dos", "db")
        self.assertEqual(segundo, primero)
        self.assertEqual(segundo["motivo"], "motivo uno")

    def test_sin_cola_ni_registro_falla_como_hoy(self):
        with self.assertRaisesRegex(ValueError, "pedido sin lanzamiento único registrado"):
            dw_cierre.descartar(self.root, self.ID, "nada", "db")

    def test_descartar_pendiente_exige_motivo(self):
        self._encolar("pending")
        with self.assertRaisesRegex(ValueError, "motivo"):
            dw_cierre.descartar(self.root, self.ID, "   ", "db")
        self.assertTrue(os.path.isfile(os.path.join(self.root, ".lanzar", f"{self.ID}.json")))


@integracion
@lento('git real con worktrees y ramas del fixture al descartar')
class DescartarSinReciboTest(_BaseTemporal):
    """Sin `.delivery`, `descartar` delega en `entrega.abort` y deja recibo descartado."""

    ID = "T-9--PM-test--001"

    @classmethod
    def setUpClass(cls):
        cls.tmp_plantilla = tempfile.TemporaryDirectory(prefix="retirar-sin-entrega-plantilla-")
        project = Path(cls.tmp_plantilla.name) / "app"
        project.mkdir()
        _ejecutar(project, "init", "-q", "-b", "main")
        _ejecutar(project, "config", "user.email", "t@example.test")
        _ejecutar(project, "config", "user.name", "T")
        (project / "base.txt").write_text("base\n")
        _ejecutar(project, "add", ".")
        _ejecutar(project, "commit", "-qm", "base")
        cls.tpl_project = project
        cls.tpl_main = _ejecutar(project, "rev-parse", "HEAD")

    @classmethod
    def tearDownClass(cls):
        cls.tmp_plantilla.cleanup()

    def setUp(self):
        super().setUp()
        self.project = self.base / "app"
        repo_base.clonar(self.project, origen=self.tpl_project)
        self.main = self.tpl_main
        self.workdir = str(self.base / "wt")
        _ejecutar(self.project, "worktree", "add", "-b", f"dev/{self.ID}", self.workdir, self.main)
        self.entry = {"id": self.ID, "project": str(self.project), "ticket": "T-9",
                      "pm": "PM-test", "session": "ses_x", "gestion": str(self.base),
                      "directory": self.workdir, "branch": f"dev/{self.ID}", "base": self.main}
        meta = {k: self.entry[k] for k in ("id", "project", "branch", "base", "gestion", "directory")}
        gitdir = _ejecutar(self.workdir, "rev-parse", "--absolute-git-dir")
        Path(gitdir, "scrum-dev.json").write_text(json.dumps(meta) + "\n")
        self.estados = {"ses_x": "inactiva"}
        self._harness = mock.patch.object(harness, "cargar", return_value=type(
            "Cargador", (), {"crear": lambda _s, _r: type(
                "Puerto", (), {"estado": lambda _s, sid: {"estado": self.estados[sid]}})()})())
        self._harness.start()
        self._entry = mock.patch.object(dw_cierre, "_entry", return_value=self.entry)
        self._entry.start()
        # abort resuelve `_entry` en su propio módulo (CORTE-DW): se parcha ahí también.
        self._entry_abort = mock.patch.object(dw_entrega, "_entry", return_value=self.entry)
        self._entry_abort.start()

    def tearDown(self):
        self._entry_abort.stop()
        self._entry.stop()
        self._harness.stop()
        super().tearDown()

    def _fijar_entry(self, entry):
        """Reapunta ambos bindings de `_entry` (cierre y entrega) a `entry`."""
        self._entry.stop()
        self._entry_abort.stop()
        self._entry = mock.patch.object(dw_cierre, "_entry", return_value=entry)
        self._entry.start()
        self._entry_abort = mock.patch.object(dw_entrega, "_entry", return_value=entry)
        self._entry_abort.start()

    def _recibo(self):
        return dw_nucleo.receipt(self.root, self.ID)

    def test_sin_recibo_retira_worktree_y_rama_y_deja_recibo_descartado(self):
        resultado = dw_cierre.descartar(self.root, self.ID, "dev muerto sin entregar", "db")
        self.assertEqual(resultado["status"], "descartado")
        self.assertEqual(resultado["motivo"], "dev muerto sin entregar")
        self.assertTrue(resultado["fecha"])
        self.assertFalse(os.path.exists(self.workdir))
        with self.assertRaises(subprocess.CalledProcessError):
            _ejecutar(self.project, "rev-parse", "--verify", f"refs/heads/dev/{self.ID}")
        guardado = json.loads(self._recibo().read_text())
        self.assertEqual((guardado["status"], guardado["motivo"]),
                         ("descartado", "dev muerto sin entregar"))

    @lento('git real: stub lanzado sin commit con worktree vivo y sesión muerta')
    def test_stub_lanzado_sin_commit_retira_como_sin_recibo(self):
        # Stub huérfano de lanzamiento: sin commit, sin campos de entrega; sesión muerta.
        self._recibo().write_text(json.dumps({"id": self.ID, "status": "lanzado",
                                              "session": "ses_x"}))
        with mock.patch.object(dw_entrega, "abort", wraps=dw_entrega.abort) as abort:
            try:
                resultado = dw_cierre.descartar(
                    self.root, self.ID, "detenido antes de entregar", "db")
            except ValueError as e:
                self.fail(f"sin fix: {e}")
        abort.assert_called_once_with(self.root, self.ID, "detenido antes de entregar", "db")
        self.assertEqual((resultado["status"], resultado["motivo"]),
                         ("descartado", "detenido antes de entregar"))
        self.assertTrue(resultado["fecha"])
        self.assertFalse(os.path.exists(self.workdir))
        ref = Path(self.project, ".git", "refs", "heads", "dev", self.ID)
        self.assertFalse(ref.exists())
        guardado = json.loads(self._recibo().read_text())
        self.assertEqual((guardado["status"], guardado["motivo"]),
                         ("descartado", "detenido antes de entregar"))

    def test_sin_recibo_es_idempotente(self):
        primero = dw_cierre.descartar(self.root, self.ID, "dev muerto", "db")
        with mock.patch.object(dw_entrega, "abort",
                               side_effect=AssertionError("abort no corre dos veces")):
            segundo = dw_cierre.descartar(self.root, self.ID, "otro motivo", "db")
        self.assertEqual(segundo, primero)
        self.assertEqual(segundo["motivo"], "dev muerto")

    def test_con_sesion_ocupada_se_rechaza_sin_tocar_nada(self):
        self.estados["ses_x"] = "ocupada"
        with self.assertRaisesRegex(ValueError, "terminada/idle"):
            dw_cierre.descartar(self.root, self.ID, "prisa", "db")
        self.assertFalse(self._recibo().exists())
        self.assertTrue(os.path.exists(self.workdir))

    def test_con_recibo_no_delega_en_abort(self):
        (self.base / "wt" / "entrega.txt").write_text("entrega\n")
        _ejecutar(self.workdir, "add", "entrega.txt")
        _ejecutar(self.workdir, "commit", "-qm", "entrega")
        sha = _ejecutar(self.workdir, "rev-parse", "HEAD")
        self._recibo().write_text(json.dumps(dict(
            {k: self.entry[k] for k in ("id", "project", "branch", "base", "gestion", "directory", "session")},
            commit=sha, status="delivered")))
        with mock.patch.object(dw_entrega, "abort",
                               side_effect=AssertionError("con recibo no se aborta")):
            resultado = dw_cierre.descartar(self.root, self.ID, "ya no va", "db")
        self.assertEqual((resultado["status"], resultado["motivo"]), ("descartado", "ya no va"))
        self.assertFalse(os.path.exists(self.workdir))

    def test_revert_de_linea_en_conflicto_no_llega_a_abort(self):
        entry = dict(self.entry, linea="repost")
        self._fijar_entry(entry)
        with mock.patch.object(dw_cierre, "revertir_integra",
                               side_effect=ValueError("conflicto al revertir Integra X")) as revertir, \
             mock.patch.object(dw_entrega, "abort",
                               side_effect=AssertionError("sin revert no hay abort")):
            with self.assertRaisesRegex(ValueError, "conflicto al revertir"):
                dw_cierre.descartar(self.root, self.ID, "no va", "db")
        revertir.assert_called_once_with(self.root, entry, "cerrado sin merge")
        self.assertFalse(self._recibo().exists())
        self.assertTrue(os.path.exists(self.workdir))

    def test_revert_de_linea_ok_delega_en_abort(self):
        entry = dict(self.entry, linea="repost")
        self._fijar_entry(entry)
        with mock.patch.object(dw_cierre, "revertir_integra", return_value="r" * 40) as revertir, \
             mock.patch.object(dw_entrega, "abort", wraps=dw_entrega.abort) as abort:
            resultado = dw_cierre.descartar(self.root, self.ID, "no va", "db")
        revertir.assert_called_once_with(self.root, entry, "cerrado sin merge")
        abort.assert_called_once_with(self.root, self.ID, "no va", "db")
        self.assertEqual(resultado["status"], "descartado")


@integracion  # GATE-QUEUE-IO-NATIVE: the queue file is written by the relay binary
@lento("the gate queue file is written by the relay binary")
class DescartarReciboConCommitTest(_BaseTemporal):
    """Con commit la comparación de campos sigue intacta: delivered y superseded."""

    ID = "T-9--PM-test--001"

    def test_recibo_con_commit_no_se_confunde_con_stub(self):
        entry = {"id": self.ID, "project": "/app", "ticket": "T-9", "pm": "PM-test",
                 "session": "ses_x", "gestion": self.root, "directory": "/wt",
                 "branch": f"dev/{self.ID}", "base": "0" * 40}
        path = Path(self.root, ".lanzar", f"{self.ID}.delivery")
        for status in ("delivered", "superseded"):
            with self.subTest(status=status):
                # commit presente + campo distinto: debe seguir rechazando por comparación.
                recibo = dict(entry, status=status, commit="c" * 40,
                              branch="dev/otra")
                path.write_text(json.dumps(recibo))
                with mock.patch.object(dw_cierre, "_entry", return_value=entry), \
                     mock.patch.object(dw_cierre, "receipt", return_value=path), \
                     mock.patch.object(dw_entrega, "abort") as abort:
                    with self.assertRaisesRegex(ValueError, "la entrega no corresponde al lanzamiento"):
                        dw_cierre.descartar(self.root, self.ID, "no va", "db")
                abort.assert_not_called()
                self.assertEqual(json.loads(path.read_text()), recibo)


if __name__ == "__main__":
    unittest.main()
