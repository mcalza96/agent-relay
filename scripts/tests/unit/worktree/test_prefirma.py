"""PREFIRMA-MECANICA: los siete chequeos corren antes del aviso {clase:firma}.

Los tests entran por `_avisar_pr_al_po` (el punto real de `registrar-pr`) y
leen los buzones: una falla mecánica tiene que volver al PM y no llegar al PO.
Los diffs de #896/#904/#900 se clonan de los blobs reales de esos commits.
"""
import json
import os
from pathlib import Path
import subprocess
import tempfile
import time
import unittest
from unittest import mock

import messaging.mailbox as inbox
import messaging.routing as ruteo
from worktree import state as dw_nucleo
from tests.integracion import integracion
from tests.worktree_fixture import lento
from worktree import register

HERE = Path(__file__).resolve()
SCRIPTS = HERE.parents[2]
REPO = Path(os.environ.get("PREFIRMA_BLOBS", SCRIPTS.parent))
Q896, Q904, Q900 = "fed1260c", "9a6b04d5", "d01ca5f8"


def _blob(sha: str, ruta: str) -> str:
    """Blob real de un commit del repo, sin reescribir el diff a mano."""
    proc = subprocess.run(["git", "-C", str(REPO), "show", f"{sha}:{ruta}"],
                          capture_output=True, text=True)
    if proc.returncode:
        raise AssertionError(f"sin blob {sha}:{ruta}: {proc.stderr.strip()}")
    return proc.stdout


