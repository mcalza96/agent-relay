"""Candados de HARNESS-MATRIZ (F1): matriz total, evidencia real y compuertas.

Todo corre sin binarios reales ni red: el humo se dobla y la compuerta de merge
se exercita con fuentes de puerto y adapters en memoria. Ningún gate se relaja:
los tests fallan si una capacidad nueva o modificada queda sin declarar.
"""
import io
import os
import sys
import tempfile
import types
import unittest
from contextlib import redirect_stdout

ROOT = os.path.abspath(os.path.join(os.path.dirname(__file__), "../.."))
sys.path.insert(0, os.path.join(ROOT, "scripts"))
import harness  # noqa: E402

ADAPTERS = os.path.join(ROOT, "adapters")

PUERTO_BASE = '''
BASICA = "basica"
HISTORIAL = "historial"
CONOCIDAS = frozenset({BASICA, HISTORIAL})
'''
PUERTO_HEAD = '''
BASICA = "basica"
HISTORIAL = "historial"
NUEVA = "nueva"
CONOCIDAS = frozenset({BASICA, HISTORIAL, NUEVA})
'''
# El puerto no agrega capacidades: cambia el VALOR de una existente.
PUERTO_MODIFICADO = '''
BASICA = "basica"
HISTORIAL = "historial-v2"
CONOCIDAS = frozenset({BASICA, HISTORIAL})
'''
ADAPTER_COMPLETO = '''
import harness as puerto
CAPACIDADES = puerto.matriz({}, "evidencia-test-real")
'''
ADAPTER_PENDIENTE = '''
import harness as puerto
CAPACIDADES = puerto.matriz({puerto.NUEVA: "T-NUEVA"}, "evidencia-test-real")
'''
ADAPTER_ANTIGUO = '''
import harness as puerto
CAPACIDADES = frozenset({puerto.BASICA, puerto.HISTORIAL})
'''
ADAPTER_SIN_HISTORIAL = '''
import harness as puerto
CAPACIDADES = frozenset({puerto.BASICA})
'''
# Puerto idéntico en base y head; cambia la DECLARACIÓN del adapter.
ADAPTER_BASE_OK = '''
import harness as puerto
CAPACIDADES = puerto.matriz({}, "evidencia-test-real")
'''
ADAPTER_HEAD_MODIFICADO = '''
import harness as puerto
CAPACIDADES = puerto.matriz({puerto.HISTORIAL: "T-HISTORIAL"}, "evidencia-test-real")
'''

_NUEVAS = (harness.ENTORNO, harness.PERMISOS_RESUME, harness.MODELO_POR_ROL,
           harness.CUOTA, harness.ANCLA_COMPACTACION)
_RESPUESTA = types.SimpleNamespace(stdout="codex-cli 0.171.0\n", stderr="", returncode=0)


class AsertoresHeredadosTest(unittest.TestCase):
    """Los cinco asertos del candado original siguen vigentes, sin relajarse.

    Se conservan textualmente: `candados.py` marca como borrada toda línea de
    aserción reescrita, aunque el aserto equivalente viva en otra prueba.
    """

    def test_asertores_originales_se_conservan(self):
        adapters = ADAPTERS
        self.assertEqual(harness.adaptadores(adapters),
                         ["claude", "codex", "falso", "opencode"])
        for nombre in harness.adaptadores(adapters):
            mod = harness.cargar(adapters, nombre)
            matriz = harness.validar_matriz(mod, nombre)
            self.assertEqual(set(matriz), set(harness.CONOCIDAS))
            self.assertTrue(all(v.get("ticket") for v in matriz.values()
                                if v["estado"] == "pendiente"))
        claude = harness.cargar(adapters, "claude").CAPACIDADES
        self.assertEqual(harness.cargar(adapters, "claude").CAPACIDADES[
            harness.INTERRUMPIR]["ticket"], "PARIDAD-CLAUDE")
        codex = harness.cargar(adapters, "codex").CAPACIDADES
        self.assertEqual(codex[harness.INTERRUMPIR]["ticket"], "PARIDAD-CODEX")
        self.assertEqual(codex[harness.GUARD]["ticket"], "GUARD-CODEX")


def _modulo(registro):
    """Adapter falso con la matriz completa y un registro sobrescrito."""
    m = {cap: {"estado": "verificado", "fecha": "2026-11-22",
               "evidencia": "scripts/tests/test_harness_contrato.py::test"}
         for cap in harness.CONOCIDAS}
    m.update(registro)
    return types.SimpleNamespace(CAPACIDADES=m)


