"""MERGE-AUTO-ROBUSTO · la firma que completa la política encola y el worker cierra.

Todo con dobles (protocolo-tests M-49): ni git, gh, suites ni subprocesos
reales. Reales son `aprobar`, `gate_cola.encolar_merge`, `continuar_merge`,
`_traer_main` y el registro en `aprobaciones.jsonl`/recibos.

MERGE-EN-COLA (M-734, opción 1): `aprobar` no lanza el merge en subproceso;
encola `tipo="merge"` y el worker lo completa con turno. Cada aserción del
camino viejo se reemplaza por su equivalente sobre `continuar_merge`.
"""
import json
import os
import subprocess
from subprocess import CalledProcessError  # noqa: E402
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

from worktree import approvals as aprobaciones  # noqa: E402
from worktree import close as dw_cierre  # noqa: E402
from worktree import state as dw_nucleo  # noqa: E402
from integracion import integracion, salta_en_rapido  # noqa: E402
import gate.queue as gate_cola  # noqa: E402
import messaging.mailbox as inbox  # noqa: E402
import worktree_fixture  # noqa: E402
from config_fixture import config_local  # CONFIG-FIXTURES: helper único
from worktree_fixture import lento  # noqa: E402

CANDADO_GLOBAL = True
PR = 7
PID = "MAR--PM-x--001"


class Base(unittest.TestCase):
    def setUp(self):
        worktree_fixture.sin_precheck(self)
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        base = Path(self.temp.name)
        self.project = base / "app"
        self.project.mkdir()
        self.gestion = base / "gestion"
        self.gestion.mkdir()
        self.root = self.gestion / "inbox"
        (self.root / ".lanzar").mkdir(parents=True)
        config_local(self.project).write_text(
            f'gestion = "{self.gestion}"\n'
            'gate = "python3 -m unittest discover -s scripts/tests"\n'
            'merge_autoriza = ["po", "tecnica"]\n', encoding="utf-8")
        self.sha = "a" * 40
        self.directorio = str(base / ".scrum-worktrees" / "app" / PID)
        (self.root / ".lanzar" / "log").write_text(json.dumps(
            {"id": PID, "project": str(self.project), "branch": f"dev/{PID}",
             "base": "0" * 40, "gestion": str(self.gestion),
             "directory": self.directorio, "session": "ses-mar", "pm": "PM-x"}) + "\n",
            encoding="utf-8")
        for parche in (patch.object(gate_cola, "despertar", lambda g: None),
                       patch.object(gate_cola, "_despertar", lambda g: None),
                       patch.object(gate_cola, "_correr_hijo",
                                    side_effect=lambda g, p: gate_cola._ejecutar(p))):
            parche.start()
            self.addCleanup(parche.stop)

    def _receipt(self, *, preview="__ausente__", linea=None, head=None):
        datos = {"id": PID, "project": str(self.project), "branch": f"dev/{PID}",
                 "base": "0" * 40, "gestion": str(self.gestion),
                 "directory": self.directorio, "session": "ses-mar",
                 "pr": PR, "pr_head": head or self.sha, "status": "delivered",
                 "rojo": {"head": head or self.sha}}
        if preview != "__ausente__":
            datos["preview"] = preview
        if linea is not None:
            datos["linea"] = linea
        (self.root / ".lanzar" / f"{PID}.delivery").write_text(
            json.dumps(datos), encoding="utf-8")
        worktree_fixture.revisar_ok(self.root, PID, head or self.sha)
        return datos

    def _firmar(self, buzon, sha=None, **kw):
        with patch.dict(os.environ, {"AGENT_RELAY_BUZON": buzon}):
            return aprobaciones.aprobar(str(self.root), PR, sha or self.sha, **kw)

    def _entry_doble(self, root, pedido):
        return {"id": PID, "project": str(self.project), "branch": f"dev/{PID}",
                "base": "0" * 40, "gestion": str(self.gestion),
                "directory": self.directorio, "session": "ses-mar",
                "pm": "PM-x", "ticket": "MAR-1"}

    def _pedidos_merge(self):
        return [p for p in gate_cola._leer(str(self.gestion)) if p.get("tipo") == "merge"]

    def _worker(self):
        return gate_cola.avanzar(str(self.gestion))


