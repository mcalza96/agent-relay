"""PANEL-PO-PMS: columna `PO/PMs` y sublíneas por rol en la expansión compartida.

Candados: (1) `PO✓ 3/5` con PO vivo y 3 de 5 PMs ocupados, `PO✗` sin PO;
(2) marca de alerta si no hay PO vivo o hay lanzables sin PM trabajando;
(3) Enter muestra PO primero y luego los PMs con estado, línea y minutos, y
otro Enter contrae; (4) registro ilegible o puerto caído da CIEGO:sesiones sin
inventar estados; (5) repintar diez veces sin muestreo no consulta el puerto.
Sin sesión ni capturas: el puerto se inyecta, el panel solo pinta la foto.
"""
import datetime
import json
import os
import sys
import tempfile
import unittest
from unittest import mock

HERE = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
import observe.style as estilo       # noqa: E402
import observe.panel as panel        # noqa: E402
import observe.pulse as pulso        # noqa: E402
import observe.pulse_roles as pulso_roles  # noqa: E402
import observe.keys as teclado      # noqa: E402
from unit.observe.test_panel import AHORA  # noqa: E402

PLANO = estilo.Modo(color=False, unicode=True)


from tests.integracion import integracion
import worktree_fixture  # noqa: E402  # RUST-52: `pulse` llega al binario vía lanzables


class RegistroVacio:
    def lista(self, casa):
        return []


def pm(buzon, estado="trabajando", linea="", minutos=6):
    return {"buzon": buzon, "estado": estado, "linea": linea, "min": minutos}


def sesiones(po="PO", po_estado="trabajando", activos=0, registrados=0,
             ciego=False, lanzables=False, alerta=False, pms=(), po_min=2):
    return {"po": {"buzon": po, "estado": po_estado, "linea": "", "min": po_min},
            "pms": list(pms), "activos": activos, "registrados": registrados,
            "po_vivo": po_estado in ("trabajando", "ocioso"),
            "lanzables": lanzables, "ciego": ciego, "alerta": alerta}


def resumen(nombre, s=None, gates=None):
    return {"nombre": nombre, "gestion": "/g/" + nombre, "devs": 3, "suites": 1,
            "atascos": 0, "prs_espera": 2, "merges_hoy": 34,
            "gates": gates if gates is not None else
                     {"corriendo": 0, "encolados": 0, "ciego": False, "vivos": []},
            "tope": 3,
            "sesiones": s if s is not None else sesiones(alerta=False)}


def pestanas(foto):
    estado = panel.PanelPestanas(registro=RegistroVacio())
    estado.fotos = [foto]
    return estado


def columna(texto, nombre):
    cabecera = next(l for l in texto.splitlines() if l.startswith("proyecto"))
    fila = next(l for l in texto.splitlines()
                if nombre + " · " in l and not l.strip().startswith("proyecto"))
    assert "PO/PMs" in cabecera and "suites" in cabecera, cabecera
    i, j = cabecera.index("PO/PMs"), cabecera.index("suites")
    while i and cabecera[i - 1] == " ": i -= 1
    while j and cabecera[j - 1] == " ": j -= 1
    return cabecera, fila[i:j].strip()


def registro(root, datos):
    os.makedirs(os.path.join(root, "inbox"), exist_ok=True)
    with open(os.path.join(root, "inbox", ".pm-sessions.json"), "w",
              encoding="utf-8") as f:
        json.dump(datos, f)


class PuertoFalso:
    def __init__(self, estados, llamadas=None):
        self.estados, self.llamadas = estados, llamadas if llamadas is not None else []

    def estado(self, sid):
        self.llamadas.append(sid)
        return {"estado": self.estados[sid]}


