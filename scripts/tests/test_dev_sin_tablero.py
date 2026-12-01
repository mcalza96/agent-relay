"""DEV-SIN-TABLERO: ningún texto que lee el dev le pide escribir su fila.

Candado 1: el prompt canónico no menciona la fila y solo nombra `STATUS.md` en
la prohibición. Candado 2: los textos del dev son coherentes con el núcleo.
Candado 3: se cita en `test_estado_derivado.py` (no se duplica). Candado 4: el
mensaje del guard explica los estados derivados y los decisionables a mano.
"""
import os
import re
import sys
import tempfile
import unittest
from pathlib import Path

HERE = os.path.dirname(os.path.abspath(__file__))
RAIZ = Path(HERE).parents[1]
sys.path.insert(0, str(RAIZ / "scripts"))

import launcher.launch as lanzar  # noqa: E402

PROMPT = RAIZ / "templates" / "PROMPT.md"
PROMPTS = RAIZ / "references" / "prompts.md"
SKILL = RAIZ / "SKILL.md"
GUARD = RAIZ / "adapters" / "lib" / "shell_guard.js"
REGLA_ROJA = ("Un test nuevo debe fallar en main con una aserción sobre el resultado esperado, "
              "no con una excepción ni con un error de import. Si el bug es justo una excepción, "
              "el test la captura y verifica el resultado que debería haber.")


class PromptSinTableroTest(unittest.TestCase):
    def test_candado_1_prompt_canonico_sin_fila_reported(self):
        with tempfile.TemporaryDirectory() as tmp:
            raiz = Path(tmp)
            gestion = raiz / "gestion"
            (gestion / "epic-Q" / "tickets").mkdir(parents=True)
            ruta = Path(lanzar._prompt_canonico(str(raiz), str(gestion), "QQ-1", ["scripts/a.py"]))
            texto = ruta.read_text(encoding="utf-8")
        self.assertNotIn("fila reported", texto)
        self.assertNotIn("declarar reported", texto)
        for linea in texto.splitlines():
            if "reported" in linea:
                self.assertNotRegex(linea, r"(?i)fila|row|marca|declara", linea)
        prohibido = texto.split("4. Prohibido:")[1].split("5. Después de entregar")[0]
        self.assertEqual(texto.count("STATUS.md"), prohibido.count("STATUS.md"))
        self.assertIn("editar `STATUS.md`: el tablero se deriva de tu entrega", prohibido)
        for paso in ("scripts/relay.py dev_worktree entregar", "gate_pedido", "no esperes el gate", "D-26b"):
            self.assertIn(paso, texto)

    def test_candado_5_prompt_canonico_dice_como_debe_fallar_el_test_rojo(self):
        with tempfile.TemporaryDirectory() as tmp:
            raiz = Path(tmp)
            gestion = raiz / "gestion"
            (gestion / "epic-Q" / "tickets").mkdir(parents=True)
            ruta = Path(lanzar._prompt_canonico(str(raiz), str(gestion), "QQ-1", ["scripts/a.py"]))
            canonico = ruta.read_text(encoding="utf-8")
        for fuente, contenido in (("plantilla", PROMPT.read_text(encoding="utf-8")),
                                  ("canonico", canonico)):
            with self.subTest(fuente=fuente):
                self.assertIn(REGLA_ROJA, contenido)
                self.assertIn("no con una excepción ni con un error de import", contenido)


class TextosDelDevTest(unittest.TestCase):
    def test_candado_2_textos_del_dev_no_piden_la_fila(self):
        patron = r"(?i)(set|sets|pone|poner|marca)\s+(your|its|su)\s+(row|fila)"
        for ruta in (PROMPT, PROMPTS, SKILL):
            texto = ruta.read_text(encoding="utf-8")
            self.assertIsNone(re.search(patron, texto), str(ruta))
            self.assertNotIn("row in `reported`", texto)
        self.assertIn("Do not edit `STATUS.md`", PROMPT.read_text(encoding="utf-8"))

    def test_candado_3_lo_prometido_ya_esta_cubierto(self):
        fuente = (Path(HERE) / "unit/board/test_estado_derivado.py").read_text(encoding="utf-8")
        self.assertIn("def test_pr_registrada_abierta_da_reported_y_sin_pr_da_in_progress", fuente)
        self.assertIn("def test_marcar_rechaza_los_derivados_y_dice_que_se_derivan", fuente)


class MensajeDelGuardTest(unittest.TestCase):
    def test_candado_4_mensaje_no_ensena_a_marcar_reported(self):
        fuente = GUARD.read_text(encoding="utf-8")
        inicio = fuente.index("export function enforceStatusSoloStatuspy")
        mensaje = fuente[inicio:fuente.index("\n}", inicio)]
        self.assertIn("deferred|dropped|returned", mensaje)
        self.assertNotIn("marcar <raíz> <ticket> <estado>", mensaje)
        self.assertIn("Un dev no edita el tablero", mensaje)


if __name__ == "__main__":
    unittest.main()
