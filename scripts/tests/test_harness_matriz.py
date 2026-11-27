"""Candados de HARNESS-MATRIZ (F1): matriz total, evidencia real y compuertas.

Todo corre sin binarios reales ni red: el humo se dobla y la compuerta de merge
se exercita con fuentes de puerto y adapters en memoria. Ningún gate se relaja:
los tests fallan si una capacidad nueva o modificada queda sin declarar.
"""
import copy
import io
import os
import re
import shutil
import sys
import tempfile
import types
import unittest
from contextlib import redirect_stderr, redirect_stdout
from unittest import mock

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
# D41: puerto idéntico en base y head; la misma firma (pendiente incluida) se
# muda de carpeta. Sin emparejar por renombre, la carpeta nueva parece adapter
# nuevo y todas sus capacidades se marcan modificadas.
PUERTO_RENOMBRE = '''
BASICA = "basica"
NUEVA = "nueva"
CONOCIDAS = frozenset({BASICA, NUEVA})
'''

_NUEVAS = (harness.ENTORNO, harness.PERMISOS_RESUME, harness.MODELO_POR_ROL,
           harness.CUOTA, harness.ANCLA_COMPACTACION)
_RESPUESTA = types.SimpleNamespace(stdout="codex-cli 0.171.0\n", stderr="", returncode=0)

# Foto de referencia (D-QT4, dueño M-2633). Toda capacidad que estuvo
# `pendiente` en F1, con el ticket que la tenia. La foto vive AQUI, en el test,
# como FRONTERA-NUCLEO guarda sus excepciones: la lista de pendientes solo
# puede achicarse (pendiente -> verificado), nunca al revés ni hacia otro
# ticket. Las cuatro de claude con ticket PARIDAD-CLAUDE ya se promovieron
# a `verificado` con prueba en runtime; el resto sigue pendiente del ticket.
_PROMOVIDAS_CAP = (harness.INTERRUMPIR, harness.PREGUNTAS, harness.BORRAR,
                   harness.LANZAR)
PROMOVIDAS = frozenset(("claude", cap) for cap in _PROMOVIDAS_CAP)
FOTO_PENDIENTES = {
    ("claude", harness.GUARD): "GUARD-PUERTO",
    ("codex", harness.INTERRUMPIR): "PARIDAD-CODEX",
    ("codex", harness.PREGUNTAS): "PARIDAD-CODEX",
    ("codex", harness.BORRAR): "PARIDAD-CODEX",
    ("codex", harness.GUARD): "GUARD-CODEX",
    ("opencode", harness.GUARD): "GUARD-PUERTO",
    **{(nombre, cap): "HARNESS-MATRIZ-F2"
       for nombre in ("claude", "codex", "ficticio", "opencode") for cap in _NUEVAS},
    **{("claude", cap): "PARIDAD-CLAUDE" for cap in _PROMOVIDAS_CAP},
}
# Decisión del dueño 2026-11-25 (M-1825, enmienda M-1827): `codex exec` corre
# por turno, sin app-server persistente; interrumpir un turno y leer preguntas
# pendientes requieren ese cliente. SOLO estas dos claves pueden pasar de
# `pendiente` a `no-soporta`; cualquier otra `no-soporta` sigue siendo rojo.
NO_SOPORTA_APROBADAS = {("codex", harness.INTERRUMPIR), ("codex", harness.PREGUNTAS)}


