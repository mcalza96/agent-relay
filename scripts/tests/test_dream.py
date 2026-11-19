"""DREAM-F3: disparo manual con cursor (sin cron).

Fixtures de cursor + metricas.jsonl con firmas por clase: cada comando tiene
caso positivo y caso negativo, y cada test es rojo sin el cambio (verificado
por saboteo: `scripts/dream.py` ausente o con la marca/agregación rota hace
fallar el test correspondiente).
"""
import json
import os
import subprocess
import sys
import tempfile
import unittest

HERE = os.path.dirname(__file__)
RAIZ = os.path.join(HERE, "..", "..")
sys.path.insert(0, os.path.join(HERE, ".."))
import dream  # noqa: E402

I1 = "2026-11-18T09:33:06-03:00"
I2 = "2026-11-18T10:15:00-03:00"
I3 = "2026-11-18T11:02:00-03:00"
I4 = "2026-11-19T08:00:00-03:00"

USO_CLI = {"clase": "uso_cli", "clave": "dev_worktree.py entregar", "n": 1}
REP = {"clase": "repeticion", "clave": "pytest <wt> obs:abcd1234", "n": 4}


def _fila(sid, inicio, firmas, ticket="DREAM-F1"):
    return {"gen_ai.conversation.id": sid, "titulo": f"dev {ticket} […]",
            "rol": "dev", "ticket": ticket,
            "inicio": inicio, "firmas": firmas,
            "archivo": f".sesiones/2026-11/{sid}.jsonl.gz", "esquema": 1}


