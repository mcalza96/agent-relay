"""Candados COSTO-FONDO-TOPE: tope de líneas y omisiones como conteo.

- Rojo sin el fix: escribir tope+100 filas deja el archivo en el tope.
- 30 omisiones iguales en el mismo minuto dejan 1 fila con `n=30`, y
  `resumen` cuenta 30.
- Una fila vieja sin `n` cuenta 1 en `resumen`.
- El tope se reutiliza de `carga.py` (no se copia el número) y el único
  punto de recorte es el lado Python.
"""
import json
import os
import shutil
import subprocess
import sys
import tempfile
import time
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.join(HERE, ".."))
sys.path.insert(0, HERE)

import carga  # noqa: E402
import costo_fondo  # noqa: E402
from integracion import integracion  # noqa: E402

RAIZ = os.path.dirname(os.path.dirname(HERE))
INBOX_JS = os.path.join(RAIZ, "adapters", "opencode", "inbox.js")
TIENE_NODE = shutil.which("node") is not None


def _lee_js():
    with open(INBOX_JS, encoding="utf-8") as f:
        return f.read()


def _lee_py():
    with open(costo_fondo.__file__, encoding="utf-8") as f:
        return f.read()


def _cuerpo_funcion_js(src, nombre):
    """Cuerpo de `function <nombre>(...) {...}` (llaves balanceadas)."""
    aguja = "function %s(" % nombre
    i = src.find(aguja)
    if i < 0:
        return ""
    j = src.index("{", i)
    prof = 0
    for k in range(j, len(src)):
        if src[k] == "{":
            prof += 1
        elif src[k] == "}":
            prof -= 1
            if prof == 0:
                return src[i:k + 1]
    raise AssertionError("sin cierre: %s" % nombre)


