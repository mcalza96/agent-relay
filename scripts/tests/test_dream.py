"""DREAM-F3: disparo manual con cursor (sin cron).

Fixtures de cursor + metricas.jsonl con firmas por clase: cada comando tiene
caso positivo y caso negativo, y cada test es rojo sin el cambio (verificado
por saboteo: `scripts/dream.py` ausente o con la marca/agregación rota hace
fallar el test correspondiente).
"""
import datetime
import gzip
import json
import os
import subprocess
import sys
import tempfile
import unittest
from integracion import salta_en_rapido
from unittest import mock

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


class ValidarTest(Base):
    """DREAM-F4: `validar` clasifica por las 5 reglas sin mutar el paquete.

    Fixture: paquete esquema 2 con una propuesta válida y cinco
    inválidas (una por regla). Cada test de rechazo muere si se quita su
    regla (verificado por saboteo) y vive con ella. T1: escalón fuera de
    1-4 se rechaza antes que justificación y escalón 4. T2: las firmas
    de `propuestas_previas` cuentan como duplicadas entre corridas.
    """

    def _paquete(self, propuestas, nombre="0-2.json", previas=None):
        path = os.path.join(self.tmp.name, "2026-11-18", nombre)
        os.makedirs(os.path.dirname(path), exist_ok=True)
        datos = {"esquema": 2, "propuestas": propuestas}
        if previas is not None:
            datos["propuestas_previas"] = previas
        with open(path, "w", encoding="utf-8") as f:
            json.dump(datos, f, ensure_ascii=False)
        return path

    def _completa(self, **cambios):
        prop = {"firma": {"clase": "uso_cli",
                          "clave": "entregar sin --pedido"},
                "escalon": 1, "devs": 3, "n": 7,
                "caso_positivo": "entregar sin --pedido pasa y debe fallar",
                "caso_negativo": "entregar con --pedido sigue pasando"}
        prop.update(cambios)
        return prop

    def _f4(self):
        valida = self._completa()
        duplicada = self._completa(devs=4, n=9)
        un_dev = {"firma": {"clase": "repeticion",
                            "clave": "pytest <wt> obs:1"},
                  "escalon": 1, "devs": 1, "n": 4,
                  "caso_positivo": "pasa y debe fallar",
                  "caso_negativo": "lo correcto sigue pasando"}
        sin_justificar = {
            "firma": {"clase": "repeticion", "clave": "reintento sin causa"},
            "escalon": 2, "devs": 3, "n": 5,
            "caso_positivo": "pasa y debe fallar",
            "caso_negativo": "lo correcto sigue pasando"}
        escalon4 = {"firma": {"clase": "uso_cli", "clave": "nota al dueño"},
                    "escalon": 4,
                    "por_que_no_mas_arriba": "solo el dueño decide",
                    "devs": 3, "n": 6,
                    "caso_positivo": "pasa y debe fallar",
                    "caso_negativo": "lo correcto sigue pasando"}
        sin_casos = {"firma": {"clase": "repeticion", "clave": "loop sin fin"},
                     "escalon": 1, "devs": 2, "n": 3,
                     "caso_positivo": "pasa y debe fallar"}
        return self._paquete([valida, duplicada, un_dev, sin_justificar,
                              escalon4, sin_casos])

    def test_positivo_acepta_propuesta_completa(self):
        salida, rechazadas = dream.validar([self._paquete([self._completa()])])
        self.assertEqual(rechazadas, 0)
        self.assertIn("aceptadas: 1", salida)
        self.assertIn("uso_cli | entregar sin --pedido", salida)
        self.assertIn("rechazadas: 0", salida)
        self.assertIn("duplicadas: 0", salida)

    def test_rechazo_duplicada_firma_con_propuesta_y_cuenta(self):
        salida, rechazadas = dream.validar([self._f4()])
        self.assertIn("aceptadas: 1", salida)
        self.assertIn("rechazadas: 5", salida)
        self.assertIn("duplicadas: 1", salida)
        dups = [l for l in salida.splitlines()
                if l.startswith("- ") and "duplicada" in l]
        self.assertEqual(len(dups), 1)
        self.assertIn("entregar sin --pedido", dups[0])

    def test_rechazo_devs_menor_2(self):
        salida, _ = dream.validar([self._f4()])
        devs = [l for l in salida.splitlines() if "pytest <wt> obs:1" in l]
        self.assertEqual(len(devs), 1)
        self.assertIn("devs < 2", devs[0])

    def test_rechazo_escalon_mayor_1_sin_justificacion(self):
        salida, _ = dream.validar([self._f4()])
        just = [l for l in salida.splitlines()
                if "reintento sin causa" in l]
        self.assertEqual(len(just), 1)
        self.assertIn("por_que_no_mas_arriba", just[0])

    def test_rechazo_escalon_4_aunque_justifique(self):
        salida, _ = dream.validar([self._f4()])
        cuatro = [l for l in salida.splitlines() if "nota al dueño" in l]
        self.assertEqual(len(cuatro), 1)
        self.assertIn("escalon 4", cuatro[0])

    def test_rechazo_sin_casos(self):
        salida, _ = dream.validar([self._f4()])
        casos = [l for l in salida.splitlines() if "loop sin fin" in l]
        self.assertEqual(len(casos), 1)
        self.assertIn("caso_positivo", casos[0])

    def test_rechazo_escalon_fuera_de_rango_aunque_justifique(self):
        for escalon in (9, 0):
            prop = self._completa(
                escalon=escalon,
                por_que_no_mas_arriba="la justificación no salva el rango",
                firma={"clase": "repeticion",
                       "clave": f"escalon {escalon}"})
            salida, rechazadas = dream.validar([self._paquete([prop])])
            self.assertEqual(rechazadas, 1, f"escalon={escalon}")
            linea = [l for l in salida.splitlines()
                     if f"escalon {escalon}" in l]
            self.assertEqual(len(linea), 1)
            self.assertIn("escalon", linea[0])

    def test_positivo_escalones_1_a_3_con_justificacion_cuando_corresponde(self):
        p1 = self._completa(firma={"clase": "uso_cli", "clave": "e1"})
        p2 = self._completa(escalon=2, por_que_no_mas_arriba="porque sí",
                            firma={"clase": "uso_cli", "clave": "e2"})
        p3 = self._completa(escalon=3, por_que_no_mas_arriba="porque sí",
                            firma={"clase": "uso_cli", "clave": "e3"})
        salida, rechazadas = dream.validar([self._paquete([p1, p2, p3])])
        self.assertEqual(rechazadas, 0)
        self.assertIn("aceptadas: 3", salida)

    def test_rechazo_duplicada_de_paquete_previo_y_cuenta(self):
        firma = {"clase": "uso_cli", "clave": "entregar sin --pedido"}
        self._paquete([self._completa(firma=firma)], nombre="previo.json")
        nuevo = self._paquete(
            [self._completa(firma=firma, devs=5)],
            nombre="nuevo.json",
            previas=[{"paquete": "previo.json"}])
        salida, rechazadas = dream.validar([nuevo])
        self.assertEqual(rechazadas, 1)
        self.assertIn("aceptadas: 0", salida)
        dups = [l for l in salida.splitlines()
                if l.startswith("- ") and "duplicada" in l]
        self.assertEqual(len(dups), 1)
        self.assertIn("duplicadas: 1", salida)

    def test_positivo_firma_no_listada_en_previo_se_evalua_por_merito(self):
        self._paquete([self._completa()], nombre="previo.json")
        otra = self._completa(firma={"clase": "repeticion",
                                     "clave": "firma nueva"})
        nuevo = self._paquete([otra], nombre="nuevo.json",
                              previas=[{"paquete": "previo.json"}])
        salida, rechazadas = dream.validar([nuevo])
        self.assertEqual(rechazadas, 0)
        self.assertIn("aceptadas: 1", salida)

    def test_previo_inexistente_no_bloquea_la_corrida(self):
        nuevo = self._paquete(
            [self._completa()], nombre="nuevo.json",
            previas=[{"paquete": "borrado.json"}])
        salida, rechazadas = dream.validar([nuevo])
        self.assertEqual(rechazadas, 0)
        self.assertIn("aceptadas: 1", salida)

    def test_negativo_esquema_distinto(self):
        path = os.path.join(self.tmp.name, "viejo.json")
        with open(path, "w", encoding="utf-8") as f:
            json.dump({"esquema": 1, "propuestas": []}, f)
        with self.assertRaises(ValueError):
            dream.validar([path])

    def test_negativo_sin_propuestas(self):
        path = os.path.join(self.tmp.name, "sin.json")
        with open(path, "w", encoding="utf-8") as f:
            json.dump({"esquema": 2}, f)
        with self.assertRaises(ValueError):
            dream.validar([path])

    def test_negativo_paquete_inexistente(self):
        with self.assertRaises(ValueError):
            dream.validar([os.path.join(self.tmp.name, "no-existe.json")])

    def test_no_muta_el_paquete(self):
        path = self._f4()
        with open(path, "rb") as f:
            antes = f.read()
        dream.validar([path])
        with open(path, "rb") as f:
            self.assertEqual(f.read(), antes)


