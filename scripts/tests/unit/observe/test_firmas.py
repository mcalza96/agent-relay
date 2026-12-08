"""DREAM-F2: firmas de fricción deterministas (sin LLM). PUENTE (RUST-84B).

Los 26 tests de detectores se portaron a `crates/relay-observe/tests/firmas.rs`
(`Replacement:` en el commit); acá quedan los 2 de `HookMetricasTest`, que
cubren `session_archive` (no portado): ahora ejercitan el puente de punta a
punta, así que van marcados `@integracion` + `lento` (binario relay real).
"""
import gzip
import json
import os
import sqlite3
import tempfile
import unittest

from integracion import integracion  # noqa: E402  # RUST-52
import worktree_fixture  # noqa: E402  # RUST-52

HERE = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
import core.session_archive as archivo_sesiones  # noqa: E402
import core.signatures as firmas  # noqa: E402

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


@integracion
@worktree_fixture.lento("binario relay real: las firmas se deciden en Rust (RUST-84B)")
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
