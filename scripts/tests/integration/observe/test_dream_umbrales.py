"""Candados DREAM-UMBRALES (dueño, M-189, parte 2 de 3):

§0 gate escribe `<gestion>/.sesiones/gates.jsonl` (una fila por corrida: inicio,
proyecto, ticket, pr, duracion_s, resultado ok|rojo|tope, carga_1m; append
atómico, best-effort sin tumbar el gate, NUNCA en metricas.jsonl).

§1 `dream.py umbrales <gestion> [...]`: ticket sano = una sola sesión dev;
gate sano = resultado ok; ventana desde el último cambio aplicado del archivo
de umbrales, máx 30 días; n≥20 o global; SOLO propone en
`umbrales-propuestos.json` + stdout, nunca escribe el archivo de umbrales.

Lección GATE-LOCK: todo test que llame `gate()` aísla VERIFICAR_COMMIT_LOCK_DIR
por fixture (el candado global lo retiene una suite ajena corriendo a la vez).
"""
import datetime
import contextlib
import io
import json
import os
import subprocess
import sys
import tempfile
import unittest
from integracion import salta_en_rapido
from unittest.mock import patch
from worktree_fixture import lento  # noqa: E402

HERE = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
RAIZ = os.path.join(HERE, "..", "..")
RELAY = os.path.join(RAIZ, "scripts", "relay.py")
from dw_fixture import DevWorktreeFixture  # noqa: E402
import _junit_falso  # noqa: E402
from gate import runner as dw_gate  # noqa: E402
import observe.dream as dream  # noqa: E402
import core.config as gestion  # noqa: E402
import core.thresholds as umbrales  # noqa: E402
from config_fixture import config_local  # CONFIG-FIXTURES: helper único


def _iso_hace(dias=0, segundos=0):
    return (datetime.datetime.now().astimezone()
            - datetime.timedelta(days=dias, seconds=segundos)).isoformat(
                timespec="seconds")


def _fila_ticket(sid, ticket, inicio, duracion, rol="dev"):
    return {"gen_ai.conversation.id": sid, "titulo": f"dev {ticket}",
            "rol": rol, "ticket": ticket, "inicio": inicio,
            "duracion_s": duracion, "firmas": [],
            "archivo": f".sesiones/2026-11/{sid}.jsonl.gz", "esquema": 1}


def _fila_gate(inicio, duracion, resultado="ok"):
    return {"inicio": inicio, "proyecto": "app", "ticket": "T-1", "pr": 1,
            "duracion_s": duracion, "resultado": resultado, "carga_1m": 1.0}


class BaseUmbrales(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)

    def gestion(self, nombre="g"):
        path = os.path.join(self.tmp.name, nombre)
        os.makedirs(path, exist_ok=True)
        return path

    def metricas(self, gestion, filas):
        base = os.path.join(gestion, ".sesiones")
        os.makedirs(base, exist_ok=True)
        with open(os.path.join(base, "metricas.jsonl"), "a",
                   encoding="utf-8") as f:
            for fila in filas:
                f.write(json.dumps(fila, ensure_ascii=False) + "\n")

    def gates(self, gestion, filas):
        base = os.path.join(gestion, ".sesiones")
        os.makedirs(base, exist_ok=True)
        with open(os.path.join(base, "gates.jsonl"), "a",
                   encoding="utf-8") as f:
            for fila in filas:
                f.write(json.dumps(fila, ensure_ascii=False) + "\n")

    def propuestos(self, gestion):
        with open(os.path.join(gestion, ".sesiones", "dream",
                               "umbrales-propuestos.json"),
                  encoding="utf-8") as f:
            return json.load(f)

    def umbrales_json(self, gestion, datos):
        with open(os.path.join(gestion, "umbrales.json"), "w",
                   encoding="utf-8") as f:
            json.dump(datos, f)