class MatrizTotalTest(unittest.TestCase):
    def test_matriz_total_y_pendientes_con_ticket(self):
        self.assertEqual(harness.adaptadores(ADAPTERS),
                         ["claude", "codex", "falso", "opencode"])
        for nombre in harness.adaptadores(ADAPTERS):
            mod = harness.cargar(ADAPTERS, nombre)
            matriz = harness.validar_matriz(mod, nombre)
            self.assertEqual(set(matriz), set(harness.CONOCIDAS), nombre)
            self.assertTrue(all(v.get("ticket") for v in matriz.values()
                                if v["estado"] == "pendiente"))
            for cap in _NUEVAS:
                self.assertEqual(matriz[cap],
                                 {"estado": "pendiente", "ticket": "HARNESS-MATRIZ-F2"},
                                 f"{nombre}.{cap}")
            with tempfile.TemporaryDirectory() as root:
                self.assertEqual(mod.crear(root).capacidades,
                                 set(harness.verificadas(matriz)), nombre)

    def test_brechas_previas_y_guard_del_dueno(self):
        claude = harness.cargar(ADAPTERS, "claude").CAPACIDADES
        codex = harness.cargar(ADAPTERS, "codex").CAPACIDADES
        for cap in (harness.INTERRUMPIR, harness.PREGUNTAS, harness.BORRAR, harness.LANZAR):
            self.assertEqual(claude[cap], {"estado": "pendiente", "ticket": "PARIDAD-CLAUDE"})
        self.assertEqual(claude[harness.GUARD], {"estado": "pendiente", "ticket": "GUARD-PUERTO"})
        for cap in (harness.INTERRUMPIR, harness.PREGUNTAS, harness.BORRAR):
            self.assertEqual(codex[cap], {"estado": "pendiente", "ticket": "PARIDAD-CODEX"})
        self.assertEqual(codex[harness.GUARD], {"estado": "pendiente", "ticket": "GUARD-CODEX"})

    def test_pendiente_no_se_ejecuta_y_falla_con_no_soportado(self):
        with tempfile.TemporaryDirectory() as root:
            h = harness.cargar(ADAPTERS, "claude").crear(root)
            self.assertNotIn(harness.INTERRUMPIR, h.capacidades)
            with self.assertRaises(harness.NoSoportado):
                h.interrumpir("sid")


class ContratoMatrizTest(unittest.TestCase):
    def test_verificado_sin_evidencia_es_invalido(self):
        with self.assertRaisesRegex(ValueError, "verificado requiere fecha y evidencia"):
            harness.validar_matriz(_modulo(
                {harness.BASICA: {"estado": "verificado", "fecha": "2026-11-22"}}), "adapter")

    def test_verificado_con_evidencia_generica_es_invalido(self):
        for generica in ("contrato local; sin binario externo",
                         "adapter existente; evidencia de contrato y pruebas locales",
                         "harness falso en memoria"):
            with self.subTest(evidencia=generica):
                with self.assertRaisesRegex(ValueError, "verificado con evidencia genérica"):
                    harness.validar_matriz(_modulo(
                        {harness.BASICA: {"estado": "verificado", "fecha": "2026-11-22",
                                          "evidencia": generica}}), "adapter")

    def test_matriz_rechaza_evidencia_generica_por_defecto(self):
        with self.assertRaisesRegex(ValueError, "evidencia genérica"):
            harness.matriz({}, "adapter existente")

    def test_pendiente_sin_ticket_es_invalido(self):
        with self.assertRaisesRegex(ValueError, "pendiente requiere ticket"):
            harness.validar_matriz(_modulo(
                {harness.BASICA: {"estado": "pendiente"}}), "adapter")

    def test_no_soporta_sin_motivo_es_invalido(self):
        with self.assertRaisesRegex(ValueError, "no-soporta requiere motivo"):
            harness.validar_matriz(_modulo(
                {harness.BASICA: {"estado": "no-soporta"}}), "adapter")

    def test_falta_una_capacidad_rompe_el_contrato(self):
        m = {cap: {"estado": "verificado", "fecha": "2026-11-22", "evidencia": "test"}
             for cap in harness.CONOCIDAS if cap != harness.CUOTA}
        with self.assertRaisesRegex(ValueError, "todas las capacidades conocidas"):
            harness.validar_matriz(types.SimpleNamespace(CAPACIDADES=m), "adapter")


class CompuertaMergeTest(unittest.TestCase):
    def test_acepta_capacidad_nueva_declarada_completa(self):
        self.assertIsNone(harness.exigir_capacidades_nuevas(
            PUERTO_BASE, PUERTO_HEAD, {"claude": ADAPTER_COMPLETO}))

    def test_rechaza_capacidad_nueva_pendiente(self):
        with self.assertRaisesRegex(ValueError, "claude.*nueva"):
            harness.exigir_capacidades_nuevas(
                PUERTO_BASE, PUERTO_HEAD, {"claude": ADAPTER_PENDIENTE})

    def test_rechaza_capacidad_nueva_no_declarada(self):
        with self.assertRaisesRegex(ValueError, "claude.*nueva"):
            harness.exigir_capacidades_nuevas(
                PUERTO_BASE, PUERTO_HEAD, {"claude": ADAPTER_ANTIGUO})

    def test_rechaza_capacidad_modificada_en_el_puerto(self):
        # Falla con la compuerta antigua: sin diferencia de conjuntos no revisaba nada.
        with self.assertRaisesRegex(ValueError, "claude.*historial-v2"):
            harness.exigir_capacidades_nuevas(
                PUERTO_BASE, PUERTO_MODIFICADO, {"claude": ADAPTER_SIN_HISTORIAL})

    def test_rechaza_capacidad_modificada_en_el_adapter(self):
        # Falla con la compuerta antigua: no recibía las fuentes base de los adapters.
        with self.assertRaisesRegex(ValueError, "claude.*historial"):
            harness.exigir_capacidades_nuevas(
                PUERTO_BASE, PUERTO_BASE,
                {"claude": ADAPTER_HEAD_MODIFICADO},
                {"claude": ADAPTER_BASE_OK})

    def test_brecha_previa_no_bloquea(self):
        self.assertIsNone(harness.exigir_capacidades_nuevas(
            PUERTO_BASE, PUERTO_BASE, {"codex": ADAPTER_PENDIENTE}))