class Base(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.gestion = os.path.join(self.tmp.name, "gestion")
        self.root = os.path.join(self.gestion, "inbox")
        os.makedirs(self.root)

    def _t0_minuto(self):
        """t0_ms clavado al inicio del minuto actual (misma cubeta)."""
        return (int(time.time()) // 60) * 60 * 1000


class TopeTest(Base):
    def test_tope_mas_100_filas_queda_en_el_tope(self):
        """Rojo sin el fix: sin recorte quedarían tope+101 filas."""
        destino = costo_fondo.ruta(self.root)
        os.makedirs(os.path.dirname(destino), exist_ok=True)
        with open(destino, "w", encoding="utf-8") as f:
            for i in range(carga.CARGA_MAX_LINEAS + 100):
                f.write(json.dumps({"tarea": "tick", "inicio_s": 1_700_000_000.0 + i,
                                    "duracion_ms": 1.0, "resultado": "hizo",
                                    "ppid": 1}) + "\n")
        costo_fondo.anotar("carga", self.root, costo_fondo.ahora_ms(), "hizo")
        with open(destino, encoding="utf-8") as f:
            lineas = [l for l in f if l.strip()]
        self.assertLessEqual(len(lineas), carga.CARGA_MAX_LINEAS)

    def test_el_tope_se_reutiliza_no_se_copia(self):
        src = _lee_py()
        self.assertIn("CARGA_MAX_LINEAS", src)
        self.assertNotIn("11_000", src)
        self.assertNotIn("11000", src)

    def test_un_solo_punto_de_recorte_lado_python(self):
        self.assertIn("_recorta_tick_log", _lee_py())
        js = _lee_js()
        self.assertNotIn("_recorta_tick_log", js)
        self.assertNotIn("CARGA_MAX_LINEAS", js)


class ConteoOmisionesTest(Base):
    def test_30_omisiones_iguales_dejan_1_fila_con_n_30(self):
        t0 = self._t0_minuto()
        for _ in range(30):
            costo_fondo.anotar("reap", self.root, t0, "omitido: intervalo")
        with open(costo_fondo.ruta(self.root), encoding="utf-8") as f:
            filas = [json.loads(l) for l in f if l.strip()]
        self.assertEqual(len(filas), 1)
        self.assertEqual(filas[0].get("n"), 30)
        self.assertEqual((filas[0]["tarea"], filas[0]["resultado"]),
                         ("reap", "omitido: intervalo"))
        res = costo_fondo.resumir(self.root)["reap"]
        self.assertEqual((res["n"], res["omitido"]), (30, 30))

    def test_la_omision_solitaria_guarda_la_forma_de_siempre(self):
        t0 = self._t0_minuto()
        costo_fondo.anotar("reap", self.root, t0, "omitido: intervalo")
        with open(costo_fondo.ruta(self.root), encoding="utf-8") as f:
            filas = [json.loads(l) for l in f if l.strip()]
        self.assertEqual(len(filas), 1)
        self.assertNotIn("n", filas[0])
        res = costo_fondo.resumir(self.root)["reap"]
        self.assertEqual((res["n"], res["omitido"]), (1, 1))

    def test_claves_distintas_no_se_mezclan(self):
        t0 = self._t0_minuto()
        for _ in range(3):
            costo_fondo.anotar("reap", self.root, t0, "omitido: intervalo")
        costo_fondo.anotar("reap", self.root, t0, "omitido: otro-motivo")
        costo_fondo.anotar("reap", self.root, t0, "hizo")
        costo_fondo.anotar("reap", self.root, t0, "omitido: intervalo",
                           buzon="PM-X")
        with open(costo_fondo.ruta(self.root), encoding="utf-8") as f:
            filas = [json.loads(l) for l in f if l.strip()]
        self.assertEqual(len(filas), 4)
        res = costo_fondo.resumir(self.root)["reap"]
        self.assertEqual((res["n"], res["omitido"], res["hizo"]), (6, 5, 1))

    def test_fila_vieja_sin_n_cuenta_1(self):
        destino = costo_fondo.ruta(self.root)
        os.makedirs(os.path.dirname(destino), exist_ok=True)
        with open(destino, "w", encoding="utf-8") as f:
            f.write(json.dumps({"tarea": "tick", "inicio_s": 1_700_000_000.0,
                                "duracion_ms": 2.0, "resultado": "hizo",
                                "ppid": 1}) + "\n")
        res = costo_fondo.resumir(self.root)["tick"]
        self.assertEqual((res["n"], res["hizo"]), (1, 1))


class SoloAppendTest(Base):
    def test_anotarTick_nunca_lee_ni_reescribe(self):
        """anotarTick y sus ayudantes de agregación solo hacen append."""
        src = _lee_js()
        for nombre in ("anotarTick", "_claveTick",
                       "_descargarTick", "_descargarTicks"):
            cuerpo = _cuerpo_funcion_js(src, nombre)
            self.assertNotIn("readFileSync", cuerpo, msg=nombre)
            self.assertNotIn("writeFileSync", cuerpo, msg=nombre)
        self.assertIn("appendFileSync",
                      _cuerpo_funcion_js(src, "anotarTick"))


@integracion
@unittest.skipUnless(TIENE_NODE, "sin node: no se prueba el escritor JS")
class EscritorJsTest(Base):
    def setUp(self):
        super().setUp()
        # El plugin nunca crea carpetas (lo fija test_buzon_huerfano): el
        # fixture crea .sesiones, como en producción lo crea el lado Python.
        os.makedirs(os.path.join(self.gestion, ".sesiones"), exist_ok=True)
    def _node(self, script):
        r = subprocess.run(["node", "--input-type=module", "-e", script],
                           capture_output=True, text=True, timeout=60)
        self.assertEqual(r.returncode, 0, msg=r.stderr)
        return r

    def test_js_agrega_omisiones_y_python_sigue_la_cuenta(self):
        """El JS agrega en memoria y emite al salir; Python suma a esa fila
        (misma cubeta de minuto en ambos lados)."""
        t0 = self._t0_minuto()

        def js(resultado, veces=1):
            lineas = "".join(
                "m.anotarTick(%r, %d, %r);\n" % (self.root, t0, resultado)
                for _ in range(veces))
            self._node("const m = await import(%r);\n%s" % (INBOX_JS, lineas))

        js("omitido: no-lider", veces=5)
        costo_fondo.anotar("tick", self.root, t0, "omitido: no-lider")
        js("hizo")
        with open(costo_fondo.ruta(self.root), encoding="utf-8") as f:
            filas = [json.loads(l) for l in f if l.strip()]
        self.assertEqual(len(filas), 2)
        self.assertEqual((filas[0]["tarea"], filas[0]["resultado"],
                          filas[0].get("n")), ("tick", "omitido: no-lider", 6))
        self.assertNotIn("n", filas[1])
        res = costo_fondo.resumir(self.root)["tick"]
        self.assertEqual((res["n"], res["omitido"], res["hizo"]), (7, 6, 1))

    def test_append_ajeno_en_ventana_lectura_escritura_no_se_pierde(self):
        """Un escritor Python que hace append entre la lectura y la
        escritura de un tick no pierde su fila.

        La trampa (parche a JSON.stringify, al que el código viejo llama
        justo antes de reescribir) mete la fila ajena en esa ventana, como
        un append concurrente; con solo-append la trampa cae en el flush de
        salida y nada se pisa. Sin restaurar el parche: el proceso termina
        justo después."""
        t0 = self._t0_minuto()
        destino = costo_fondo.ruta(self.root)
        os.makedirs(os.path.dirname(destino), exist_ok=True)
        script = (
            "const m = await import(%r);\n"
            "const fs = await import('node:fs');\n"
            "const dest = %r;\n"
            "const t0 = %d;\n"
            "const root = %r;\n"
            "const ajena = {tarea: 'despertar', inicio_s: t0 / 1000,"
            " duracion_ms: 1, resultado: 'hizo', ppid: 999, ajena: true};\n"
            "m.anotarTick(root, t0, 'omitido: no-lider');\n"
            "const orig = JSON.stringify;\n"
            "let armada = true;\n"
            "JSON.stringify = function (...a) {\n"
            "  if (armada) { armada = false;\n"
            "    fs.appendFileSync(dest, orig(ajena) + '\\n'); }\n"
            "  return orig(...a);\n"
            "};\n"
            "m.anotarTick(root, t0, 'omitido: no-lider');\n"
            % (INBOX_JS, destino, t0, self.root))
        self._node(script)
        with open(destino, encoding="utf-8") as f:
            filas = [json.loads(l) for l in f if l.strip()]
        ajenas = [x for x in filas if x.get("ajena") is True]
        self.assertEqual(len(ajenas), 1, msg=filas)
        ticks = [x for x in filas if x.get("tarea") == "tick"]
        self.assertEqual(sum(int(x.get("n", 1)) for x in ticks), 2)


if __name__ == "__main__":
    unittest.main()