@salta_en_rapido
class EfectoTest(Base):
    """DREAM-F5: `efecto` compara frecuencia por 100 sesiones de la firma
    a ambos lados del merge (`inicio < merge` vs `inicio >= merge`).

    Fixtures de juguete a ambos lados de un merge fijo. Rojo verificado:
    sin `efecto` todos mueren (AttributeError) y el empate muere si la
    regla usa `<=` en vez de `<` estricto.
    """
    MERGE = "2026-11-18T10:00:00-03:00"
    FIRMA = "uso_cli|dev_worktree.py entregar"
    A1 = "2026-11-18T08:00:00-03:00"
    A2 = "2026-11-18T09:00:00-03:00"
    D1 = "2026-11-18T10:00:00-03:00"
    D2 = "2026-11-18T11:00:00-03:00"
    OTRA = {"clase": "repeticion", "clave": "otra firma", "n": 1}

    def test_baja_efecto_real(self):
        self.metricas([
            _fila("a1", self.A1, [USO_CLI]), _fila("a2", self.A1, [USO_CLI]),
            _fila("a3", self.A2, [USO_CLI]), _fila("a4", self.A2, [self.OTRA]),
            _fila("d1", self.D1, [USO_CLI]), _fila("d2", self.D2, [self.OTRA]),
            _fila("d3", self.D2, [self.OTRA]), _fila("d4", self.D1, [self.OTRA])])
        salida, real = dream.efecto(self.gestion, self.FIRMA, self.MERGE)
        self.assertTrue(real)
        self.assertIn("frecuencia=75.0 por 100 sesiones", salida)
        self.assertIn("frecuencia=25.0 por 100 sesiones", salida)
        self.assertIn("efecto real", salida)

    def test_no_baja_vuelve_al_paquete(self):
        self.metricas([
            _fila("a1", self.A1, [USO_CLI]), _fila("a2", self.A1, [self.OTRA]),
            _fila("a3", self.A2, [self.OTRA]), _fila("a4", self.A2, [self.OTRA]),
            _fila("d1", self.D1, [USO_CLI]), _fila("d2", self.D2, [USO_CLI]),
            _fila("d3", self.D2, [USO_CLI]), _fila("d4", self.D1, [self.OTRA])])
        salida, real = dream.efecto(self.gestion, self.FIRMA, self.MERGE)
        self.assertFalse(real)
        self.assertIn("frecuencia=25.0 por 100 sesiones", salida)
        self.assertIn("frecuencia=75.0 por 100 sesiones", salida)
        self.assertIn("vuelve al paquete", salida)

    def test_empate_vuelve_al_paquete(self):
        self.metricas([_fila("a1", self.A1, [USO_CLI]),
                       _fila("a2", self.A2, [self.OTRA]),
                       _fila("d1", self.D1, [USO_CLI]),
                       _fila("d2", self.D2, [self.OTRA])])
        salida, real = dream.efecto(self.gestion, self.FIRMA, self.MERGE)
        self.assertFalse(real)
        self.assertIn("vuelve al paquete", salida)

    def test_inicio_igual_al_merge_cuenta_despues(self):
        self.metricas([_fila("a1", self.A1, [USO_CLI]),
                       _fila("d1", self.D1, [self.OTRA])])
        salida, real = dream.efecto(self.gestion, self.FIRMA, self.MERGE)
        self.assertTrue(real)
        self.assertIn("efecto real", salida)
        self.assertIn("antes: 1 sesiones, 1 tocan", salida)
        self.assertIn("después: 1 sesiones, 0 tocan", salida)

    def test_merge_invalido_falla_sin_pr_vinculado(self):
        self.metricas([_fila("a1", self.A1, [USO_CLI])])
        with self.assertRaises(ValueError) as ctx:
            dream.efecto(self.gestion, self.FIRMA, "sha-inexistente-zzz")
        self.assertIn("sin PR vinculado", str(ctx.exception))

    def test_ventana_antes_vacia_sin_con_que_comparar(self):
        self.metricas([_fila("d1", self.D1, [USO_CLI]),
                       _fila("d2", self.D2, [self.OTRA])])
        with self.assertRaises(ValueError) as ctx:
            dream.efecto(self.gestion, self.FIRMA, self.MERGE)
        self.assertIn("sin con qué comparar", str(ctx.exception))

    def test_ventana_despues_vacia_sin_con_que_comparar(self):
        self.metricas([_fila("a1", self.A1, [USO_CLI])])
        with self.assertRaises(ValueError) as ctx:
            dream.efecto(self.gestion, self.FIRMA, self.MERGE)
        self.assertIn("sin con qué comparar", str(ctx.exception))

    def test_merge_sha_se_resuelve_por_git(self):
        sha = subprocess.run(
            ["git", "rev-parse", "HEAD"], capture_output=True, text=True,
            cwd=RAIZ, timeout=60).stdout.strip()
        iso = subprocess.run(
            ["git", "log", "-1", "--format=%cI", sha], capture_output=True,
            text=True, cwd=RAIZ, timeout=60).stdout.strip()
        self.assertTrue(sha and iso)
        antes = (dream._parse_iso(iso)
                 - datetime.timedelta(days=1)).isoformat()
        despues = (dream._parse_iso(iso)
                   + datetime.timedelta(hours=1)).isoformat()
        self.metricas([_fila("a1", antes, [USO_CLI]),
                       _fila("a2", antes, [USO_CLI]),
                       _fila("d1", despues, [self.OTRA]),
                       _fila("d2", despues, [self.OTRA])])
        salida, real = dream.efecto(self.gestion, self.FIRMA, sha)
        self.assertTrue(real)
        self.assertIn("efecto real", salida)

    def test_merge_sin_git_cae_a_iso_o_sin_pr(self):
        iso = "2026-11-18T10:00:00-03:00"
        with mock.patch.object(dream.subprocess, "run",
                               side_effect=OSError("sin git")):
            self.assertEqual(dream._fecha_merge(iso),
                             dream._parse_iso(iso))
            with self.assertRaises(ValueError) as ctx:
                dream._fecha_merge("sha-inexistente-zzz")
        self.assertIn("sin PR vinculado", str(ctx.exception))

    def test_no_muta_nada(self):
        self.metricas([_fila("a1", self.A1, [USO_CLI]),
                       _fila("d1", self.D1, [self.OTRA])])
        base = os.path.join(self.gestion, ".sesiones")
        antes = sorted(os.listdir(base))
        dream.efecto(self.gestion, self.FIRMA, self.MERGE)
        self.assertEqual(sorted(os.listdir(base)), antes)


