"""RUST-02: el gate acepta una lista de comandos, cada uno con su JUnit.

Una fase por comando (Python, nextest, clippy); el veredicto une los JUnit
declarados (`junit = [...]`) y es rojo si alguna fase falla. Unitario con
dobles sobre el núcleo: ni git ni procesos (el `git` y `_correr_en_temporal`
son dobles; el JUnit lo escribe el doble en un temporal).
"""
import io
import tempfile
import unittest
import xml.etree.ElementTree as ET
from pathlib import Path
from unittest.mock import patch

from gate import runner as gate  # noqa: E402

BASE = "b" * 40
HEAD = "a" * 40
FASE_PY = "fase-py"
FASE_RS = "fase-rs"


def _exige_lista(test):
    """Rojo legítimo sin el fix: el runner debe unir `gate=[...]`/`junit=[...]`.

    Sin `_junits`/`_leer_junits` en scripts/gate/runner.py el `contrato.junit`
    de la base revienta con `TypeError: ... not list` (carga, no veredicto).
    Esta aserción nombra lo que falta y convierte ese error en fallo.
    """
    test.assertTrue(hasattr(gate, "_junits") and hasattr(gate, "_leer_junits"),
                    "falta soporte de gate=[...]/junit=[...] en scripts/gate/runner.py"
                    " (_junits/_leer_junits)")


def _junit(tests, fallidos=0, errores=0, nombres=()):
    """JUnit con `tests` casos; los primeros `fallidos+errores` llevan marca."""
    raiz = ET.Element("testsuite", tests=str(tests), failures=str(fallidos), errors=str(errores))
    nombres = list(nombres)
    for i in range(tests):
        caso = ET.SubElement(raiz, "testcase", name=(nombres[i] if i < len(nombres) else f"test_{i}"),
                             classname="fase")
        if i < fallidos:
            ET.SubElement(caso, "failure", message="boom")
        elif i < fallidos + errores:
            ET.SubElement(caso, "error", message="boom")
    return ET.tostring(raiz, encoding="unicode")


