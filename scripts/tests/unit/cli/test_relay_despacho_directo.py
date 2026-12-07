"""Candado RELAY-DESPACHO-DIRECTO: relay.py parsea solo el módulo pedido.

El despacho (`relay.py <modulo> ...`) lee y hace `ast.parse` solo de
`<modulo>.py`; la lista completa (`_fuentes`) queda para `--help` y
para el error de módulo inexistente. Sin tabla a mano: ningún nombre
de módulo aparece como literal en relay.py (lo candadea
test_relay_entrada_unica).

1. Despachar no lee otro `.py` vecino (rojo sin el atajo, que leía y
   parseaba todos en `_fuentes` + `_declara_main`).
2. Un módulo inexistente sigue fallando (rc 2) con la lista de válidos.
3. `relay` no se despacha a sí mismo.
"""
import contextlib
import io
import os
import sys
import unittest
from pathlib import Path

TESTS = Path(__file__).resolve().parents[2]
SCRIPTS = TESTS.parent

import cli.relay as relay  # noqa: E402


def en_proceso(argv):
    """Corre relay.main(argv) aislado; devuelve (rc, stdout, stderr)."""
    viejo_argv, viejo_environ = sys.argv, os.environ.copy()
    sal, err = io.StringIO(), io.StringIO()
    sys.argv = ["relay.py", *argv]
    try:
        with contextlib.redirect_stdout(sal), contextlib.redirect_stderr(err):
            try:
                rc = relay.main(list(argv))
            except SystemExit as e:
                rc = e.code if isinstance(e.code, int) else (0 if e.code is None else 1)
    finally:
        sys.argv = viejo_argv
        os.environ.clear()
        os.environ.update(viejo_environ)
    return (rc if isinstance(rc, int) else 0), sal.getvalue(), err.getvalue()


def sin_puerta_skill():
    """Neutraliza skill_al_dia.verificar (git/red); devuelve el original."""
    import sweep.skill_sync as skill_al_dia
    original = skill_al_dia.verificar
    skill_al_dia.verificar = lambda *a, **k: None
    return original


def en_proceso_dream(mod):
    """rc de mod.py --help en proceso (equivale a su bloque __main__)."""
    viejo_argv = sys.argv
    sys.argv = ["%s.py" % mod.__name__, "--help"]
    try:
        with contextlib.redirect_stdout(io.StringIO()), \
                contextlib.redirect_stderr(io.StringIO()):
            try:
                rc = mod.main(["--help"])
            except SystemExit as e:
                rc = e.code if isinstance(e.code, int) else 0
    finally:
        sys.argv = viejo_argv
    return rc if isinstance(rc, int) else 0


class DespachoDirectoTest(unittest.TestCase):
    def test_despacho_solo_lee_el_modulo_pedido(self):
        # Rojo sin el fix: el despacho viejo llamaba modulos() (barre
        # todos los .py con _fuentes + ast.parse). Con el atajo solo se
        # lee el pedido: ningún otro .py vecino pasa por read_text.
        leidos = []
        original_read = Path.read_text

        def espia(self, *args, **kwargs):
            if self.parent == SCRIPTS and self.suffix == ".py":
                leidos.append(self.name)
            return original_read(self, *args, **kwargs)

        import sweep.skill_sync as skill_al_dia
        Path.read_text = espia
        original = sin_puerta_skill()
        try:
            rc, _, _ = en_proceso(["observa", "--help"])
            import observe.observe as observa
            directo = en_proceso_dream(observa)
        finally:
            Path.read_text = original_read
            skill_al_dia.verificar = original
        self.assertEqual(rc, directo, "relay observa --help sale como directo")
        self.assertEqual(sorted(set(leidos)), ["observa.py"],
                         "el despacho leyó más que el módulo pedido: %r" % (leidos,))

    def test_modulo_inexistente_falla_con_lista_de_validos(self):
        # El error arma la lista completa: rc 2 y un válido conocido.
        rc, _, err = en_proceso(["no_existe_zzz"])
        self.assertEqual(rc, 2, "rc de módulo inexistente")
        self.assertIn("no_existe_zzz", err)
        self.assertIn("inbox", err, "el error lista los válidos")

    def test_relay_no_se_despacha_a_si_mismo(self):
        rc, _, _ = en_proceso(["relay"])
        self.assertEqual(rc, 2, "relay relay debe fallar con los válidos")

    def test_lee_fuente_un_solo_modulo(self):
        texto = relay._lee_fuente("observa")
        self.assertIsNotNone(texto)
        self.assertTrue(relay._despachable(texto, "observa"))
        self.assertIsNone(relay._lee_fuente("no_existe_zzz"))
        self.assertIsNone(relay._lee_fuente("relay"))
        self.assertIsNone(relay._lee_fuente("../relay"))
        self.assertIsNone(relay._lee_fuente(""))

    def test_sin_main_no_despacha_directo(self):
        # firmas.py existe pero no declara main(): cae a argparse (2),
        # igual que con el despacho viejo.
        rc, _, _ = en_proceso(["firmas"])
        self.assertEqual(rc, 2, "relay firmas debe fallar con los válidos")


if __name__ == "__main__":
    unittest.main()