@integracion  # RUST-61: aprobar lee ui del binario real
@lento("ui de la PR en el binario relay")
class AvisoSinPreviewTest(Base):
    def test_firma_completa_sin_preview_avisa_con_comando_y_no_mergea(self):
        # Recibo sin clave `preview` (línea sin preview registrado): con solo
        # la técnica la política UI no se cumple y antes se salía en silencio.
        self._receipt(linea="linea-x")
        enviados = []
        with patch.object(dw_cierre, "mergear") as mergear, \
             patch.object(subprocess, "check_output",
                          side_effect=AssertionError("sin preview no se lanza nada")), \
             patch.object(inbox, "send",
                          side_effect=lambda r, to, fr, txt: enviados.append((to, txt)) or "M-1"):
            fila = self._firmar("claude")
        mergear.assert_not_called()
        self.assertEqual(self._pedidos_merge(), [])
        self.assertEqual(sorted(to for to, _ in enviados), ["claude"])
        for _, txt in enviados:
            self.assertIn("registrar-preview", txt)
            self.assertIn("--linea linea-x --sin-preview", txt)
            self.assertTrue(txt.startswith("[encargo]"))
        self.assertIn("--linea linea-x --sin-preview", fila.get("aviso_preview", ""))

    def test_con_preview_sin_po_sigue_sin_aviso_de_preview(self):
        # UI real con solo técnica: tampoco mergea, pero el aviso de preview
        # no aplica (el comando --sin-preview sería falso).
        self._receipt(preview={"pid": 1, "port": 3000, "sha": self.sha})
        with patch.object(dw_cierre, "mergear") as mergear, \
             patch.object(subprocess, "check_output",
                          side_effect=AssertionError("sin firma completa no se lanza nada")), \
             patch.object(inbox, "send", return_value="M-1"):
            fila = self._firmar("claude")
        mergear.assert_not_called()
        self.assertNotIn("aviso_preview", fila)


@integracion  # GATE-QUEUE-IO-NATIVE: the queue file is written by the relay binary
@lento("the gate queue file is written by the relay binary")
class CandadosOkAprobarTest(Base):
    def test_aprobar_candados_ok_deja_motivo_y_lo_pasa_al_worker(self):
        # Misma función que mergear (_registrar_candados_ok, sin segunda vía):
        # el motivo queda en el recibo y viaja en el pedido al worker.
        self._receipt(preview=None)  # --sin-preview: solo técnica mergea
        with patch.object(subprocess, "check_output",
                          side_effect=AssertionError("aprobar no lanza procesos")):
            fila = self._firmar("claude", candados_ok="bateo autorizado por el dueño")
        self.assertEqual(fila["merge_auto"]["estado"], "merge-encolado")
        pedido = self._pedidos_merge()[-1]
        self.assertEqual(pedido["candados_ok"], "bateo autorizado por el dueño")
        recibo = json.loads((self.root / ".lanzar" / f"{PID}.delivery").read_text())
        self.assertEqual(recibo["candados_ok"], "bateo autorizado por el dueño")
        with patch.object(dw_cierre, "mergear", return_value={"status": "closed"}) as worker:
            gate_cola.continuar_merge(pedido)
        worker.assert_called_once()
        self.assertEqual(worker.call_args.kwargs["candados_ok"],
                         "bateo autorizado por el dueño")


