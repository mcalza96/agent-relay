"""Candado de regresion WAKE-NUCLEO: el corte es limpio y los parches apuntan
al modulo donde se USA la funcion (decisiones/wake-agnostico-2026-11-21.md).

Si alguien reexporta un nombre movido en `adapters/opencode/wake.py`, un
`patch.object(wake, <nombre>)` pasa pero NO afecta las llamadas que el
driver hace via `wake_nucleo`: el test romperia en silencio. Este candado
falla antes: (a) ningun nombre movido existe en `wake`; (b) ningun test
parchea `wake.<movido>`; (c) `wake_nucleo` no menciona el harness opencode;
(d) parchear el modulo viejo falla fuerte (AttributeError), no en silencio.
"""
import ast
import os
import re
import sys
import unittest
from unittest import mock

HERE = os.path.dirname(__file__)
sys.path.insert(0, os.path.join(HERE, ".."))
sys.path.insert(0, os.path.join(HERE, "../../adapters/opencode"))
import wake  # noqa: E402
import wake_nucleo  # noqa: E402

# Candado global: mira toda la suite o todo el árbol; el gate incremental lo corre siempre.
CANDADO_GLOBAL = True

# Funciones y constantes movidas de adapters/opencode/wake.py a scripts/wake_nucleo.py.
MOVIDOS = (
    "log_path", "log", "_notify_po_bloqueo", "_stale_bloqueos", "woken_ids",
    "repo_arg", "mailbox_root", "_mtime", "_once", "prompt_text",
    "_ticket_from_title", "_is_dev", "_is_reported", "_load_log_sids",
    "_load_log_expected", "_expected_exists", "_managed_commits",
    "_accion_previa", "_registrar_vigilante", "_form_kind", "_pty_daemons",
    "_pty_hijos", "_pty_muerto", "_pty_anotar", "_pty_ultimo_estado",
    "_pty_terminar", "_pty_avisar_po", "vigilar_pty", "_lanzar_sids",
    "etiqueta_barrido", "texto_plist_barrido", "instala_barrido",
    "_git_common_dir", "reap_lock_path", "_reap_try_lock", "_inside",
    "worktrees", "BLOQUEO_LOG", "VIGILANTE_LOG", "PTY_PATRON",
    "PTY_TOPE_ZOMBIS", "PTY_TOPE_BLOQUEO", "PTY_LOG", "PTY_AVISO",
    "REAP_LOCK_NAME", "BARRIDO_INTERVALO_S",
)

# Literales propios del harness opencode fuera de adapters/opencode/.
MARCADORES_HARNESS = ("session_v2", "session_message", "OPENCODE_DB")


class CorteWakeNucleoTest(unittest.TestCase):
    def test_corte_limpio(self):
        with self.subTest("sin reexport en el driver"):
            reexportados = [m for m in MOVIDOS if m in wake.__dict__]
            self.assertEqual(reexportados, [],
                             f"wake reexporta {reexportados}: un patch ahi no tendria efecto")
        with self.subTest("parches apuntan al nucleo"):
            mal = []
            for nombre in sorted(os.listdir(HERE)):
                if not (nombre.startswith("test_") and nombre.endswith(".py")):
                    continue
                if nombre == os.path.basename(__file__):
                    continue  # el candado mismo demuestra el fallo en (d)
                src = open(os.path.join(HERE, nombre), encoding="utf-8").read()
                for m in MOVIDOS:
                    if re.search(r"patch(\.object)?\(\s*wake\s*,\s*[\"']" + re.escape(m) + r"[\"']",
                                 src):
                        mal.append(f"{nombre}: patch a wake.{m}")
                    if re.search(r"patch[^(]*\(\s*[\"'].*\bwake\." + re.escape(m) + r"\b", src):
                        mal.append(f"{nombre}: patch en cadena a wake.{m}")
            self.assertEqual(mal, [], f"parches al modulo viejo: {mal}")
        with self.subTest("nucleo agnostico"):
            src = open(os.path.join(HERE, "..", "wake_nucleo.py"), encoding="utf-8").read()
            for marca in MARCADORES_HARNESS:
                self.assertNotIn(marca, src, f"wake_nucleo menciona el harness: {marca}")
            arbol = ast.parse(src)
            importados = set()
            for nodo in ast.walk(arbol):
                if isinstance(nodo, ast.Import):
                    importados.update(a.name.split(".")[0] for a in nodo.names)
                elif isinstance(nodo, ast.ImportFrom):
                    if nodo.module:
                        importados.add(nodo.module.split(".")[0])
            self.assertNotIn("wake", importados - {"wake_nucleo"},
                             "wake_nucleo importa al driver: corte circular")
        with self.subTest("parche al modulo viejo falla fuerte"):
            with self.assertRaises(AttributeError):
                with mock.patch.object(wake, "_stale_bloqueos"):
                    pass


if __name__ == "__main__":
    unittest.main()
