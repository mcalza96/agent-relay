"""DREAM-F2: firmas de fricción deterministas (sin LLM).

Fixtures por detector, caso positivo y caso negativo. Cada detector es puro:
misma entrada -> misma salida, y la clave nunca lleva la sesión.
"""
import gzip
import hashlib
import json
import os
import sqlite3
import sys
import tempfile
import unittest

HERE = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
import core.session_archive as archivo_sesiones  # noqa: E402
import core.signatures as firmas  # noqa: E402
import observe.dream as dream  # noqa: E402

T0 = 1795019000000


def _datos_fila(datos):
    """El `data` de una fila del gz como dict; None si la fila no es JSON válido."""
    if isinstance(datos, str):
        try:
            return json.loads(datos)
        except ValueError:
            return None
    return datos


def _shell(cmd, salida="", exit=0, t0=T0, t1=None):
    return {"type": "tool", "id": f"call_{t0}", "name": "bash",
            "state": {"status": "completed", "input": {"command": cmd},
                      "content": [{"type": "text", "text": salida}],
                      "metadata": {"exit": exit} if exit is not None else {}},
            "time": {"created": t0, "completed": t1 or t0}}


def _ev(cmd, salida="", exit=0):
    """Evento tal como lo ve un detector (vía el helper de archivo_sesiones)."""
    return archivo_sesiones._evento("bash", _shell(cmd, salida, exit))


class RepeticionTest(unittest.TestCase):
    def test_positivo_misma_accion_y_observacion_x3(self):
        ev = [_ev("pytest /tmp/x/.scrum-worktrees/costos/T1--a/cotizacionTab.py",
                  salida="FAILED", exit=1) for _ in range(3)]
        out = firmas.repeticion(ev)
        self.assertEqual(len(out), 1)
        f = out[0]
        self.assertEqual(f["clase"], "repeticion")
        self.assertEqual(f["n"], 3)
        obs = hashlib.sha1(b"FAILED").hexdigest()[:8]
        self.assertEqual(f["clave"], f"pytest <wt> obs:{obs}")
        self.assertNotIn("T1--a", f["clave"])

    def test_negativo_bajo_umbral(self):
        ev = [_ev("pytest a.py", salida="FAILED", exit=1) for _ in range(2)]
        self.assertEqual(firmas.repeticion(ev), [])

    def test_negativo_misma_accion_distinta_observacion(self):
        ev = [_ev("pytest a.py", salida=f"FAILED {i}", exit=1) for i in range(3)]
        self.assertEqual(firmas.repeticion(ev), [])


class ErrorHerramientaTest(unittest.TestCase):
    CMD = "python3 scripts/dev_worktree.py entregar --pedido X --commit abc"

    def _tool_ev(self, nombre, comando, salida="", exit=None, error=""):
        return {"comando": comando, "salida": salida, "exit": exit,
                "herramienta": nombre, "error": error}

    def test_positivo_uso_absorbe_uso_cli(self):
        ev = [self._tool_ev("shell", self.CMD,
                            salida="error: unrecognized arguments: --pedido",
                            exit=2)]
        out = firmas.error_herramienta(ev)
        self.assertEqual(len(out), 1)
        self.assertEqual(out[0]["clase"], "error_herramienta")
        self.assertEqual(out[0]["clave"], "dev_worktree.py entregar:uso")
        self.assertEqual(out[0]["n"], 1)

    def test_positivo_edit_oldstring(self):
        ev = [self._tool_ev(
            "edit", "edit {...}",
            error="Could not find oldString in /tmp/x.py")]
        out = firmas.error_herramienta(ev)
        self.assertEqual(len(out), 1)
        self.assertEqual(out[0]["clave"], "edit:oldString")

    def test_negativo_exit_no_cero_sin_error_ni_uso(self):
        ev = [self._tool_ev("shell", "pytest a.py",
                            salida="1 failed", exit=1)]
        self.assertEqual(firmas.error_herramienta(ev), [])

    def test_negativo_exit_cero(self):
        ev = [self._tool_ev("shell", self.CMD,
                            salida="usage: dev_worktree.py ...", exit=0)]
        self.assertEqual(firmas.error_herramienta(ev), [])

    def test_positivo_bloqueo_shell_da_tipo_bloqueo(self):
        ev = [self._tool_ev("shell", "sleep 45",
                            error="bloqueado: sleep-umbral (sleep 45 > 5)")]
        out = firmas.error_herramienta(ev)
        self.assertEqual(out[0]["clave"], "sleep 45:bloqueo-sleep-umbral")


