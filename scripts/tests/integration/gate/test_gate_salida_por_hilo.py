"""GATE-SALIDA-POR-HILO: cada gate en su hilo se queda con SU salida.

Dos `_verificar_gate` en paralelo con comandos distintos (`Ran 1` / `Ran 2`)
deben devolver cada uno su propia salida. Sin el fix, el `redirect_stdout` de
cada llamador cambia `sys.stdout` para TODO el proceso: uno se queda vacío o
con la salida del otro, y un gate puede quedar verde con el conteo ajeno.

Candado estructural: ningún `with redirect_stdout(...)` de `scripts/dw/` puede
envolver una llamada a `_correr_en_temporal`. La salida se toma del valor
devuelto por el chokepoint, no del stdout global.
"""
import ast
import contextlib
import io
import json
import subprocess
from datetime import datetime, timedelta
import tempfile
import threading
import unittest
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
from unittest.mock import patch
from integracion import integracion
from worktree_fixture import lento

from gate import runner as dw_gate  # noqa: E402
import core.config as gestion  # noqa: E402
import _junit_falso  # noqa: E402




class EstructuraSalidaPorHiloTest(unittest.TestCase):
    def test_ningun_redirect_stdout_envuelve_correr_en_temporal(self):
        """Candado estructural: los fuentes de `dw/` no redirigen stdout ahí."""
        raiz = Path(__file__).resolve().parents[3] / "dw"
        envueltos = []
        for ruta in sorted(raiz.glob("*.py")):
            arbol = ast.parse(ruta.read_text(encoding="utf-8"), filename=str(ruta))
            for nodo in ast.walk(arbol):
                if not isinstance(nodo, ast.With):
                    continue
                redirige = any(
                    isinstance(item.context_expr, ast.Call)
                    and getattr(item.context_expr.func, "attr", None) == "redirect_stdout"
                    for item in nodo.items)
                if not redirige:
                    continue
                for hijo in ast.walk(nodo):
                    if not isinstance(hijo, ast.Call):
                        continue
                    nombre = getattr(hijo.func, "id", None) or getattr(hijo.func, "attr", None)
                    if nombre == "_correr_en_temporal":
                        envueltos.append(f"{ruta.name}:{nodo.lineno}")
        self.assertEqual(envueltos, [],
                         f"redirect_stdout global alrededor de _correr_en_temporal: {envueltos}")