@integracion
@worktree_fixture.lento("binario `relay lanzables` real vía `pulse`")
class PoPmsTest(unittest.TestCase):
    def test_1_columna_po_pms_por_proyecto(self):
        a = sesiones(activos=3, registrados=5, alerta=False)
        b = sesiones(po_estado="sin sesión", activos=0, registrados=2, alerta=True)
        texto = panel.render_global({"proyectos": [resumen("A", a), resumen("B", b)],
                                     "roles": []}, 120, PLANO)
        _, ca = columna(texto, "A")
        _, cb = columna(texto, "B")
        self.assertEqual(ca, "PO✓ 3/5", texto)
        self.assertEqual(cb, "▲PO✗ 0/2", texto)

    def test_2_marca_por_lanzables_sin_pm_trabajando(self):
        sin_pm = sesiones(po_estado="sin sesión", activos=0, registrados=2,
                          lanzables=True, alerta=True)
        con_pm = sesiones(activos=1, registrados=2, lanzables=True, alerta=False)
        texto = panel.render_global({"proyectos": [resumen("A", sin_pm),
                                                   resumen("B", con_pm)],
                                     "roles": []}, 120, PLANO)
        _, a = columna(texto, "A")
        _, b = columna(texto, "B")
        self.assertIn("▲", a)
        self.assertIn("PO✗", a)
        self.assertNotIn("▲", b)
        self.assertIn("PO✓", b)

    def test_2b_pulso_roles_deriva_la_alerta_y_excluye_creating(self):
        with tempfile.TemporaryDirectory() as root:
            registro(root, {"PO": {"id": "s-po"},
                            "PM-uno": {"id": "s-uno"},
                            "PM-dos": {"id": "s-dos"},
                            "PM-creando": {"id": "s-nuevo", "creating": True}})
            estados = {"s-po": "inactiva", "s-uno": "ocupada", "s-dos": "inactiva"}
            puerto = PuertoFalso(estados)
            with mock.patch("board.launchable.lanzables", return_value=[{"motivo": None}]):
                s = pulso_roles.sesiones(root, AHORA.timestamp(), puerto=lambda *_: puerto)
            self.assertEqual(s["registrados"], 2, s)
            self.assertEqual(s["activos"], 1, s)
            self.assertFalse(s["alerta"], s)
            puerto.estados["s-uno"] = "inactiva"
            with mock.patch("board.launchable.lanzables", return_value=[{"motivo": None}]):
                s = pulso_roles.sesiones(root, AHORA.timestamp(), puerto=lambda *_: puerto)
            self.assertEqual(s["activos"], 0, s)
            self.assertTrue(s["alerta"], s)

    def test_3_enter_expande_po_primero_y_contrae(self):
        pms = [pm("PM-calidad-tests", "trabajando", "pm/frontera-cero", 6),
               pm("PM-ejecutable", "ocioso", "pm/carga-en-fondo", 25),
               pm("PM-tests", "muerto", "", 80)]
        foto = {"proyectos": [resumen("A", sesiones(activos=1, registrados=3,
                                                    pms=pms, alerta=False))],
                "roles": []}
        estado = pestanas(foto)
        estado.cambiar(teclado.ENTER[0])
        self.assertEqual(estado.abierta, 0)
        texto = estilo.quitar_escapes(estado.dibujar(120))
        sub = [l.strip() for l in texto.splitlines()
               if l.strip().startswith(("PO/PMs", "PO ", "PM-"))]
        self.assertEqual(sub[0], "PO/PMs", sub)
        self.assertIn("PO", sub[1])
        self.assertIn("trabajando", sub[1])
        self.assertIn("2 min", sub[1])
        self.assertIn("PM-calidad-tests", sub[2])
        self.assertIn("trabajando", sub[2])
        self.assertIn("pm/frontera-cero", sub[2])
        self.assertIn("6 min", sub[2])
        self.assertIn("PM-ejecutable", sub[3])
        self.assertIn("ocioso", sub[3])
        self.assertIn("pm/carga-en-fondo", sub[3])
        self.assertIn("25 min", sub[3])
        self.assertIn("PM-tests", sub[4])
        self.assertIn("muerto", sub[4])
        self.assertIn("80 min", sub[4])
        estado.cambiar(teclado.ENTER[1])
        self.assertIsNone(estado.abierta)
        self.assertNotIn("PM-calidad-tests", estilo.quitar_escapes(estado.dibujar(120)))

    def test_4_ciego_no_inventa_estados(self):
        texto = panel.render_global({"proyectos": [resumen("A", pulso_roles.VACIO)],
                                     "roles": []}, 120, PLANO)
        _, valor = columna(texto, "A")
        self.assertEqual(valor, "CIEGO:sesiones", texto)
        estado = pestanas({"proyectos": [resumen("A", pulso_roles.VACIO)], "roles": []})
        estado.cambiar(teclado.ENTER[0])
        abierto = estilo.quitar_escapes(estado.dibujar(120))
        self.assertEqual(abierto.count("PO/PMs"), 1, abierto)   # solo la cabecera
        self.assertNotIn("trabajando", abierto)

    def test_4b_registro_ilegible_y_puerto_caido_son_ciegos(self):
        with tempfile.TemporaryDirectory() as root:
            os.makedirs(os.path.join(root, "inbox"), exist_ok=True)
            with open(os.path.join(root, "inbox", ".pm-sessions.json"), "w",
                      encoding="utf-8") as f:
                f.write("{ roto")
            roto = pulso_roles.sesiones(root, AHORA.timestamp(), puerto=lambda *_: None)
            self.assertTrue(roto["ciego"])
            self.assertEqual(pulso_roles.celda(roto), "CIEGO:sesiones")
            self.assertEqual(pulso_roles.filas(roto), [])
        with tempfile.TemporaryDirectory() as root:
            registro(root, {"PO": {"id": "s-po"}, "PM-uno": {"id": "s-uno"}})
            def caido(*_):
                raise RuntimeError("puerto caído")
            ciego = pulso_roles.sesiones(root, AHORA.timestamp(), puerto=caido)
            self.assertTrue(ciego["ciego"])
            self.assertEqual(pulso_roles.filas(ciego), [])

    def test_5_diez_repintados_no_consultan_el_puerto(self):
        with tempfile.TemporaryDirectory() as root:
            registro(root, {"PO": {"id": "s-po"}, "PM-uno": {"id": "s-uno"}})
            llamadas = []
            puerto = PuertoFalso({"s-po": "inactiva", "s-uno": "ocupada"}, llamadas)
            s = pulso_roles.sesiones(root, AHORA.timestamp(), puerto=lambda *_: puerto)
            self.assertEqual(len(llamadas), 2, llamadas)   # PO + PM, una vez
            foto = {"proyectos": [resumen("A", s)], "roles": []}
            estado = pestanas(foto)
            estado.cambiar(teclado.ENTER[0])
            for _ in range(10):
                estado.dibujar(120)
            self.assertEqual(len(llamadas), 2, llamadas)

    def test_5b_pulso_muestrea_las_sesiones_con_el_reloj(self):
        with tempfile.TemporaryDirectory() as gestion:
            os.makedirs(os.path.join(gestion, ".sesiones"), exist_ok=True)
            esperado = sesiones(activos=3, registrados=5)
            with mock.patch.object(pulso_roles, "sesiones", return_value=esperado) as muestreo:
                estado = pulso.Pulso(gestion, ahora=AHORA)
                estado.foto()
                self.assertEqual(muestreo.call_count, 1)
                self.assertIs(estado.sesiones_roles(), esperado)
                self.assertEqual(muestreo.call_count, 1)

    def test_estado_linea_y_minutos_desde_el_buzon(self):
        with tempfile.TemporaryDirectory() as root:
            registro(root, {"PO": {"id": "s-po"}, "PM-uno": {"id": "s-uno"}})
            for buzon, minutos in (("PO", 2), ("PM-uno", 25)):
                sello = AHORA.timestamp() - minutos * 60
                hora = datetime.datetime.fromtimestamp(
                    sello, AHORA.tzinfo).strftime("%Y-%m-%d %H:%M %z")
                with open(os.path.join(root, "inbox", buzon + ".md"), "w",
                          encoding="utf-8") as f:
                    f.write("| Id | From | Sent | Message | Read |\n|---|---|---|---|---|\n"
                            f"| M-1 | sistema | {hora} | [aviso] hola | read |\n")
            os.makedirs(os.path.join(root, "inbox", ".lineas"), exist_ok=True)
            with open(os.path.join(root, "inbox", ".lineas", "carga.json"), "w",
                      encoding="utf-8") as f:
                json.dump({"linea": "carga-en-fondo", "pm": "PM-uno",
                           "branch": "pm/carga-en-fondo", "project": "/repo"}, f)
            puerto = PuertoFalso({"s-po": "ocupada", "s-uno": "inactiva"})
            with mock.patch("board.launchable.lanzables", return_value=[]):
                s = pulso_roles.sesiones(root, AHORA.timestamp(), puerto=lambda *_: puerto)
            self.assertEqual(s["po"]["estado"], "trabajando")
            self.assertEqual(s["po"]["min"], 2, s)
            self.assertEqual(s["pms"][0]["estado"], "ocioso")
            self.assertEqual(s["pms"][0]["linea"], "pm/carga-en-fondo")
            self.assertEqual(s["pms"][0]["min"], 25, s)


if __name__ == "__main__":
    unittest.main()
