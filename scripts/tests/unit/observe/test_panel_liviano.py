"""PANEL-LIVIANO: sin L/E ni RELOJES, `desp` real, nombres completos y caché %.

Candados de la entrega: un refresco con fixture no evalúa `lanzables` ni llama
a `gh`; el último despertar se mide en minutos, no en el valor `1` del registro;
dos PM con el mismo prefijo de 13 caracteres siguen siendo dos filas; las dos
pestañas no dibujan RELOJES y `factor_de_tope` sigue duplicando; la columna de
caché dice «caché %». Sin sesión, sin git y sin capturas: todo con dobles.
"""
import datetime
import json
import os
import tempfile
import unittest
from unittest import mock

import observe.style as estilo       # noqa: E402
import board.launchable as lanzables    # noqa: E402
import observe.panel as panel        # noqa: E402
import worktree.pr_watch as pr_watch     # noqa: E402
import observe.pulse as pulso        # noqa: E402
import core.records as registros    # noqa: E402

AHORA = datetime.datetime(2026, 11, 30, 16, 0, 0,
                          tzinfo=datetime.timezone(datetime.timedelta(hours=-3)))
PLANO = estilo.Modo(color=False, unicode=True)
PM_A, PM_B = "PM-cotizacion-A", "PM-cotizacion-B"


def iso(minutos):
    t = AHORA.timestamp() - minutos * 60
    return datetime.datetime.fromtimestamp(t, AHORA.tzinfo).isoformat(timespec="seconds")


def sello(minutos):
    """Tres tokens con zona, como los parsea `registros.sello_linea`."""
    t = AHORA.timestamp() - minutos * 60
    return datetime.datetime.fromtimestamp(t, AHORA.tzinfo).strftime("%Y-%m-%d %H:%M:%S") + " -0300"


class Base(unittest.TestCase):
    def setUp(self):
        temporal = tempfile.TemporaryDirectory()
        self.addCleanup(temporal.cleanup)
        self.gestion = os.path.join(temporal.name, "gestion")
        os.makedirs(os.path.join(self.gestion, ".sesiones"))
        os.makedirs(os.path.join(self.gestion, "inbox", ".lanzar"))
        os.makedirs(os.path.join(self.gestion, "epic-X", "tickets"))
        with open(os.path.join(self.gestion, "epic-X", "STATUS.md"), "w",
                  encoding="utf-8") as f:
            f.write("| Ticket | Lane | Depends on | State | Agent | Report | Updated |\n"
                    "|---|---|---|---|---|---|---|\n"
                    "| T-PEND | PM-x | — | pending | — | — | 2026-11-30 |\n")
        self.escribir("tokens", [
            {"ts": iso(20), "rol": "pm", "buzon": PM_A, "harness": "h-a",
             "modelo": "modelo-a", "tokens": {"entrada": 10, "cache": 2, "salida": 3}},
            {"ts": iso(20), "rol": "pm", "buzon": PM_B, "harness": "h-b",
             "modelo": "modelo-b", "tokens": {"entrada": 10, "cache": 2, "salida": 3}},
        ])
        self.escribir_lineas("wakes", [
            f"{sello(10)} {PM_A} woke ses for {PM_A}",
            f"{sello(40)} {PM_B} woke ses for {PM_B}",
        ])

    def escribir(self, nombre, filas):
        ruta = registros.ruta(self.gestion, nombre)
        os.makedirs(os.path.dirname(ruta), exist_ok=True)
        with open(ruta, "w", encoding="utf-8") as f:
            f.write("\n".join(json.dumps(x, ensure_ascii=False) for x in filas) + "\n")

    def escribir_lineas(self, nombre, lineas):
        ruta = registros.ruta(self.gestion, nombre)
        os.makedirs(os.path.dirname(ruta), exist_ok=True)
        with open(ruta, "w", encoding="utf-8") as f:
            f.write("\n".join(lineas) + "\n")

    def refresco(self):
        return panel.Panel(self.gestion, ahora=AHORA).refresco()

    def lineas(self):
        estado = pulso.Pulso(self.gestion, ahora=AHORA)
        estado.foto()
        return estado.lineas()["hoy"]