class ErrorTurnoTest(unittest.TestCase):
    def test_positivo_cuota_agrupa_por_tipo(self):
        out = firmas.error_turno(["provider.go-limit", "provider.go-limit",
                                  "aborted"])
        self.assertEqual(
            out, [{"clase": "error_turno", "clave": "aborted",
                   "n": 1, "evidencia": []},
                  {"clase": "error_turno", "clave": "provider.go-limit",
                   "n": 2, "evidencia": []}])

    def test_negativo_sin_errores(self):
        self.assertEqual(firmas.error_turno([]), [])
        self.assertEqual(firmas.error_turno(None), [])


class EsperaFueraDeRepeticionTest(unittest.TestCase):
    def test_sondeo_no_da_firma_aunque_repita(self):
        for cmd in ("true", "echo listo", "ps -p 123", "sleep 45"):
            ev = [_ev(cmd, salida="x", exit=0) for _ in range(4)]
            self.assertEqual(firmas.repeticion(ev), [], cmd)

    def test_comando_real_sigue_dando_firma(self):
        ev = [_ev("pytest a.py", salida="FAILED", exit=1) for _ in range(3)]
        out = firmas.repeticion(ev)
        self.assertEqual(len(out), 1)
        self.assertEqual(out[0]["n"], 3)


class BloqueoGuardTest(unittest.TestCase):
    LOG = ('2026-11-18T10:00:00 ses_a "sleep 30; cat out" sleep-umbral detalle\n'
           '2026-11-18T10:01:00 ses_a "sleep 60" sleep-umbral detalle\n'
           '2026-11-18T10:02:00 ses_b "sleep 30; cat out" sleep-umbral detalle\n'
           '2026-11-18T10:03:00 ses_a "sleep 30 &" segundo-plano detalle\n')

    def test_positivo_lineas_de_la_sesion_sin_segundo_plano(self):
        out = firmas.bloqueo_guard(self.LOG, "ses_a")
        self.assertEqual(len(out), 1)
        f = out[0]
        self.assertEqual(f["clase"], "bloqueo_guard")
        self.assertEqual(f["clave"], "sleep-umbral")
        self.assertEqual(f["n"], 2)
        self.assertEqual(f["evidencia"], ["sleep 30; cat out", "sleep 60"])

    def test_negativo_otra_sesion(self):
        self.assertEqual(firmas.bloqueo_guard(self.LOG, "ses_z"), [])

    def test_negativo_solo_segundo_plano(self):
        log = '2026-11-18T10:03:00 ses_a "sleep 30 &" segundo-plano detalle\n'
        self.assertEqual(firmas.bloqueo_guard(log, "ses_a"), [])

    def test_negativo_regla_segundo_plano_sin_ampersand(self):
        log = ('2026-11-18T18:57:45.979Z ses_a "cd '
               '/Users/mcalzadilla/.scrum-worktrees/agent-relay/'
               'DREAM-F2--PM-calidad--20261118155414-44110 '
               '&& python3 -m unittest dis" segundo-plano\n')
        self.assertEqual(firmas.bloqueo_guard(log, "ses_a"), [])


class ClaveReglaTest(unittest.TestCase):
    """DREAM-F2b: la clave es la regla del guard, no el comando entero."""

    def test_candado_misma_regla_comandos_distintos_una_firma(self):
        log = ('2026-11-18T10:00:00 ses_a "sleep 30; cat out" sleep-umbral d\n'
               '2026-11-18T10:01:00 ses_a "sleep 60" sleep-umbral d\n')
        out = firmas.bloqueo_guard(log, "ses_a")
        self.assertEqual(len(out), 1)
        self.assertEqual(out[0]["clave"], "sleep-umbral")
        self.assertEqual(out[0]["n"], 2)
        self.assertEqual(out[0]["evidencia"],
                         ["sleep 30; cat out", "sleep 60"])

    def test_candado_regla_fuera_de_catalogo_no_agrega(self):
        # DREAM-PARSER: 'import' no lo emite el guard (venía de líneas
        # viejas cortadas en la primera comilla). Sin firma, sin agregación.
        log = ('2026-11-18T10:00:00 ses_a "import os" import d\n'
               '2026-11-18T10:01:00 ses_a "import python3 -c pass" import d\n')
        self.assertEqual(firmas.bloqueo_guard(log, "ses_a"), [])
        self.assertEqual(firmas.bloqueo_no_parsean(log, "ses_a"), 2)

    def test_patron_vs_instancia_agregacion(self):
        """Mismo patrón relanzado no duplica firma; instancias sí cuentan.

        Dos sesiones con la misma regla y comandos distintos agregan en
        UNA firma (n=4, devs=2, punto crítico) vía `dream._agregar`.
        """
        filas = [
            {"gen_ai.conversation.id": "ses_a", "ticket": "T1",
             "archivo": "a.gz",
             "firmas": firmas.bloqueo_guard(
                 '2026-11-18T10:00:00 ses_a "sleep 30" sleep-umbral d\n'
                 '2026-11-18T10:01:00 ses_a "sleep 31" sleep-umbral d\n',
                 "ses_a")},
            {"gen_ai.conversation.id": "ses_b", "ticket": "T1",
             "archivo": "b.gz",
             "firmas": firmas.bloqueo_guard(
                 '2026-11-18T10:00:00 ses_b "sleep 30" sleep-umbral d\n'
                 '2026-11-18T10:01:00 ses_b "sleep 32" sleep-umbral d\n',
                 "ses_b")},
        ]
        agregadas = dream._agregar(filas)
        self.assertEqual(len(agregadas), 1)
        f = agregadas[0]
        self.assertEqual((f["clase"], f["clave"]),
                         ("bloqueo_guard", "sleep-umbral"))
        self.assertEqual(f["n"], 4)
        self.assertEqual(f["devs"], 2)
        self.assertTrue(f["punto_critico"])