def chequear_foto(matrices):
    """Sube la foto: pendiente -> verificado (o no-soporta aprobada), nunca al revés.

    Lanza AssertionError ante cualquier pendiente nueva, cambio de ticket,
    retroceso de una promovida o promoción a un estado no permitido.
    """
    actuales = {(nombre, cap): reg["ticket"]
                for nombre, matriz in matrices.items()
                for cap, reg in matriz.items() if reg["estado"] == "pendiente"}
    nuevas = sorted(set(actuales) - set(FOTO_PENDIENTES))
    if nuevas:
        raise AssertionError(f"pendientes nuevas fuera de la foto: {nuevas}")
    retrocesos = sorted(k for k in PROMOVIDAS
                        if matrices[k[0]][k[1]]["estado"] != "verificado")
    if retrocesos:
        raise AssertionError(f"retroceso de verificado a pendiente: {retrocesos}")
    cambiadas = sorted(k for k, ticket in actuales.items()
                       if FOTO_PENDIENTES.get(k) != ticket)
    if cambiadas:
        raise AssertionError(f"ticket cambiado: {cambiadas}")
    aprobadas = {k for k in NO_SOPORTA_APROBADAS
                 if matrices[k[0]][k[1]]["estado"] == "no-soporta"}
    ilegales = sorted(k for k in FOTO_PENDIENTES
                      if k not in actuales and k not in PROMOVIDAS
                      and k not in aprobadas
                      and matrices[k[0]][k[1]]["estado"] != "verificado")
    if ilegales:
        raise AssertionError(f"pendiente promovida a estado invalido: {ilegales}")


class AsertoresHeredadosTest(unittest.TestCase):
    """Los asertos del candado original siguen vigentes, sin relajarse.

    El de claude.INTERRUMPIR se reescribió 1:1 a `verificado` (D-QT4): la foto
    de pendientes vive en FOTO_PENDIENTES y la sube FotoPendientesTest.
    """

    def test_asertores_originales_se_conservan(self):
        adapters = ADAPTERS
        self.assertEqual(harness.adaptadores(adapters),
                         ["claude", "codex", "ficticio", "opencode"])
        for nombre in harness.adaptadores(adapters):
            mod = harness.cargar(adapters, nombre)
            matriz = harness.validar_matriz(mod, nombre)
            self.assertEqual(set(matriz), set(harness.CONOCIDAS))
            self.assertTrue(all(v.get("ticket") for v in matriz.values()
                                if v["estado"] == "pendiente"))
        claude = harness.cargar(adapters, "claude").MATRIZ
        self.assertEqual(claude[harness.INTERRUMPIR]["estado"], "verificado")
        codex = harness.cargar(adapters, "codex").MATRIZ
        self.assertEqual(codex[harness.INTERRUMPIR]["estado"], "no-soporta")
        self.assertEqual(codex[harness.GUARD]["ticket"], "GUARD-CODEX")


def _modulo(registro):
    """Adapter ficticio con la matriz completa y un registro sobrescrito."""
    m = {cap: {"estado": "verificado", "fecha": "2026-11-22",
               "evidencia": "scripts/tests/test_harness_contrato.py::test"}
         for cap in harness.CONOCIDAS}
    m.update(registro)
    return types.SimpleNamespace(CAPACIDADES=m)