@salta_en_rapido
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

    def _paquete_cli(self, propuestas):
        path = os.path.join(self.tmp.name, "paquete.json")
        with open(path, "w", encoding="utf-8") as f:
            json.dump({"esquema": 2, "propuestas": propuestas}, f)
        return path

    def _valida_cli(self):
        return {"firma": {"clase": "uso_cli", "clave": "entregar sin --pedido"},
                "escalon": 1, "devs": 3, "n": 7,
                "caso_positivo": "pasa y debe fallar",
                "caso_negativo": "lo correcto sigue pasando"}

    def test_cli_validar_acepta_sale_0(self):
        r = self._cli("validar", self._paquete_cli([self._valida_cli()]))
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("aceptadas: 1", r.stdout)
        self.assertIn("duplicadas: 0", r.stdout)

    def test_cli_validar_rechaza_sale_1_con_regla(self):
        mala = dict(self._valida_cli(), devs=1)
        mala["firma"] = {"clase": "repeticion", "clave": "una sola vez"}
        r = self._cli("validar", self._paquete_cli([self._valida_cli(), mala]))
        self.assertEqual(r.returncode, 1, r.stderr)
        self.assertIn("aceptadas: 1", r.stdout)
        self.assertIn("rechazadas: 1", r.stdout)
        self.assertIn("devs < 2", r.stdout)

    def test_cli_validar_sin_ruta_falla_uso(self):
        r = self._cli("validar")
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("Uso:", r.stderr)

    def test_cli_efecto_real_sale_0(self):
        self.metricas([_fila("a1", I1, [USO_CLI]),
                       _fila("d1", I4, [REP])])
        r = self._cli("efecto", self.gestion, "uso_cli|dev_worktree.py entregar",
                      "2026-11-18T12:00:00-03:00")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("efecto real", r.stdout)
        self.assertIn("frecuencia=", r.stdout)

    def test_cli_efecto_no_baja_sale_1_y_vuelve(self):
        self.metricas([_fila("a1", I1, [REP]),
                       _fila("d1", I4, [USO_CLI])])
        r = self._cli("efecto", self.gestion, "uso_cli|dev_worktree.py entregar",
                      "2026-11-18T12:00:00-03:00")
        self.assertEqual(r.returncode, 1, r.stderr)
        self.assertIn("vuelve al paquete", r.stdout)

    def test_cli_efecto_merge_invalido_sale_2(self):
        self.metricas([_fila("a1", I1, [USO_CLI])])
        r = self._cli("efecto", self.gestion, "uso_cli|clave x",
                      "sha-inexistente-zzz")
        self.assertEqual(r.returncode, 2, r.stdout)
        self.assertIn("sin PR vinculado", r.stderr)

    def test_cli_efecto_ventana_vacia_sale_2(self):
        self.metricas([_fila("a1", I1, [USO_CLI])])
        r = self._cli("efecto", self.gestion, "uso_cli|dev_worktree.py entregar",
                      "2026-11-18T12:00:00-03:00")
        self.assertEqual(r.returncode, 2, r.stdout)
        self.assertIn("sin con qué comparar", r.stderr)

    def test_cli_efecto_sin_merge_falla_uso(self):
        r = self._cli("efecto", self.gestion)
        self.assertEqual(r.returncode, 2)
        self.assertIn("Uso:", r.stderr)

    def test_cli_efecto_sin_merge_informa_uso_unico(self):
        r = self._cli("efecto", self.gestion)
        self.assertEqual(r.returncode, 2)
        for linea in ("estado <gestion>", "ciclo <gestion>",
                      "pmpo <gestion>", "validar <paquete>",
                      "efecto <gestion>"):
            self.assertIn(linea, r.stderr)


