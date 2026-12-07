"""Candados CERRAR-SIN-WORKTREE (protocolo del dueño: git y procesos doblados,
salvo el binario `relay`, que decide el veredicto y el sello).

`@integracion` (RUST-64): el `cerrado-por` sale de `relay request close`; la
cobertura pura de la decisión vive en `crates/relay-request/src/` (`close`,
`retiro`, `mod pruebas`).

Cubre `dw.cierre.close`: retira la entrega cuando el commit entregado es
ancestro de origin/main aunque falte el worktree, la rama local, los sellos
de pr/preview o el HEAD haya avanzado (F2b limpio); registra
`cerrado-por: integracion-en-main <sha>`. Con cambios sin commitear o con
el commit fuera de main sigue rechazando igual que hoy.
"""
import json
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

from worktree import close as dw_cierre; from worktree import lines as dw_lineas; from worktree import state as dw_nucleo
import messaging.mailbox as inbox
from integracion import integracion  # noqa: E402 -- RUST-64: el sello sale del binario
from worktree_fixture import lento  # noqa: E402 -- RUST-64: el sello sale del binario


@lento('el sello cerrado-por sale del binario relay de verdad sobre git real')
@integracion
class CerrarSinWorktreeUnitTest(unittest.TestCase):
    TIP = "a" * 40
    MAIN = "b" * 40
    CABEZA = "c" * 40
    BASE = "d" * 40
    REMOTA = "e" * 40
    ORIGEN = "f" * 40  # origin/main cuando la entrega solo está en el main local

    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.base = Path(self.temp.name).resolve()
        self.proyecto = str(self.base / "proj")
        self.branch = "dev/T-1--PM-x--001"
        self.directory = str(self.base / "wt-T-1")
        self.recibo = self.base / "T-1.delivery"
        self.entry = {"id": "T-1--PM-x--001", "project": self.proyecto, "ticket": "T-1",
                      "pm": "PM-x", "session": "ses-1", "branch": self.branch,
                      "base": self.BASE, "gestion": str(self.base / "gestion"),
                      "directory": self.directory}
        self.git_llamados = []
        self.retirar_llamados = []

    def tearDown(self):
        self.temp.cleanup()

    def _recibo_inicial(self, preview=True, pr=True):
        data = {k: self.entry[k] for k in ("id", "project", "branch", "base", "gestion", "directory", "session")}
        data.update(commit=self.TIP, status="delivered")
        if pr:
            data.update(pr=7, pr_repo="owner/app", pr_head=self.TIP, pr_branch=self.branch)
        if preview:
            data["preview"] = {"pid": 999999, "port": 3101, "cwd": self.directory,
                               "started": "x", "sha": self.TIP}
        self.recibo.write_text(json.dumps(data))

    def _cerrar_con_dobles(self, existe_dir, cabeza, en_main, rama_local, remota,
                           limpio, integrado_ok=True, preview=True, pr=True,
                           remota_en_main=True, en_main_origen=None):
        """Corre dw_cierre.close con todos los procesos doblados; devuelve el resultado.

        `en_main` es refs/heads/main (local); `en_main_origen` es origin/main y
        por defecto igual. M-277: solo el segundo autoriza relajar o borrar la
        remota, así que separarlos simula el bug de seguridad devuelto.
        """
        from contextlib import ExitStack
        import worktree.close as despliegue
        if existe_dir:
            os.makedirs(self.directory, exist_ok=True)
        self._recibo_inicial(preview=preview, pr=pr)
        if en_main_origen is None:
            en_main_origen = en_main
        origen = self.MAIN if en_main_origen else self.ORIGEN
        # El SHA entregado como --integrado es un commit de origin/main: la ref
        # remota siempre lo contiene, aunque la entrega (TIP) esté solo en el
        # main local. Sin esto el doble es imposible (main remoto sin su propio tip).
        en_main_set = {(self.MAIN, self.MAIN), (origen, origen), (self.MAIN, origen)}
        if en_main:
            en_main_set.update({(self.TIP, self.MAIN), (cabeza, self.MAIN)})
        if en_main_origen:
            en_main_set.update({(self.TIP, origen), (cabeza, origen)})
        sha_remota = self.TIP if remota_en_main else self.REMOTA
        if remota and remota_en_main and en_main_origen:
            en_main_set.add((sha_remota, origen))

        def git_falso(repo, *args):
            self.git_llamados.append(args)
            if args == ("fetch", "origin", "main"):
                return ""
            if args == ("rev-parse", "refs/heads/main"):
                return self.MAIN
            if args == ("rev-parse", "refs/remotes/origin/main"):
                return origen
            if args == ("rev-parse", "HEAD"):
                return cabeza
            if args == ("worktree", "list", "--porcelain"):
                return ""
            if args == ("rev-parse", f"refs/remotes/origin/{self.branch}"):
                return sha_remota
            if args[:2] == ("update-ref", "-d"):
                return ""
            if args[:3] == ("push", "origin", "--delete"):
                return ""
            if args[:2] == ("fetch", "origin"):
                return ""
            raise AssertionError(f"git inesperado: {args!r}")

        def borrar_remota_falsa(proyecto, rama):
            # RUST-66 3a: the remote delete runs in Rust (lineas_remotas.rs
            # covers it on real repos); here only its contract: delete when
            # the remote tip is in origin/main, otherwise the annotation.
            if not remota:
                return None
            if (sha_remota, origen) in en_main_set:
                self.git_llamados.append(("push", "origin", "--delete", rama))
                return None
            return "rama remota con commits fuera de origin/main: no se borra"

        def run_falso(*args, **kwargs):
            cmd = list(args[0])
            if cmd[-1] in ("refs/heads/main", "refs/remotes/origin/main") and "--verify" in cmd:
                return subprocess.CompletedProcess(cmd, 0, "", "")
            if cmd[-2:] == ["--verify", f"refs/heads/{self.branch}"]:
                if rama_local is None:
                    return subprocess.CompletedProcess(cmd, 1, "", "")
                sha = self.TIP if rama_local == "tip" else cabeza
                return subprocess.CompletedProcess(cmd, 0, sha + "\n", "")
            if cmd[-2:] == ["--verify", f"refs/remotes/origin/{self.branch}"]:
                return subprocess.CompletedProcess(cmd, 0 if remota else 1, "", "")
            if len(cmd) > 3 and cmd[3] == "fetch":
                return subprocess.CompletedProcess(cmd, 0, "", "")
            raise AssertionError(f"run inesperado: {cmd!r}")

        def clean_falso(directory):
            if not limpio:
                raise ValueError("el worktree tiene cambios sin commit o archivos sin seguimiento")

        def integrated_falso(entry, sha, tip):
            if not integrado_ok:
                raise ValueError("el commit entregado todavía no está integrado en main")

        pila = ExitStack()
        self.addCleanup(pila.close)
        pila.enter_context(patch.object(dw_cierre, "_entry", return_value=self.entry))
        pila.enter_context(patch.object(dw_cierre, "receipt", return_value=self.recibo))
        pila.enter_context(patch.object(dw_cierre, "_idle", return_value=None))
        pila.enter_context(patch.object(dw_cierre, "_commit", side_effect=lambda proyecto, valor: valor))
        pila.enter_context(patch.object(dw_cierre, "git", side_effect=git_falso))
        pila.enter_context(patch.object(dw_nucleo, "git", side_effect=git_falso))
        pila.enter_context(patch.object(dw_lineas, "git", side_effect=git_falso))
        pila.enter_context(patch("subprocess.run", side_effect=run_falso))
        pila.enter_context(patch.object(dw_cierre, "metadata",
                                        return_value={k: self.entry[k] for k in
                                                      ("id", "project", "branch", "base", "gestion", "directory")}))
        pila.enter_context(patch.object(dw_cierre, "_clean", side_effect=clean_falso))
        pila.enter_context(patch.object(dw_nucleo, "_clean", side_effect=clean_falso))
        pila.enter_context(patch.object(dw_cierre, "_integrated", side_effect=integrated_falso))
        pila.enter_context(patch.object(dw_cierre, "_borrar_rama_remota", side_effect=borrar_remota_falsa))
        pila.enter_context(patch.object(dw_cierre, "_ancestor",
                                        side_effect=lambda proyecto, viejo, nuevo: (viejo, nuevo) in en_main_set))
        pila.enter_context(patch.object(inbox, "launch_lock"))
        pila.enter_context(patch.object(dw_cierre, "_preview_extra", return_value=None))
        pila.enter_context(patch.object(dw_cierre, "_retirar_worktree",
                                        side_effect=lambda proyecto, directory, forzado=False:
                                        self.retirar_llamados.append((proyecto, directory))))
        pila.enter_context(patch.object(despliegue, "_estado_despliegue", return_value={"estado": "sin_estado"}))
        pila.enter_context(patch.object(despliegue, "_aviso_despliegue", return_value=""))
        return dw_cierre.close("inbox-falso", self.entry["id"], self.MAIN, "db-falsa")

    def _sin_borrado(self):
        self.assertFalse(any(a[:3] == ("push", "origin", "--delete") for a in self.git_llamados))
        self.assertFalse(any(a[:2] == ("update-ref", "-d") for a in self.git_llamados))
        self.assertEqual(json.loads(self.recibo.read_text())["status"], "delivered")

    def test_con_worktree_head_igual_entrega_cierra_igual_que_hoy(self):
        # Candado 3 del ticket: con worktree presente, HEAD = entrega y commit
        # en main, el cierre es el ordinario (no relajado): no lleva sello
        # `cerrado-por`, apaga el preview y retira rama local y remota.
        result = self._cerrar_con_dobles(existe_dir=True, cabeza=self.TIP, en_main=True,
                                         rama_local="tip", remota=True, limpio=True)
        self.assertEqual(result["status"], "closed")
        self.assertNotIn("cerrado-por", result)
        self.assertIn(("update-ref", "-d", f"refs/heads/{self.branch}", self.TIP), self.git_llamados)
        self.assertIn(("push", "origin", "--delete", self.branch), self.git_llamados)
        self.assertEqual(len(self.retirar_llamados), 1)

    def test_sin_worktree_en_main_cierra_y_borra_remota(self):
        result = self._cerrar_con_dobles(existe_dir=False, cabeza=self.TIP, en_main=True,
                                         rama_local=None, remota=True, limpio=True)
        self.assertEqual(result["status"], "closed")
        self.assertEqual(result["cerrado-por"], f"integracion-en-main {self.MAIN}")
        self.assertIn(("push", "origin", "--delete", self.branch), self.git_llamados)
        self.assertFalse(any(a[:2] == ("update-ref", "-d") for a in self.git_llamados))

    def test_sin_worktree_fuera_de_main_rechaza_sin_borrar(self):
        with self.assertRaisesRegex(ValueError, "el worktree desapareció"):
            self._cerrar_con_dobles(existe_dir=False, cabeza=self.TIP, en_main=False,
                                    rama_local="tip", remota=True, limpio=True)
        self._sin_borrado()

    def test_f2b_head_y_entrega_en_main_cierra_limpio(self):
        result = self._cerrar_con_dobles(existe_dir=True, cabeza=self.CABEZA, en_main=True,
                                         rama_local="cabeza", remota=False, limpio=True)
        self.assertEqual(result["status"], "closed")
        self.assertEqual(result["cerrado-por"], f"integracion-en-main {self.MAIN}")
        self.assertIn(("update-ref", "-d", f"refs/heads/{self.branch}", self.CABEZA), self.git_llamados)
        self.assertFalse(any(a[:3] == ("push", "origin", "--delete") for a in self.git_llamados))

    def test_f2b_sucio_rechaza_sin_borrar(self):
        with self.assertRaisesRegex(ValueError, "sin commit"):
            self._cerrar_con_dobles(existe_dir=True, cabeza=self.CABEZA, en_main=True,
                                    rama_local="cabeza", remota=False, limpio=False)
        self._sin_borrado()

    def test_sin_sellos_en_main_cierra(self):
        result = self._cerrar_con_dobles(existe_dir=False, cabeza=self.TIP, en_main=True,
                                         rama_local=None, remota=False, limpio=True,
                                         preview=False, pr=False)
        self.assertEqual(result["status"], "closed")
        self.assertEqual(result["cerrado-por"], f"integracion-en-main {self.MAIN}")

    def test_remota_fuera_de_main_no_se_borra_y_se_anota(self):
        result = self._cerrar_con_dobles(existe_dir=False, cabeza=self.TIP, en_main=True,
                                         rama_local=None, remota=True, limpio=True,
                                         remota_en_main=False)
        self.assertEqual(result["status"], "closed")
        self.assertEqual(result["cerrado-por"], f"integracion-en-main {self.MAIN}")
        self.assertFalse(any(a[:3] == ("push", "origin", "--delete") for a in self.git_llamados))
        self.assertEqual(result["rama-remota"], "rama remota con commits fuera de origin/main: no se borra")
        self.assertEqual(json.loads(self.recibo.read_text())["rama-remota"],
                         "rama remota con commits fuera de origin/main: no se borra")

    def test_sin_sellos_fuera_de_main_rechaza(self):
        with self.assertRaisesRegex(ValueError, "falta registrar preview"):
            self._cerrar_con_dobles(existe_dir=False, cabeza=self.TIP, en_main=False,
                                    rama_local="tip", remota=False, limpio=True,
                                    preview=False, pr=False)
        self._sin_borrado()

    def test_tip_solo_en_main_local_no_relaja_ni_borra_remota_y_anota(self):
        # M-277 (bug de seguridad): la entrega está en refs/heads/main pero no
        # en origin/main. No hay sello de integración ni push --delete; la rama
        # remota queda anotada en el resultado y en el recibo.
        result = self._cerrar_con_dobles(existe_dir=True, cabeza=self.TIP, en_main=True,
                                         rama_local="tip", remota=True, limpio=True,
                                         en_main_origen=False, remota_en_main=False)
        self.assertEqual(result["status"], "closed")
        self.assertIn(("rev-parse", "refs/remotes/origin/main"), self.git_llamados)
        self.assertNotIn("cerrado-por", result)
        self.assertFalse(any(a[:3] == ("push", "origin", "--delete") for a in self.git_llamados))
        anotacion = "rama remota con commits fuera de origin/main: no se borra"
        self.assertEqual(result["rama-remota"], anotacion)
        guardado = json.loads(self.recibo.read_text())
        self.assertNotIn("cerrado-por", guardado)
        self.assertEqual(guardado["rama-remota"], anotacion)

    def test_tip_solo_en_main_local_sin_worktree_rechaza_sin_borrar(self):
        # El main local tampoco suple la falta de worktree: se rechaza igual
        # que una entrega fuera de main y no se toca nada.
        with self.assertRaisesRegex(ValueError, "el worktree desapareció"):
            self._cerrar_con_dobles(existe_dir=False, cabeza=self.TIP, en_main=True,
                                    rama_local=None, remota=True, limpio=True,
                                    en_main_origen=False, remota_en_main=False)
        self._sin_borrado()


if __name__ == "__main__":
    unittest.main()