class MatrizTotalTest(unittest.TestCase):
    def test_matriz_total_y_pendientes_con_ticket(self):
        self.assertEqual(harness.adaptadores(ADAPTERS),
                         ["claude", "codex", "ficticio", "opencode"])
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
        # D-QT4: la foto de brechas ya no se fija aqui; vive en FOTO_PENDIENTES
        # y la comprueba FotoPendientesTest. Las cuatro de PARIDAD-CLAUDE pasaron
        # de pendiente a verificado con prueba en runtime (reemplazo 1:1).
        claude = harness.cargar(ADAPTERS, "claude").MATRIZ
        for cap in _PROMOVIDAS_CAP:
            self.assertEqual(claude[cap]["estado"], "verificado")

    def test_interrumpir_ya_no_es_pendiente_y_se_ejecuta(self):
        # Reemplazo 1:1 del viejo `assertNotIn(INTERRUMPIR, h.capacidades)`.
        with tempfile.TemporaryDirectory() as root:
            h = harness.cargar(ADAPTERS, "claude").crear(root)
            self.assertIn(harness.INTERRUMPIR, h.capacidades)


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

    def test_renombrado_puro_no_exige(self):
        # D41 candado 1: `falso` -> `ficticio`, misma firma; `claude` arrastra
        # la misma brecha en base y head. Sin el emparejamiento lanza.
        self.assertIsNone(harness.exigir_capacidades_nuevas(
            PUERTO_RENOMBRE, PUERTO_RENOMBRE,
            {"ficticio": ADAPTER_PENDIENTE, "claude": ADAPTER_PENDIENTE},
            {"falso": ADAPTER_PENDIENTE, "claude": ADAPTER_PENDIENTE},
            {"ficticio": "falso"}))

    def test_adapter_nuevo_de_verdad_sigue_exigiendo(self):
        # D41 candado 2 (no regresión): no hay desaparecido, así que el emparejo
        # no se aplica; la capacidad pendiente del nuevo sigue nombrándose.
        with self.assertRaises(ValueError) as ctx:
            harness.exigir_capacidades_nuevas(
                PUERTO_RENOMBRE, PUERTO_RENOMBRE,
                {"claude": ADAPTER_PENDIENTE, "nuevo": ADAPTER_PENDIENTE},
                {"claude": ADAPTER_PENDIENTE})
        mensaje = str(ctx.exception)
        self.assertIn("nuevo", mensaje)
        self.assertIn("nueva", mensaje)

    def test_renombrado_que_cambia_capacidad_exige_solo_esa(self):
        # D41 candado 3: emparejado, pero `historial` pasa a pendiente. Debe
        # nombrar `historial` y no arrastrar `basica` (que quedó verificado).
        with self.assertRaises(ValueError) as ctx:
            harness.exigir_capacidades_nuevas(
                PUERTO_BASE, PUERTO_BASE,
                {"ficticio": ADAPTER_HEAD_MODIFICADO},
                {"falso": ADAPTER_BASE_OK},
                {"ficticio": "falso"})
        mensaje = str(ctx.exception)
        self.assertIn("historial", mensaje)
        self.assertNotIn("basica", mensaje)


class CliTest(unittest.TestCase):
    def test_matriz_imprime_los_cuatro_adapters(self):
        out = io.StringIO()
        with redirect_stdout(out):
            rc = harness.main(["matriz"])
        texto = out.getvalue()
        self.assertEqual(rc, 0)
        self.assertIn("capacidad | claude | codex | ficticio | opencode", texto)
        self.assertIn("no-soporta", texto)
        self.assertIn("pendiente GUARD-PUERTO", texto)
        self.assertIn("pendiente HARNESS-MATRIZ-F2", texto)

    def test_verificar_humo_con_doble(self):
        out = io.StringIO()
        with redirect_stdout(out):
            rc = harness.verificar("codex", ADAPTERS, correr=lambda cmd: _RESPUESTA,
                                   humo=lambda *a, **kw: {})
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
            rc = harness.verificar("opencode", ADAPTERS, correr=lambda cmd: fallo,
                                   humo=lambda *a, **kw: {})
        self.assertEqual(rc, 1)
        self.assertIn("estado: pendiente HARNESS-MATRIZ-F2", out.getvalue())

    def test_verificar_rechaza_adapter_sin_binario(self):
        with self.assertRaisesRegex(ValueError, "no tiene humo real"):
            harness.verificar("ficticio", ADAPTERS, correr=lambda cmd: _RESPUESTA,
                              humo=lambda *a, **kw: {})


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