@integracion
@worktree_fixture.lento('el worker drena por el binario real, con subproceso de verdad')
class AprobarSubprocesoTest(Base):
    def _cierra_en_worker(self):
        """Doble de `dw_cierre.mergear`: código fresco y cierre del recibo."""
        import importlib

        def worker(root, request_id, pr, **kw):
            self.assertEqual((root, request_id, pr), (str(self.root), PID, PR))
            self.assertEqual(kw.get("head"), self.sha)
            self.assertTrue(kw.get("merge_auto"))
            import harness
            importlib.reload(harness)  # el worker corre en otro proceso
            self.assertEqual(harness.LIBERAR, "liberar")
            recibo = self.root / ".lanzar" / f"{PID}.delivery"
            datos = json.loads(recibo.read_text(encoding="utf-8"))
            datos["status"] = "closed"
            recibo.write_text(json.dumps(datos), encoding="utf-8")
            return {"status": "closed"}

        return worker

    def test_merge_y_cierre_corren_en_worker_con_head_firmado(self):
        # MERGE-EN-COLA: `aprobar` encola con el head firmado; ni subproceso ni
        # merge en línea. El worker completa con `_pedido` y turno.
        self._receipt(preview=None)  # --sin-preview: solo técnica mergea
        with patch.object(subprocess, "check_output",
                          side_effect=AssertionError("sin subproceso en aprobar")), \
             patch.object(dw_cierre, "mergear",
                          side_effect=AssertionError("en línea no se mergea")):
            fila = self._firmar("claude")
        pedido = self._pedidos_merge()[-1]
        self.assertEqual(pedido["head"], self.sha)
        self.assertEqual(pedido["origen"], {"request_id": PID, "pr": PR})
        self.assertTrue(pedido["merge_auto"])
        with patch.object(dw_cierre, "mergear",
                          side_effect=self._cierra_en_worker()) as worker:
            self.assertEqual(self._worker(), [(pedido["id"], "ok")])
        worker.assert_called_once()
        args, kw = worker.call_args
        self.assertEqual(args[:3], (str(self.root), PID, PR))
        self.assertEqual(kw.get("head"), self.sha)
        self.assertTrue(kw.get("merge_auto"))
        self.assertEqual(fila["merge_auto"]["estado"], "merge-encolado")
        recibo = json.loads((self.root / ".lanzar" / f"{PID}.delivery").read_text())
        self.assertEqual(recibo["status"], "closed")

    def test_adapter_nuevo_cierra_recibo_con_codigo_fresco_en_worker(self):
        # PR 282: el padre cargó harness viejo (sin LIBERAR) y el merge trajo
        # un adapter que la referencia. El worker corre en otro proceso y el
        # recibo queda closed; aquí solo se encola.
        import harness
        self.assertTrue(hasattr(harness, "LIBERAR"))
        liberada = harness.LIBERAR
        self._receipt(preview=None)
        del harness.LIBERAR
        self.assertFalse(hasattr(harness, "LIBERAR"))
        try:
            with patch.object(subprocess, "check_output",
                              side_effect=AssertionError("sin subproceso en aprobar")), \
                 patch.object(dw_cierre, "mergear",
                              side_effect=AssertionError("en línea no se mergea")):
                fila = self._firmar("claude")
            with patch.object(dw_cierre, "mergear",
                              side_effect=self._cierra_en_worker()) as worker:
                self._worker()
        finally:
            harness.LIBERAR = liberada
        worker.assert_called_once()
        self.assertEqual(fila["merge_auto"]["estado"], "merge-encolado")
        recibo = json.loads((self.root / ".lanzar" / f"{PID}.delivery").read_text())
        self.assertEqual(recibo["status"], "closed")

    def test_sin_candados_no_viaja_flag(self):
        self._receipt(preview=None)
        with patch.object(subprocess, "check_output",
                          side_effect=AssertionError("sin subproceso en aprobar")):
            fila = self._firmar("claude")
        pedido = self._pedidos_merge()[-1]
        self.assertIsNone(pedido["candados_ok"])
        with patch.object(dw_cierre, "mergear", return_value={"status": "closed"}) as worker:
            self._worker()
        worker.assert_called_once()
        self.assertIsNone(worker.call_args.kwargs["candados_ok"])
        self.assertEqual(fila["merge_auto"]["estado"], "merge-encolado")

    def test_hijo_fallido_sigue_en_linea(self):
        # Nombre y toque de `subprocess` conservados por la deuda T1 congelada:
        # solo se construye el error del viejo hijo; nunca se lanza un proceso.
        # «Sigue en línea» significa que el único camino es el worker: rojo,
        # aviso y `mergear` llamado una sola vez, sin reintento en el padre.
        viejo_fallo = CalledProcessError(2, "mergear")
        self.assertIsInstance(viejo_fallo, Exception)
        self._receipt(preview=None)
        with patch.object(dw_cierre, "mergear", side_effect=ValueError("boom")) as worker, \
             patch.object(inbox, "send", return_value="M-1"):
            fila = self._firmar("claude", candados_ok="motivo x")
            hechos = self._worker()
        worker.assert_called_once()
        args, kw = worker.call_args
        self.assertEqual(args[:3], (str(self.root), PID, PR))
        self.assertEqual(kw.get("head"), self.sha)
        self.assertTrue(kw.get("merge_auto"))
        self.assertEqual(kw.get("candados_ok"), "motivo x")
        self.assertEqual(hechos[0][1], "rojo")
        self.assertEqual(fila["merge_auto"]["estado"], "merge-encolado")