@salta_en_rapido
@lento('worktree y gate reales: registra la fila de duración del gate')
class GateRegistroTest(DevWorktreeFixture, unittest.TestCase):
    prefijo = DevWorktreeFixture.prefijo
    prefijo_registrado = DevWorktreeFixture.prefijo_registrado
    def setUp(self):
        super().setUp()
        self._candado = patch.dict(
            os.environ,
            {"VERIFICAR_COMMIT_LOCK_DIR": str(self.base / "candado")})
        self._candado.start()
        self.addCleanup(self._candado.stop)
        self.sesiones = self.root.parent / ".sesiones"

    def filas(self):
        path = self.sesiones / "gates.jsonl"
        if not path.is_file():
            return []
        return [json.loads(linea) for linea in path.read_text().splitlines()
                if linea.strip()]

    def test_ok_deja_una_fila_con_los_7_campos(self):
        e = self.launch()
        sha = self.commit(e)
        self.assertEqual(
            dw_gate.gate(str(self.project), sha, ticket="T-1", pr=7), sha)
        filas = self.filas()
        self.assertEqual(len(filas), 1)
        fila = filas[0]
        self.assertEqual(fila["proyecto"], "app")
        self.assertEqual(fila["ticket"], "T-1")
        self.assertEqual(fila["pr"], 7)
        self.assertEqual(fila["resultado"], "ok")
        self.assertIsInstance(fila["duracion_s"], int)
        self.assertGreaterEqual(fila["duracion_s"], 0)
        self.assertIsInstance(fila["carga_1m"], float)
        datetime.datetime.fromisoformat(fila["inicio"])

    def test_rojo_y_tope_tambien_dejan_fila(self):
        e = self.launch()
        sha = self.commit(e)
        (self.base / "gate-red").touch()
        with self.assertRaises(ValueError):
            dw_gate.gate(str(self.project), sha)
        (self.base / "gate-red").unlink()
        with open(config_local(self.project), "a", encoding="utf-8") as f:
            f.write(f"gate = '{_junit_falso.comando()} && sleep 60'\n")
        with open(self.root.parent / "umbrales.json", "w",
                  encoding="utf-8") as f:
            json.dump({"gate_tope_s": 1}, f)
        with self.assertRaises(ValueError):
            dw_gate.gate(str(self.project), self.commit(e, "otra"))
        resultados = [fila["resultado"] for fila in self.filas()]
        # El tope corre en otro árbol: van 1 rojo + 1 tope (la caché no
        # reutiliza entre árboles distintos).
        self.assertEqual(resultados, ["rojo", "tope"])

    def test_cache_verde_no_es_corrida_no_deja_fila(self):
        e = self.launch()
        sha = self.commit(e)
        dw_gate.gate(str(self.project), sha)
        dw_gate.gate(str(self.project), sha)
        self.assertEqual(len(self.filas()), 1)

    def test_registro_best_effort_no_tumba_el_gate(self):
        e = self.launch()
        sha = self.commit(e)
        with patch.object(gestion, "raiz_gestion",
                          side_effect=ValueError("gestion rota")):
            self.assertEqual(dw_gate.gate(str(self.project), sha), sha)
        self.assertEqual(self.filas(), [])

    def test_nunca_escribe_en_metricas(self):
        e = self.launch()
        sha = self.commit(e)
        dw_gate.gate(str(self.project), sha)
        self.assertFalse((self.sesiones / "metricas.jsonl").exists())

    def test_registrar_pr_y_cerrar_llevan_ticket_y_pr(self):
        e, sha = self.prefijo_registrado()
        # MERGE-AL-REGISTRAR (#485) agrega al final la fila `mergear` del merge
        # automático: toda fila, también el rechazo, lleva ticket y PR.
        filas = self.filas()
        self.assertEqual({(f.get("ticket"), f.get("pr")) for f in filas}, {("T-1", 1)})
        # REGISTRO-SIN-SUITE: el registro no corre gate; la fila es la del rojo-sin-fix.
        self.assertIn("rojo", [f["resultado"] for f in filas])


