"""Candado de regresion EJEC-0C: el nucleo no depende de ningun harness.

El nucleo (`scripts/despertar_nucleo.py`) solo usa stdlib y recibe las tres
operaciones del harness inyectadas (encontrar sesion, ocupada, entregar).
La parte de marcas de harness la cubre `test_frontera.py` (R2), con marcas
derivadas del arbol en vez de una lista fija. Determinista, sin fixtures.
"""
import ast
import os
import sys
import unittest

HERE = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
from core.paths import script  # noqa: E402 -- fuente real del módulo movido
NUCLEO = script("despertar_nucleo")


class NucleoSinHarnessTest(unittest.TestCase):
    def fuente(self):
        with open(NUCLEO, encoding="utf-8") as f:
            return f.read()

    def test_solo_importa_stdlib(self):
        # WAKE-AGRUPADO: `umbrales` es la configuración única del proyecto
        # (exigida por el ticket), no un harness: el núcleo sigue sin conocer
        # a ningún driver. El allowlist es explícito y de una sola entrada.
        permitidos = sys.stdlib_module_names | {"umbrales"}
        arbol = ast.parse(self.fuente())
        for nodo in ast.walk(arbol):
            if isinstance(nodo, ast.Import):
                modulos = [a.name.split(".")[0] for a in nodo.names]
            elif isinstance(nodo, ast.ImportFrom):
                modulos = [nodo.module.split(".")[0]] if nodo.module else []
            else:
                continue
            for mod in modulos:
                self.assertIn(mod, permitidos, f"el nucleo importa {mod}, fuera de stdlib/umbrales")

    def test_driver_opencode_expone_las_tres_operaciones(self):
        import despertar_nucleo as nucleo
        import wake
        for op in ("_encontrar_sesion", "_sesion_ocupada", "_entregar_aviso"):
            self.assertTrue(callable(getattr(wake, op, None)), f"driver sin {op}")
        self.assertTrue(callable(nucleo.bucle_despertar))
        # DESPERTAR-CON-MENSAJES: un solo constructor, en inbox; ni TEXT ni AVISO.
        import inbox
        self.assertTrue(callable(inbox.aviso_wake))
        self.assertFalse(hasattr(wake, "TEXT"))
        self.assertFalse(hasattr(nucleo, "AVISO"))

    def test_bucle_con_driver_falso(self):
        """El bucle decide sin base de harness: respeta al ocupado, despierta
        una vez por id nuevo y no re-despierta lo ya anunciado."""
        import despertar_nucleo as nucleo

        class Msg:
            def __init__(self, id):
                self.id = id

        buzon = [Msg("M-1")]
        entregados = []
        anunciadas = set()
        registro = []
        driver = {"sid": "ses-1", "ocupada": True}

        def anunciados(sid):
            return set(anunciadas)

        def entregar(sid, texto):
            entregados.append((sid, texto))
            anunciadas.update(m.id for m in buzon)
            return True

        def bucle():
            return nucleo.bucle_despertar(
                "/tmp", "PM-x",
                no_leidos=lambda: list(buzon),
                anunciados=anunciados,
                encontrar_sesion=lambda: driver["sid"],
                ocupada=lambda sid: driver["ocupada"],
                construir_aviso=lambda ids: f"aviso {','.join(ids)}",
                entregar=entregar,
                registrar_decision=registro.append,
                mensaje_sin_sesion=lambda: "skipped")

        self.assertTrue(bucle().startswith("busy: ses-1"))
        self.assertEqual(entregados, [])
        driver["ocupada"] = False
        # Despierta una vez y el retorno final cuenta lo nuevo restante (nada).
        self.assertEqual(bucle(), "nothing new unread")
        self.assertEqual(entregados, [("ses-1", "aviso M-1")])
        # M-2 llega durante el turno: un turno mas con ambos ids.
        buzon.append(Msg("M-2"))
        self.assertEqual(bucle(), "nothing new unread")
        self.assertEqual(entregados[-1], ("ses-1", "aviso M-1,M-2"))
        # Sin nada nuevo no hay entrega.
        antes = len(entregados)
        self.assertEqual(bucle(), "nothing new unread")
        self.assertEqual(len(entregados), antes)


if __name__ == "__main__":
    unittest.main()