class GateListaComandosTest(unittest.TestCase):
    """El veredicto de la lista sale de los JUnit unidos, no de uno solo."""

    def setUp(self):
        self.gate = gate
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        raiz = Path(self.temp.name)
        self.proyecto = raiz / "app"
        (self.proyecto / ".agent-relay").mkdir(parents=True)
        (self.proyecto / ".agent-relay" / "proyecto.toml").write_text(
            'gate = ["%s", "%s"]\n'
            'gate_entrega = ["%s", "%s"]\n'
            'junit = ["reports/junit.xml", "reports/junit-rust.xml"]\n'
            % (FASE_PY, FASE_RS, FASE_PY, FASE_RS), encoding="utf-8")
        (raiz / "gitdir").mkdir()
        self.filas, self.corridas = [], []
        self._parches = [
            patch.object(self.gate, "git", side_effect=self._git),
            patch.object(self.gate, "_commit", side_effect=lambda _p, s: s),
            patch.object(self.gate, "_registrar_gate", side_effect=lambda _p, f: self.filas.append(f)),
            patch.object(self.gate.sys, "stdout", new=io.StringIO()),
        ]
        for parche in self._parches:
            parche.start()
            self.addCleanup(parche.stop)

    def _git(self, _proyecto, *args):
        a = list(args)
        if a[0] == "rev-parse" and a[-1].endswith("^{tree}"):
            return "e" * 40
        if a[0] == "rev-parse" and "--git-common-dir" in a:
            return str(Path(self.temp.name) / "gitdir")
        if a[0] == "merge-base":
            return BASE
        raise AssertionError(f"git inesperado: {a!r}")

    def _correr(self, fases):
        """Doble de `_correr_en_temporal`: emula `correr_fases` sobre la lista.

        `fases`: {comando: (codigo, junit_relativo | None, xml)}. Corre en
        orden, para en el primer rojo, escribe cada XML y devuelve el resumen
        unido con el lector real (`despues`), igual que el núcleo.
        """
        def correr(proyecto, tip, comando, **kw):
            pasos = list(comando) if isinstance(comando, (list, tuple)) else [comando]
            self.corridas.append((pasos, kw.get("extra_env") or {}))
            scratch = Path(tempfile.mkdtemp(dir=self.temp.name))
            codigo, salida = 0, ""
            for paso in pasos:
                codigo, relativo, xml = fases[paso]
                if relativo is not None:
                    destino = scratch / relativo
                    destino.parent.mkdir(parents=True, exist_ok=True)
                    destino.write_text(xml, encoding="utf-8")
                if codigo:
                    break
            return codigo, salida, kw["despues"](str(scratch))
        return correr

    def _entregar(self):
        return self.gate._gate_entrega(str(self.proyecto), HEAD, BASE, ticket="T-1")

    def test_lista_verde_une_los_dos_junit(self):
        _exige_lista(self)
        fases = {FASE_PY: (0, "reports/junit.xml", _junit(2)),
                 FASE_RS: (0, "reports/junit-rust.xml", _junit(3))}
        with patch.object(self.gate, "_correr_en_temporal", side_effect=self._correr(fases)):
            self.assertEqual(self._entregar(), HEAD)
        fila = self.filas[-1]
        self.assertEqual((fila["resultado"], fila["modo"]), ("ok-incremental", "incremental"))
        self.assertEqual((fila["tests"]["corridos"], fila["tests"]["fallidos"]), (5, 0))
        self.assertEqual(self.corridas[0][0], [FASE_PY, FASE_RS])

    def test_fallo_rust_es_rojo_y_nombra_el_test(self):
        _exige_lista(self)
        fases = {FASE_PY: (0, "reports/junit.xml", _junit(2)),
                 FASE_RS: (1, "reports/junit-rust.xml", _junit(2, fallidos=1, nombres=["t_roto", "t_ok"]))}
        with patch.object(self.gate, "_correr_en_temporal", side_effect=self._correr(fases)):
            with self.assertRaises(ValueError) as ctx:
                self._entregar()
        self.assertIn("fase > t_roto", str(ctx.exception))
        fila = self.filas[-1]
        self.assertEqual(fila["resultado"], "rojo")
        self.assertEqual((fila["tests"]["corridos"], fila["tests"]["fallidos"]), (4, 1))

    def test_fallo_python_no_corre_la_fase_rust(self):
        _exige_lista(self)
        fases = {FASE_PY: (1, "reports/junit.xml", _junit(2, fallidos=1, nombres=["t_py", "t_otro"])),
                 FASE_RS: (0, "reports/junit-rust.xml", _junit(3))}
        with patch.object(self.gate, "_correr_en_temporal", side_effect=self._correr(fases)):
            with self.assertRaises(ValueError) as ctx:
                self._entregar()
        self.assertIn("fase > t_py", str(ctx.exception))
        fila = self.filas[-1]
        self.assertEqual((fila["tests"]["corridos"], fila["tests"]["fallidos"]), (2, 1))

    def test_sin_ningun_junit_es_sin_resultados(self):
        _exige_lista(self)
        fases = {FASE_PY: (1, None, ""), FASE_RS: (1, None, "")}
        with patch.object(self.gate, "_correr_en_temporal", side_effect=self._correr(fases)):
            with self.assertRaisesRegex(ValueError, "sin resultados"):
                self._entregar()
        self.assertEqual(self.filas[-1]["motivo"], "sin-resultados")

    def test_junit_en_cadena_sigue_valiendo(self):
        _exige_lista(self)
        (self.proyecto / ".agent-relay" / "proyecto.toml").write_text(
            'gate = "%s"\njunit = "reports/junit.xml"\n' % FASE_PY, encoding="utf-8")
        self.assertEqual(self.gate._junits(str(self.proyecto)), ["reports/junit.xml"])

    def test_junit_invalido_en_lista_es_error_config(self):
        _exige_lista(self)
        (self.proyecto / ".agent-relay" / "proyecto.toml").write_text(
            'gate = ["%s"]\njunit = ["reports/junit.xml", "../x.xml"]\n' % FASE_PY, encoding="utf-8")
        with self.assertRaisesRegex(ValueError, "junit debe ser relativo"):
            self.gate._junits(str(self.proyecto))


if __name__ == "__main__":
    unittest.main()