@lento('repo temporal + binario real: verde() evalua filas cruzadas de verdad')
@integracion
class VerdeCrucePreFixTest(unittest.TestCase):
    """R4: verde() no reutiliza una completa SIN `salida_por_hilo` que se cruza.

    El campo lo escribe el código nuevo; no hay corte de tiempo. Las filas se
    escriben en un gates.jsonl temporal con su `gestion` (la ruta que
    `_filas_gate` inyecta en producción); se calcula desde el archivo, sin
    reescribirlo. Con los fuentes base `verde` acepta las filas cruzadas.
    """

    CONTEO = {"corridos": 3, "fallidos": 0, "errores": 0, "saltados": 0}
    ANTES = "2026-11-25T14:00:00-03:00"   # sin campo: pasa por el cruce
    DESPUES = "2026-11-25T16:00:00-03:00"  # sin campo: también pasa por el cruce

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.gestion = Path(self.tmp.name) / "gestion"
        (self.gestion / ".sesiones").mkdir(parents=True)
        self.gates = self.gestion / ".sesiones" / dw_gate.GATES

    def _fila(self, *, inicio, duracion_s, sha, resultado="ok", tests=None, **campos):
        fila = {"proyecto": "app", "sha": sha, "inicio": inicio,
                "duracion_s": duracion_s, "resultado": resultado, "modo": "completa",
                "gestion": str(self.gestion),
                "tests": self.CONTEO if resultado.startswith("ok") and tests is None else tests}
        fila.update(campos)
        with self.gates.open("a", encoding="utf-8") as f:
            f.write(json.dumps(fila, ensure_ascii=False) + "\n")
        return fila

    def test_completas_anteriores_cruzadas_no_son_verdes(self):
        a = self._fila(inicio=self.ANTES, duracion_s=60, sha="a" * 40)
        b = self._fila(inicio=(datetime.fromisoformat(self.ANTES)
                               + timedelta(seconds=30)).isoformat(),
                       duracion_s=60, sha="b" * 40)
        self.assertFalse(dw_gate.verde(a))
        self.assertFalse(dw_gate.verde(b))

    def test_completas_anteriores_sin_cruce_siguen_siendo_verdes(self):
        a = self._fila(inicio=self.ANTES, duracion_s=60, sha="a" * 40)
        b = self._fila(inicio=(datetime.fromisoformat(self.ANTES)
                               + timedelta(seconds=120)).isoformat(),
                       duracion_s=60, sha="b" * 40)
        self.assertTrue(dw_gate.verde(a))
        self.assertTrue(dw_gate.verde(b))

    def test_fila_con_espera_dos_veces_detecta_cruce(self):
        """Enmienda 3: duracion_s 0 con espera_s 390 (G-461) sí cruza con la siguiente."""
        inicio_b = (datetime.fromisoformat(self.ANTES) + timedelta(seconds=100)).isoformat()
        a = self._fila(inicio=self.ANTES, duracion_s=0, espera_s=390, sha="a" * 40)
        b = self._fila(inicio=inicio_b, duracion_s=120, sha="b" * 40)
        self.assertFalse(dw_gate.verde(a))
        self.assertFalse(dw_gate.verde(b))

    def test_fila_nueva_con_campo_cruzada_sigue_siendo_verde(self):
        """El campo, no la fecha, decide: las filas del código nuevo se exceptúan."""
        a = self._fila(inicio=self.ANTES, duracion_s=60, sha="a" * 40, salida_por_hilo=True)
        b = self._fila(inicio=(datetime.fromisoformat(self.ANTES)
                               + timedelta(seconds=30)).isoformat(),
                       duracion_s=60, sha="b" * 40, salida_por_hilo=True)
        self.assertTrue(dw_gate.verde(a))
        self.assertTrue(dw_gate.verde(b))

    def test_fila_posterior_sin_campo_cruza_y_no_es_verde(self):
        """M-627: sin corte de tiempo, una fila tardía sin el campo también se rechaza."""
        a = self._fila(inicio=self.DESPUES, duracion_s=60, sha="a" * 40)
        b = self._fila(inicio=(datetime.fromisoformat(self.DESPUES)
                               + timedelta(seconds=30)).isoformat(),
                       duracion_s=60, sha="b" * 40)
        self.assertFalse(dw_gate.verde(a))
        self.assertFalse(dw_gate.verde(b))

    def test_filas_reales_contaminadas_dejan_de_ser_verdes(self):
        """M-627: G-445, G-463 y G-464 (gates.jsonl real) dejan de ser verdes."""
        g444 = self._fila(inicio="2026-11-25T15:15:02-03:00", duracion_s=92,
                          espera_s=195.99, sha="43414889" + "a" * 32)
        g445 = self._fila(inicio="2026-11-25T15:18:08-03:00", duracion_s=16,
                          espera_s=192.35, sha="02164acc" + "b" * 32)
        g461 = self._fila(inicio="2026-11-25T16:16:18-03:00", duracion_s=0,
                          espera_s=390.64, sha="063f6be3" + "c" * 32)
        g463_otra = self._fila(inicio="2026-11-25T16:20:38-03:00", duracion_s=0,
                               espera_s=612.46, sha="5b90aa5d" + "d" * 32)
        g463 = self._fila(inicio="2026-11-25T16:20:39-03:00", duracion_s=140,
                          espera_s=195.37, sha="774ec779" + "e" * 32)
        g464 = self._fila(inicio="2026-11-25T16:29:22-03:00", duracion_s=18,
                          espera_s=283.31, sha="77c9d2bb" + "f" * 32)
        self.assertFalse(dw_gate.verde(g445))
        self.assertFalse(dw_gate.verde(g463))
        self.assertFalse(dw_gate.verde(g464))
        # Las contrapartes con las que se cruzan también quedan fuera de caché.
        self.assertFalse(dw_gate.verde(g444))
        self.assertFalse(dw_gate.verde(g463_otra))
        self.assertFalse(dw_gate.verde(g461))






if __name__ == "__main__":
    unittest.main()