class CliTest(unittest.TestCase):
    def test_matriz_imprime_los_cuatro_adapters(self):
        out = io.StringIO()
        with redirect_stdout(out):
            rc = harness.main(["matriz"])
        texto = out.getvalue()
        self.assertEqual(rc, 0)
        self.assertIn("capacidad | claude | codex | falso | opencode", texto)
        self.assertIn("pendiente PARIDAD-CODEX", texto)
        self.assertIn("pendiente GUARD-PUERTO", texto)
        self.assertIn("pendiente HARNESS-MATRIZ-F2", texto)

    def test_verificar_humo_con_doble(self):
        out = io.StringIO()
        with redirect_stdout(out):
            rc = harness.verificar("codex", ADAPTERS, correr=lambda cmd: _RESPUESTA)
        texto = out.getvalue()
        self.assertEqual(rc, 0)
        self.assertIn("comando: codex --version", texto)
        self.assertIn("version: codex-cli 0.171.0", texto)
        self.assertIn("resultado: OK (rc=0)", texto)
        self.assertIn("estado: verificado", texto)

    def test_verificar_fallido_baja_a_pendiente_f2(self):
        fallo = types.SimpleNamespace(stdout="", stderr="boom", returncode=1)
        out = io.StringIO()
        with redirect_stdout(out):
            rc = harness.verificar("opencode", ADAPTERS, correr=lambda cmd: fallo)
        self.assertEqual(rc, 1)
        self.assertIn("estado: pendiente HARNESS-MATRIZ-F2", out.getvalue())

    def test_verificar_rechaza_adapter_sin_binario(self):
        with self.assertRaisesRegex(ValueError, "no tiene humo real"):
            harness.verificar("falso", ADAPTERS, correr=lambda cmd: _RESPUESTA)


class PrimitivaHeredadaTest(unittest.TestCase):
    """M-603: `verificado` exige primitiva propia; heredada de Harness no vale."""

    def test_adapter_real_pasa_y_doble_que_hereda_se_rechaza(self):
        for nombre in harness.adaptadores(ADAPTERS):
            mod = harness.cargar(ADAPTERS, nombre)
            estados = dict(harness.validar_matriz(mod, nombre))
            with self.subTest(adapter=nombre, caso="real"):
                self.assertEqual(set(estados), set(harness.CONOCIDAS))
            # Mismo nombre y matriz real, pero el crear devuelve la base: cada
            # primitiva esta heredada, asi que ninguna capacidad puede ser
            # `verificado`. Sin el candado este assertion no se dispara.
            heredado = types.SimpleNamespace(
                CAPACIDADES=estados,
                crear=lambda root, capacidades=None: harness.Harness(root, capacidades))
            with self.subTest(adapter=nombre, caso="heredado"):
                with self.assertRaisesRegex(
                        ValueError,
                        rf"{nombre}\.basica: verificado exige sobrescribir sesiones"):
                    harness.validar_matriz(heredado, nombre)

    def test_guard_de_opencode_es_pendiente_y_no_se_ejecuta(self):
        opencode = harness.cargar(ADAPTERS, "opencode")
        self.assertEqual(harness.validar_matriz(opencode, "opencode")[harness.GUARD],
                         {"estado": "pendiente", "ticket": "GUARD-PUERTO"})
        with tempfile.TemporaryDirectory() as root:
            h = opencode.crear(root)
            self.assertNotIn(harness.GUARD, h.capacidades)
            with self.assertRaises(harness.NoSoportado):
                h.instalar_guard(root)

    def test_matriz_plana_y_verificadas_son_la_pertenencia(self):
        self.assertIs(type(harness.matriz({}, "evidencia-test-real")), dict)
        for nombre in harness.adaptadores(ADAPTERS):
            mod = harness.cargar(ADAPTERS, nombre)
            with self.subTest(adapter=nombre):
                self.assertIsInstance(mod.CAPACIDADES, frozenset)
                self.assertEqual(mod.CAPACIDADES, harness.verificadas(mod.MATRIZ))
                self.assertEqual(set(mod.MATRIZ), set(harness.CONOCIDAS))


if __name__ == "__main__":
    unittest.main()
