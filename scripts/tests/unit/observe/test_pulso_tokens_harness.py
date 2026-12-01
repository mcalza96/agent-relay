"""PULSO-TOKENS-HARNESS: los tokens de PO/PM se leen en cualquier harness.

Candados (dobles, sin red ni CLI real):

- un transcript Claude falso de dos mensajes suma sus `usage` y entrega modelo;
- un rollout Codex falso toma el último `total_token_usage` y el modelo;
- una sesión sin archivo sale CIEGO (`None`), nunca ceros;
- los tres adapters devuelven las mismas claves en `totales`;
- `muestrear_tokens` toma el modelo del detalle si el registro no lo trae.

Ejecutar: `cd scripts && python3 -m unittest tests.test_pulso_tokens_harness`.
"""
import datetime
import importlib.util
import json
import os
import sqlite3
import sys
import tempfile
import unittest

HERE = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
ROOT = os.path.normpath(os.path.join(HERE, "..", ".."))
import observe.observe_devs as observa_devs  # noqa: E402
import wakeup.sessions as pm_sessions  # noqa: E402
import core.records as registros  # noqa: E402

AHORA = datetime.datetime(2026, 11, 26, 16, 0, 0,
                          tzinfo=datetime.timezone(datetime.timedelta(hours=-3)))
SID = "11111111-2222-3333-4444-555555555555"
CLAVES = {"entrada", "cache", "salida", "razonamiento"}


def _cargar(nombre, harness):
    ruta = os.path.join(ROOT, "adapters", harness, "harness.py")
    spec = importlib.util.spec_from_file_location(f"pulso_tokens_{nombre}", ruta)
    mod = importlib.util.module_from_spec(spec)
    sys.modules[spec.name] = mod
    spec.loader.exec_module(mod)
    return mod


CLAUDE = _cargar("claude", "claude")
CODEX = _cargar("codex", "codex")
OPENCODE = _cargar("opencode", "opencode")


def _totales(entrada, cache=0, salida=0, razonamiento=None):
    return {"entrada": entrada, "cache": cache, "salida": salida,
            "razonamiento": razonamiento}


