"""DEV-TOKENS: `observa devs` mide por pedido dónde gasta un dev.

Base doble con la base real de lectura (sqlite con el esquema nuevo de
opencode: `session`/`message`/`part`): un pedido con 3 `read` completos del
mismo archivo y otro con 2 corridas de tests. `observa devs` atribuye bytes,
relecturas y corridas al pedido correcto; el costo acumulado es
bytes × (N - k); un harness sin lector sale «sin datos», no cero; la
pantalla pesa ≤2 KB. Cada test es rojo sin el cambio (verificado por
saboteo: sin `observa_devs`, sin `detalle_sesion` o con costo plano
`bytes × N` fallan).
"""
import json
import os
import sqlite3
import sys
import tempfile
import unittest
from unittest import mock

HERE = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
SCRIPTS = os.path.join(HERE, "..")
ADAPTERS = os.path.join(HERE, "..", "..", "adapters")
import harness as puerto  # noqa: E402
import observe.observe as observa_mod  # noqa: E402 (despacho `dream observa`)
import observe.observe_devs as devs_mod  # noqa: E402 (módulo propio R5)

ARCHIVO = "/repo/src/app.py"


def _base_nueva(path: str) -> None:
    """Esquema mínimo de lectura del adapter (tablas nuevas de opencode)."""
    db = sqlite3.connect(path)
    db.executescript(
        "create table session (id text primary key, tokens_input integer,"
        " tokens_output integer, tokens_reasoning integer,"
        " tokens_cache_read integer);"
        "create table message (id text primary key, session_id text not null,"
        " time_created integer not null, time_updated integer not null,"
        " data text not null);"
        "create table part (id text primary key, message_id text not null,"
        " session_id text not null, time_created integer not null,"
        " time_updated integer not null, data text not null);")
    db.commit()
    db.close()


def _base_vieja(path: str) -> None:
    """Espejo viejo (`session_v2`/`session_message`, lo que escribe `run`)."""
    db = sqlite3.connect(path)
    db.executescript(
        "create table session_v2 (id text primary key, tokens_input integer,"
        " tokens_output integer, tokens_reasoning integer,"
        " tokens_cache_read integer);"
        "create table session_message (id text primary key, session_id text,"
        " type text, time_created integer, time_updated integer,"
        " data text);")
    db.commit()
    db.close()


def _turno(db, sid: str, mid: str, k: int, total: int, entrada: int = 0,
           cache: int = 0, salida: int = 0, razon: int = 0) -> None:
    db.execute("insert into message values (?,?,?,?,?)",
               (mid, sid, 1000 * k, 1000 * k + 500, json.dumps({
                   "role": "assistant",
                   "tokens": {"total": total, "input": entrada, "output": salida,
                              "reasoning": razon,
                              "cache": {"write": 0, "read": cache}}})))


def _tool(db, sid: str, mid: str, pid: str, tool: str, entrada: dict,
          salida: str) -> None:
    db.execute("insert into part values (?,?,?,?,?,?)",
               (pid, mid, sid, 1000, 1000, json.dumps({
                   "type": "tool", "tool": tool,
                   "state": {"status": "completed", "input": entrada,
                             "output": salida}})))