class CatalogoReglasTest(unittest.TestCase):
    """DREAM-PARSER: parser con escapes + catálogo único de reglas.

    Rojo sin el cambio (verificado contra el firmas.py de la base):
    la línea vieja da firma 'import', la escapada no parsea (corta en
    la `\"`) y la regla inventada da firma.
    """

    LINEA_VIEJA = ('2026-11-18T15:36:36.665Z ses_e10b44900ffe0ksUSybTH9Z5OZ "python3 -c " '
                   "import sys, unittest from unittest.mock import patch sys.path.insert(0, 'scripts') "
                   'sys.path.insert(0, \'scri" segundo-plano')
    LINEA_ESCAPADA = ('2026-11-19T01:00:00Z ses_nueva '
                      '"python3 -c \'print(\\"hola\\")\'" sleep-umbral detalle')

    def test_candado_linea_vieja_no_genera_import(self):
        sid = "ses_e10b44900ffe0ksUSybTH9Z5OZ"
        self.assertEqual(firmas.bloqueo_guard(self.LINEA_VIEJA, sid), [])
        self.assertEqual(firmas.bloqueo_no_parsean(self.LINEA_VIEJA, sid), 1)

    def test_candado_linea_escapada_actual_parsea_pero_una_sola_no_da_firma(self):
        sid, cmd, regla = firmas._linea_bloqueo(self.LINEA_ESCAPADA)
        self.assertEqual(sid, "ses_nueva")
        self.assertEqual(regla, "sleep-umbral")
        self.assertEqual(cmd, "python3 -c 'print(\"hola\")'")
        # Una sola línea es primera vez (la cuenta bloqueo_primera_vez).
        self.assertEqual(firmas.bloqueo_guard(self.LINEA_ESCAPADA,
                                              "ses_nueva"), [])
        self.assertEqual(firmas.bloqueo_primera_vez(self.LINEA_ESCAPADA,
                                                    "ses_nueva"), 1)
        doble = (self.LINEA_ESCAPADA + "\n"
                 + self.LINEA_ESCAPADA.replace("01:00:00", "01:01:00"))
        out = firmas.bloqueo_guard(doble, "ses_nueva")
        self.assertEqual(len(out), 1)
        self.assertEqual(out[0]["n"], 2)

    def test_candado_regla_fuera_de_catalogo_no_genera_firma(self):
        log = ('2026-11-19T01:00:00Z ses_a "hace algo" regla-inventada d\n')
        self.assertEqual(firmas.bloqueo_guard(log, "ses_a"), [])
        self.assertEqual(firmas.bloqueo_no_parsean(log, "ses_a"), 1)


class BloqueoPrimeraVezTest(unittest.TestCase):
    LOG1 = '2026-11-18T10:00:00 ses_a "sleep 30" sleep-umbral d\n'
    LOG2 = ('2026-11-18T10:00:00 ses_a "sleep 30" sleep-umbral d\n'
            '2026-11-18T10:01:00 ses_a "sleep 60" sleep-umbral d\n')

    def test_una_sola_linea_no_da_firma_pero_cuenta_primera_vez(self):
        self.assertEqual(firmas.bloqueo_guard(self.LOG1, "ses_a"), [])
        self.assertEqual(firmas.bloqueo_primera_vez(self.LOG1, "ses_a"), 1)

    def test_dos_lineas_dan_firma_y_no_primera_vez(self):
        out = firmas.bloqueo_guard(self.LOG2, "ses_a")
        self.assertEqual(len(out), 1)
        self.assertEqual(out[0]["n"], 2)
        self.assertEqual(firmas.bloqueo_primera_vez(self.LOG2, "ses_a"), 0)

    def test_sin_lineas_ni_firma_ni_primera_vez(self):
        self.assertEqual(firmas.bloqueo_primera_vez("", "ses_a"), 0)


