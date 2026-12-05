"""PULSO-CICLO: dónde se va el tiempo, hoy contra ayer a esta hora.

Candados: con sellos conocidos cada p50 es el valor exacto; un merge sin
aprobación deja su tramo fuera de la mediana y baja el n (nunca entra como 0);
con reloj inyectado a las 10:00, «ayer» cuenta solo hasta las 10:00 de ayer.
Sin git, sin sesión y sin capturas: todo son dobles de archivos.
"""
import datetime
import io
import json
import os
import sys
import tempfile
import unittest
import worktree_fixture  # noqa: E402  # RUST-52
from integracion import integracion  # noqa: E402  # RUST-52

HERE = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
import observe.style as estilo       # noqa: E402
import observe.panel as panel        # noqa: E402
import observe.pulse as pulso        # noqa: E402
import core.records as registros    # noqa: E402

ZONA = datetime.timezone(datetime.timedelta(hours=-3))
AHORA = datetime.datetime(2026, 11, 26, 16, 0, 0, tzinfo=ZONA)
AHORA_10 = datetime.datetime(2026, 11, 26, 10, 0, 0, tzinfo=ZONA)
PLANO = estilo.Modo(color=False, unicode=True)


class Base(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.gestion = os.path.join(tmp.name, "gestion")
        self.inbox = os.path.join(self.gestion, "inbox")
        self.lanzar = os.path.join(self.inbox, ".lanzar")
        os.makedirs(os.path.join(self.gestion, ".sesiones"))
        os.makedirs(self.lanzar)
        self.ahora = AHORA

    def iso(self, minutos):
        t = self.ahora.timestamp() - minutos * 60
        return datetime.datetime.fromtimestamp(t, self.ahora.tzinfo).isoformat()

    def escribir(self, nombre, filas):
        ruta = registros.ruta(self.gestion, nombre)
        os.makedirs(os.path.dirname(ruta), exist_ok=True)
        with open(ruta, "w", encoding="utf-8") as f:
            f.write("\n".join(json.dumps(x, ensure_ascii=False) for x in filas) + "\n")

    def log(self, filas):
        with open(os.path.join(self.lanzar, "log"), "w", encoding="utf-8") as f:
            f.write("\n".join(json.dumps(x, ensure_ascii=False) for x in filas) + "\n")

    def foto(self, ahora=None):
        return panel.Panel(self.gestion, ahora=ahora or self.ahora).refresco()

    def reloj(self):
        return lambda: self.ahora


class CicloTest(Base):
    """Tres tramos y el total, sobre los merges de la ventana."""

    def ciclo_conocido(self, con_aprobacion=True):
        # (pr, ticket, lanzar, entrega verde, aprobada, merge) en minutos atrás.
        datos = [(11, "CICLO-11", 480, 450, 420, 415),
                 (12, "CICLO-12", 470, 430, 400, 395),
                 (13, "CICLO-13", 460, 420, 380, 375)]
        if not con_aprobacion:
            datos.append((14, "CICLO-14", 450, 410, None, 365))
        self.log([{"id": f"p-{pr}", "ts": self.iso(lanz), "pm": "tests",
                   "ticket": ticket}
                  for pr, ticket, lanz, _, _, _ in datos])
        self.escribir("gate-cola", [
            {"id": f"G-{pr}", "tipo": "entrega", "pr": pr, "ticket": ticket,
             "estado": "ok", "fin": self.iso(verde)}
            for pr, ticket, _, verde, _, _ in datos])
        aprobaciones = [{"pr": pr, "sha": str(pr) * 40, "por": "PO",
                         "fecha": self.iso(ap)}
                        for pr, _, _, _, ap, _ in datos if ap is not None]
        self.escribir("aprobaciones", aprobaciones)
        self.escribir("gates", [
            {"inicio": self.iso(merge), "etapa": "mergear-total",
             "resultado": "ok", "pr": pr, "ticket": ticket}
            for pr, ticket, _, _, _, merge in datos])

    @integracion
    @worktree_fixture.lento("binario relay real: la planificación de lanzables corre en Rust (RUST-52)")
    def test_cada_p50_es_el_valor_exacto(self):
        self.ciclo_conocido()
        hoy = self.foto()["ciclo"]["hoy"]
        self.assertEqual(hoy["n"], 3)
        self.assertEqual(hoy["lanzar_entrega"], {"p50": 2400, "n": 3})
        self.assertEqual(hoy["entrega_aprobada"], {"p50": 1800, "n": 3})
        self.assertEqual(hoy["aprobada_main"], {"p50": 300, "n": 3})
        self.assertEqual(hoy["total"], {"p50": 4500, "n": 3})
        self.assertEqual(set(hoy), {"n", "lanzar_entrega", "entrega_aprobada",
                                    "aprobada_main", "total"})

    @integracion
    @worktree_fixture.lento("binario relay real: la planificación de lanzables corre en Rust (RUST-52)")
    def test_merge_sin_aprobacion_baja_el_n_y_no_entra_como_cero(self):
        self.ciclo_conocido(con_aprobacion=False)
        hoy = self.foto()["ciclo"]["hoy"]
        self.assertEqual(hoy["n"], 3)   # el merge sin aprobación no cuenta
        for tramo in pulso.TRAMOS_CICLO:
            self.assertEqual(hoy[tramo]["n"], 3)
            self.assertGreater(hoy[tramo]["p50"], 0)
        self.assertEqual(hoy["total"], {"p50": 4500, "n": 3})

    @integracion
    @worktree_fixture.lento("binario relay real: la planificación de lanzables corre en Rust (RUST-52)")
    def test_merges_por_hora_y_ventanas_sin_1h(self):
        self.ciclo_conocido()
        ciclo = self.foto()["ciclo"]
        self.assertNotIn("1h", ciclo)
        self.assertEqual(set(ciclo), {"hoy", "ayer", "merges_por_hora"})
        por_hora = ciclo["merges_por_hora"]
        self.assertEqual(len(por_hora), AHORA.hour + 1)
        self.assertEqual(sum(por_hora), 3)
        self.assertEqual(por_hora[9], 3)

    @integracion
    @worktree_fixture.lento("binario relay real: la planificación de lanzables corre en Rust (RUST-52)")
    def test_sin_merges_el_p50_es_guion_y_el_n_cero(self):
        ciclo = self.foto()["ciclo"]
        self.assertEqual(ciclo["hoy"]["n"], 0)
        for tramo in pulso.TRAMOS_CICLO:
            self.assertEqual(ciclo["hoy"][tramo], {"p50": None, "n": 0})


class AyerTest(Base):
    """Ayer a esta hora: la ventana se corta en la hora del reloj inyectado."""

    def setUp(self):
        super().setUp()
        self.ahora = AHORA_10

    @integracion
    @worktree_fixture.lento("binario relay real: la planificación de lanzables corre en Rust (RUST-52)")
    def test_ayer_cuenta_solo_hasta_las_10_de_ayer(self):
        # 09:00 de ayer = 1500 min atrás; 11:00 de ayer = 1380 min atrás.
        self.escribir("gates", [
            {"inicio": self.iso(1500), "etapa": "mergear-total",
             "resultado": "ok", "pr": 1, "ticket": "AYER-DENTRO"},
            {"inicio": self.iso(1380), "etapa": "mergear-total",
             "resultado": "ok", "pr": 2, "ticket": "AYER-FUERA"},
            {"inicio": self.iso(60), "etapa": "mergear-total",
             "resultado": "ok", "pr": 3, "ticket": "HOY"},
            {"inicio": self.iso(1500), "etapa": "entrega", "ticket": "AYER-DENTRO",
             "resultado": "ok"},
            {"inicio": self.iso(1380), "etapa": "entrega", "ticket": "AYER-FUERA",
             "resultado": "ok"},
            {"inicio": self.iso(1500), "etapa": "fusionado", "resultado": "rojo",
             "espera_s": 60},
            {"inicio": self.iso(1380), "etapa": "fusionado", "resultado": "rojo",
             "espera_s": 600},
        ])
        ayer = self.foto()["ayer_a_esta_hora"]
        self.assertEqual(ayer["merges"], 1)
        self.assertEqual(ayer["entregas"], 1)
        self.assertEqual(ayer["rojos"], 1)
        self.assertEqual(ayer["espera"], {"p50": 60, "p90": 60})
        self.assertLess(ayer["hasta"], self.ahora.timestamp() - 86400 + 1)

    def test_la_ventana_ayer_termina_en_la_misma_hora_de_ayer(self):
        estado = pulso.Pulso(self.gestion, ahora=AHORA_10)
        desde, hasta = estado._ayer_ventana()
        self.assertEqual(desde, estado.hoy_ts - 86400)
        self.assertEqual(hasta - desde, estado.ahora_ts - estado.hoy_ts)


class VistaTest(Base):
    """Los campos nuevos van en el JSON de la vista; `pulso.foto()` no cambia."""

    @integracion
    @worktree_fixture.lento("binario relay real: la planificación de lanzables corre en Rust (RUST-52)")
    def test_json_nuevos_campos_bajo_esquema_1(self):
        self.escribir("gates", [
            {"inicio": self.iso(1500), "etapa": "mergear-total",
             "resultado": "ok", "pr": 1, "ticket": "AYER"}])
        salida = io.StringIO()
        rc = panel.main([self.gestion, "--json", "--una-vez"], reloj=self.reloj(),
                        dormir=lambda s: None, tty=False, salida=salida)
        self.assertEqual(rc, 0)
        foto = json.loads(salida.getvalue().splitlines()[0])
        self.assertEqual(foto["esquema"], 1)
        self.assertIn("ciclo", foto)
        self.assertIn("ayer_a_esta_hora", foto)
        self.assertEqual(set(foto["ciclo"]), {"hoy", "ayer", "merges_por_hora"})
        self.assertEqual(set(foto["ayer_a_esta_hora"]),
                         {"desde", "hasta", "merges", "entregas", "rojos", "espera"})

    @integracion
    @worktree_fixture.lento("binario relay real: la planificación de lanzables corre en Rust (RUST-52)")
    def test_pulso_foto_conserva_su_esquema(self):
        base = pulso.foto(self.gestion, ahora=AHORA)
        self.assertNotIn("ciclo", base)
        self.assertNotIn("ayer_a_esta_hora", base)
        self.assertEqual(set(base), {"esquema", "t", "ventanas", "ahora", "cobertura"})

    @integracion
    @worktree_fixture.lento("binario relay real: la planificación de lanzables corre en Rust (RUST-52)")
    def test_columna_ayer_sin_1h_y_gate_conserva_1h(self):
        self.log([{"id": "p-1", "ts": self.iso(480), "pm": "tests",
                   "ticket": "CICLO-11"}])
        self.escribir("gate-cola", [
            {"id": "G-1", "tipo": "entrega", "pr": 11, "ticket": "CICLO-11",
             "estado": "ok", "fin": self.iso(450)}])
        self.escribir("aprobaciones", [
            {"pr": 11, "sha": "a" * 40, "por": "PO", "fecha": self.iso(420)}])
        self.escribir("gates", [
            {"inicio": self.iso(415), "etapa": "mergear-total",
             "resultado": "ok", "pr": 11, "ticket": "CICLO-11"}])
        texto = panel.render(self.foto(), 120, modo=PLANO)
        self.assertIn("ayer a esta hora", texto)
        self.assertNotIn("CICLO p50       1h", texto)
        self.assertIn("GATE", texto)
        self.assertTrue(any("GATE" in l and "1h" in l for l in texto.splitlines()))
        self.assertTrue(all(estilo.ancho_visible(l) <= 120
                            for l in texto.splitlines()))


if __name__ == "__main__":
    unittest.main()