def _gestion(tmp: str) -> str:
    """Gestión con 3 pedidos: A (reads), B (tests), C (codex, sin lector)."""
    g = os.path.join(tmp, "gestion")
    lanzar = os.path.join(g, "inbox", ".lanzar")
    os.makedirs(lanzar)
    with open(os.path.join(lanzar, "log"), "w", encoding="utf-8") as f:
        for e in ({"id": "pA", "pm": "PM-1", "ticket": "T-A",
                   "session": "ses_A", "harness": "opencode",
                   "ts": "2026-11-24T10:00:00-03:00"},
                  {"id": "pB", "pm": "PM-1", "ticket": "T-B",
                   "session": "ses_B", "harness": "opencode",
                   "ts": "2026-11-24T11:00:00-03:00"},
                  {"id": "pC", "pm": "PM-2", "ticket": "T-C",
                   "session": "ses_C", "harness": "codex",
                   "ts": "2026-11-24T12:00:00-03:00"}):
            f.write(json.dumps(e) + "\n")
    with open(os.path.join(lanzar, "pA.delivery"), "w",
              encoding="utf-8") as f:
        json.dump({"status": "delivered"}, f)
    with open(os.path.join(lanzar, "pB.delivery"), "w",
              encoding="utf-8") as f:
        json.dump({"status": "superseded"}, f)
    db_path = os.path.join(tmp, "opencode.db")
    _base_nueva(db_path)
    db = sqlite3.connect(db_path)
    db.execute("insert into session values ('ses_A', 600, 180, 60, 136000)")
    db.execute("insert into session values ('ses_B', 900, 170, 90, 21000)")
    # A: 3 turnos, un read completo del mismo archivo por turno.
    _turno(db, "ses_A", "mA1", 1, 17000, entrada=100, cache=16000,
           salida=50, razon=10)
    _turno(db, "ses_A", "mA2", 2, 89000, entrada=200, cache=80000,
           salida=60, razon=20)
    _turno(db, "ses_A", "mA3", 3, 50000, entrada=300, cache=40000,
           salida=70, razon=30)
    _tool(db, "ses_A", "mA1", "pA1", "read", {"filePath": ARCHIVO}, "x" * 100)
    _tool(db, "ses_A", "mA2", "pA2", "read", {"filePath": ARCHIVO}, "y" * 200)
    _tool(db, "ses_A", "mA3", "pA3", "read", {"filePath": ARCHIVO}, "z" * 300)
    db.execute("insert into message values (?,?,?,?,?)",
               ("mAu", "ses_A", 500, 500, json.dumps({
                   "role": "user",
                   "summary": {"title": "resumen", "diffs": []}})))
    # B: 2 turnos, una corrida de tests por turno.
    _turno(db, "ses_B", "mB1", 1, 12000, entrada=400, cache=10000,
           salida=80, razon=40)
    _turno(db, "ses_B", "mB2", 2, 13000, entrada=500, cache=11000,
           salida=90, razon=50)
    _tool(db, "ses_B", "mB1", "pB1", "bash",
          {"command": "pytest scripts/tests/test_x.py -q"}, "t" * 1000)
    _tool(db, "ses_B", "mB2", "pB2", "bash",
          {"command": "python -m unittest discover -s scripts/tests"}, "u" * 2000)
    db.commit()
    db.close()
    return g


def _crear(db_path: str):
    mod = puerto.cargar(ADAPTERS, "opencode")

    def crear(nombre, root):
        if nombre == "opencode":
            return mod.crear(root, db_path=db_path)
        return puerto.Harness(root)  # sin capacidades: sin lector
    return crear