@salta_en_rapido
class RecalcularTest(Base):
    """DREAM-F2c: `recalcular` re-deriva firmas desde el .gz con el
    firmas.py vigente (punto único) y reescribe atómico.

    Fixture: fila vieja partida (misma regla, dos comandos -> dos firmas
    con clave regla+comando) más .gz con 3 tool iguales (repeticion) y
    .bloqueos.log con las dos líneas bajo la misma regla. Sin el cambio
    todos mueren (AttributeError: no hay `recalcular`).
    """

    SID = "ses_vieja_partida"

    def _tool(self, cmd, salida="sal", exit=0):
        return {"content": [{
            "type": "tool", "name": "shell",
            "state": {"input": {"command": cmd},
                      "metadata": {"exit": exit},
                      "content": [{"text": salida}]}}]}

    def _gz(self, sid, mensajes):
        dest = os.path.join(self.gestion, ".sesiones", "2026-11",
                            f"{sid}.jsonl.gz")
        os.makedirs(os.path.dirname(dest), exist_ok=True)
        with gzip.open(dest, "wt", encoding="utf-8") as gz:
            gz.write(json.dumps({"tabla": "session_v2",
                                 "fila": {"id": sid}}) + "\n")
            for tipo, datos in mensajes:
                gz.write(json.dumps({"tabla": "session_message",
                                     "fila": {"type": tipo,
                                              "data": datos}}) + "\n")
        return f".sesiones/2026-11/{sid}.jsonl.gz"

    def _log(self, lineas):
        base = os.path.join(self.gestion, "inbox")
        os.makedirs(base, exist_ok=True)
        with open(os.path.join(base, ".bloqueos.log"), "w",
                  encoding="utf-8") as f:
            f.write("\n".join(lineas) + "\n")

    def _vieja_partida(self):
        msgs = [("assistant", self._tool("pytest <wt>", "sal"))] * 3
        archivo = self._gz(self.SID, msgs)
        self._log([
            f"2026-11-18T10:00:00Z {self.SID} \"cmd-a\" sleep-umbral resto",
            f"2026-11-18T10:01:00Z {self.SID} \"cmd-b\" sleep-umbral resto",
            f"2026-11-18T10:02:00Z {self.SID} \"sleep 5\" segundo-plano",
            "2026-11-18T10:03:00Z ses_otra \"cmd-a\" sleep-umbral resto",
        ])
        fila = _fila(self.SID, I1, [
            {"clase": "bloqueo_guard", "clave": "sleep-umbral cmd-a",
             "n": 1, "evidencia": ["linea vieja a"]},
            {"clase": "bloqueo_guard", "clave": "sleep-umbral cmd-b",
             "n": 1, "evidencia": ["linea vieja b"]},
            {"clase": "relanzamiento", "clave": "DREAM-X", "n": 2,
             "evidencia": ["ses_1", "ses_2"]},
        ], "DREAM-X")
        fila["archivo"] = archivo
        self.metricas([fila])

    def _firmas(self):
        with open(os.path.join(self.gestion, ".sesiones",
                               "metricas.jsonl"), encoding="utf-8") as f:
            return [json.loads(l) for l in f if l.strip()][0]["firmas"]

    def test_partida_misma_regla_queda_en_una_firma_con_clave_de_regla(self):
        self._vieja_partida()
        out = dream.recalcular(self.gestion)
        self.assertIn("recalculadas: 1 de 1 filas", out)
        bloqueos = [f for f in self._firmas()
                    if f["clase"] == "bloqueo_guard"]
        self.assertEqual(len(bloqueos), 1)
        self.assertEqual(bloqueos[0]["clave"], "sleep-umbral")
        self.assertEqual(bloqueos[0]["n"], 2)
        self.assertEqual(bloqueos[0]["evidencia"], ["cmd-a", "cmd-b"])

    def test_repeticion_se_rederiva_del_gz(self):
        self._vieja_partida()
        dream.recalcular(self.gestion)
        rep = [f for f in self._firmas() if f["clase"] == "repeticion"]
        self.assertEqual(len(rep), 1)
        self.assertEqual(rep[0]["n"], 3)

    def test_relanzamiento_se_preserva(self):
        self._vieja_partida()
        dream.recalcular(self.gestion)
        rela = [f for f in self._firmas() if f["clase"] == "relanzamiento"]
        self.assertEqual(rela, [{"clase": "relanzamiento",
                                "clave": "DREAM-X", "n": 2,
                                "evidencia": ["ses_1", "ses_2"]}])

    def test_doble_corrida_idempotente(self):
        self._vieja_partida()
        dream.recalcular(self.gestion)
        path = os.path.join(self.gestion, ".sesiones", "metricas.jsonl")
        with open(path, "rb") as f:
            primera = f.read()
        out = dream.recalcular(self.gestion)
        with open(path, "rb") as f:
            segunda = f.read()
        self.assertEqual(primera, segunda)
        self.assertIn("recalculadas: 1 de 1 filas", out)

    def test_gz_faltante_fila_igual_y_se_informa(self):
        self._vieja_partida()
        perdida = _fila("ses_perdida", I2, [USO_CLI], "DREAM-Y")
        perdida["archivo"] = ".sesiones/2026-11/no-existe.jsonl.gz"
        self.metricas([perdida])
        with open(os.path.join(self.gestion, ".sesiones",
                               "metricas.jsonl"), "rb") as f:
            linea_perdida = f.read().splitlines()[1]
        out = dream.recalcular(self.gestion)
        self.assertIn("recalculadas: 1 de 2 filas", out)
        self.assertIn("omitidas: 1", out)
        self.assertIn("ses_perdida", out)
        with open(os.path.join(self.gestion, ".sesiones",
                               "metricas.jsonl"), "rb") as f:
            lineas = f.read().splitlines()
        self.assertEqual(lineas[1], linea_perdida)
        self.assertEqual(json.loads(lineas[1])["firmas"], [USO_CLI])

    def test_gz_ilegible_fila_igual_y_se_informa(self):
        self._vieja_partida()
        malo = os.path.join(self.gestion, ".sesiones", "2026-11",
                            "ses_mala.jsonl.gz")
        with open(malo, "wb") as f:
            f.write(b"esto no es gzip")
        fila = _fila("ses_mala", I2, [USO_CLI], "DREAM-Y")
        fila["archivo"] = ".sesiones/2026-11/ses_mala.jsonl.gz"
        self.metricas([fila])
        out = dream.recalcular(self.gestion)
        self.assertIn("omitidas: 1", out)
        self.assertIn("ses_mala", out)
        with open(os.path.join(self.gestion, ".sesiones",
                               "metricas.jsonl"), encoding="utf-8") as f:
            filas = [json.loads(l) for l in f if l.strip()]
        self.assertEqual(filas[1]["firmas"], [USO_CLI])

    def test_sin_log_bloqueo_viejo_se_conserva(self):
        msgs = [("assistant", self._tool("pytest <wt>", "sal"))] * 3
        archivo = self._gz("ses_sinlog", msgs)
        vieja = {"clase": "bloqueo_guard", "clave": "regla-vieja cmd",
                 "n": 1, "evidencia": ["linea"]}
        fila = _fila("ses_sinlog", I1, [vieja], "DREAM-X")
        fila["archivo"] = archivo
        self.metricas([fila])
        out = dream.recalcular(self.gestion)
        self.assertIn("bloqueos.log ausente", out)
        self.assertEqual(
            [f for f in self._firmas_sinlog() if f["clase"]
             == "bloqueo_guard"], [vieja])

    def _firmas_sinlog(self):
        with open(os.path.join(self.gestion, ".sesiones",
                               "metricas.jsonl"), encoding="utf-8") as f:
            return [json.loads(l) for l in f if l.strip()][0]["firmas"]

    def test_no_toca_cursor_ni_gz_ni_deja_tmp(self):
        self._vieja_partida()
        base = os.path.join(self.gestion, ".sesiones", "dream")
        os.makedirs(base, exist_ok=True)
        cursor = os.path.join(base, "cursor.json")
        with open(cursor, "w", encoding="utf-8") as f:
            json.dump({"filas": 1}, f)
        gz = os.path.join(self.gestion, ".sesiones", "2026-11",
                          f"{self.SID}.jsonl.gz")
        import hashlib
        with open(gz, "rb") as f:
            sha_antes = hashlib.sha256(f.read()).hexdigest()
        dream.recalcular(self.gestion)
        with open(cursor, encoding="utf-8") as f:
            self.assertEqual(json.load(f), {"filas": 1})
        with open(gz, "rb") as f:
            self.assertEqual(hashlib.sha256(f.read()).hexdigest(), sha_antes)
        self.assertEqual([p for p in os.listdir(
            os.path.join(self.gestion, ".sesiones"))
            if p.endswith(".tmp")], [])

    def test_cli_recalcular_ok(self):
        self._vieja_partida()
        r = subprocess.run(
            [sys.executable, os.path.join(RAIZ, "scripts", "dream.py"),
             "recalcular", self.gestion],
            capture_output=True, text=True, cwd=RAIZ, timeout=60)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("recalculadas: 1 de 1 filas", r.stdout)

    def test_cli_negativo_gestion_sin_metricas(self):
        r = subprocess.run(
            [sys.executable, os.path.join(RAIZ, "scripts", "dream.py"),
             "recalcular", self.gestion],
            capture_output=True, text=True, cwd=RAIZ, timeout=60)
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("metricas.jsonl", r.stderr)