class CompactacionTest(unittest.TestCase):
    def test_positivo_dos_compactions(self):
        out = firmas.compactacion([{"tipo": "compaction"}, {"tipo": "compaction"}])
        self.assertEqual(out, [{"clase": "compactacion", "clave": "compaction",
                                "n": 2, "evidencia": []}])

    def test_negativo_sin_compactions(self):
        self.assertEqual(firmas.compactacion([{"tipo": "assistant"}]), [])
        self.assertEqual(firmas.compactacion(0), [])


class HookMetricasTest(unittest.TestCase):
    """T2: metricas() llena firmas y se re-calculan desde el .gz."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.gestion = os.path.join(self.tmp.name, "gestion")
        os.makedirs(os.path.join(self.gestion, "inbox"), exist_ok=True)
        self.db = sqlite3.connect(":memory:")
        self.db.executescript(
            "create table session_v2 (id text, parent_id text, title text, directory text,"
            " time_created int, time_updated int, model text);"
            "create table session_message (id text, session_id text, type text, seq int,"
            " time_created int, time_updated int, data text);")
        self.db.execute("insert into session_v2 values (?,?,?,?,?,?,?)",
                        ("ses_r", None, "dev T2 [T2--x]",
                         "/tmp/x/.scrum-worktrees/costos/T2--PM-a--1", T0, T0, None))
        self.db.execute("insert into session_message values (?,?,?,?,?,?,?)",
                        ("m0", "ses_r", "user", 0, T0, T0,
                         json.dumps({"text": "TO: dev T2 haz esto"})))
        for i in range(3):
            self.db.execute("insert into session_message values (?,?,?,?,?,?,?)",
                            ("m%d" % (i + 1), "ses_r", "assistant", i + 1,
                             T0 + i, T0 + i, json.dumps({
                                 "time": {"created": T0 + i}, "model": {"id": "m1"},
                                 "content": [_shell("pytest a.py", salida="FAILED",
                                                    exit=1, t0=T0 + i)],
                                 "tokens": {}})))
        self.db.execute("insert into session_message values (?,?,?,?,?,?,?)",
                        ("m4", "ses_r", "compaction", 4, T0 + 9, T0 + 9, json.dumps({})))
        self.db.commit()

    def tearDown(self):
        self.db.close()
        self.tmp.cleanup()

    def _neutral(self):
        """Dato neutral que el puerto entrega al núcleo (sin consultar la base aquí)."""
        mensajes = [{"tipo": "user", "data": {"text": "TO: dev T2 haz esto"}}]
        for i in range(3):
            mensajes.append({"tipo": "assistant", "data": {
                "time": {"created": T0 + i}, "model": {"id": "m1"},
                "content": [_shell("pytest a.py", salida="FAILED", exit=1, t0=T0 + i)],
                "tokens": {}}})
        mensajes.append({"tipo": "compaction", "data": {}})
        return {"id": "ses_r", "sesion": {
            "id": "ses_r", "parent_id": None, "titulo": "dev T2 [T2--x]",
            "directorio": "/tmp/x/.scrum-worktrees/costos/T2--PM-a--1",
            "time_created": T0, "time_updated": T0, "model": None},
            "mensajes": mensajes}

    def test_metricas_llena_repeticion_y_compactacion(self):
        fila = archivo_sesiones.metricas(self._neutral())
        clases = sorted(f["clase"] for f in fila["firmas"])
        self.assertEqual(clases, ["compactacion", "repeticion"])
        rep = next(f for f in fila["firmas"] if f["clase"] == "repeticion")
        self.assertEqual(rep["n"], 3)
        self.assertNotIn("ses_r", rep["clave"])

    def test_firmas_recalculables_desde_el_gz(self):
        fila = archivo_sesiones.archivar(self._neutral(), self.gestion, "ses_r")
        with gzip.open(os.path.join(self.gestion, fila["archivo"]), "rt",
                       encoding="utf-8") as gz:
            lineas = [json.loads(line) for line in gz]
        eventos, compactados = [], 0
        for l in lineas:
            if l["tabla"] != "session_message":
                continue
            m = l["fila"]
            if m["type"] == "compaction":
                compactados += 1
            elif m["type"] == "assistant":
                datos = _datos_fila(m["data"])
                if datos is None:
                    continue
                if not isinstance(datos, dict):
                    continue
                for p in archivo_sesiones._partes_tool(datos):
                    eventos.append(archivo_sesiones._evento(
                        archivo_sesiones._nombre_herramienta(p), p))
        recalc = (firmas.repeticion(eventos)
                   + firmas.error_herramienta(eventos)
                   + firmas.error_turno([])
                   + firmas.compactacion(compactados))
        self.assertEqual(recalc, fila["firmas"])


if __name__ == "__main__":
    unittest.main()