@salta_en_rapido
@lento('git real: fecha del último cambio de umbrales.json en el repo temporal')
class UmbralesTest(BaseUmbrales):
    def _commitar_con_fecha(self, gestion, fecha):
        """Repo temporal con umbrales.json cometido en `fecha` (git del helper, T1)."""
        subprocess.run(["git", "init", "-q", "-b", "main"], cwd=gestion,
                       check=True)
        env = dict(os.environ, GIT_AUTHOR_NAME="T", GIT_AUTHOR_EMAIL="t@t",
                   GIT_COMMITTER_NAME="T", GIT_COMMITTER_EMAIL="t@t",
                   GIT_AUTHOR_DATE=fecha, GIT_COMMITTER_DATE=fecha)
        self.umbrales_json(gestion, {})
        subprocess.run(["git", "add", "umbrales.json"], cwd=gestion, check=True)
        subprocess.run(["git", "-c", "user.email=t@t", "-c", "user.name=T",
                        "commit", "-qm", "umbrales"], cwd=gestion, check=True,
                       env=env)

    def test_proyecto_con_n20_propone_p90_del_proyecto(self):
        g = self.gestion()
        self.metricas(g, [_fila_ticket(f"ses{i}", f"T-{i}", _iso_hace(1),
                                       10 * i) for i in range(1, 26)])
        self.gates(g, [_fila_gate(_iso_hace(1), i) for i in range(1, 26)])
        salida = dream.umbrales([g])
        doc = self.propuestos(g)
        self.assertEqual(doc["ticket"],
                         {"p90_s": 230, "n": 25, "fuente": "proyecto",
                          "actual_s": None})
        self.assertEqual(doc["gate"],
                         {"p90_s": 23, "n": 25, "fuente": "proyecto",
                          "actual_s": None})
        self.assertIn(f"{g}: ticket: actual sin umbral → propuesto 230 s "
                      "(proyecto, n=25)", salida)
        self.assertIn(f"{g}: gate: actual sin umbral → propuesto 23 s "
                      "(proyecto, n=25)", salida)
        self.assertIn("desde", doc["ventana"])
        self.assertIn("hasta", doc["ventana"])

    def test_ticket_sano_es_una_sola_sesion_dev(self):
        g = self.gestion()
        filas = [_fila_ticket(f"ses{i}", f"T-{i}", _iso_hace(1), 100 + i)
                 for i in range(1, 21)]
        # T-X con dos sesiones dev no es sano (relanzado): no cuenta.
        filas += [_fila_ticket("ses-a", "T-X", _iso_hace(1), 10),
                  _fila_ticket("ses-b", "T-X", _iso_hace(1), 20)]
        # Las sesiones pm del mismo ticket no quitan lo sano.
        filas.append(_fila_ticket("ses-pm", "T-1", _iso_hace(1), 9999,
                                  rol="pm"))
        self.metricas(g, filas)
        self.gates(g, [_fila_gate(_iso_hace(1), 5)])
        salida = dream.umbrales([g])
        doc = self.propuestos(g)
        # 20 sanos + T-X excluido: n=20 justo propone con el proyecto.
        self.assertEqual(doc["ticket"]["n"], 20)
        self.assertEqual(doc["ticket"]["fuente"], "proyecto")

    def test_gate_sano_es_solo_resultado_ok(self):
        g = self.gestion()
        self.metricas(g, [_fila_ticket(f"ses{i}", f"T-{i}", _iso_hace(1),
                                       100 + i) for i in range(1, 26)])
        gates = [_fila_gate(_iso_hace(1), i) for i in range(1, 21)]
        gates += [_fila_gate(_iso_hace(1), 500, "rojo"),
                  _fila_gate(_iso_hace(1), 600, "tope")]
        self.gates(g, gates)
        dream.umbrales([g])
        doc = self.propuestos(g)
        # 20 ok + rojo/tope fuera: n=20 justo propone con el proyecto.
        self.assertEqual(doc["gate"]["n"], 20)
        self.assertEqual(doc["gate"]["fuente"], "proyecto")

    def test_n_menor_20_usa_global_y_lo_dice(self):
        a = self.gestion("a")
        b = self.gestion("b")
        self.metricas(a, [_fila_ticket(f"sa{i}", f"TA-{i}", _iso_hace(1),
                                       1000 + i) for i in range(3)])
        self.gates(a, [_fila_gate(_iso_hace(1), 7)])
        self.metricas(b, [_fila_ticket(f"sb{i}", f"TB-{i}", _iso_hace(1),
                                       10 * i) for i in range(1, 26)])
        self.gates(b, [_fila_gate(_iso_hace(1), i) for i in range(1, 26)])
        salida = dream.umbrales([a, b])
        doc_a = self.propuestos(a)
        # Global ticket: 25 de B + 3 de A = 28 valores; p90 = 26.º = 1000.
        self.assertEqual(doc_a["ticket"]["fuente"], "global")
        self.assertEqual(doc_a["ticket"]["n"], 28)
        self.assertEqual(doc_a["ticket"]["p90_s"], 1000)
        self.assertIn(f"{a}: ticket: actual sin umbral → propuesto 1000 s "
                      "(global, n=28)", salida)
        doc_b = self.propuestos(b)
        self.assertEqual(doc_b["ticket"]["fuente"], "proyecto")

    def test_global_con_n_menor_20_sin_propuesta_se_informa_n(self):
        g = self.gestion()
        self.metricas(g, [_fila_ticket(f"ses{i}", f"T-{i}", _iso_hace(1),
                                       100 + i) for i in range(5)])
        self.gates(g, [_fila_gate(_iso_hace(1), 5 + i) for i in range(3)])
        salida = dream.umbrales([g])
        doc = self.propuestos(g)
        self.assertEqual(doc["ticket"],
                         {"p90_s": None, "n": 5, "fuente": "global",
                          "actual_s": None})
        self.assertEqual(doc["gate"],
                         {"p90_s": None, "n": 3, "fuente": "global",
                          "actual_s": None})
        self.assertIn(f"{g}: ticket: sin propuesta (n=5 en global < 20)",
                      salida)
        self.assertIn(f"{g}: gate: sin propuesta (n=3 en global < 20)",
                      salida)

    def test_ventana_desde_ultimo_cambio_del_archivo(self):
        g = self.gestion()
        hace_10 = (datetime.datetime.now().astimezone()
                   - datetime.timedelta(days=10)).isoformat(timespec="seconds")
        self._commitar_con_fecha(g, hace_10)
        # 1 fila anterior al cambio (fuera) + 20 sanas recientes (dentro).
        self.metricas(g, [_fila_ticket("vieja", "T-0", _iso_hace(20), 5)]
                      + [_fila_ticket(f"ses{i}", f"T-{i}", _iso_hace(1),
                                      100 + i) for i in range(1, 21)])
        self.gates(g, [_fila_gate(_iso_hace(1), 5 + i) for i in range(20)])
        dream.umbrales([g])
        doc = self.propuestos(g)
        self.assertEqual(doc["ticket"]["n"], 20)
        self.assertEqual(doc["ticket"]["fuente"], "proyecto")
        desde = datetime.datetime.fromisoformat(doc["ventana"]["desde"])
        cambio = datetime.datetime.fromisoformat(hace_10)
        self.assertLess(abs((desde - cambio).total_seconds()), 5)

    def test_ventana_maximo_30_dias(self):
        g = self.gestion()
        hace_60 = (datetime.datetime.now().astimezone()
                   - datetime.timedelta(days=60)).isoformat(timespec="seconds")
        self._commitar_con_fecha(g, hace_60)
        self.metricas(g, [_fila_ticket("vieja", "T-0", _iso_hace(40), 5),
                           _fila_ticket("nueva", "T-1", _iso_hace(1), 50)])
        dream.umbrales([g])
        doc = self.propuestos(g)
        # La de hace 40 días cae fuera del tope de 30: global n=1, sin propuesta.
        self.assertEqual(doc["ticket"]["n"], 1)
        self.assertIsNone(doc["ticket"]["p90_s"])
        desde = datetime.datetime.fromisoformat(doc["ventana"]["desde"])
        ahora = datetime.datetime.now().astimezone()
        self.assertLess((ahora - desde).total_seconds(), 30 * 86400 + 120)
        self.assertGreater((ahora - desde).total_seconds(), 29 * 86400)

    def test_actual_sale_del_archivo_y_no_lo_escribe(self):
        g = self.gestion()
        self.umbrales_json(g, {"ticket_p90_s": 1800})
        # El archivo se "aplicó" hace 10 días: las filas recientes caen dentro.
        hace_10 = (datetime.datetime.now().astimezone()
                   - datetime.timedelta(days=10)).timestamp()
        os.utime(os.path.join(g, "umbrales.json"), (hace_10, hace_10))
        antes = open(os.path.join(g, "umbrales.json"),
                     "rb").read()
        self.metricas(g, [_fila_ticket(f"ses{i}", f"T-{i}", _iso_hace(1),
                                       10 * i) for i in range(1, 26)])
        self.gates(g, [_fila_gate(_iso_hace(1), i) for i in range(1, 26)])
        salida = dream.umbrales([g])
        doc = self.propuestos(g)
        self.assertEqual(doc["ticket"]["actual_s"], 1800)
        self.assertIsNone(doc["gate"]["actual_s"])
        self.assertIn("actual 1800 s → propuesto 230 s (proyecto, n=25)",
                      salida)
        # El archivo de umbrales queda byte-idéntico: solo propone.
        self.assertEqual(open(os.path.join(g, "umbrales.json"), "rb").read(),
                         antes)

    def test_sin_archivos_aporta_cero_y_no_falla(self):
        g = self.gestion()
        salida = dream.umbrales([g])
        doc = self.propuestos(g)
        self.assertEqual(doc["ticket"]["n"], 0)
        self.assertIsNone(doc["ticket"]["p90_s"])
        self.assertIn("sin propuesta (n=0 en global < 20)", salida)

    def test_gestion_inexistente_falla_en_voz_alta(self):
        with self.assertRaises(ValueError):
            dream.umbrales([os.path.join(self.tmp.name, "no-existe")])


