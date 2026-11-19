"""Candado de regresion EJEC-0C: el nucleo no depende de ningun harness.

El nucleo (`scripts/despertar_nucleo.py`) solo usa stdlib y recibe las tres
operaciones del harness inyectadas (encontrar sesion, ocupada, entregar).
Si el nucleo vuelve a importar o nombrar algo propio de un harness, este
test rompe. Determinista, sin fixtures.
"""
import ast
import os
import re
import sys
import unittest

HERE = os.path.dirname(__file__)
NUCLEO = os.path.join(HERE, "..", "despertar_nucleo.py")

# Literales propios de un harness fuera de `adapters/<harness>/`.
MARCADORES = [
    r"opencode\.db",
    r"session_v2",
    r"opencode run",
    r"claude --resume",
    r"codex exec",
    r"antigravity",
]


class NucleoSinHarnessTest(unittest.TestCase):
    def fuente(self):
        with open(NUCLEO, encoding="utf-8") as f:
            return f.read()

    def test_sin_marcadores_de_harness(self):
        src = self.fuente()
        for patron in MARCADORES:
            self.assertNotRegex(src, patron, f"el nucleo menciona un harness: {patron}")

    def test_solo_importa_stdlib(self):
        arbol = ast.parse(self.fuente())
        # Enmienda 2 EJEC-P1: el núcleo usa el chokepoint `portable` (sin
        # harness) para los candados; se acepta stdlib más `portable`, nada más.
        permitidos = set(sys.stdlib_module_names) | {"portable"}
        for nodo in ast.walk(arbol):
            if isinstance(nodo, ast.Import):
                modulos = [a.name.split(".")[0] for a in nodo.names]
            elif isinstance(nodo, ast.ImportFrom):
                modulos = [nodo.module.split(".")[0]] if nodo.module else []
            else:
                continue
            for mod in modulos:
                self.assertIn(mod, permitidos, f"el nucleo importa {mod}: solo stdlib más portable")

    def test_driver_opencode_expone_las_tres_operaciones(self):
        sys.path.insert(0, os.path.join(HERE, ".."))
        sys.path.insert(0, os.path.join(HERE, "../../adapters/opencode"))
        import despertar_nucleo as nucleo
        import wake
        for op in ("encontrar_sesion", "sesion_ocupada", "entregar_aviso"):
            self.assertTrue(callable(getattr(wake, op, None)), f"driver sin {op}")
        self.assertTrue(callable(nucleo.bucle_despertar))
        self.assertIs(wake.TEXT, nucleo.AVISO)

    def test_bucle_con_driver_falso(self):
        """El bucle decide sin base de harness: respeta al ocupado, despierta
        una vez por id nuevo y no re-despierta lo ya anunciado."""
        sys.path.insert(0, os.path.join(HERE, ".."))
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
                mensaje_sin_sesion=lambda: "skipped",
                espera=0, intervalo=0, dormir=lambda s: None)

        self.assertTrue(bucle().startswith("skipped: ses-1 busy"))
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