class Base(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = os.path.join(self.tmp.name, "inbox")
        os.makedirs(self.root)
        CLAUDE._CACHE_TOKENS.clear()
        CODEX._CACHE_TOKENS.clear()

    def _transcript(self, mensajes, sid=SID):
        base = os.path.join(self.tmp.name, "projects", "surf")
        os.makedirs(base, exist_ok=True)
        path = os.path.join(base, sid + ".jsonl")
        with open(path, "w", encoding="utf-8") as f:
            for m in mensajes:
                f.write(json.dumps(m) + "\n")
        return path

    @staticmethod
    def _asis(i, modelo, entrada, creacion, leido, salida):
        return {"type": "assistant", "timestamp": f"2026-11-26T16:00:0{i}Z",
                "sessionId": SID,
                "message": {"role": "assistant", "model": modelo,
                            "content": [{"type": "text", "text": "ok"}],
                            "usage": {
                                "input_tokens": entrada,
                                "cache_creation_input_tokens": creacion,
                                "cache_read_input_tokens": leido,
                                "output_tokens": salida}}}

    @staticmethod
    def _rollout(path, eventos):
        os.makedirs(os.path.dirname(path), exist_ok=True)
        with open(path, "w", encoding="utf-8") as f:
            for e in eventos:
                f.write(json.dumps(e) + "\n")

    @staticmethod
    def _token_count(entrada, cache, salida, razonamiento):
        return {"type": "event_msg", "payload": {
            "type": "token_count",
            "info": {"total_token_usage": {
                "input_tokens": entrada, "cached_input_tokens": cache,
                "output_tokens": salida,
                "reasoning_output_tokens": razonamiento}}}}

    def _ruta_rollout(self, sid=SID):
        return os.path.join(self.tmp.name, "codex", "sessions", "2026", "11", "26",
                            f"rollout-2026-11-26T16-00-00Z-{sid}.jsonl")


class ClaudeTest(Base):
    def test_suma_usage_de_dos_mensajes_y_toma_modelo(self):
        pm_sessions.save(self.root, {"PM-cc": {"harness": "claude", "id": SID}})
        self._transcript([
            self._asis(1, "claude-viejo", 100, 20, 5, 10),
            self._asis(2, "claude-nuevo", 200, 30, 15, 20),
        ])
        h = CLAUDE.crear(self.root, proyectos=os.path.join(self.tmp.name, "projects"),
                         binario="/fake/claude", ocupada_fn=lambda sid: False)
        detalle = h.detalle_sesion(SID)
        self.assertEqual(detalle["totales"], _totales(350, 20, 30))
        self.assertEqual(detalle["modelo"], "claude-nuevo")
        self.assertEqual(observa_devs.totales_sesion(h, SID),
                         {"entrada": 350, "cache": 20, "salida": 30})

    def test_sin_transcript_es_ciego_nunca_ceros(self):
        pm_sessions.save(self.root, {"PM-cc": {"harness": "claude", "id": SID}})
        h = CLAUDE.crear(self.root, proyectos=os.path.join(self.tmp.name, "projects"),
                         binario="/fake/claude", ocupada_fn=lambda sid: False)
        with self.assertRaises(KeyError):
            h.detalle_sesion(SID)
        self.assertIsNone(observa_devs.totales_sesion(h, SID))

    def test_transcript_sin_usage_es_ciego_nunca_ceros(self):
        pm_sessions.save(self.root, {"PM-cc": {"harness": "claude", "id": SID}})
        self._transcript([{"type": "user", "message": {"content": "hola"}}])
        h = CLAUDE.crear(self.root, proyectos=os.path.join(self.tmp.name, "projects"),
                         binario="/fake/claude", ocupada_fn=lambda sid: False)
        self.assertIsNone(h.detalle_sesion(SID)["totales"])
        self.assertIsNone(observa_devs.totales_sesion(h, SID))

    def test_lectura_en_caché_no_relee_transcript_igual(self):
        pm_sessions.save(self.root, {"PM-cc": {"harness": "claude", "id": SID}})
        path = self._transcript([self._asis(1, "m", 10, 0, 2, 3)])
        h = CLAUDE.crear(self.root, proyectos=os.path.join(self.tmp.name, "projects"),
                         binario="/fake/claude", ocupada_fn=lambda sid: False)
        primero = h.detalle_sesion(SID)
        with open(path, "a", encoding="utf-8") as f:
            f.write("  \n")  # cambia el tamaño: la firma deja de servir
        segundo = h.detalle_sesion(SID)
        self.assertEqual(primero["totales"], segundo["totales"])


class CodexTest(Base):
    def test_toma_ultimo_total_token_usage_y_modelo(self):
        self._rollout(self._ruta_rollout(), [
            {"type": "turn_context", "payload": {"model": "gpt-viejo"}},
            self._token_count(10, 2, 3, 1),
            self._token_count(50, 7, 11, 4),
            {"type": "turn_context", "payload": {"model": "gpt-nuevo"}},
        ])
        h = CODEX.crear(self.root, home=os.path.join(self.tmp.name, "codex"))
        detalle = h.detalle_sesion(SID)
        self.assertEqual(detalle["totales"], _totales(50, 7, 11, 4))
        self.assertEqual(detalle["modelo"], "gpt-nuevo")
        self.assertEqual(observa_devs.totales_sesion(h, SID),
                         {"entrada": 50, "cache": 7, "salida": 11})

    def test_sin_rollout_es_ciego_nunca_ceros(self):
        h = CODEX.crear(self.root, home=os.path.join(self.tmp.name, "codex"))
        with self.assertRaises(KeyError):
            h.detalle_sesion(SID)
        self.assertIsNone(observa_devs.totales_sesion(h, SID))

    def test_rollout_sin_token_count_es_ciego(self):
        self._rollout(self._ruta_rollout(), [
            {"type": "turn_context", "payload": {"model": "gpt-x"}},
        ])
        h = CODEX.crear(self.root, home=os.path.join(self.tmp.name, "codex"))
        self.assertIsNone(h.detalle_sesion(SID)["totales"])
        self.assertIsNone(observa_devs.totales_sesion(h, SID))


class ContratoTest(Base):
    def test_los_tres_adapters_devuelven_las_mismas_claves(self):
        pm_sessions.save(self.root, {"PM-cc": {"harness": "claude", "id": SID}})
        self._transcript([self._asis(1, "m-claude", 10, 0, 2, 3)])
        self._rollout(self._ruta_rollout(), [
            {"type": "turn_context", "payload": {"model": "gpt-x"}},
            self._token_count(4, 1, 2, 0),
        ])
        dbp = os.path.join(self.tmp.name, "opencode.db")
        db = sqlite3.connect(dbp)
        db.execute("create table session_v2 (id text, tokens_input int,"
                   " tokens_cache_read int, tokens_output int, tokens_reasoning int)")
        db.execute("insert into session_v2 values (?,?,?,?,?)",
                   ("ses-op", 10, 5, 3, None))
        db.commit()
        db.close()
        detalles = {
            "claude": CLAUDE.crear(
                self.root, proyectos=os.path.join(self.tmp.name, "projects"),
                binario="/fake/claude", ocupada_fn=lambda sid: False).detalle_sesion(SID),
            "codex": CODEX.crear(
                self.root, home=os.path.join(self.tmp.name, "codex")
            ).detalle_sesion(SID),
            "opencode": OPENCODE.crear(self.root, db_path=dbp).detalle_sesion("ses-op"),
        }
        for nombre, detalle in detalles.items():
            with self.subTest(adapter=nombre):
                self.assertEqual(set(detalle["totales"]), CLAVES)
                self.assertTrue(all(isinstance(detalle["totales"][c], int)
                                    for c in ("entrada", "cache", "salida")))
        self.assertEqual(detalles["claude"]["modelo"], "m-claude")
        self.assertEqual(detalles["codex"]["modelo"], "gpt-x")


class MuestreoTest(Base):
    """El modelo viaja como dato del detalle al registro de muestras."""

    class Lector:
        def __init__(self, detalle):
            self.detalle = detalle

        def detalle_sesion(self, sid):
            return self.detalle

    def setUp(self):
        super().setUp()
        self.gestion = os.path.join(self.tmp.name, "gestion")
        self.root = os.path.join(self.gestion, "inbox")
        os.makedirs(os.path.join(self.gestion, ".sesiones"))
        os.makedirs(os.path.join(self.root, ".lanzar"))
        self.ts = AHORA.timestamp()

    def _muestras(self, estado):
        with open(observa_devs.ruta_muestras(self.gestion), "w",
                  encoding="utf-8") as f:
            json.dump(estado, f)

    def _filas(self):
        ruta = registros.ruta(self.gestion, "tokens")
        if not os.path.isfile(ruta):
            return []
        with open(ruta, encoding="utf-8") as f:
            return [json.loads(x) for x in f if x.strip()]

    def test_modelo_del_detalle_va_a_la_fila_cuando_el_registro_no_lo_trae(self):
        pm_sessions.save(self.root, {
            "PM-x": {"harness": "h", "id": "ses-x", "modelo": None}})
        self._muestras({"ses-x": {"ts": self.ts - 1200,
                                  "totales": _totales(10, 0, 3)}})
        lector = self.Lector({"totales": _totales(20, 0, 6),
                              "modelo": "modelo-del-detalle"})
        filas = observa_devs.muestrear_tokens(
            self.gestion, ahora=AHORA, crear_lector=lambda nombre, root: lector)
        self.assertEqual(len(filas), 1)
        self.assertEqual(filas[0]["modelo"], "modelo-del-detalle")
        self.assertEqual(self._filas()[0]["modelo"], "modelo-del-detalle")

    def test_modelo_del_registro_gana_al_del_detalle(self):
        pm_sessions.save(self.root, {
            "PM-x": {"harness": "h", "id": "ses-x", "modelo": "modelo-del-registro"}})
        self._muestras({"ses-x": {"ts": self.ts - 1200,
                                  "totales": _totales(10, 0, 3)}})
        lector = self.Lector({"totales": _totales(20, 0, 6),
                              "modelo": "modelo-del-detalle"})
        filas = observa_devs.muestrear_tokens(
            self.gestion, ahora=AHORA, crear_lector=lambda nombre, root: lector)
        self.assertEqual(filas[0]["modelo"], "modelo-del-registro")


if __name__ == "__main__":
    unittest.main()