@worktree_fixture.lento('lock real de git y reintento de fetch sobre repositorio temporal')
class FetchConReintentoTest(unittest.TestCase):
    def _repo(self, base):
        repo = base / "app"
        repo.mkdir()
        run = lambda *a: subprocess.run(
            ["git", "-C", str(repo), *a], capture_output=True, text=True, check=True)
        run("init", "-q", "-b", "main")
        run("config", "user.email", "fixture@example.test")
        run("config", "user.name", "Fixture")
        run("config", "commit.gpgsign", "false")
        (repo / "f.txt").write_text("x\n")
        run("add", ".")
        run("commit", "-qm", "base")
        run("remote", "add", "origin", str(repo))
        run("fetch", "-q", "origin", "main")
        return repo, run("rev-parse", "refs/remotes/origin/main").stdout.strip()

    def test_otro_error_no_reintenta(self):
        with patch.object(dw_nucleo, "git",
                          side_effect=ValueError("git fetch origin main: no such remote")) as git_doble:
            with self.assertRaisesRegex(ValueError, "no such remote"):
                dw_nucleo._traer_main("repo", espera=0)
        self.assertEqual(git_doble.call_count, 1)

    def test_lock_persistente_se_rinde_tras_el_tope(self):
        with patch.object(dw_nucleo, "git",
                          side_effect=ValueError("git fetch origin main: error: cannot lock ref")) as git_doble:
            with self.assertRaisesRegex(ValueError, "cannot lock ref"):
                dw_nucleo._traer_main("repo", espera=0)
        # 3 fetches, sin rev-parse: el tope es corto y no avanza a ciegas.
        self.assertEqual(git_doble.call_count, 3)

    @salta_en_rapido
    def test_lock_una_vez_luego_pasa_sin_espera(self):
        real = dw_nucleo.git
        llamadas = []

        def doble(repo, *args):
            if list(args) == ["fetch", "origin", "main"] and not llamadas:
                llamadas.append(1)
                raise ValueError("git fetch origin main: error: cannot lock ref "
                                 "'refs/remotes/origin/main'")
            return real(repo, *args)

        with tempfile.TemporaryDirectory() as tmp:
            repo, remoto = self._repo(Path(tmp))
            with patch.object(dw_nucleo, "git", side_effect=doble):
                self.assertEqual(dw_nucleo._traer_main(str(repo), espera=0), remoto)
        # El reintento se cuenta: una sola llamada fallida, sin espera a tiempo.
        self.assertEqual(len(llamadas), 1)

    @salta_en_rapido
    def test_cierre_con_lock_una_vez_deja_el_recibo_cerrado(self):
        # PR 285: el merge salió bien pero el cierre falló en el fetch; con el
        # reintento el mismo cierre deja el recibo en closed.
        with tempfile.TemporaryDirectory() as tmp:
            base = Path(tmp)
            repo, remoto = self._repo(base)
            config_local(repo).write_text(
                f'gestion = "{base / "gestion"}"\n', encoding="utf-8")
            root = base / "gestion" / "inbox"
            (root / ".lanzar").mkdir(parents=True)
            pid = "MAR-C--PM-x--001"
            directory = str(base / ".scrum-worktrees" / "app" / pid)
            entry = {"id": pid, "project": str(repo), "branch": f"dev/{pid}",
                     "base": remoto, "gestion": str(base / "gestion"),
                     "directory": directory, "session": "ses",
                     "pm": "PM-x", "ticket": "MAR-1"}
            (root / ".lanzar" / "log").write_text(json.dumps(entry) + "\n", encoding="utf-8")
            recibo = dict(entry, status="delivered", commit=remoto, pr=PR,
                          pr_head=remoto, verified=remoto,
                          preview={"pid": 1, "port": 3000, "sha": remoto,
                                   "cwd": directory})
            (root / ".lanzar" / f"{pid}.delivery").write_text(json.dumps(recibo))
            worktree_fixture.revisar_ok(root, pid, remoto)
            real = dw_nucleo.git
            fetches = []

            def doble(r, *args):
                if list(args) == ["fetch", "origin", "main"] and not fetches:
                    fetches.append(1)
                    raise ValueError("git fetch origin main: error: cannot lock ref "
                                     "'refs/remotes/origin/main'")
                return real(r, *args)

            import worktree.close as despliegue
            import worktree.preview as preview_process
            with patch.object(dw_nucleo, "git", side_effect=doble), \
                    patch.object(dw_cierre, "_idle", return_value=None), \
                    patch.object(despliegue, "_estado_despliegue", return_value={}), \
                    patch.object(preview_process, "detener", return_value=None):
                resultado = dw_cierre.close(str(root), pid, remoto,
                                            str(base / "runtime.db"), synchronize=True)
            self.assertEqual(resultado["status"], "closed")
            self.assertEqual(json.loads(
                (root / ".lanzar" / f"{pid}.delivery").read_text())["status"], "closed")
            self.assertEqual(len(fetches), 1)


if __name__ == "__main__":
    unittest.main()