class RecalcularSinReglaTest(Base):
    """DREAM-F2c-r2 (M-159) + DREAM-PARSER: filas viejas con `"` sin escapar
    dejan un fragmento como regla (`p` en DREAM-F2, `t` en DREAM-F4).
    DREAM-PARSER: el fragmento no está en el catálogo (`REGLAS_GUARD`),
    así que no produce firma y cuenta como «no parsea»; el recálculo deja
    0 claves de 1 caracter y 0 firmas `bloqueo_guard` para esas líneas.
    (`_linea_bloqueo` no se toca a nivel sintáctico: DREAM-F7 fija su
    lectura en test_guard.py.)
    """

    P_SID = "ses_frag_p"
    T_SID = "ses_frag_t"
    P_LINEA = ('2026-11-18T19:08:35.557Z ses_frag_p '
               '"cp scripts/archivo_sesiones.py /tmp/archivo_sesiones.py.orig'
               ' && python3 -c " p = \'scripts/archivo_sesiones.py\' s = open("'
               ' segundo-plano')
    T_LINEA = ('2026-11-19T01:57:26.138Z ses_frag_t "python3 -c "'
               ' t = open(\'scripts/dream.py\').read() resto('
               ' segundo-plano')

    def _tool(self, cmd):
        return {"content": [{
            "type": "tool", "name": "shell",
            "state": {"input": {"command": cmd},
                      "metadata": {"exit": 0},
                      "content": [{"text": "sal"}]}}]}

    def _gz(self, sid):
        dest = os.path.join(self.gestion, ".sesiones", "2026-11",
                            f"{sid}.jsonl.gz")
        os.makedirs(os.path.dirname(dest), exist_ok=True)
        with gzip.open(dest, "wt", encoding="utf-8") as gz:
            gz.write(json.dumps({"tabla": "session_v2",
                                 "fila": {"id": sid}}) + "\n")
            gz.write(json.dumps({"tabla": "session_message",
                                 "fila": {"type": "assistant",
                                          "data": self._tool("echo ok")}})
                     + "\n")
        return f".sesiones/2026-11/{sid}.jsonl.gz"

    def _gestion_con_fragmentos(self):
        base = os.path.join(self.gestion, "inbox")
        os.makedirs(base, exist_ok=True)
        with open(os.path.join(base, ".bloqueos.log"), "w",
                  encoding="utf-8") as f:
            f.write(self.P_LINEA + "\n" + self.T_LINEA + "\n")
        for sid, clave, evidencia, ticket in (
                (self.P_SID, "p",
                 ["cp scripts/archivo_sesiones.py <wt> && python3 -c"],
                 "DREAM-F2"),
                (self.T_SID, "t", ["python3 -c"], "DREAM-F4")):
            fila = _fila(sid, I1, [{"clase": "bloqueo_guard",
                                    "clave": clave, "n": 1,
                                    "evidencia": evidencia}], ticket)
            fila["archivo"] = self._gz(sid)
            self.metricas([fila])

    def _claves_1char(self):
        with open(os.path.join(self.gestion, ".sesiones",
                               "metricas.jsonl"), encoding="utf-8") as f:
            filas = [json.loads(l) for l in f if l.strip()]
        return [f["clave"] for fila in filas for f in fila.get("firmas", [])
                if isinstance(f, dict) and len(str(f.get("clave"))) == 1]

    def test_fragmento_p_no_da_firma(self):
        self._gestion_con_fragmentos()
        dream.recalcular(self.gestion)
        self.assertEqual(self._claves_1char(), [])
        with open(os.path.join(self.gestion, ".sesiones",
                               "metricas.jsonl"), encoding="utf-8") as f:
            filas = [json.loads(l) for l in f if l.strip()]
        p = next(r for r in filas
                 if r["gen_ai.conversation.id"] == self.P_SID)
        bloqueos = [f for f in p["firmas"]
                    if f["clase"] == "bloqueo_guard"]
        self.assertEqual(bloqueos, [])

    def test_fragmento_t_no_da_firma(self):
        self._gestion_con_fragmentos()
        dream.recalcular(self.gestion)
        self.assertEqual(self._claves_1char(), [])
        with open(os.path.join(self.gestion, ".sesiones",
                               "metricas.jsonl"), encoding="utf-8") as f:
            filas = [json.loads(l) for l in f if l.strip()]
        t = next(r for r in filas
                 if r["gen_ai.conversation.id"] == self.T_SID)
        bloqueos = [f for f in t["firmas"]
                    if f["clase"] == "bloqueo_guard"]
        self.assertEqual(bloqueos, [])

    def test_normalizar_un_caracter_es_sin_regla(self):
        import firmas as firmas_mod
        self.assertEqual(firmas_mod.normalizar_clave_bloqueo("p"),
                         "sin-regla")
        self.assertEqual(firmas_mod.normalizar_clave_bloqueo("t"),
                         "sin-regla")
        self.assertEqual(firmas_mod.normalizar_clave_bloqueo(""), "sin-regla")
        self.assertEqual(firmas_mod.normalizar_clave_bloqueo('exit=$?";'),
                         "sin-regla")
        self.assertEqual(firmas_mod.normalizar_clave_bloqueo("import"),
                         "import")
        self.assertEqual(firmas_mod.normalizar_clave_bloqueo("sleep-umbral"),
                         "sleep-umbral")