class ObservaDevsTest(unittest.TestCase):
    def _corre(self, tmp, desde=None):
        g = _gestion(tmp)
        salida = devs_mod.observa_devs(
            g, desde, crear_lector=_crear(os.path.join(tmp, "opencode.db")))
        filas = {}
        with open(os.path.join(
                g, "observabilidad",
                [n for n in os.listdir(os.path.join(g, "observabilidad"))
                 if n.startswith("devs-")][0]),
                encoding="utf-8") as f:
            for linea in f:
                if linea.strip():
                    d = json.loads(linea)
                    filas[d["ticket"]] = d
        return salida, filas

    def test_atribuye_al_pedido_correcto(self):
        with tempfile.TemporaryDirectory() as tmp:
            _, filas = self._corre(tmp)
            a, b, c = filas["T-A"], filas["T-B"], filas["T-C"]
            self.assertEqual(a["estado"], "ok")
            self.assertEqual((a["ticket"], a["pm"], a["resultado"]),
                             ("T-A", "PM-1", "entregado"))
            self.assertEqual(a["herramientas"]["read"],
                             {"llamadas": 3, "bytes": 600, "promedio": 200.0})
            self.assertEqual(a["read_completo"], {"llamadas": 3, "bytes": 600})
            self.assertEqual(a["tests"], {"corridas": 0, "bytes": 0})
            self.assertEqual(b["herramientas"]["shell"]["llamadas"], 2)
            self.assertEqual(b["tests"], {"corridas": 2, "bytes": 3000})
            self.assertEqual(b["read_completo"], {"llamadas": 0, "bytes": 0})
            self.assertEqual(b["resultado"], "devuelto")

    def test_costo_acumulado_bytes_por_N_menos_k(self):
        with tempfile.TemporaryDirectory() as tmp:
            _, filas = self._corre(tmp)
            # A: 100×2 + 200×1 + 300×0 (el último turno no se relee).
            self.assertEqual(filas["T-A"]["costo"],
                             {"total": 400, "read": 400, "tests": 0,
                              "resto": 0})
            # B: 1000×1 + 2000×0.
            self.assertEqual(filas["T-B"]["costo"],
                             {"total": 1000, "read": 0, "tests": 1000,
                              "resto": 0})

    def test_relecturas_turnos_y_contexto(self):
        with tempfile.TemporaryDirectory() as tmp:
            _, filas = self._corre(tmp)
            a = filas["T-A"]
            self.assertEqual(a["relecturas"],
                             {"turnos": 2, "archivos": [ARCHIVO]})
            self.assertEqual(filas["T-B"]["relecturas"],
                             {"turnos": 0, "archivos": []})
            self.assertEqual(a["contexto"], {"primero": 17000, "p50": 50000,
                                             "max": 89000, "ultimo": 50000})
            self.assertEqual(a["tokens"], {"entrada": 600, "cache": 136000,
                                           "salida": 180, "razonamiento": 60})
            self.assertEqual(a["compactaciones"], 1)
            self.assertEqual(a["turnos"], 3)
            self.assertEqual(a["duracion_s"], 2.5)

    def test_harness_sin_lector_sale_sin_datos_no_cero(self):
        with tempfile.TemporaryDirectory() as tmp:
            _, filas = self._corre(tmp)
            c = filas["T-C"]
            self.assertEqual(c["estado"], "sin datos")
            self.assertEqual(c["motivo"], "harness sin lector")
            for clave in ("turnos", "duracion_s", "compactaciones"):
                self.assertIsNone(c[clave])
            for grupo in ("tokens", "costo"):
                for v in c[grupo].values():
                    self.assertIsNone(v)
            self.assertEqual(c["resultado"], "en curso")

    def test_pantalla_no_pasa_de_2KB(self):
        with tempfile.TemporaryDirectory() as tmp:
            salida, _ = self._corre(tmp)
            self.assertLessEqual(len(salida.encode("utf-8")), 2048)
            self.assertIn("T-A 400", salida)
            self.assertIn("T-B 1000", salida)

    def test_desde_filtra_y_fecha_invalida_falla(self):
        with tempfile.TemporaryDirectory() as tmp:
            salida, _ = self._corre(tmp, desde="2026-11-24T12:00:00-03:00")
            self.assertIn("n=1", salida)
            g = os.path.join(tmp, "gestion")
            with self.assertRaises(ValueError):
                devs_mod.observa_devs(
                    g, "ayer",
                    crear_lector=_crear(os.path.join(tmp, "opencode.db")))