class FotoPendientesTest(unittest.TestCase):
    """D-QT4: la lista de pendientes solo achica, y el retroceso la rompe.

    `test_pendientes_solo_achican` es el candado del candado: con el código
    anterior (las cuatro de claude todavia `pendiente PARIDAD-CLAUDE`) falla.
    """

    def _matrices(self):
        return {nombre: harness.validar_matriz(harness.cargar(ADAPTERS, nombre), nombre)
                for nombre in harness.adaptadores(ADAPTERS)}

    def test_pendientes_solo_achican(self):
        matrices = self._matrices()
        chequear_foto(matrices)
        self.assertEqual(
            set(PROMOVIDAS),
            {k for k in PROMOVIDAS if matrices[k[0]][k[1]]["estado"] == "verificado"},
            "toda capacidad promovida debe quedar verificado")

    def test_verificado_promovido_tiene_prueba_en_runtime(self):
        for adapter, cap in sorted(PROMOVIDAS):
            reg = harness.cargar(ADAPTERS, adapter).MATRIZ[cap]
            self.assertEqual(reg["estado"], "verificado")
            evidencia = reg["evidencia"]
            self.assertRegex(evidencia, r"\d+\.\d+\.\d+",
                             f"{adapter}.{cap}: sin version real del binario")
            prueba = re.search(r"(scripts/tests/[A-Za-z0-9_./]+\.py)", evidencia)
            self.assertIsNotNone(prueba, f"{adapter}.{cap}: sin prueba en runtime")
            self.assertTrue(os.path.isfile(os.path.join(ROOT, prueba.group(1))),
                            f"{adapter}.{cap}: la prueba citada no existe")

    def test_candado_del_candado_detecta_retrocesos(self):
        base = self._matrices()
        # Una promovida vuelve a pendiente del MISMO ticket: retroceso.
        m = copy.deepcopy(base)
        m["claude"][harness.INTERRUMPIR] = {"estado": "pendiente", "ticket": "PARIDAD-CLAUDE"}
        with self.assertRaisesRegex(AssertionError, "retroceso"):
            chequear_foto(m)
        # Una promovida muda a OTRO ticket: tampoco.
        m = copy.deepcopy(base)
        m["claude"][harness.LANZAR] = {"estado": "pendiente", "ticket": "GUARD-PUERTO"}
        with self.assertRaisesRegex(AssertionError, "retroceso"):
            chequear_foto(m)
        # Una pendiente existente cambia de ticket.
        m = copy.deepcopy(base)
        m["codex"][harness.GUARD] = {"estado": "pendiente", "ticket": "OTRO-TICKET"}
        with self.assertRaisesRegex(AssertionError, "ticket cambiado"):
            chequear_foto(m)
        # Una verificada se declara pendiente: pendiente nueva fuera de la foto.
        m = copy.deepcopy(base)
        m["claude"][harness.BASICA] = {"estado": "pendiente", "ticket": "PARIDAD-CLAUDE"}
        with self.assertRaisesRegex(AssertionError, "pendientes nuevas"):
            chequear_foto(m)

    def test_no_soporta_fuera_de_la_lista_aprobada_sigue_rojo(self):
        base = self._matrices()
        # M-1827: la enmienda cubre SOLO las dos de codex aprobadas por el dueño.
        # Un `no-soporta` en cualquier otra clave de la foto sigue siendo rojo.
        for adapter, cap in (("codex", harness.GUARD), ("codex", harness.BORRAR)):
            with self.subTest(adapter=adapter, cap=cap):
                m = copy.deepcopy(base)
                m[adapter][cap] = {"estado": "no-soporta", "motivo": "motivo de prueba"}
                with self.assertRaisesRegex(AssertionError, "estado invalido"):
                    chequear_foto(m)


class OpencodeRespaldoSinPathTest(unittest.TestCase):
    """Candado 2 (FONDO-UNICO f1r3, M-217): el adapter opencode resuelve su
    binario sin depender del PATH del plist del fondo.

    Con `shutil.which` doblado a None (PATH sin `.opencode/bin`), `_bin()` y
    `lanzar()` igual resuelven el respaldo `~/.opencode/bin/opencode`.
    Determinista, sin procesos: `lanzar_proceso` se dobla y solo se captura
    el argv.
    """

    def test_bin_respaldo_sin_which(self):
        opencode = harness.cargar(ADAPTERS, "opencode")
        esperado = os.path.expanduser("~/.opencode/bin/opencode")
        with mock.patch.object(opencode.shutil, "which", return_value=None):
            self.assertEqual(opencode._bin(), esperado)

    def test_lanzar_usa_respaldo_sin_which(self):
        opencode = harness.cargar(ADAPTERS, "opencode")
        esperado = os.path.expanduser("~/.opencode/bin/opencode")
        with tempfile.TemporaryDirectory() as root:
            h = opencode.crear(root)
            pedido = {"titulo": "T-1", "prompt": "haz T-1", "directorio": root}
            cmds = []

            def falso_lanzar(pedido, cmd, leer_sid):
                cmds.append(cmd)
                return "ses_abc"

            with mock.patch.object(opencode.shutil, "which", return_value=None), \
                 mock.patch.object(opencode.puerto, "lanzar_proceso",
                                   side_effect=falso_lanzar):
                sid = h.lanzar(pedido)
        self.assertEqual(sid, "ses_abc")
        self.assertEqual(cmds[0][0], esperado)