def _subcomandos_uso(texto):
    """Subcomandos que nombra el USO (uno por línea `... dream.py <cmd>`)."""
    import re
    return [m.group(1) for linea in texto.splitlines()
            for m in [re.search(r"dream\.py\s+(\S+)", linea)] if m]


def verificar_tabla_uso(despacho, uso_args, uso):
    """Candado tabla-USO como función: levanta si USO y tabla divergen."""
    texto = uso.format(prog="dream.py")
    errores = [f"tabla sin USO: {cmd}" for cmd in despacho if cmd not in texto]
    errores += [f"USO sin tabla: {cmd}" for cmd in _subcomandos_uso(texto)
                if cmd not in despacho]
    if set(despacho) != set(uso_args):
        errores.append("argspec no cubre la tabla")
    if errores:
        raise AssertionError("; ".join(errores))


class TablaUsoTest(unittest.TestCase):
    """DREAM-DISPATCH (M-295): USO y dispatch salen de la misma tabla."""

    def test_claves_de_tabla_aparecen_en_uso(self):
        texto = dream.USO.format(prog="dream.py")
        for cmd in dream.DESPACHO:
            self.assertIn(cmd, texto)

    def test_subcomandos_de_uso_estan_en_tabla(self):
        texto = dream.USO.format(prog="dream.py")
        for cmd in _subcomandos_uso(texto):
            self.assertIn(cmd, dream.DESPACHO)

    def test_argspec_cubre_toda_la_tabla(self):
        self.assertEqual(set(dream.DESPACHO), set(dream._USO_ARGS))

    def test_ciclo_y_pmpo_bajo_la_tabla(self):
        for cmd in ("ciclo", "pmpo"):
            self.assertIn(cmd, dream.DESPACHO)


