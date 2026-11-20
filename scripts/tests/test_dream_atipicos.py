"""Candados DREAM-ATIPICOS (dueño, M-213, parte 3 de 3, diseño §2):

Detección en `preparar` (ticket dev con `duracion_s` > umbral vigente, gate
con `duracion_s` > p90 vigente o `resultado = tope`, campo `atipicos`; sin
umbral no hay atípicos), `causas` de catálogo cerrado con `validar-atipicos`
que exige cita literal en la sesión archivada, firma `{clase: atipico,
clave: causa}` con caso (1) vs patrón (≥2) vs sistémica (relay en ≥2
proyectos), e informes generados por código (`dream/` en git).

Sin el cambio todos mueren (verificado por corrida contra HEAD: no hay
`atipicos`, `validar_atipicos` ni `informe_*`).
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

HERE = os.path.dirname(__file__)
sys.path.insert(0, os.path.join(HERE, ".."))
import dream  # noqa: E402
import firmas as firmas_mod  # noqa: E402

I1 = "2026-11-18T09:33:06-03:00"
I2 = "2026-11-18T10:15:00-03:00"


def _fila(sid, ticket, inicio, duracion, rol="dev"):
    fila = {"gen_ai.conversation.id": sid, "titulo": f"dev {ticket}",
            "rol": rol, "ticket": ticket, "firmas": [],
            "archivo": f".sesiones/2026-11/{sid}.jsonl.gz"}
    if inicio is not None:
        fila["inicio"] = inicio
    if duracion is not None:
        fila["duracion_s"] = duracion
    return fila


def _gate(inicio, duracion, resultado="ok", ticket="T-1"):
    fila = {"inicio": inicio, "proyecto": "g", "ticket": ticket,
            "pr": 1, "resultado": resultado, "carga_1m": 1.0}
    if duracion is not None:
        fila["duracion_s"] = duracion
    return fila


class Base(unittest.TestCase):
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

    def umbrales_json(self, gestion, datos):
        with open(os.path.join(gestion, "umbrales.json"), "w",
                   encoding="utf-8") as f:
            json.dump(datos, f)

    def gz(self, gestion, sid, textos):
        dest = os.path.join(gestion, ".sesiones", "2026-11",
                            f"{sid}.jsonl.gz")
        os.makedirs(os.path.dirname(dest), exist_ok=True)
        with gzip.open(dest, "wt", encoding="utf-8") as fh:
            fh.write(json.dumps({"tabla": "session_v2",
                                 "fila": {"id": sid}}) + "\n")
            for texto in textos:
                fh.write(json.dumps(
                    {"tabla": "session_message",
                     "fila": {"type": "assistant",
                              "data": {"texto": texto}}}) + "\n")
        return dest

    def causas(self, gestion, entradas):
        base = os.path.join(gestion, ".sesiones", "dream")
        os.makedirs(base, exist_ok=True)
        with open(os.path.join(base, "causas.json"), "w",
                   encoding="utf-8") as f:
            json.dump(entradas, f, ensure_ascii=False)

    def paquete(self, gestion, rel=None):
        base = os.path.join(gestion, ".sesiones", "dream")
        if rel is None:
            fechas = sorted(d for d in os.listdir(base)
                            if os.path.isdir(os.path.join(base, d)))
            nombres = sorted(n for n in os.listdir(
                os.path.join(base, fechas[-1])) if n.endswith(".json"))
            rel = f"{fechas[-1]}/{nombres[-1]}"
        with open(os.path.join(base, rel), encoding="utf-8") as f:
            return json.load(f)

    def causa(self, sid, clave, cita, **extra):
        entrada = {"sesion": sid, "causa": clave,
                   "evidencia": {"sesion": sid, "cita": cita},
                   "leccion": f"lección de {sid}"}
        entrada.update(extra)
        return entrada


class DeteccionTest(Base):
    def test_ticket_sobre_umbral_es_atipico_con_los_6_campos(self):
        g = self.gestion()
        self.umbrales_json(g, {"ticket_p90_s": 100})
        self.metricas(g, [_fila("ses_a", "T-1", I1, 250)])
        dream.preparar(g)
        self.assertEqual(self.paquete(g)["atipicos"],
                         [{"tipo": "ticket", "ticket": "T-1",
                           "sesion": "ses_a",
                           "archivo": ".sesiones/2026-11/ses_a.jsonl.gz",
                           "duracion_s": 250, "umbral_s": 100}])

    def test_ticket_bajo_umbral_y_pm_no_son_atipicos(self):
        g = self.gestion()
        self.umbrales_json(g, {"ticket_p90_s": 100})
        self.metricas(g, [_fila("ses_a", "T-1", I1, 50),
                          _fila("ses_pm", "T-1", I1, 5000, rol="pm")])
        dream.preparar(g)
        self.assertEqual(self.paquete(g)["atipicos"], [])

    def test_sin_umbral_vigente_no_hay_atipicos(self):
        g = self.gestion()
        self.metricas(g, [_fila("ses_a", "T-1", I1, 99999)])
        self.gates(g, [_gate(I1, 99999)])
        dream.preparar(g)
        self.assertEqual(self.paquete(g)["atipicos"], [])

    def test_gate_sobre_p90_es_atipico(self):
        g = self.gestion()
        self.umbrales_json(g, {"gate_p90_s": 60})
        self.metricas(g, [_fila("ses_a", "T-1", I1, 10)])
        self.gates(g, [_gate(I1, 200)])
        dream.preparar(g)
        atipicos = self.paquete(g)["atipicos"]
        self.assertEqual(atipicos,
                         [{"tipo": "gate", "ticket": "T-1", "sesion": None,
                           "archivo": ".sesiones/gates.jsonl",
                           "duracion_s": 200, "umbral_s": 60,
                           "resultado": "ok"}])

    def test_gate_tope_es_atipico_aunque_no_haya_umbral(self):
        g = self.gestion()
        self.metricas(g, [_fila("ses_a", "T-1", I1, 10)])
        self.gates(g, [_gate(I1, 5, resultado="tope")])
        dream.preparar(g)
        atipicos = self.paquete(g)["atipicos"]
        self.assertEqual(len(atipicos), 1)
        self.assertEqual(atipicos[0]["tipo"], "gate")
        self.assertEqual(atipicos[0]["resultado"], "tope")
        self.assertIsNone(atipicos[0]["umbral_s"])

    def test_gate_rojo_bajo_umbral_no_cuenta(self):
        g = self.gestion()
        self.umbrales_json(g, {"gate_p90_s": 60})
        self.metricas(g, [_fila("ses_a", "T-1", I1, 10)])
        self.gates(g, [_gate(I1, 5, resultado="rojo")])
        dream.preparar(g)
        self.assertEqual(self.paquete(g)["atipicos"], [])

    def test_gate_fuera_de_la_ventana_no_cuenta(self):
        g = self.gestion()
        self.umbrales_json(g, {"gate_p90_s": 60})
        self.metricas(g, [_fila("ses_a", "T-1", I1, 10)])
        viejo = (datetime.datetime.fromisoformat(I1)
                 - datetime.timedelta(days=40)).isoformat()
        self.gates(g, [_gate(viejo, 5000)])
        dream.preparar(g)
        self.assertEqual(self.paquete(g)["atipicos"], [])

    def test_paquete_sin_inicios_no_inventa_gate(self):
        g = self.gestion()
        self.umbrales_json(g, {"ticket_p90_s": 100})
        self.metricas(g, [_fila("ses_a", "T-1", None, 500)])
        self.gates(g, [_gate(I1, 5, resultado="tope")])
        dream.preparar(g)
        atipicos = self.paquete(g)["atipicos"]
        self.assertEqual(len(atipicos), 1)
        self.assertEqual(atipicos[0]["tipo"], "ticket")


class ValidarCausasTest(Base):
    CITA = "esperando candado /private/tmp/verificar-commit.lock"

    def gestion_con_sesion(self, sid="ses_a", textos=None):
        g = self.gestion()
        self.gz(g, sid, textos if textos is not None else [self.CITA])
        return g

    def test_acepta_causa_con_cita_literal_y_deriva_origen(self):
        g = self.gestion_con_sesion()
        self.causas(g, [self.causa("ses_a", "candado", self.CITA)])
        salida, rechazadas = dream.validar_atipicos(g)
        self.assertEqual(rechazadas, 0)
        self.assertIn("aceptadas: 1", salida)
        self.assertIn("- ses_a: candado (agent-relay)", salida)
        self.assertIn("rechazadas: 0", salida)

    def test_rechaza_cita_inventada(self):
        g = self.gestion_con_sesion()
        self.causas(g, [self.causa("ses_a", "candado", "cita que nadie dijo")])
        salida, rechazadas = dream.validar_atipicos(g)
        self.assertEqual(rechazadas, 1)
        self.assertIn("cita ausente", salida)

    def test_rechaza_cita_menor_de_20_caracteres(self):
        # Candado 1 CITA-MINIMA: literal pero de 19 < 20 (default) → rechaza.
        # Caracteres repetidos distintos por largo: "a" * 19 no es
        # subcadena de ningún otro texto del .gz.
        g = self.gestion()
        self.gz(g, "ses_a", ["a" * 19])
        self.causas(g, [self.causa("ses_a", "candado", "a" * 19)])
        salida, rechazadas = dream.validar_atipicos(g)
        self.assertEqual(rechazadas, 1)
        self.assertIn("demasiado corta", salida)

    def test_cita_de_20_o_mas_pasa_y_el_dueno_la_ajusta(self):
        # Candado 2 CITA-MINIMA: con el default, 20 caracteres pasan; el
        # dueño ajusta el mínimo editando umbrales.json (el dream solo lee
        # vía `umbrales.leer` y nunca escribe ese archivo).
        g = self.gestion()
        self.gz(g, "ses_a", ["b" * 20, "c" * 25, "d" * 30])
        self.causas(g, [self.causa("ses_a", "candado", "b" * 20)])
        _, rechazadas = dream.validar_atipicos(g)
        self.assertEqual(rechazadas, 0)
        self.umbrales_json(g, {"cita_minima": 30})
        with open(os.path.join(g, "umbrales.json"), "rb") as f:
            antes = f.read()
        self.causas(g, [self.causa("ses_a", "candado", "c" * 25)])
        salida, rechazadas = dream.validar_atipicos(g)
        self.assertEqual(rechazadas, 1)
        self.assertIn("demasiado corta", salida)
        self.causas(g, [self.causa("ses_a", "candado", "d" * 30)])
        _, rechazadas = dream.validar_atipicos(g)
        self.assertEqual(rechazadas, 0)
        with open(os.path.join(g, "umbrales.json"), "rb") as f:
            self.assertEqual(f.read(), antes)

    def test_rechaza_sesion_inexistente(self):
        g = self.gestion()
        self.causas(g, [self.causa("ses_fantasma", "candado", self.CITA)])
        salida, rechazadas = dream.validar_atipicos(g)
        self.assertEqual(rechazadas, 1)
        self.assertIn("sesion inexistente", salida)

    def test_rechaza_causa_fuera_del_catalogo(self):
        g = self.gestion_con_sesion()
        self.causas(g, [self.causa("ses_a", "duende", self.CITA)])
        salida, rechazadas = dream.validar_atipicos(g)
        self.assertEqual(rechazadas, 1)
        self.assertIn("fuera del catálogo", salida)

    def test_otra_sin_descripcion_rechaza_con_descripcion_acepta(self):
        g = self.gestion_con_sesion()
        self.causas(g, [self.causa("ses_a", "otra", self.CITA)])
        _, rechazadas = dream.validar_atipicos(g)
        self.assertEqual(rechazadas, 1)
        self.causas(g, [self.causa("ses_a", "otra", self.CITA,
                                  descripcion="algo nuevo que no calza")])
        salida, rechazadas = dream.validar_atipicos(g)
        self.assertEqual(rechazadas, 0)
        self.assertIn("(por clasificar)", salida)

    def test_origen_escrito_por_el_agente_se_ignora(self):
        g = self.gestion_con_sesion()
        self.causas(g, [self.causa("ses_a", "tests-lentos", self.CITA,
                                  origen="agent-relay")])
        validas, _ = dream._causas_validadas([g])
        self.assertEqual(len(validas), 1)
        self.assertEqual(validas[0]["origen"], "proyecto")

    def test_sin_causas_nada_que_validar(self):
        g = self.gestion()
        salida, rechazadas = dream.validar_atipicos(g)
        self.assertEqual(rechazadas, 0)
        self.assertIn("sin causas", salida)

    def test_causas_con_forma_distinta_de_lista_falla(self):
        g = self.gestion()
        base = os.path.join(g, ".sesiones", "dream")
        os.makedirs(base, exist_ok=True)
        with open(os.path.join(base, "causas.json"), "w",
                   encoding="utf-8") as f:
            json.dump({"causa": "candado"}, f)
        with self.assertRaises(ValueError):
            dream.validar_atipicos(g)


class CatalogoFirmasTest(Base):
    def test_catalogo_cerrado_con_los_11(self):
        self.assertEqual(firmas_mod.CAUSAS_ATIPICO,
                         firmas_mod.CAUSAS_RELAY
                         | firmas_mod.CAUSAS_PROYECTO | {"otra"})
        self.assertEqual(len(firmas_mod.CAUSAS_ATIPICO), 11)

    def test_origen_se_deriva_de_la_causa(self):
        for causa in ("candado", "gate-lento-relay", "wake", "lanzador",
                      "carga-maquina"):
            self.assertEqual(firmas_mod.origen_causa(causa), "agent-relay")
        for causa in ("ticket-grande", "tests-lentos", "tests-fragiles",
                      "archivo-caliente", "dependencia"):
            self.assertEqual(firmas_mod.origen_causa(causa), "proyecto")
        self.assertIsNone(firmas_mod.origen_causa("otra"))
        self.assertIsNone(firmas_mod.origen_causa("duende"))

    def test_causa_validada_es_firma_atipico(self):
        causas = [{"sesion": "ses_a", "causa": "candado",
                   "proyecto": "g"},
                  {"sesion": "ses_b", "causa": "candado",
                   "proyecto": "g"}]
        self.assertEqual(dream.firmas_atipico(causas),
                         [{"clase": "atipico", "clave": "candado",
                           "n": 2, "devs": 2,
                           "sesiones": ["ses_a", "ses_b"],
                           "proyectos": ["g"], "punto_critico": True}])

    def test_caso_patron_y_sistemica(self):
        self.assertEqual(dream._estado_causa("candado", {"s1"}, {"g"}),
                         "caso")
        self.assertEqual(dream._estado_causa("candado", {"s1", "s2"}, {"g"}),
                         "patrón")
        self.assertEqual(dream._estado_causa("candado", {"s1"},
                                             {"g1", "g2"}), "sistémica")
        self.assertEqual(dream._estado_causa("tests-lentos", {"s1"},
                                             {"g1", "g2"}), "caso")


class InformesTest(Base):
    CITA = "esperando candado /private/tmp/verificar-commit.lock"

    def test_proyecto_solo_proyecto_en_llano_sin_rutas(self):
        g = self.gestion()
        self.gz(g, "ses_a", [self.CITA, "suite lenta del proyecto: 40 min"])
        self.causas(g, [self.causa("ses_a", "tests-lentos",
                                   "suite lenta del proyecto: 40 min"),
                        self.causa("ses_a", "candado", self.CITA)])
        resumen, destino = dream.informe_proyecto(g)
        with open(destino, encoding="utf-8") as f:
            texto = f.read()
        self.assertIn("tests-lentos — caso", texto)
        self.assertIn("lección de ses_a", texto)
        self.assertNotIn("candado", texto)
        for prohibida in (".sesiones", "gates.jsonl", ".gz",
                          "verificar-commit"):
            self.assertNotIn(prohibida, texto)
        self.assertTrue(destino.startswith(
            os.path.join(g, "dream", "informe-")))
        self.assertIn("informe:", resumen)

    def test_proyecto_patron_marca_propuesta_y_repite_lecciones(self):
        g2 = self.gestion("h")
        for sid in ("ses_a", "ses_b"):
            self.gz(g2, sid, ["suite lenta del proyecto"])
        self.causas(g2, [self.causa("ses_a", "tests-lentos", "suite lenta del proyecto"),
                         self.causa("ses_b", "tests-lentos", "suite lenta del proyecto")])
        _, destino = dream.informe_proyecto(g2)
        with open(destino, encoding="utf-8") as f:
            texto = f.read()
        self.assertIn("tests-lentos — patrón", texto)
        self.assertIn("Veces: 2 en 2 sesiones.", texto)
        self.assertIn("requiere propuesta de código", texto)

    def test_mantenedor_junta_gestiones_y_marca_sistemica(self):
        g1 = self.gestion("g1")
        g2 = self.gestion("g2")
        for g in (g1, g2):
            self.gz(g, "ses_a", [self.CITA])
            self.causas(g, [self.causa("ses_a", "candado", self.CITA)])
        destino = os.path.join(self.tmp.name, "informe-mantenedor.md")
        resumen, _ = dream.informe_mantenedor([g1, g2], destino=destino)
        with open(destino, encoding="utf-8") as f:
            texto = f.read()
        self.assertIn("causa | proyectos | atípicos | evidencia "
                      "(sesión + cita) | estado | propuesta", texto)
        self.assertIn("sistémica", texto)
        self.assertIn("ses_a: " + self.CITA, texto)
        self.assertIn("g1, g2", texto)
        self.assertIn("obligatoria, escalón 1", texto)
        self.assertIn("informe:", resumen)

    def test_mantenedor_caso_sin_propuesta(self):
        g = self.gestion()
        self.gz(g, "ses_a", [self.CITA])
        self.causas(g, [self.causa("ses_a", "candado", self.CITA)])
        destino = os.path.join(self.tmp.name, "m-caso.md")
        dream.informe_mantenedor([g], destino=destino)
        with open(destino, encoding="utf-8") as f:
            texto = f.read()
        self.assertIn("caso", texto)
        self.assertIn("— (caso: sin propuesta)", texto)

    def test_mantenedor_sin_relay_escribe_tabla_vacia(self):
        g = self.gestion()
        self.gz(g, "ses_a", ["suite lenta del proyecto"])
        self.causas(g, [self.causa("ses_a", "tests-lentos", "suite lenta del proyecto")])
        destino = os.path.join(self.tmp.name, "m-vacio.md")
        dream.informe_mantenedor([g], destino=destino)
        with open(destino, encoding="utf-8") as f:
            texto = f.read()
        self.assertIn("| causa |", texto.replace(
            "causa | proyectos", "| causa |"))
        self.assertNotIn("tests-lentos", texto)

    def test_rechazadas_no_entran_al_informe(self):
        g = self.gestion()
        self.gz(g, "ses_a", [self.CITA])
        self.causas(g, [self.causa("ses_a", "candado", "cita inventada")])
        _, destino = dream.informe_proyecto(g)
        with open(destino, encoding="utf-8") as f:
            texto = f.read()
        self.assertIn("0 causas validadas", texto)
        self.assertNotIn("candado", texto)

    def test_mantenedor_por_defecto_escribe_bajo_gestion_no_cwd(self):
        g = self.gestion()
        self.gz(g, "ses_a", [self.CITA])
        self.causas(g, [self.causa("ses_a", "candado", self.CITA)])
        otro_cwd = tempfile.mkdtemp(dir=self.tmp.name)
        anterior = os.getcwd()
        os.chdir(otro_cwd)
        try:
            _, destino = dream.informe_mantenedor([g])
        finally:
            os.chdir(anterior)
        self.assertTrue(os.path.isabs(destino))
        self.assertTrue(destino.startswith(
            os.path.join(g, "dream") + os.sep))
        self.assertTrue(os.path.isfile(destino))
        self.assertFalse(os.path.exists(os.path.join(
            otro_cwd, "dream")))

    def test_proyecto_dedup_recomendacion_repetida(self):
        g = self.gestion()
        self.gz(g, "ses_a", ["suite lenta del proyecto"])
        self.gz(g, "ses_b", ["suite lenta del proyecto"])
        misma = "achicar el ticket antes de codear"
        self.causas(g, [self.causa("ses_a", "tests-lentos",
                                   "suite lenta del proyecto",
                                   leccion=misma),
                        self.causa("ses_b", "tests-lentos",
                                   "suite lenta del proyecto",
                                   leccion=misma)])
        _, destino = dream.informe_proyecto(g)
        with open(destino, encoding="utf-8") as f:
            texto = f.read()
        self.assertEqual(texto.count(f"- Recomendación: {misma}"), 1)


@salta_en_rapido
class CliTest(Base):
    def _cli(self, *args, **kwargs):
        return subprocess.run(
            [sys.executable, os.path.join(HERE, "..", "dream.py"), *args],
            capture_output=True, text=True, timeout=120, **kwargs)

    def test_cli_validar_atipicos_acepta_sale_0(self):
        g = self.gestion()
        self.gz(g, "ses_a", ["esperando el candado verde"])
        self.causas(g, [self.causa("ses_a", "candado",
                                   "esperando el candado verde")])
        r = self._cli("validar-atipicos", g)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("aceptadas: 1", r.stdout)

    def test_cli_validar_atipicos_rechaza_sale_1_con_regla(self):
        g = self.gestion()
        self.gz(g, "ses_a", ["nada que ver"])
        self.causas(g, [self.causa("ses_a", "candado", "cita inventada")])
        r = self._cli("validar-atipicos", g)
        self.assertEqual(r.returncode, 1, r.stderr)
        self.assertIn("rechazadas: 1", r.stdout)
        self.assertIn("cita ausente", r.stdout)

    def test_cli_informe_proyecto_ok(self):
        g = self.gestion()
        self.gz(g, "ses_a", ["suite lenta del proyecto"])
        self.causas(g, [self.causa("ses_a", "tests-lentos", "suite lenta del proyecto")])
        r = self._cli("informe-proyecto", g)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("informe:", r.stdout)
        self.assertEqual(len([n for n in os.listdir(
            os.path.join(g, "dream")) if n.startswith("informe-")]), 1)

    def test_cli_informe_mantenedor_ok(self):
        g = self.gestion()
        self.gz(g, "ses_a", ["esperando el candado verde"])
        self.causas(g, [self.causa("ses_a", "candado",
                                   "esperando el candado verde")])
        r = self._cli("informe-mantenedor", g, cwd=self.tmp.name)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("informe:", r.stdout)
        dream_dir = os.path.join(g, "dream")
        self.assertEqual(len([n for n in os.listdir(dream_dir)
                              if n.startswith("informe-mantenedor-")]), 1)

    def test_cli_uso_lista_los_tres_comandos(self):
        r = self._cli()
        self.assertNotEqual(r.returncode, 0)
        for comando in ("validar-atipicos <gestion>",
                        "informe-proyecto <gestion>",
                        "informe-mantenedor <gestion>"):
            self.assertIn(comando, r.stderr)
        r = self._cli("informe-mantenedor")
        self.assertNotEqual(r.returncode, 0)


if __name__ == "__main__":
    unittest.main()