@salta_en_rapido
@lento('CLI real: intérprete hijo invoca dream umbrales')
class UmbralesDreamChokepointTest(BaseUmbrales):
    """Candados UMBRALES-DREAM (dueño vía claude M-636, PO M-234): un solo
    lector (`dream` vía `umbrales.leer`), `ticket_p90_s`/`gate_p90_s` en
    POR_DEFECTO con 0 = sin umbral."""

    def aplicado_hace(self, gestion, dias=10):
        """El archivo se «aplicó» hace días: las filas recientes caen dentro."""
        ts = (datetime.datetime.now().astimezone()
              - datetime.timedelta(days=dias)).timestamp()
        os.utime(os.path.join(gestion, "umbrales.json"), (ts, ts))

    def _cli_umbrales(self, gestion):
        """Umbrales en intérprete hijo (CLI del helper, no del test: regla T1)."""
        return subprocess.run(
            [sys.executable, RELAY, "dream", "umbrales", gestion],
            capture_output=True, text=True, cwd=RAIZ, timeout=120)

    def test_ticket_p90_en_archivo_es_valido_y_dream_lo_ve_vigente(self):
        g = self.gestion()
        self.umbrales_json(g, {"ticket_p90_s": 1800, "gate_p90_s": 90})
        self.aplicado_hace(g)
        with contextlib.redirect_stderr(io.StringIO()) as ruido:
            vigentes = umbrales.leer(g)
        self.assertEqual(ruido.getvalue(), "")
        self.assertEqual(vigentes["ticket_p90_s"], 1800)
        self.assertEqual(vigentes["gate_p90_s"], 90)
        self.metricas(g, [_fila_ticket(f"ses{i}", f"T-{i}", _iso_hace(1),
                                       10 * i) for i in range(1, 26)])
        self.gates(g, [_fila_gate(_iso_hace(1), i) for i in range(1, 26)])
        salida = dream.umbrales([g])
        doc = self.propuestos(g)
        self.assertEqual(doc["ticket"]["actual_s"], 1800)
        self.assertEqual(doc["gate"]["actual_s"], 90)
        self.assertIn("ticket: actual 1800 s → propuesto 230 s "
                      "(proyecto, n=25)", salida)

    def test_cero_o_sin_clave_es_sin_umbral(self):
        for i, datos in enumerate(({"ticket_p90_s": 0, "gate_p90_s": 0},
                                   {})):
            g = self.gestion(f"g-{i}")
            self.umbrales_json(g, datos)
            self.aplicado_hace(g)
            self.metricas(g, [_fila_ticket(f"ses{i}", f"T-{i}", _iso_hace(1),
                                           10 * i) for i in range(1, 26)])
            self.gates(g, [_fila_gate(_iso_hace(1), i)
                            for i in range(1, 26)])
            with contextlib.redirect_stderr(io.StringIO()) as ruido:
                vigentes = umbrales.leer(g)
            self.assertEqual(ruido.getvalue(), "", msg=repr(datos))
            self.assertEqual(vigentes["ticket_p90_s"], 0)
            self.assertEqual(vigentes["gate_p90_s"], 0)
            salida = dream.umbrales([g])
            doc = self.propuestos(g)
            self.assertIsNone(doc["ticket"]["actual_s"], msg=repr(datos))
            self.assertIsNone(doc["gate"]["actual_s"], msg=repr(datos))
            self.assertIn("ticket: actual sin umbral → propuesto 230 s",
                          salida)

    def test_clave_desconocida_sigue_invalidando_todo(self):
        g = self.gestion()
        self.umbrales_json(g, {"ticket_p90_s": 1800, "otra_clave": 1})
        self.aplicado_hace(g)
        with contextlib.redirect_stderr(io.StringIO()) as ruido:
            vigentes = umbrales.leer(g)
        self.assertEqual(vigentes, umbrales.POR_DEFECTO)
        self.assertIn("[bloqueo]", ruido.getvalue())
        self.metricas(g, [_fila_ticket(f"ses{i}", f"T-{i}", _iso_hace(1),
                                       10 * i) for i in range(1, 26)])
        self.gates(g, [_fila_gate(_iso_hace(1), i) for i in range(1, 26)])
        salida = dream.umbrales([g])
        doc = self.propuestos(g)
        self.assertIsNone(doc["ticket"]["actual_s"])
        self.assertIn("ticket: actual sin umbral → propuesto 230 s",
                      salida)

    def test_cli_umbrales_y_uso(self):
        g = self.gestion()
        self.metricas(g, [_fila_ticket(f"ses{i}", f"T-{i}", _iso_hace(1),
                                       10 * i) for i in range(1, 26)])
        self.gates(g, [_fila_gate(_iso_hace(1), i) for i in range(1, 26)])
        r = self._cli_umbrales(g)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("ticket: actual sin umbral → propuesto 230 s "
                      "(proyecto, n=25)", r.stdout)
        self.assertTrue(os.path.isfile(
            os.path.join(g, ".sesiones", "dream",
                         "umbrales-propuestos.json")))
        self.assertEqual(dream.main(["umbrales"]), 2)
        self.assertEqual(dream.main(["umbrales",
                                     os.path.join(self.tmp.name,
                                                  "no-existe")]), 1)


if __name__ == "__main__":
    unittest.main()
