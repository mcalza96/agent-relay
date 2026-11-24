"""MERGE-AUTO-ROBUSTO · la firma que completa la política mergea y cierra.

Cuatro candados (uno por punto del alcance), todo con dobles salvo git real
en el cierre (protocolo-tests M-49): ni gh ni suites reales. Reales son
`aprobar`, `_mergear_en_proceso_nuevo`, `_traer_main`, `close` y el registro en
`gates.jsonl`/`aprobaciones.jsonl`/recibos.

Punto 3 (M-3973, opción b): quien llama (`aprobar`) lanza
`dev_worktree.py mergear --pr N --head SHA --merge-auto` en subproceso; merge
y cierre corren completos con código fresco. `cierre.py` no se toca.
"""
import json
import os
import subprocess
import sys
import tempfile
import time
import unittest
from pathlib import Path
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from dw import aprobaciones  # noqa: E402
from dw import cierre as dw_cierre  # noqa: E402
from dw import nucleo as dw_nucleo  # noqa: E402
from integracion import salta_en_rapido  # noqa: E402
import inbox  # noqa: E402

CANDADO_GLOBAL = True
PR = 7
PID = "MAR--PM-x--001"
DEV_WORKTREE = str(Path(aprobaciones.__file__).resolve().parents[1] / "dev_worktree.py")