class CostoTest(Base):
    def test_un_refresco_no_evalua_lanzables(self):
        with mock.patch.object(lanzables, "lanzables", return_value=[]) as evaluar:
            self.refresco()
        self.assertEqual(evaluar.call_count, 0, evaluar.call_args_list)

    def test_un_refresco_no_llama_a_gh(self):
        con_gh = mock.Mock(return_value="[]")
        with mock.patch.object(pr_watch, "_gh", con_gh), \
             mock.patch("wakeup.wake_loop.puede_lanzar", return_value=(True, "")), \
             mock.patch("board.closes_trailer.repo_de", return_value="/repo/falso"), \
             mock.patch("board.closes_trailer.leer", return_value=set()):
            self.refresco()
        self.assertEqual(con_gh.call_count, 0, con_gh.call_args_list)


class DatosTest(Base):
    def test_desp_es_el_sello_mas_reciente_del_buzon(self):
        filas = {f["pm"]: f for f in self.lineas()}
        self.assertAlmostEqual(filas[PM_A]["desp"], 10 * 60, delta=1)
        self.assertAlmostEqual(filas[PM_B]["desp"], 40 * 60, delta=1)

    def test_la_columna_tickets_y_sus_sublineas_desaparecen(self):
        foto = pulso.foto(self.gestion, ahora=AHORA)
        foto["ahora"]["carga"]["gates"]["tickets"] = {
            "celda": "1/1", "filas": ["T-PEND · listo"]}
        resumen = panel._resumen({"nombre": "A", "gestion": self.gestion,
                                  "foto": foto}, tope=3)
        texto = panel.render_global({"proyectos": [resumen], "roles": []}, 120, PLANO)
        self.assertNotIn("tickets", texto, texto)
        self.assertNotIn("T-PEND", texto, texto)


class VistaTest(Base):
    def _foto(self):
        return self.refresco()

    def test_las_dos_vistas_no_dibujan_la_tabla_de_relojes(self):
        self.escribir("costo-fondo", [
            {"inicio_s": AHORA.timestamp() - 300, "tarea": "pulso",
             "cpu_ms": 15, "duracion_ms": 50, "resultado": "hizo"},
            {"inicio_s": AHORA.timestamp() - 360, "tarea": "sweep",
             "cpu_ms": 100, "duracion_ms": 50, "resultado": "hizo"},
        ])
        estado = panel.Panel(self.gestion, cada=2.0, ahora=AHORA)
        foto = estado.refresco()
        self.assertEqual(pulso.factor_de_tope(foto), 2)
        self.assertEqual(estado.factor, 2)
        global_foto = dict(foto, maquina=None, proyectos=[], roles=[],
                           lineas={"hoy": []})
        for texto in (panel.render_global(global_foto, 120, PLANO),
                      panel.render(foto, 120, modo=PLANO),
                      panel.render_maquina(foto, 120, PLANO)):
            self.assertNotIn("RELOJES", texto, texto)
        self.assertFalse(hasattr(panel, "render_relojes"))
        self.assertFalse(hasattr(panel, "_bloque_relojes"))

    def test_dos_pm_con_el_mismo_prefijo_se_ven_distintos(self):
        filas = self.lineas()
        texto = panel.render_global({"maquina": None, "proyectos": [],
                                     "roles": [], "lineas": {"hoy": filas}},
                                    120, PLANO)
        self.assertIn(PM_A, texto, texto)
        self.assertIn(PM_B, texto, texto)
        self.assertEqual(len([x for x in texto.splitlines()
                              if x.strip().startswith(PM_A[:8])]), 2, texto)

    def test_modelos_con_el_mismo_prefijo_se_ven_distintos(self):
        foto = self._foto()
        foto["ventanas"]["hoy"]["devs"]["modelos"] = {
            "modelo-cotizacion-A": 2, "modelo-cotizacion-B": 1}
        texto = "\n".join(panel._bloque_devs(foto, PLANO))
        self.assertIn("modelo-cotizacion-A", texto, texto)
        self.assertIn("modelo-cotizacion-B", texto, texto)

    def test_la_columna_de_caché_dice_por_ciento(self):
        fila = {"rol": "pm", "buzon": PM_A, "harness": "h-a", "modelo": "modelo-a",
                "n": 1, "1h": {"tokens": 10, "cache_pct": 97},
                "hoy": {"tokens": 20, "cache_pct": 98}, "ciego": False}
        roles = {"roles": [{"nombre": "app", "filas": [fila]}]}
        texto = "\n".join(panel._bloque_roles(roles, 120, PLANO))
        self.assertIn("caché %", texto, texto)


if __name__ == "__main__":
    unittest.main()
