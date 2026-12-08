"""DREAM-F1: archivo + métricas antes del borrado (chokepoint _borrar_sesion).

La base sqlite es solo el fixture del adapter; el núcleo recibe datos neutrales
del puerto y es dueño de los dos archivos que se escriben. Nada toca la base real.
"""
import datetime
import gzip
import importlib.util
import json
import os
import sqlite3
import sys
import tempfile
import unittest
from unittest import mock
import worktree_fixture  # noqa: E402  # RUST-84B
from integracion import integracion  # noqa: E402  # RUST-84B

HERE = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
import core.session_archive as archivo_sesiones  # noqa: E402
import cli.wake as wake  # noqa: E402

def _cargar_puerto():
    spec = importlib.util.spec_from_file_location(
        "puerto_opencode_archivo", os.path.join(HERE, "../../adapters/opencode/harness.py"))
    mod = importlib.util.module_from_spec(spec)
    sys.modules["puerto_opencode_archivo"] = mod
    spec.loader.exec_module(mod)
    return mod


_harness = _cargar_puerto()

T0 = 1795019000000  # ms fijos: el fixture es determinista en cualquier TZ


class Base(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.gestion = os.path.join(self.tmp.name, "gestion")
        self.root = os.path.join(self.gestion, "inbox")
        os.makedirs(self.root, exist_ok=True)
        self.db_path = os.path.join(self.tmp.name, "opencode.db")
        self.db = sqlite3.connect(self.db_path)
        self.db.executescript(
            "create table session_v2 (id text, parent_id text, title text, directory text,"
            " time_created int, time_updated int, model text);"
            "create table session_message (id text, session_id text, type text, seq int,"
            " time_created int, time_updated int, data text);"
            # Esquema de producción (verificado en runtime): sin estos índices
            # una consulta acotada también escalaría con la base y el candado
            # mediría el fixture, no la forma de la consulta. `id` es PK en
            # producción; aquí se declara como índice único equivalente.
            "create unique index session_v2_id_idx on session_v2(id);"
            "create unique index session_message_id_idx on session_message(id);"
            "create index session_v2_parent_idx on session_v2(parent_id);"
            "create unique index session_message_session_seq_idx on session_message(session_id, seq);"
            "create index session_message_session_type_seq_idx"
            " on session_message(session_id, type, seq);"
            "create index session_message_session_time_created_id_idx"
            " on session_message(session_id, time_created, id);"
            "create index session_message_time_created_idx on session_message(time_created);")
        self.db.commit()
        self.seq = 0

    def tearDown(self):
        try:
            self.db.close()
        except Exception:
            pass
        self.tmp.cleanup()

    def sesion(self, sid, parent, titulo, directorio, t0=T0, t1=None):
        self.db.execute("insert into session_v2 values (?,?,?,?,?,?,?)",
                        (sid, parent, titulo, directorio, t0, t1 if t1 is not None else t0, None))
        self.db.commit()

    def mensaje(self, sid, tipo, t, data):
        self.seq += 1
        self.db.execute("insert into session_message values (?,?,?,?,?,?,?)",
                        (f"m{self.seq}", sid, tipo, self.seq, t, t,
                         json.dumps(data, ensure_ascii=False)))
        self.db.commit()

    def usuario(self, sid, texto, t=T0):
        self.mensaje(sid, "user", t, {"text": texto, "time": {"created": t}})

    def neutral(self, sid):
        """Lo que el puerto entrega: el adapter traduce su base al dato neutral."""
        h = _harness.crear(self.root)
        return h._datos_archivo(self.db, sid)


def _tool(nombre, entrada, t0, t1, meta=None, contenido="ok"):
    return {"type": "tool", "id": f"call_{nombre}_{t0}", "name": nombre,
            "state": {"status": "completed", "input": entrada,
                      "content": [{"type": "text", "text": contenido}],
                      "metadata": meta or {}},
            "time": {"created": t0, "completed": t1}}


def fixture_metrica(base):
    """Dev con métricas conocidas + padre PM."""
    base.sesion("ses_pm1", None, "PM-a",
                "/tmp/x/.scrum-worktrees/costos/PM-a--1", t0=T0 - 1000)
    base.usuario("ses_pm1", "TO: PM-a lee el buzón", t=T0 - 1000)
    base.sesion("ses_dev1", "ses_pm1", "dev T1 [T1--x]",
                "/tmp/x/.scrum-worktrees/costos/T1--PM-a--1", t0=T0, t1=T0 + 1274000)
    base.usuario("ses_dev1", "TO: dev T1 haz esto")
    base.mensaje("ses_dev1", "assistant", T0 + 1000, {
        "time": {"created": T0 + 1000, "firstToken": T0 + 520000,
                 "streamed": T0 + 600000, "completed": T0 + 600000},
        "model": {"id": "m1", "providerID": "p"},
        "content": [
            {"type": "text", "text": "hola",
             "native": {"itemId": "i1", "reasoningEncryptedContent": "cifrado"}},
            _tool("edit", {"path": "a.py"}, T0 + 2000, T0 + 5000),
            _tool("bash", {"command": "pytest run"}, T0 + 6000, T0 + 9000,
                  meta={"exit": 1}, contenido="1 failed"),
        ],
        "tokens": {"input": 100, "output": 200, "reasoning": 50,
                   "cache": {"read": 30, "write": 0}}})
    base.mensaje("ses_dev1", "assistant", T0 + 20000, {
        "time": {"created": T0 + 20000, "firstToken": T0 + 21000,
                 "streamed": T0 + 22000, "completed": T0 + 22000},
        "model": {"id": "m1", "providerID": "p"},
        "content": [_tool("read", {"filePath": "a.py"}, T0 + 20500, T0 + 20500)],
        "tokens": {"input": 10, "output": 20, "reasoning": 5,
                   "cache": {"read": 3}}})
    base.mensaje("ses_dev1", "compaction", T0 + 30000, {"status": "completed"})
    base.mensaje("ses_dev1", "idle", T0 + 40000,
                 {"time": {"created": T0 + 40000}, "outcome": "succeeded"})


def fila_esperada():
    mes = datetime.datetime.fromtimestamp(T0 / 1000).astimezone().strftime("%Y-%m")
    return {
        "gen_ai.conversation.id": "ses_dev1",
        "titulo": "dev T1 [T1--x]",
        "rol": "dev",
        "ticket": "T1",
        "buzon": "PM-a",
        # PULSO-TOKENS (enmienda): sin registro de lanzamiento ni sesión PO/PM
        # en el fixture, no hay dato de harness: null, nunca un nombre inventado.
        "harness": None,
        "proyecto": "costos",
        "gen_ai.request.model": "m1",
        "inicio": archivo_sesiones._iso(T0),
        "duracion_s": 1274,
        "fin": archivo_sesiones._iso(T0 + 1274 * 1000),
        "gen_ai.usage.input_tokens": 110,
        "gen_ai.usage.output_tokens": 220,
        "gen_ai.usage.reasoning.output_tokens": 55,
        "gen_ai.usage.cache_read.input_tokens": 33,
        "espera_primer_token_s": 520.0,
        "gen_ai.conversation.compacted": 1,
        "gen_ai.invoke_agent.tool_calls": 3,
        "herramientas": {"edit": {"n": 1, "s": 3.0},
                         "bash:pytest": {"n": 1, "s": 3.0},
                         "read": {"n": 1, "s": 0.0}},
        "shell_exit_no_cero": 1,
        "bloqueo_primera_vez": 0,
        "firmas": [{"clase": "compactacion", "clave": "compaction", "n": 1,
                    "evidencia": []}],
        "archivo": f".sesiones/{mes}/ses_dev1.jsonl.gz",
        "esquema": 1,
        "relay_version": archivo_sesiones._version(),
    }


class ArchivoAntesDeBorrarTest(Base):
    def test_si_archivar_lanza_delete_no_se_llama(self):
        self.sesion("s1", None, "dev T9", "/tmp/x/p", t0=T0)
        self.usuario("s1", "TO: dev T9 haz esto")
        borrados = []

        def boom(sid, destino, h):
            raise RuntimeError("disco lleno")

        with self.assertRaises(RuntimeError):
            wake._borrar_sesion("s1", runner=borrados.append, archivo=boom,
                                db_path=self.db_path, root=self.root)
        self.assertEqual(borrados, [])

    @integracion
    @worktree_fixture.lento("binario relay real: las firmas se deciden en Rust (RUST-84B)")
    def test_si_archivar_ok_delete_se_llama_y_deja_gz(self):
        self.sesion("s1", None, "dev T9", "/tmp/x/p", t0=T0)
        self.usuario("s1", "TO: dev T9 haz esto")
        borrados = []
        wake._borrar_sesion("s1", runner=borrados.append,
                            archivo=lambda sid, destino, h: h.archivar(sid, destino),
                            db_path=self.db_path, root=self.root)
        self.assertEqual(borrados, ["s1"])
        mes = datetime.datetime.fromtimestamp(T0 / 1000).astimezone().strftime("%Y-%m")
        gz = os.path.join(self.gestion, ".sesiones", mes, "s1.jsonl.gz")
        self.assertTrue(os.path.exists(gz))
        with open(os.path.join(self.gestion, ".sesiones", "metricas.jsonl"),
                  encoding="utf-8") as f:
            filas = [json.loads(line) for line in f]
        self.assertEqual(len(filas), 1)
        self.assertEqual(filas[0]["gen_ai.conversation.id"], "s1")
        self.assertEqual(set(filas[0]), set(archivo_sesiones.CAMPOS))


class ArchivaHijasTest(Base):
    @integracion
    @worktree_fixture.lento("binario relay real: las firmas se deciden en Rust (RUST-84B)")
    def test_sesion_con_2_hijas_el_gz_trae_las_3(self):
        self.sesion("padre", None, "dev T2", "/tmp/x/p", t0=T0)
        self.usuario("padre", "TO: dev T2 haz esto")
        for h in ("hija1", "hija2"):
            self.sesion(h, "padre", "sub", "/tmp/x/p", t0=T0 + 10)
            self.usuario(h, "hola")
        fila = archivo_sesiones.archivar(self.neutral("padre"), self.gestion, "padre")
        self.assertEqual(fila["gen_ai.conversation.id"], "padre")
        with gzip.open(os.path.join(self.gestion, fila["archivo"]), "rt",
                       encoding="utf-8") as gz:
            lineas = [json.loads(line) for line in gz]
        sesiones = [l["fila"]["id"] for l in lineas if l["tabla"] == "sesion"]
        self.assertEqual(sorted(sesiones), ["hija1", "hija2", "padre"])
        self.assertNotIn("reasoningEncryptedContent", "\n".join(
            json.dumps(l) for l in lineas))


class FilaMetricasTest(Base):
    @integracion
    @worktree_fixture.lento("binario relay real: las firmas se deciden en Rust (RUST-84B)")
    def test_fila_desde_fixture_es_exacta(self):
        fixture_metrica(self)
        fila = archivo_sesiones.metricas(self.neutral("ses_dev1"))
        self.assertEqual(fila, fila_esperada())
        self.assertEqual(set(fila), set(archivo_sesiones.CAMPOS))


class EscalaTest(Base):
    @integracion
    @worktree_fixture.lento("binario relay real: las firmas se deciden en Rust (RUST-84B)")
    def test_archivar_a_escala_de_C2_A33_menos_de_1s(self):
        # ~300 turnos con 2 herramientas cada uno (PLAN F1: C2-A33 trae 260 tool calls)
        self.sesion("grande", None, "dev TC", "/tmp/x/.scrum-worktrees/costos/TC--1", t0=T0)
        self.usuario("grande", "TO: dev TC haz esto")
        for i in range(300):
            t = T0 + i * 1000
            self.mensaje("grande", "assistant", t, {
                "time": {"created": t, "firstToken": t + 50, "streamed": t + 100,
                         "completed": t + 100},
                "model": {"id": "m1", "providerID": "p"},
                "content": [
                    {"type": "text", "text": f"turno {i}",
                     "native": {"itemId": f"i{i}", "reasoningEncryptedContent": "x" * 200}},
                    _tool("edit", {"path": "a.py"}, t + 10, t + 60),
                    _tool("bash", {"command": "pytest -q"}, t + 70, t + 90,
                          meta={"exit": 0}),
                ],
                "tokens": {"input": 500, "output": 300, "reasoning": 100,
                           "cache": {"read": 200}}})
        datos = self.neutral("grande")
        # C2-A33 escala en TRABAJO: 300 turnos x 2 herramientas debe producir
        # 600 eventos, sin cronómetro de pared (la carga de la máquina no cuenta).
        eventos = [0]
        real_evento = archivo_sesiones._evento

        def contar_evento(nombre, parte):
            eventos[0] += 1
            return real_evento(nombre, parte)

        with mock.patch.object(archivo_sesiones, "_evento", side_effect=contar_evento):
            fila = archivo_sesiones.archivar(datos, self.gestion, "grande")
        self.assertEqual(eventos[0], 600)
        self.assertEqual(fila["gen_ai.invoke_agent.tool_calls"], 600)


if __name__ == "__main__":
    unittest.main()


class ArchivoPorSesion(Base):
    """Candado: archivar una sesión lee solo su familia, nunca la base entera."""

    def test_lee_solo_la_familia_e_incluye_nietas(self):
        self.sesion("ses_padre", None, "PM", "/r")
        self.sesion("ses_a", "ses_padre", "dev", "/r")
        self.sesion("ses_hija", "ses_a", "sub", "/r")
        self.sesion("ses_nieta", "ses_hija", "subsub", "/r")
        self.sesion("ses_ajena", None, "otra", "/r")
        for sid in ("ses_padre", "ses_a", "ses_hija", "ses_nieta", "ses_ajena"):
            self.usuario(sid, f"hola {sid}")
        # Reemplazo 1:1 del assert de texto (`" where " not in q.lower()`), que
        # `where 1=1` burlaba. Mide el trabajo real de SQLite: archivar la misma
        # familia debe costar las mismas instrucciones aunque crezcan las ajenas.
        def medir():
            contador = [0]

            def progreso():
                contador[0] += 1
                return 0

            self.db.set_progress_handler(progreso, 1)
            try:
                return self.neutral("ses_a"), contador[0]
            finally:
                self.db.set_progress_handler(None, 0)

        datos, base = medir()
        self.assertEqual(datos["id"], "ses_a")
        self.assertEqual(sorted(h["id"] for h in datos["hijas"]), ["ses_hija", "ses_nieta"])
        self.assertEqual([p["id"] for p in datos["padres"]], ["ses_padre"])
        textos = json.dumps(datos, ensure_ascii=False)
        self.assertNotIn("ses_ajena", textos)
        for i in range(60):
            self.sesion(f"ses_ajena{i}", None, "otra", "/r", t0=T0 - 10000)
            self.usuario(f"ses_ajena{i}", f"hola {i}")
        _, con_ajenas = medir()
        self.assertLess(max(base, con_ajenas), 1.05 * min(base, con_ajenas),
                        f"archivar la familia costó {base} instrucciones con una ajena "
                        f"y {con_ajenas} con 61: la lectura creció con la base")