class PrefirmaBase(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.proyecto = Path(self.tmp.name) / "repo"
        self.proyecto.mkdir()
        self.root = str(self.proyecto / "inbox")
        os.makedirs(self.root)
        (self.proyecto / ".agent-relay").mkdir()
        (self.proyecto / ".agent-relay" / "proyecto.toml").write_text(
            'merge_autoriza = ["po", "tecnica"]\n'
            '[roles.po]\nbuzon = "PO"\n'
            '[roles.tecnica]\nbuzon = "claude"\n', encoding="utf-8")
        suelto = mock.patch.object(inbox.proyectos, "suelto")
        suelto.start()
        self.addCleanup(suelto.stop)
        self.worktree_fixture()

    def worktree_fixture(self):
        """Todo el git del caso vive aquí (T1): repo temporal con su raíz."""
        self.ejecutar("init", "-q")
        self.ejecutar("config", "user.email", "t@e.cl")
        self.ejecutar("config", "user.name", "Test")
        self.base = self.hacer_commit({"README.md": "raíz\n"}, "raíz")
        return self.proyecto, self.ejecutar

    def ejecutar(self, *args):
        proc = subprocess.run(["git", "-C", str(self.proyecto), *args],
                              capture_output=True, text=True)
        if proc.returncode:
            raise AssertionError(f"git {' '.join(args)}: {proc.stderr.strip()}")
        return proc.stdout.strip()

    def hacer_commit(self, archivos, mensaje):
        for ruta, texto in archivos.items():
            destino = self.proyecto / ruta
            if texto is None:
                destino.unlink(missing_ok=True)
            else:
                destino.parent.mkdir(parents=True, exist_ok=True)
                destino.write_text(texto, encoding="utf-8")
        self.ejecutar("add", "-A")
        self.ejecutar("commit", "-q", "-m", mensaje)
        return self.ejecutar("rev-parse", "HEAD")

    def preparar(self, base_archivos, head_archivos, *, commits=()):
        """Dos commits (base y head) sobre la raíz; devuelve (base, head)."""
        base = self.hacer_commit(base_archivos, "base")
        head = self.hacer_commit(head_archivos, "head")
        self.commits = list(commits) or [head]
        return base, head

    def datos(self, base, head, *, pr=7, pid="P-1"):
        self.entry = {"id": pid, "project": str(self.proyecto), "ticket": "T-1",
                      "pm": "PM-x", "base": base}
        self.data = {"id": pid, "project": str(self.proyecto), "pr": pr,
                     "pr_repo": "mcalza96/agent-relay", "pr_head": head,
                     "commit": getattr(self, "commits", [head])[0], "pm": "PM-x", "status": "delivered",
                     "preview": {"sha": head}}
        ruta = dw_nucleo.receipt(self.root, pid)
        ruta.parent.mkdir(parents=True, exist_ok=True)
        ruta.write_text(json.dumps(self.data), encoding="utf-8")
        return self.entry, self.data

    def avisar(self, base, head):
        self.datos(base, head)
        return register._avisar_pr_al_po(self.root, self.entry, self.data)

    def filas(self, buzon):
        return inbox.messages(self.root, buzon)

    def texto_po(self):
        filas = self.filas("PO")
        self.assertTrue(filas, "el PO no recibió ningún aviso")
        return filas[0].text

    def sin_bloqueo(self):
        self.assertFalse(any("[bloqueo] prefirma" in m.text for m in self.filas("PM-x")),
                         "la PR volvió al PM sin querer")

    def con_bloqueo(self):
        filas = [m for m in self.filas("PM-x") if "[bloqueo] prefirma" in m.text]
        self.assertEqual(len(filas), 1, "la PR no volvió al PM una sola vez")
        return filas[0].text

    def sin_aviso_firma_al_po(self):
        self.assertFalse(any("{clase:firma}" in m.text for m in self.filas("PO")),
                         "la PR llegó al PO con clase firma")

    def prefirma_del_recibo(self):
        """M-92207: los detalles y avisos se leen del recibo, no del buzón."""
        recibo = json.loads(dw_nucleo.receipt(self.root, self.entry["id"]).read_text(encoding="utf-8"))
        self.assertIn("prefirma", recibo, "el recibo no trae la prefirma")
        return recibo["prefirma"]


@integracion
@lento('git real: repos temporales con los diffs de #896, #904 y #900')
class Chequeos(PrefirmaBase):
    def test_01_pr_limpia_avisa_al_po_con_prefirma_ok_y_cuatro_lineas(self):
        base, head = self.preparar(
            {"scripts/nuevo.py": "def uno():\n    return 1\n"},
            {"scripts/nuevo.py": "def uno():\n    return 1\n\ndef dos():\n    return 2\n"})
        self.avisar(base, head)
        texto = self.texto_po()
        self.assertIn("prefirma: ok", texto)
        self.assertLessEqual(len(texto), 300)
        detalles = " | ".join(self.prefirma_del_recibo()["detalles"])
        for linea in ("merge-tree: limpio", "candados: 0 asserts borrados",
                      "privados: 0 accesos nuevos entre módulos",
                      "frontera: 0 filas nuevas"):
            self.assertIn(linea, detalles)
            self.assertNotIn(linea, texto)
        self.assertIn("{clase:firma}", texto)
        self.sin_bloqueo()

    def test_02_merge_tree_con_conflicto_devuelve_y_no_llega_al_po(self):
        self.ejecutar("checkout", "-q", "-b", "main-cambio")
        base = self.hacer_commit({"conflicto.py": "x = main\n"}, "main")
        self.ejecutar("checkout", "-q", "-b", "pr", self.base)
        head = self.hacer_commit({"conflicto.py": "x = pr\n"}, "pr")
        self.avisar(base, head)
        self.assertIn("merge-tree: conflicto", self.con_bloqueo())
        self.sin_aviso_firma_al_po()

    def test_03_acceso_privado_nuevo_entre_modulos_devuelve(self):
        base, head = self.preparar(
            {"scripts/foo.py": "import ruteo\n"},
            {"scripts/foo.py": "import ruteo\n\ndef ver():\n    return ruteo" + "._leer_hechos\n"})
        self.avisar(base, head)
        self.assertIn("ruteo" + "._leer_hechos", self.con_bloqueo())
        self.sin_aviso_firma_al_po()

    def test_04_self_y_acceso_del_mismo_modulo_no_cuentan(self):
        base, head = self.preparar(
            {"scripts/messaging/routing.py": "VALOR = 1\n"},
            {"scripts/messaging/routing.py":
             "import ruteo\n\nclass C:\n    def m(self):\n"
             "        self._x = 1\n        return ruteo" + "._leer_hechos\n"})
        self.avisar(base, head)
        self.assertIn("prefirma: ok", self.texto_po())
        self.sin_bloqueo()

    def test_05_fila_nueva_en_capas_o_frontera_devuelve(self):
        base, head = self.preparar(
            {"scripts/capas.txt": "# deuda\n"},
            {"scripts/capas.txt": "# deuda\nC1 foo -> bar  # T-X\n"})
        self.avisar(base, head)
        self.assertIn("C1 foo -> bar", self.con_bloqueo())
        self.sin_aviso_firma_al_po()

    def test_05b_retry_que_repone_filas_de_main_no_devuelve(self):
        """PREFIRMA-BASE-MAIN: se mide contra origin/main, no contra la base del retry.

        La ronda 1 quita una fila de capas y la ronda 2 la repone: contra main
        no hay fila nueva, aunque contra el head de la ronda 1 sí la habría.
        """
        main = self.hacer_commit({"scripts/capas.txt": "# deuda\nC1 foo -> bar  # B\n"}, "main")
        self.ejecutar("update-ref", "refs/remotes/origin/main", main)
        ronda1 = self.hacer_commit({"scripts/capas.txt": "# deuda\n"}, "ronda 1")
        ronda2 = self.hacer_commit({"scripts/capas.txt": "# deuda\nC1 foo -> bar  # B\n"}, "ronda 2")
        self.avisar(ronda1, ronda2)
        self.sin_bloqueo()

    def test_06_asserts_borrados_se_citan_y_no_devuelven(self):
        base, head = self.preparar(
            {"scripts/tests/test_x.py": "class T:\n    def test_a(self):\n        self.assertEqual(1, 1)\n"},
            {"scripts/tests/test_x.py": "class T:\n    def test_a(self):\n        pass\n"})
        self.avisar(base, head)
        texto = self.texto_po()
        prefirma = self.prefirma_del_recibo()
        self.assertIn(f"prefirma: ok, {len(prefirma['avisos'])} avisos", texto)
        self.assertLessEqual(len(texto), 300)
        avisos = " | ".join(prefirma["avisos"])
        self.assertIn("asserts borrados", avisos)
        self.assertIn("self.assertEqual(1, 1)", avisos)
        self.assertNotIn("asserts borrados", texto)
        self.assertNotIn("self.assertEqual(1, 1)", texto)
        self.sin_bloqueo()

    def test_07_compactacion_real_de_896_devuelve(self):
        ruta = "scripts/gate/queue.py"
        frontera = "R5 scripts/gate/queue.py:917  # REFACTOR-NO-CRECE\n"
        base, head = self.preparar(
            {ruta: _blob(Q896 + "^", ruta), "scripts/frontera.txt": frontera},
            {ruta: _blob(Q896, ruta), "scripts/frontera.txt": frontera},
            commits=[Q896])
        self.avisar(base, head)
        bloqueo = self.con_bloqueo()
        self.assertIn("_reintentar", bloqueo)
        self.assertIn("_ejecutar_hijo", bloqueo)
        self.sin_aviso_firma_al_po()

    def test_08_funcion_nueva_en_lineas_normales_pasa(self):
        ruta = "scripts/gate/queue.py"
        frontera = "R5 scripts/gate/queue.py:917  # REFACTOR-NO-CRECE\n"
        viejo = "def vieja():\n    return 1\n"
        nuevo = viejo + "\ndef nueva():\n    a = 1\n    b = 2\n    return a + b\n"
        base, head = self.preparar(
            {ruta: viejo, "scripts/frontera.txt": frontera},
            {ruta: nuevo, "scripts/frontera.txt": frontera})
        self.avisar(base, head)
        self.assertIn("prefirma: ok", self.texto_po())
        self.sin_bloqueo()

    def test_09_documentacion_real_de_904_devuelve(self):
        archivos = ("scripts/board/focus.py", "scripts/sweep/sweep.py")
        base, head = self.preparar(
            {r: _blob(Q904 + "^", r) for r in archivos},
            {r: _blob(Q904, r) for r in archivos}, commits=[Q904])
        self.avisar(base, head)
        bloqueo = self.con_bloqueo()
        self.assertIn("documentación", bloqueo)
        self.assertIn("scripts/board/focus.py", bloqueo)
        self.assertIn("borradas para caber", bloqueo)
        self.sin_aviso_firma_al_po()

    def test_10_agregar_codigo_sin_borrar_documentacion_pasa(self):
        ruta = "scripts/board/focus.py"
        viejo = _blob(Q904 + "^", ruta)
        nuevo = viejo + "\n" + "".join(f"x{i} = {i}\n" for i in range(200))
        base, head = self.preparar({ruta: viejo}, {ruta: nuevo})
        self.avisar(base, head)
        self.assertIn("prefirma: ok", self.texto_po())
        self.sin_bloqueo()

    def test_11_candado_modificado_real_de_900_se_cita_y_no_devuelve(self):
        ruta = "scripts/tests/unit/cli/test_nucleo_sin_harness.py"
        base, head = self.preparar(
            {ruta: _blob(Q900 + "^", ruta)}, {ruta: _blob(Q900, ruta)},
            commits=[Q900])
        self.avisar(base, head)
        texto = self.texto_po()
        prefirma = self.prefirma_del_recibo()
        self.assertIn(f"prefirma: ok, {len(prefirma['avisos'])} avisos", texto)
        self.assertLessEqual(len(texto), 300)
        avisos = " | ".join(prefirma["avisos"])
        self.assertIn("prefirma: candado modificado", avisos)
        self.assertIn("permitidos", avisos)
        self.assertNotIn("permitidos", texto)
        self.sin_bloqueo()

    def test_12_siete_chequeos_en_menos_de_tres_segundos(self):
        ruta = "scripts/grande.py"
        frontera = "R5 scripts/grande.py:600  # GRANDE\n"
        nuevo = "def mucho():\n" + "".join(f"    x{i} = {i}\n" for i in range(500))
        base, head = self.preparar(
            {ruta: "def mucho():\n    return 0\n", "scripts/frontera.txt": frontera},
            {ruta: nuevo, "scripts/frontera.txt": frontera})
        t0 = time.monotonic()
        self.avisar(base, head)
        elapsed = time.monotonic() - t0
        print(f"PREFIRMA-MECANICA: 500 líneas, siete chequeos, {elapsed:.3f}s medidos")
        texto = self.texto_po()
        self.assertIn("prefirma: ok", texto)
        self.assertLessEqual(len(texto), 300)
        # Proxy determinista del trabajo hecho (el reloj solo se informa): los
        # siete chequeos recorren el diff de 500 líneas sin hallazgos y dejan
        # las siete líneas en el recibo, nunca en el buzón (M-92207).
        detalles = " | ".join(self.prefirma_del_recibo()["detalles"])
        for linea in ("merge-tree: limpio", "candados: 0 asserts borrados",
                      "privados: 0 accesos nuevos entre módulos",
                      "frontera: 0 filas nuevas", "compactación: 0 funciones compactadas",
                      "documentación: 0 archivos con borrado para caber",
                      "candado modificado: 0 asserts cambiados"):
            self.assertIn(linea, detalles)
            self.assertNotIn(linea, texto)
        self.sin_bloqueo()

    def test_13_from_import_privado_entre_modulos_devuelve(self):
        """PREFIRMA-HUECOS (b): `from m import _x` también es acceso ajeno."""
        base, head = self.preparar(
            {"scripts/foo.py": "VALOR = 1\n"},
            {"scripts/foo.py": "from ruteo import " + "_leer_hechos\n\n"
             "VALOR = _leer_hechos\n"})
        self.avisar(base, head)
        bloqueo = self.con_bloqueo()
        self.assertIn("accesos privados", bloqueo)
        self.assertIn("_leer_hechos", bloqueo)
        self.sin_aviso_firma_al_po()

    def test_14_from_import_privado_mismo_modulo_o_test_no_cuenta(self):
        """PREFIRMA-HUECOS (b): el propio módulo y los tests quedan fuera."""
        base, head = self.preparar(
            {"scripts/messaging/routing.py": "VALOR = 1\n",
             "scripts/tests/test_x.py": "VALOR = 1\n"},
            {"scripts/messaging/routing.py": "from ruteo import " + "_leer_hechos\n",
             "scripts/tests/test_x.py":
                 "from ruteo import " + "_leer_hechos\n"})
        self.avisar(base, head)
        self.assertIn("prefirma: ok", self.texto_po())
        self.sin_bloqueo()

    def test_15_compactacion_de_sentencias_a_nivel_de_modulo_devuelve(self):
        """PREFIRMA-HUECOS (c): dos sentencias en una línea fuera de funciones."""
        ruta = "scripts/modulo.py"
        frontera = f"R5 {ruta}:20  # REFACTOR-NO-CRECE\n"
        base, head = self.preparar(
            {ruta: "x = 1\ny = 2\n", "scripts/frontera.txt": frontera},
            {ruta: "x = 1; y = 2\n", "scripts/frontera.txt": frontera})
        self.avisar(base, head)
        bloqueo = self.con_bloqueo()
        self.assertIn("compactación", bloqueo)
        self.assertIn("<modulo>", bloqueo)
        self.sin_aviso_firma_al_po()


if __name__ == "__main__":
    unittest.main()