class EvidenciaF2Test(unittest.TestCase):
    """F2: `verificado` se lee de la gestion, nunca se declara en el codigo."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.gestion = self.tmp.name

    def _fila(self, cap, resultado="ok", version="v1", fecha="2026-11-25"):
        return {"fecha": fecha, "harness": "codex", "version": version,
                "capacidad": cap, "resultado": resultado, "salida": "extracto"}

    def test_guarda_y_lee_la_evidencia(self):
        ruta = harness.escribir_evidencia(self._fila(harness.LANZAR), self.gestion)
        self.assertTrue(ruta.endswith("/.sesiones/harness-verificacion.jsonl"))
        filas = harness.leer_evidencia(self.gestion)
        self.assertEqual(len(filas), 1)
        self.assertEqual(filas[0]["capacidad"], harness.LANZAR)
        self.assertEqual(filas[0]["resultado"], "ok")

    def test_sin_evidencia_nada_es_verificado(self):
        mod = harness.cargar(ADAPTERS, "codex")
        estados = harness.matriz_efectiva(mod, "codex", self.gestion, version="v1")
        self.assertEqual(estados[harness.LANZAR], {"estado": "pendiente",
                                                   "ticket": "HARNESS-MATRIZ-F2"})
        # Los no-soporta declarados se conservan.
        self.assertEqual(estados[harness.INTERRUMPIR]["estado"], "no-soporta")

    def test_solo_la_version_actual_acepta_la_evidencia(self):
        for cap in (harness.LANZAR, harness.BASICA):
            harness.escribir_evidencia(self._fila(cap), self.gestion)
        mod = harness.cargar(ADAPTERS, "codex")
        self.assertEqual(harness.matriz_efectiva(
            mod, "codex", self.gestion, "v1")[harness.LANZAR]["estado"], "verificado")
        self.assertEqual(harness.matriz_efectiva(
            mod, "codex", self.gestion, "v2")[harness.LANZAR]["estado"], "pendiente")

    def test_cambio_de_version_baja_a_pendiente_y_reverifica(self):
        for cap in (harness.LANZAR, harness.BASICA):
            harness.escribir_evidencia(self._fila(cap), self.gestion)
        respuesta = types.SimpleNamespace(stdout="codex-cli 0.172.0\n", stderr="", returncode=0)
        resultado = {cap: {"resultado": "ok", "salida": "sid/A"}
                     for cap in harness.HUMO_CAPACIDADES}
        rc = harness.verificar_si_cambio(
            "codex", ADAPTERS, gestion=self.gestion, correr=lambda cmd: respuesta,
            humo=lambda *a, **kw: resultado)
        self.assertEqual(rc, 0)
        filas = harness.leer_evidencia(self.gestion)
        self.assertEqual({f["version"] for f in filas}, {"v1", "codex-cli 0.172.0"})
        estados = harness.matriz_efectiva(
            harness.cargar(ADAPTERS, "codex"), "codex", self.gestion,
            "codex-cli 0.172.0")
        self.assertEqual(estados[harness.LANZAR]["estado"], "verificado")
        # Sin cambio de version no consume cuota ni escribe.
        self.assertIsNone(harness.verificar_si_cambio(
            "codex", ADAPTERS, gestion=self.gestion, correr=lambda cmd: respuesta,
            humo=lambda *a, **kw: self.fail("no debio reverificar")))

    def test_cuota_agotada_falla_visible_y_no_escribe_verificado(self):
        agotada = types.SimpleNamespace(stdout="", stderr="usage limit reached", returncode=1)
        err = io.StringIO()
        with redirect_stderr(err):
            rc = harness.verificar("codex", ADAPTERS, gestion=self.gestion,
                                   correr=lambda cmd: agotada,
                                   humo=lambda *a, **kw: self.fail("sin humo sin cuota"))
        self.assertEqual(rc, 1)
        self.assertIn("cuota agotada", err.getvalue())
        self.assertEqual(harness.leer_evidencia(self.gestion), [])

    def test_una_fila_por_capacidad_y_fallo_baja_a_pendiente(self):
        respuesta = types.SimpleNamespace(stdout="codex-cli 0.171.0\n", stderr="", returncode=0)
        fallo = {cap: {"resultado": "ok", "salida": "sid/A"}
                 for cap in harness.HUMO_CAPACIDADES}
        fallo[harness.BASICA] = {"resultado": "fallo", "salida": "boom"}
        with redirect_stdout(io.StringIO()):
            rc = harness.verificar("codex", ADAPTERS, gestion=self.gestion,
                                   correr=lambda cmd: respuesta,
                                   humo=lambda *a, **kw: fallo)
        self.assertEqual(rc, 1)
        filas = harness.leer_evidencia(self.gestion)
        self.assertEqual(len(filas), len(harness.HUMO_CAPACIDADES))
        self.assertEqual(
            [f["capacidad"] for f in filas if f["resultado"] == "fallo"],
            [harness.BASICA])
        estados = harness.matriz_efectiva(
            harness.cargar(ADAPTERS, "codex"), "codex", self.gestion,
            "codex-cli 0.171.0")
        self.assertEqual(estados[harness.BASICA]["estado"], "pendiente")


class InterrumpirOpenCodeTest(unittest.TestCase):
    """M-2445: `session.interrupt` con exito sin `data` no es un KeyError."""

    def test_api_devuelve_exito_sin_campo_data(self):
        import pm_sessions
        sin_data = types.SimpleNamespace(stdout='{"sessionID": "ses_x"}',
                                         stderr="", returncode=0)
        with mock.patch.object(pm_sessions.subprocess, "run", return_value=sin_data):
            self.assertIsNone(pm_sessions.api("binario", "session.interrupt", "ses_x"))

    def test_adapter_registra_idle_interrumpida(self):
        mod = harness.cargar(ADAPTERS, "opencode")
        with tempfile.TemporaryDirectory() as root:
            h = mod.crear(root)
            resultados = h._humo_interrumpir(
                "ses_x", api=lambda op, sid: None,
                estado=lambda sid: {"estado": "inactiva"},
                turno=lambda sid: {"outcome": "interrupted"})
        self.assertEqual(resultados, {"api_sin_keyerror": True,
                                      "idle_interrumpida": True})

    def test_keyerror_distinto_de_data_sigue_siendo_fallo(self):
        mod = harness.cargar(ADAPTERS, "opencode")
        with tempfile.TemporaryDirectory() as root:
            h = mod.crear(root)
            estado = lambda sid: {"estado": "inactiva"}
            turno = lambda sid: {"outcome": "interrupted"}
            with self.assertRaises(KeyError):
                h._humo_interrumpir(
                    "ses_x", api=lambda op, sid: (_ for _ in ()).throw(KeyError("otro")),
                    estado=estado, turno=turno)
            # Sin `data` la llamada es un exito (devuelve None) y se acredita.
            resultados = h._humo_interrumpir(
                "ses_x", api=lambda op, sid: None, estado=estado, turno=turno)
        self.assertTrue(resultados["api_sin_keyerror"])
        self.assertTrue(resultados["idle_interrumpida"])

    def test_adapter_tolera_keyerror_data_de_pm_sessions(self):
        mod = harness.cargar(ADAPTERS, "opencode")
        with tempfile.TemporaryDirectory() as root:
            h = mod.crear(root)
            with mock.patch.object(mod.pm_sessions, "api",
                                   side_effect=KeyError("data")):
                self.assertIsNone(h._api("session.interrupt", "ses_x"))


if __name__ == "__main__":
    unittest.main()
