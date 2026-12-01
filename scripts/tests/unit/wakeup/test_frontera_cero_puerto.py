"""Candado FRONTERA-CERO-PUERTO: el puerto entrega, el adapter no importa.

Rojo sin el fix: (a) un adapter con solo `harness.py` recibe registro, numeros
y archivo del puerto sin importar nada de `scripts/`; (b) ningun adapter carga
por ruta un modulo de `scripts/` distinto de `harness.py`; (c) con cuota
agotada decide el nucleo, el adapter solo informa la hora.
"""
import ast
import datetime
import os
import sys
import tempfile
import unittest
from pathlib import Path

HERE = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
RAIZ = Path(HERE).parent.parent
import harness as puerto  # noqa: E402
import wakeup.wake_loop as wake_nucleo  # noqa: E402

# Recorre scripts/ con rglob; el gate incremental lo corre siempre.
CANDADO_GLOBAL = True

ADAPTERS = str(RAIZ / "adapters")
UTC = datetime.timezone.utc

_ADAPTER_MINIMO = '''\
"""Adapter minimo de prueba: solo harness.py, nada de scripts/ salvo el puerto."""
import harness as puerto

MATRIZ = {cap: {"estado": "no-soporta", "motivo": "adapter minimo"}
          for cap in puerto.CONOCIDAS}
CAPACIDADES = puerto.verificadas(MATRIZ)


def crear(root, capacidades=None, contexto=None):
    class Minimo(puerto.Harness):
        def __init__(self, root, capacidades=None, contexto=None):
            super().__init__(root, capacidades)
            self.recibido = contexto if contexto is not None else puerto.contexto(root)
    return Minimo(root, capacidades, contexto)
'''


def _modulos_nucleo():
    return {p.stem for p in (RAIZ / "scripts").rglob("*.py")
            if "tests" not in p.parts}


class FronteraCeroPuertoTest(unittest.TestCase):
    def test_adapter_minimo_recibe_registro_numeros_y_archivo(self):
        with tempfile.TemporaryDirectory() as tmp:
            base = os.path.join(tmp, "adapters", "minimo")
            os.makedirs(base)
            with open(os.path.join(base, "harness.py"), "w", encoding="utf-8") as f:
                f.write(_ADAPTER_MINIMO)
            mod = puerto.cargar(os.path.dirname(base), "minimo")
            h = mod.crear(os.path.join(tmp, "inbox"))
            ctx = h.recibido
            self.assertEqual(set(ctx), {"registro", "archivo", "plano", "numeros",
                                        "registrar", "enviar_con_cuota"})
            self.assertTrue(callable(ctx["registro"].registry))
            self.assertTrue(callable(ctx["archivo"].archivar))
            self.assertEqual(ctx["numeros"]["ocupada_frescura_s"], 15 * 60)
            self.assertEqual(ctx["numeros"]["cuota_reanudar_min"], 60)
            # El archivo del adapter solo conoce al puerto.
            arbol = ast.parse(_ADAPTER_MINIMO)
            importados = {a.name.split(".")[0] for n in ast.walk(arbol)
                          if isinstance(n, ast.Import) for a in n.names}
            self.assertEqual(importados, {"harness"})

    def test_ningun_adapter_carga_modulos_del_nucleo_por_ruta(self):
        modulos = _modulos_nucleo()
        for nombre in ("claude", "codex"):
            ruta = Path(ADAPTERS) / nombre
            for archivo in sorted(ruta.glob("*.py")):
                arbol = ast.parse(archivo.read_text(encoding="utf-8"))
                # imports de modulos del nucleo (solo el puerto esta permitido)
                for nodo in ast.walk(arbol):
                    if isinstance(nodo, ast.Import):
                        nombres = [a.name.split(".")[0] for a in nodo.names]
                    elif isinstance(nodo, ast.ImportFrom):
                        nombres = [(nodo.module or "").split(".")[0]]
                    else:
                        continue
                    for mod in nombres:
                        if mod in modulos:
                            self.assertEqual(mod, "harness",
                                             f"{archivo.name} importa {mod}")
                # cargas por ruta: solo harness.py puede venir de scripts/
                for nodo in ast.walk(arbol):
                    if not (isinstance(nodo, ast.Call)
                            and isinstance(nodo.func, ast.Attribute)
                            and nodo.func.attr == "spec_from_file_location"):
                        continue
                    for arg in nodo.args:
                        if (isinstance(arg, ast.Constant) and isinstance(arg.value, str)
                                and "scripts" in arg.value and arg.value.endswith(".py")):
                            self.assertEqual(os.path.basename(arg.value), "harness.py",
                                             f"{archivo.name} carga {arg.value}")

    def test_la_cuota_la_decide_el_nucleo(self):
        """Sin marca entrega; con marca salta; al informar hora, pausa el nucleo."""
        with tempfile.TemporaryDirectory() as tmp:
            root = os.path.join(tmp, "inbox")
            os.makedirs(root)
            hasta = datetime.datetime.now(UTC) + datetime.timedelta(hours=1)
            informes = []

            def informar(salida):
                informes.append(salida)
                return hasta if "usage limit" in salida else None

            entregas = []
            self.assertTrue(wake_nucleo.enviar_con_cuota(
                root, "PM-x", "codex", "sid", "aviso",
                lambda sid, texto: entregas.append((sid, texto)) or True, informar))
            self.assertEqual(entregas, [("sid", "aviso")])

            def falla():
                raise RuntimeError("usage limit")

            self.assertFalse(wake_nucleo.enviar_con_cuota(
                root, "PM-x", "codex", "sid", "aviso", lambda *_a: falla(), informar))
            self.assertEqual(len(informes), 1)
            self.assertTrue(os.path.exists(wake_nucleo.ruta_cuota(root, "codex")))
            antes = len(entregas)
            self.assertFalse(wake_nucleo.enviar_con_cuota(
                root, "PM-x", "codex", "sid", "aviso",
                lambda *_a: entregas.append("no debio correr"), informar))
            self.assertEqual(len(entregas), antes)

    def test_adapters_sin_llamadas_directas_al_nucleo(self):
        for nombre in ("claude", "codex"):
            for archivo in sorted((Path(ADAPTERS) / nombre).glob("*.py")):
                texto = archivo.read_text(encoding="utf-8")
                arbol = ast.parse(texto)
                importados = {a.name.split(".")[0] for n in ast.walk(arbol)
                              if isinstance(n, ast.Import) for a in n.names}
                self.assertFalse({"wake_nucleo", "despertar_nucleo", "vigilar",
                                  "inbox", "pm_sessions", "umbrales"} & importados,
                                 archivo.name)
                self.assertNotIn("wake_nucleo.", texto)


if __name__ == "__main__":
    unittest.main()