class LectorGateTest(Base):
    """DREAM-DISPATCH M-296: solo corridas (sin etapa o fusionado)."""

    I = "2026-11-19T12:00:00-03:00"

    def _merge_sano(self):
        return [
            {"inicio": self.I, "proyecto": "app", "ticket": "DREAM-D",
             "pr": 3, "etapa": "previa-fusion", "duracion_s": 2,
             "resultado": "limpia", "archivos": [], "carga_1m": 1.0},
            {"inicio": self.I, "proyecto": "app", "ticket": "DREAM-D",
             "pr": 3, "etapa": "fusionado", "duracion_s": 60,
             "resultado": "ok", "carga_1m": 1.0},
            {"inicio": self.I, "proyecto": "app", "ticket": "DREAM-D",
             "pr": 3, "etapa": "rojo-sin-fix", "duracion_s": 55,
             "resultado": "rojo", "carga_1m": 1.0},
            {"inicio": self.I, "proyecto": "app", "ticket": "DREAM-D",
             "pr": 3, "etapa": "mergear-total", "resultado": "total",
             "total_s": 119.0,
             "etapas": {"previa_s": 2, "fusionado_s": 60, "rojo_s": 55},
             "carga_1m": 1.0},
        ]

    def _gates(self, filas):
        base = os.path.join(self.gestion, ".sesiones")
        os.makedirs(base, exist_ok=True)
        with open(os.path.join(base, "gates.jsonl"), "a",
                   encoding="utf-8") as f:
            for fila in filas:
                f.write(json.dumps(fila, ensure_ascii=False) + "\n")

    def test_merge_sano_da_gates_rojos_0(self):
        self._gates(self._merge_sano())
        filas = dream.rework_pmpo(
            {}, dream.gates_pmpo(self.gestion), {"DREAM-D"})
        self.assertEqual(filas, [])
        self.assertEqual(sum(f["gates_rojos"] for f in filas), 0)

    def test_merge_sano_no_altera_duraciones_sanas(self):
        desde = dream._consciente(
            dream._parse_iso("2026-11-19T00:00:00-03:00"))
        hasta = dream._consciente(
            dream._parse_iso("2026-11-20T00:00:00-03:00"))
        legado = [dict(self._merge_sano()[1], etapa=None)]
        del legado[0]["etapa"]
        sanas_legado = dream._sanos_gate(legado, desde, hasta)
        sanas_etapas = dream._sanos_gate(self._merge_sano(), desde, hasta)
        self.assertEqual(sanas_legado, [60])
        self.assertEqual(sanas_etapas, sanas_legado)

    def test_rojo_sin_fix_tiene_vocabulario_propio(self):
        filas = self._merge_sano()
        self.assertEqual(dream._rojo_sin_fix_estado(filas[2]), "detecta")
        self.assertEqual(dream._rojo_sin_fix_estado(
            dict(filas[2], resultado="ok")), "no-detecta")
        self.assertEqual(dream._rojo_sin_fix_estado(
            dict(filas[2], resultado="tope")), "tope")
        self.assertIsNone(dream._rojo_sin_fix_estado(filas[1]))
        self.assertIsNone(dream._rojo_sin_fix_estado(
            {"resultado": "rojo"}))


if __name__ == "__main__":
    unittest.main()