class Base(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        base = Path(self.temp.name)
        self.project = base / "app"
        self.project.mkdir()
        self.gestion = base / "gestion"
        self.gestion.mkdir()
        self.root = self.gestion / "inbox"
        (self.root / ".lanzar").mkdir(parents=True)
        (self.project / ".scrum.toml").write_text(
            f'gestion = "{self.gestion}"\n'
            'gate = "python3 -m unittest discover -s scripts/tests"\n'
            'merge_autoriza = ["po", "tecnica"]\n', encoding="utf-8")
        self.sha = "a" * 40
        self.directorio = str(base / ".scrum-worktrees" / "app" / PID)
        (self.root / ".lanzar" / "log").write_text(json.dumps(
            {"id": PID, "project": str(self.project), "branch": f"dev/{PID}",
             "base": "0" * 40, "gestion": str(self.gestion),
             "directory": self.directorio, "session": "ses-mar"}) + "\n",
            encoding="utf-8")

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
        return datos

    def _firmar(self, buzon, sha=None, **kw):
        with patch.dict(os.environ, {"AGENT_RELAY_BUZON": buzon}):
            return aprobaciones.aprobar(str(self.root), PR, sha or self.sha, **kw)

    def _entry_doble(self, root, pedido):
        return {"id": PID, "project": str(self.project), "branch": f"dev/{PID}",
                "base": "0" * 40, "gestion": str(self.gestion),
                "directory": self.directorio, "session": "ses-mar",
                "pm": "PM-x", "ticket": "MAR-1"}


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
        self.assertEqual(sorted(to for to, _ in enviados), ["PO", "claude"])
        for _, txt in enviados:
            self.assertIn("registrar-preview", txt)
            self.assertIn("--linea linea-x --sin-preview", txt)
            self.assertTrue(txt.startswith("[aviso]"))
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


class CandadosOkAprobarTest(Base):
    def test_aprobar_candados_ok_deja_motivo_y_lo_pasa_al_merge(self):
        # Misma función que mergear (_registrar_candados_ok, sin segunda vía):
        # el motivo queda en el recibo y viaja al hijo en --candados-ok.
        self._receipt(preview=None)  # --sin-preview: solo técnica mergea
        with patch.object(subprocess, "check_output",
                          return_value=json.dumps({"status": "closed"})) as hijo, \
                patch.object(dw_cierre, "mergear",
                             side_effect=AssertionError("el merge va en el hijo")):
            fila = self._firmar("claude", candados_ok="bateo autorizado por el dueño")
        hijo.assert_called_once()
        cmd = hijo.call_args[0][0]
        self.assertIn("--candados-ok", cmd)
        self.assertEqual(cmd[cmd.index("--candados-ok") + 1], "bateo autorizado por el dueño")
        recibo = json.loads((self.root / ".lanzar" / f"{PID}.delivery").read_text())
        self.assertEqual(recibo["candados_ok"], "bateo autorizado por el dueño")
        self.assertEqual(fila["merge_auto"]["estado"], "mergeado")


class AprobarSubprocesoTest(Base):
    def _hijo_que_cierra_en_fresco(self):
        # Doble de `subprocess.check_output`: simula el proceso nuevo. El hijo
        # importa todo fresco (recarga `harness`, rancio en el padre) y cierra
        # el recibo como lo haría el `mergear --pr` real.
        import importlib

        def hijo(cmd, **kw):
            self.assertEqual(cmd[:3], [sys.executable, DEV_WORKTREE, "mergear"])
            self.assertEqual(cmd[3:6], [str(self.root), "--pr", str(PR)])
            self.assertIn("--head", cmd)
            self.assertEqual(cmd[cmd.index("--head") + 1], self.sha)
            self.assertIn("--merge-auto", cmd)
            import harness
            importlib.reload(harness)  # proceso nuevo: código fresco del disco
            self.assertEqual(harness.LIBERAR, "liberar")  # el adapter nuevo la usa
            recibo = self.root / ".lanzar" / f"{PID}.delivery"
            datos = json.loads(recibo.read_text(encoding="utf-8"))
            datos["status"] = "closed"
            recibo.write_text(json.dumps(datos), encoding="utf-8")
            return json.dumps({"status": "closed"})

        return hijo

    def test_merge_y_cierre_corren_en_subproceso_con_head_firmado(self):
        # M-3973 (b): quien llama lanza `dev_worktree.py mergear --pr` con el
        # head firmado; el merge en línea de este proceso ni se intenta.
        self._receipt(preview=None)  # --sin-preview: solo técnica mergea
        with patch.object(subprocess, "check_output",
                          side_effect=self._hijo_que_cierra_en_fresco()) as hijo, \
                patch.object(dw_cierre, "mergear",
                             side_effect=AssertionError("en línea no se mergea")):
            fila = self._firmar("claude")
        hijo.assert_called_once()
        self.assertEqual(fila["merge_auto"]["estado"], "mergeado")
        recibo = json.loads((self.root / ".lanzar" / f"{PID}.delivery").read_text())
        self.assertEqual(recibo["status"], "closed")

    def test_adapter_nuevo_cierra_recibo_con_codigo_fresco(self):
        # PR 282: el padre cargó harness viejo (sin LIBERAR) y el merge trajo
        # un adapter que la referencia. El merge + cierre van en proceso nuevo
        # y el recibo queda closed en el mismo `aprobar`.
        import harness
        self.assertTrue(hasattr(harness, "LIBERAR"))
        liberada = harness.LIBERAR
        self._receipt(preview=None)  # --sin-preview: solo técnica mergea
        del harness.LIBERAR
        self.assertFalse(hasattr(harness, "LIBERAR"))
        try:
            with patch.object(subprocess, "check_output",
                              side_effect=self._hijo_que_cierra_en_fresco()) as hijo, \
                    patch.object(dw_cierre, "mergear",
                                 side_effect=AssertionError("en línea no se mergea")):
                fila = self._firmar("claude")
        finally:
            harness.LIBERAR = liberada
        hijo.assert_called_once()
        self.assertEqual(fila["merge_auto"]["estado"], "mergeado")
        recibo = json.loads((self.root / ".lanzar" / f"{PID}.delivery").read_text())
        self.assertEqual(recibo["status"], "closed")

    def test_sin_candados_no_viaja_flag(self):
        self._receipt(preview=None)
        with patch.object(subprocess, "check_output",
                          return_value=json.dumps({"status": "closed"})) as hijo, \
                patch.object(dw_cierre, "mergear",
                             side_effect=AssertionError("el merge va en el hijo")):
            fila = self._firmar("claude")
        hijo.assert_called_once()
        self.assertNotIn("--candados-ok", hijo.call_args[0][0])
        self.assertEqual(fila["merge_auto"]["estado"], "mergeado")

    def test_hijo_fallido_sigue_en_linea(self):
        # Best-effort: si el hijo falla, se sigue en línea con lo cargado
        # (mismo merge en proceso que antes; preserva los dobles de la suite).
        self._receipt(preview=None)
        with patch.object(subprocess, "check_output",
                          side_effect=subprocess.CalledProcessError(2, "mergear")) as hijo, \
                patch.object(dw_cierre, "mergear",
                             return_value={"status": "closed"}) as mergear:
            fila = self._firmar("claude", candados_ok="motivo x")
        hijo.assert_called_once()
        mergear.assert_called_once()
        args, kw = mergear.call_args
        self.assertEqual(args[:3], (str(self.root), None, PR))
        self.assertEqual(kw.get("head"), self.sha)
        self.assertTrue(kw.get("merge_auto"))
        self.assertEqual(kw.get("candados_ok"), "motivo x")
        self.assertEqual(fila["merge_auto"]["estado"], "mergeado")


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
            t0 = time.monotonic()
            with patch.object(dw_nucleo, "git", side_effect=doble):
                self.assertEqual(dw_nucleo._traer_main(str(repo), espera=0), remoto)
        self.assertEqual(len(llamadas), 1)
        self.assertLess(time.monotonic() - t0, 5)

    @salta_en_rapido
    def test_cierre_con_lock_una_vez_deja_el_recibo_cerrado(self):
        # PR 285: el merge salió bien pero el cierre falló en el fetch; con el
        # reintento el mismo cierre deja el recibo en closed.
        with tempfile.TemporaryDirectory() as tmp:
            base = Path(tmp)
            repo, remoto = self._repo(base)
            (repo / ".scrum.toml").write_text(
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
            real = dw_nucleo.git
            fetches = []

            def doble(r, *args):
                if list(args) == ["fetch", "origin", "main"] and not fetches:
                    fetches.append(1)
                    raise ValueError("git fetch origin main: error: cannot lock ref "
                                     "'refs/remotes/origin/main'")
                return real(r, *args)

            import despliegue
            import preview_process
            with patch.object(dw_nucleo, "git", side_effect=doble), \
                    patch.object(dw_cierre, "_idle", return_value=None), \
                    patch.object(despliegue, "estado", return_value={}), \
                    patch.object(preview_process, "stop", return_value=None):
                resultado = dw_cierre.close(str(root), pid, remoto,
                                            str(base / "runtime.db"), synchronize=True)
            self.assertEqual(resultado["status"], "closed")
            self.assertEqual(json.loads(
                (root / ".lanzar" / f"{pid}.delivery").read_text())["status"], "closed")
            self.assertEqual(len(fetches), 1)


if __name__ == "__main__":
    unittest.main()
