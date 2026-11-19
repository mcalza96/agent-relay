"""DREAM-F3: disparo manual con cursor (sin cron).

Fixtures de cursor + metricas.jsonl con firmas por clase: cada comando tiene
caso positivo y caso negativo, y cada test es rojo sin el cambio (verificado
por saboteo: `scripts/dream.py` ausente o con la marca/agregación rota hace
fallar el test correspondiente).
"""
import datetime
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

    def test_merge_tipo_fecha_se_resuelve_por_git_antes_que_iso(self):
        """T1 F5b: rev ambiguo tipo fecha se resuelve por git, no como ISO."""
        juguete = os.path.join(self.tmp.name, "juguete")
        os.makedirs(juguete)
        env = dict(os.environ,
                   GIT_AUTHOR_DATE="2020-01-05T12:00:00-03:00",
                   GIT_COMMITTER_DATE="2020-01-05T12:00:00-03:00")
        for args in (["git", "init", "-q"],
                     ["git", "config", "user.email", "t@t.cl"],
                     ["git", "config", "user.name", "t"]):
            r = subprocess.run(args, capture_output=True, text=True,
                               cwd=juguete, timeout=60)
            self.assertEqual(r.returncode, 0, r.stderr)
        with open(os.path.join(juguete, "f.txt"), "w",
                  encoding="utf-8") as f:
            f.write("x\n")
        for args in (["git", "add", "f.txt"],
                     ["git", "commit", "-qm", "c"],
                     ["git", "tag", "20261118"]):
            r = subprocess.run(args, capture_output=True, text=True,
                               cwd=juguete, timeout=60, env=env)
            self.assertEqual(r.returncode, 0, r.stderr)
        iso_git = subprocess.run(
            ["git", "log", "-1", "--format=%cI", "20261118"],
            capture_output=True, text=True, cwd=juguete,
            timeout=60).stdout.strip()
        esperado = dream._parse_iso(iso_git)
        self.assertTrue(esperado is not None and esperado.year == 2020)
        anterior = dream._repo_dream
        dream._repo_dream = lambda: juguete
        try:
            fecha = dream._fecha_merge("20261118")
        finally:
            dream._repo_dream = anterior
        self.assertEqual(fecha, esperado)

    def test_no_muta_nada(self):
        self.metricas([_fila("a1", self.A1, [USO_CLI]),
                       _fila("d1", self.D1, [self.OTRA])])
        base = os.path.join(self.gestion, ".sesiones")
        antes = sorted(os.listdir(base))
        dream.efecto(self.gestion, self.FIRMA, self.MERGE)
        self.assertEqual(sorted(os.listdir(base)), antes)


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

    def test_uso_unico_mismo_texto_en_todos_los_errores(self):
        """T2 F5b: un solo texto de uso (constante), mismos exits."""
        import contextlib
        import io

        def _corre(argv):
            err = io.StringIO()
            with contextlib.redirect_stderr(err):
                codigo = dream.main(argv)
            return codigo, err.getvalue()

        c1, u1 = _corre(["dream.py"])
        c2, u2 = _corre(["dream.py", "efecto", self.gestion])
        self.assertEqual(c1, 2)
        self.assertEqual(c2, 2)
        self.assertIn("Uso:", u1)
        self.assertIn("efecto <gestion> <clase|clave> <merge>", u2)
        self.assertEqual(u1, u2)
        self.assertEqual(u1, dream.USO.format(prog="dream.py"))

    def test_cli_efecto_sin_merge_falla_uso(self):
        r = self._cli("efecto", self.gestion)
        self.assertEqual(r.returncode, 2)
        self.assertIn("Uso:", r.stderr)


if __name__ == "__main__":
    unittest.main()