class Base(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.gestion = os.path.join(self.tmp.name, "gestion")
        os.makedirs(self.gestion)

    def tearDown(self):
        self.tmp.cleanup()

    def metricas(self, filas):
        base = os.path.join(self.gestion, ".sesiones")
        os.makedirs(base, exist_ok=True)
        with open(os.path.join(base, "metricas.jsonl"), "a",
                   encoding="utf-8") as f:
            for fila in filas:
                f.write(json.dumps(fila, ensure_ascii=False) + "\n")

    def cursor(self):
        with open(os.path.join(self.gestion, ".sesiones", "dream",
                               "cursor.json"), encoding="utf-8") as f:
            return json.load(f)

    def paquetes(self):
        base = os.path.join(self.gestion, ".sesiones", "dream")
        out = []
        if os.path.isdir(base):
            for fecha in sorted(os.listdir(base)):
                d = os.path.join(base, fecha)
                if not os.path.isdir(d):
                    continue
                for nombre in sorted(os.listdir(d)):
                    if nombre.endswith(".json"):
                        out.append(f"{fecha}/{nombre}")
        return out

    def paquete(self, rel):
        with open(os.path.join(self.gestion, ".sesiones", "dream", rel),
                  encoding="utf-8") as f:
            return json.load(f)


class EstadoTest(Base):
    FILAS = [_fila("ses_a", I1, [USO_CLI], "DREAM-F1"),
             _fila("ses_b", I2, [USO_CLI], "DREAM-F2"),
             _fila("ses_c", I3, [REP], "DREAM-F1")]

    def test_positivo_agrega_firmas_y_marca_punto_critico(self):
        self.metricas(self.FILAS)
        out = dream.estado(self.gestion)
        self.assertIn("sesiones nuevas: 3", out)
        self.assertIn("- repeticion: 1 firma(s), n=4, devs=1", out)
        self.assertIn("- uso_cli: 1 firma(s), n=2, devs=2 [punto crítico]",
                      out)
        self.assertIn("[punto crítico] uso_cli | dev_worktree.py entregar | "
                      "n=2 devs=2 tickets=DREAM-F1,DREAM-F2", out)
        self.assertIn("- repeticion | pytest <wt> obs:abcd1234 | "
                      "n=4 devs=1 tickets=DREAM-F1", out)

    def test_positivo_desde_origen_sin_cursor(self):
        self.metricas(self.FILAS[:1])
        out = dream.estado(self.gestion)
        self.assertIn("desde: origen", out)

    def test_negativo_cursor_filtra_viejas(self):
        self.metricas(self.FILAS)
        dream.preparar(self.gestion)
        self.metricas([_fila("ses_d", I4, [USO_CLI], "DREAM-F3")])
        out = dream.estado(self.gestion)
        self.assertIn("sesiones nuevas: 1", out)
        self.assertIn("desde: fila 3", out)

    def test_negativo_sin_filas_nuevas(self):
        self.metricas(self.FILAS)
        dream.preparar(self.gestion)
        self.assertEqual(dream.estado(self.gestion),
                         "sesiones nuevas: 0\n"
                         "sin filas nuevas desde el cursor.\n")

    def test_negativo_sin_metricas(self):
        with self.assertRaises(ValueError):
            dream.estado(self.gestion)

    def test_negativo_cursor_corrupto(self):
        self.metricas(self.FILAS)
        base = os.path.join(self.gestion, ".sesiones", "dream")
        os.makedirs(base, exist_ok=True)
        with open(os.path.join(base, "cursor.json"), "w",
                   encoding="utf-8") as f:
            f.write("{no json")
        with self.assertRaises(ValueError):
            dream.estado(self.gestion)


class PrepararTest(Base):
    def test_positivo_escribe_paquete_y_mueve_cursor(self):
        self.metricas([_fila("ses_a", I1, [USO_CLI], "DREAM-F1"),
                       _fila("ses_b", I2, [USO_CLI, REP], "DREAM-F2")])
        out = dream.preparar(self.gestion)
        self.assertIn("paquete: .sesiones/dream/2026-11-18/0-2.json "
                      "(2 sesiones, 2 firmas)", out)
        paquete = self.paquete("2026-11-18/0-2.json")
        self.assertEqual(paquete["desde"], I1)
        self.assertEqual(paquete["hasta"], I2)
        self.assertEqual(paquete["desde_fila"], 0)
        self.assertEqual(paquete["hasta_fila"], 2)
        self.assertEqual(paquete["sesiones"], 2)
        self.assertEqual(paquete["esquema"], 2)
        self.assertEqual(paquete["propuestas_previas"], [])
        cli = next(f for f in paquete["firmas"]
                   if f["clase"] == "uso_cli")
        self.assertEqual(cli, {"clase": "uso_cli",
                               "clave": "dev_worktree.py entregar",
                               "n": 2, "devs": 2,
                               "tickets": ["DREAM-F1", "DREAM-F2"],
                               "archivos": [".sesiones/2026-11/ses_a.jsonl.gz",
                                            ".sesiones/2026-11/ses_b.jsonl.gz"],
                               "punto_critico": True})
        self.assertEqual(self.cursor(), {"filas": 2})

    def test_positivo_archivos_maximo_tres(self):
        filas = [_fila(f"ses_{i}", f"2026-11-18T0{i}:00:00-03:00", [REP],
                       "DREAM-F1") for i in range(1, 6)]
        self.metricas(filas)
        dream.preparar(self.gestion)
        paquete = self.paquete("2026-11-18/0-5.json")
        rep = paquete["firmas"][0]
        self.assertEqual(rep["n"], 20)
        self.assertEqual(rep["devs"], 5)
        self.assertEqual(len(rep["archivos"]), 3)

    def test_re_ejecutable_sin_duplicar(self):
        self.metricas([_fila("ses_a", I1, [USO_CLI], "DREAM-F1")])
        primero = dream.preparar(self.gestion)
        self.assertIn("1 sesiones, 1 firmas", primero)
        antes = (self.paquetes(), self.cursor())
        segundo = dream.preparar(self.gestion)
        self.assertEqual(segundo, "sin filas nuevas: cursor sin cambios.\n")
        self.assertEqual((self.paquetes(), self.cursor()), antes)

    def test_positivo_propuestas_previas(self):
        self.metricas([_fila("ses_a", I1, [USO_CLI], "DREAM-F1")])
        dream.preparar(self.gestion)
        self.metricas([_fila("ses_b", I4, [REP], "DREAM-F2")])
        dream.preparar(self.gestion)
        paquete = self.paquete("2026-11-19/1-2.json")
        self.assertEqual(paquete["desde"], I4)
        self.assertEqual(paquete["desde_fila"], 1)
        self.assertEqual(paquete["hasta_fila"], 2)
        self.assertEqual(paquete["propuestas_previas"],
                         [{"paquete": "2026-11-18/0-1.json",
                           "hasta": I1, "sesiones": 1}])

    def test_candado_inicio_anterior_archivado_despues_igual_se_procesa(self):
        a16 = "2026-11-18T16:00:00-03:00"
        b17 = "2026-11-18T17:00:00-03:00"
        c1630 = "2026-11-18T16:30:00-03:00"
        self.metricas([_fila("ses_a", a16, [USO_CLI], "DREAM-F1"),
                       _fila("ses_b", b17, [USO_CLI], "DREAM-F2")])
        dream.preparar(self.gestion)
        self.metricas([_fila("ses_c", c1630, [REP], "DREAM-F1")])
        out = dream.preparar(self.gestion)
        self.assertIn("1 sesiones", out)
        self.assertEqual(self.cursor(), {"filas": 3})
        segundo = self.paquete("2026-11-18/2-3.json")
        self.assertEqual(segundo["sesiones"], 1)
        self.assertEqual(segundo["firmas"][0]["clase"], "repeticion")

    def test_candado_segundo_preparar_mismo_dia_no_sobrescribe(self):
        a16 = "2026-11-18T16:00:00-03:00"
        b17 = "2026-11-18T17:00:00-03:00"
        d1730 = "2026-11-18T17:30:00-03:00"
        self.metricas([_fila("ses_a", a16, [USO_CLI], "DREAM-F1"),
                       _fila("ses_b", b17, [USO_CLI], "DREAM-F2")])
        dream.preparar(self.gestion)
        self.metricas([_fila("ses_d", d1730, [REP], "DREAM-F1")])
        dream.preparar(self.gestion)
        self.assertEqual(self.paquetes(),
                         ["2026-11-18/0-2.json", "2026-11-18/2-3.json"])
        primero = self.paquete("2026-11-18/0-2.json")
        segundo = self.paquete("2026-11-18/2-3.json")
        self.assertEqual(primero["sesiones"], 2)
        self.assertEqual((primero["desde"], primero["hasta"]), (a16, b17))
        self.assertEqual(segundo["sesiones"], 1)
        self.assertEqual((segundo["desde"], segundo["hasta"]),
                         (d1730, d1730))
        self.assertEqual(segundo["propuestas_previas"],
                         [{"paquete": "2026-11-18/0-2.json",
                           "hasta": b17, "sesiones": 2}])

    def test_negativo_cursor_formato_anterior_rechazado(self):
        self.metricas([_fila("ses_a", I1, [USO_CLI], "DREAM-F1")])
        base = os.path.join(self.gestion, ".sesiones", "dream")
        os.makedirs(base, exist_ok=True)
        with open(os.path.join(base, "cursor.json"), "w",
                   encoding="utf-8") as f:
            json.dump({"hasta": I1}, f)
        with self.assertRaises(ValueError):
            dream.preparar(self.gestion)
        self.assertEqual(self.paquetes(), [])

    def test_negativo_sin_metricas(self):
        with self.assertRaises(ValueError):
            dream.preparar(self.gestion)

    def test_negativo_cursor_corrupto_no_mueve_nada(self):
        self.metricas([_fila("ses_a", I1, [USO_CLI], "DREAM-F1")])
        base = os.path.join(self.gestion, ".sesiones", "dream")
        os.makedirs(base, exist_ok=True)
        with open(os.path.join(base, "cursor.json"), "w",
                   encoding="utf-8") as f:
            f.write("{}")
        with self.assertRaises(ValueError):
            dream.preparar(self.gestion)
        self.assertEqual(self.paquetes(), [])


class CliTest(Base):
    def _cli(self, *args):
        return subprocess.run(
            [sys.executable, os.path.join(RAIZ, "scripts", "dream.py"), *args],
            capture_output=True, text=True, cwd=RAIZ, timeout=60)

    def test_cli_estado_ok(self):
        self.metricas([_fila("ses_a", I1, [USO_CLI], "DREAM-F1")])
        r = self._cli("estado", self.gestion)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("sesiones nuevas: 1", r.stdout)

    def test_cli_preparar_ok(self):
        self.metricas([_fila("ses_a", I1, [USO_CLI], "DREAM-F1")])
        r = self._cli("preparar", self.gestion)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("cursor: fila 1", r.stdout)

    def test_cli_negativo_sin_argumentos(self):
        r = self._cli()
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("Uso:", r.stderr)

    def test_cli_negativo_comando_desconocido(self):
        r = self._cli("sonar", self.gestion)
        self.assertNotEqual(r.returncode, 0)

    def test_cli_negativo_gestion_sin_metricas(self):
        r = self._cli("estado", self.gestion)
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("metricas.jsonl", r.stderr)


if __name__ == "__main__":
    unittest.main()