class EspejoViejoTest(unittest.TestCase):
    """Los devs de `run` solo escriben `session_v2`/`session_message`.

    Sin tokens por turno (contexto s/d, totales de la fila), con bytes,
    relecturas, costo y compactaciones desde el espejo.
    """

    def test_lee_tablas_viejas(self):
        with tempfile.TemporaryDirectory() as tmp:
            g = os.path.join(tmp, "gestion")
            lanzar = os.path.join(g, "inbox", ".lanzar")
            os.makedirs(lanzar)
            with open(os.path.join(lanzar, "log"), "w",
                      encoding="utf-8") as f:
                f.write(json.dumps({"id": "pV", "pm": "PM-1", "ticket": "T-V",
                                    "session": "ses_V", "harness": "opencode",
                                    "ts": "2026-11-24T10:00:00-03:00"}) + "\n")
            with open(os.path.join(lanzar, "pV.delivery"), "w",
                      encoding="utf-8") as f:
                json.dump({"status": "delivered"}, f)
            db_path = os.path.join(tmp, "vieja.db")
            _base_vieja(db_path)
            db = sqlite3.connect(db_path)
            db.execute("insert into session_v2 values ('ses_V', 1000, 200,"
                       " 30, 50000)")
            db.execute(
                "insert into session_message values (?,?,?,?,?,?)",
                ("a1", "ses_V", "assistant", 1000, 1500, json.dumps({
                    "agent": "build", "content": [
                        {"type": "tool", "name": "read",
                         "state": {"status": "completed",
                                   "input": {"path": ARCHIVO},
                                   "content": [{"text": "a" * 50}]}},
                        {"type": "tool", "name": "bash",
                         "state": {"status": "completed",
                                   "input": {"command": "pytest x -q"},
                                   "content": [{"text": "b" * 400}]}}]})))
            db.execute(
                "insert into session_message values (?,?,?,?,?,?)",
                ("a2", "ses_V", "assistant", 2000, 2500, json.dumps({
                    "agent": "build", "content": [
                        {"type": "tool", "name": "read",
                         "state": {"status": "completed",
                                   "input": {"path": ARCHIVO},
                                   "content": [{"text": "c" * 150}]}},
                        {"type": "tool", "name": "read",
                         "state": {"status": "completed",
                                   "input": {"path": ARCHIVO, "offset": 1,
                                             "limit": 10},
                                   "content": [{"text": "d" * 999}]}}]})))
            db.execute("insert into session_message values (?,?,?,?,?,?)",
                       ("c1", "ses_V", "compaction", 1600, 1600, "{}"))
            db.commit()
            db.close()
            salida = devs_mod.observa_devs(g, None,
                                              crear_lector=_crear(db_path))
            (nombre,) = [n for n in os.listdir(os.path.join(g, "observabilidad"))
                         if n.startswith("devs-")]
            with open(os.path.join(g, "observabilidad", nombre),
                      encoding="utf-8") as f:
                fila = json.loads(f.read())
            self.assertEqual(fila["estado"], "ok")
            self.assertEqual(fila["turnos"], 2)
            self.assertEqual(fila["contexto"],
                             {"primero": None, "p50": None, "max": None,
                              "ultimo": None})
            self.assertEqual(fila["tokens"], {"entrada": 1000, "cache": 50000,
                                              "salida": 200,
                                              "razonamiento": 30})
            self.assertEqual(fila["compactaciones"], 1)
            self.assertEqual(fila["herramientas"]["read"],
                             {"llamadas": 3, "bytes": 1199,
                              "promedio": 399.7})
            self.assertEqual(fila["tests"], {"corridas": 1, "bytes": 400})
            self.assertEqual(fila["read_completo"],
                             {"llamadas": 2, "bytes": 200})
            self.assertEqual(fila["relecturas"],
                             {"turnos": 1, "archivos": [ARCHIVO]})
            # read 50×1 + 150×0; tests 400×1; con rango 999×0 (resto).
            self.assertEqual(fila["costo"],
                             {"total": 450, "read": 50, "tests": 400,
                              "resto": 0})
            self.assertLessEqual(len(salida.encode("utf-8")), 2048)


class CliDevsTest(unittest.TestCase):
    def test_observa_devs_forma_y_uso(self):
        import observe.dream as dream  # noqa: E402
        with tempfile.TemporaryDirectory() as tmp:
            g = _gestion(tmp)
            with mock.patch.object(
                    observa_mod, "observa_devs",
                    return_value="devs\n") as corre:
                self.assertEqual(
                    dream.main(["observa", "devs", g, "--desde",
                                "2026-11-24"]), 0)
                corre.assert_called_once_with(g, "2026-11-24")
            self.assertEqual(dream.main(["observa", "devs"]), 2)
            self.assertIn("devs", dream.USO)


if __name__ == "__main__":
    unittest.main()
