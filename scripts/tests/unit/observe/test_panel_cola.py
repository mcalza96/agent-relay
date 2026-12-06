"""PANEL-COLA-POR-PROYECTO: columna `cola` y expansión con Enter.

Candados (rojos sin el fix): (1) `2·14m` en A y `0` en B; (2) Enter abre una
sublínea por gate vivo, corriendo antes que encolado, con id/tipo/ticket/PR y
minutos, y otro Enter contrae; (3) un solo cursor recorre proyectos y roles sin
saltos y nunca deja dos filas abiertas; (4) con la cola ciega la celda dice
`CIEGO:gates` y Enter no inventa sublíneas. Sin sesión ni capturas: la cola que
PULSO ya lee se expone una sola vez por gestión y el panel solo la pinta.
"""
import json
import os
import sys
import tempfile
import unittest
import worktree_fixture  # noqa: E402  # RUST-52
from integracion import integracion  # noqa: E402  # RUST-52
from unittest import mock

HERE = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
import observe.style as estilo       # noqa: E402
import gate.queue as gate_cola    # noqa: E402
import observe.panel as panel        # noqa: E402
import observe.pulse as pulso        # noqa: E402
import core.records as registros    # noqa: E402
import observe.keys as teclado      # noqa: E402
import wakeup.wake_loop as wake_nucleo  # noqa: E402
from unit.observe.test_panel import AHORA  # noqa: E402

PLANO = estilo.Modo(color=False, unicode=True)


class RegistroVacio:
    """Sin gestiones registradas: el panel se arma sin leer archivos."""

    def lista(self, casa):
        return []


def gates(encolados=0, antiguo=None, corriendo=0, ciego=False, vivos=()):
    return {"corriendo": corriendo, "encolados": encolados,
            "antiguo_min": antiguo, "ciego": ciego, "vivos": list(vivos)}


def resumen(nombre, g, tope=3):
    return {"nombre": nombre, "gestion": "/g/" + nombre, "devs": 1, "suites": 1,
            "atascos": 0, "prs_espera": 1, "merges_hoy": 1,
            "gates": g, "tope": tope, "vivos": g.get("vivos") or []}


def fila_rol(rol, buzon):
    return {"rol": rol, "buzon": buzon, "modelo": "x",
            "1h": {"tokens": 1, "cache_pct": 90},
            "hoy": {"tokens": 1, "costo_usd": 0, "cache_pct": 90}}


def pestanas(foto):
    estado = panel.PanelPestanas(registro=RegistroVacio())
    estado.fotos = [foto]
    return estado


def valor_cola(texto, nombre):
    cabecera = next(l for l in texto.splitlines() if l.startswith("proyecto"))
    fila = next(l for l in texto.splitlines()
                if nombre + " · " in l and not l.strip().startswith("proyecto"))
    # Sin el fix la columna no existe: falla por aserción, nunca por ValueError.
    assert "cola" in cabecera, cabecera
    assert "atascos" in cabecera, cabecera
    i, j = cabecera.index("cola"), cabecera.index("atascos")
    while i and cabecera[i - 1] == " ": i -= 1
    while j and cabecera[j - 1] == " ": j -= 1
    return cabecera, fila[i:j].strip()


VIVOS = [
    {"id": "G-1019", "estado": "encolado", "tipo": "entrega",
     "ticket": "ARRIENDO-EN-PRIMITIVA", "pr": None, "min": 2},
    {"id": "G-1018", "estado": "encolado", "tipo": "merge",
     "ticket": "CARGA-EN-FONDO", "pr": 554, "min": 14},
    {"id": "G-1017", "estado": "corriendo", "tipo": "entrega",
     "ticket": "GIT-INMUTABLE", "pr": 561, "min": 4},
]


@integracion
@worktree_fixture.lento("binario relay real: el panel se decide en Rust (RUST-80)")
class ColaTest(unittest.TestCase):
    def test_1_columna_cola_por_proyecto(self):
        foto = {"proyectos": [resumen("A", gates(2, 14, corriendo=3)),
                              resumen("B", gates(0, None, corriendo=3))],
                "roles": []}
        texto = panel.render_global(foto, 120, PLANO)
        cabecera = next(l for l in texto.splitlines() if l.startswith("proyecto"))
        self.assertIn("cola", cabecera, cabecera)
        _, a = valor_cola(texto, "A")
        _, b = valor_cola(texto, "B")
        self.assertEqual(a, "2·14m", texto)
        self.assertEqual(b, "0", texto)

    def test_1b_marca_de_alerta_con_turnos_libres(self):
        foto = {"proyectos": [resumen("A", gates(1, 5, corriendo=0))], "roles": []}
        _, valor = valor_cola(panel.render_global(foto, 120, PLANO), "A")
        self.assertEqual(valor, "▲1·5m", valor)
        foto["proyectos"][0]["tope"] = 0
        _, valor = valor_cola(panel.render_global(foto, 120, PLANO), "A")
        self.assertEqual(valor, "1·5m", valor)

    def test_2_enter_expande_y_contrae_los_gates_vivos(self):
        foto = {"proyectos": [resumen("A", gates(2, 14, corriendo=1, vivos=VIVOS))],
                "roles": []}
        estado = pestanas(foto)
        estado.cambiar(teclado.ENTER[0])
        self.assertEqual(estado.abierta, 0)
        texto = estilo.quitar_escapes(estado.dibujar(120))
        sublineas = [l for l in texto.splitlines()
                     if l.strip().startswith(("corre", "cola"))]
        self.assertEqual([l.strip().split()[1] for l in sublineas],
                         ["G-1017", "G-1018", "G-1019"], sublineas)
        self.assertIn("corre", sublineas[0])
        self.assertIn("entrega", sublineas[0])
        self.assertIn("GIT-INMUTABLE", sublineas[0])
        self.assertIn("#561", sublineas[0])
        self.assertIn("4 min", sublineas[0])
        self.assertIn("cola", sublineas[1])
        self.assertIn("merge", sublineas[1])
        self.assertIn("CARGA-EN-FONDO", sublineas[1])
        self.assertIn("#554", sublineas[1])
        self.assertIn("14 min", sublineas[1])
        self.assertIn("2 min", sublineas[2])
        estado.cambiar(teclado.ENTER[1])
        self.assertIsNone(estado.abierta)
        self.assertNotIn("G-1017", estilo.quitar_escapes(estado.dibujar(120)))

    def test_3_un_cursor_recorre_proyectos_y_roles_y_una_sola_fila_abierta(self):
        roles = [{"nombre": n, "filas": [fila_rol(r, n + "-" + r)
                                       for r in ("po", "pm", "dev")]}
                 for n in ("A", "B")]
        foto = {"proyectos": [resumen("A", gates(corriendo=1)),
                              resumen("B", gates(corriendo=1))],
                "roles": roles}
        estado = pestanas(foto)
        vistos = [estado.fila]
        for _ in range(7):
            estado.cambiar("↓")
            vistos.append(estado.fila)
        self.assertEqual(vistos, [0, 1, 2, 3, 4, 5, 6, 7], vistos)
        estado.cambiar("↑")
        self.assertEqual(estado.fila, 6)
        estado.cambiar(teclado.ENTER[0])
        self.assertEqual(estado.abierta, 6)
        estado.cambiar("↑")
        self.assertEqual(estado.fila, 5)
        estado.cambiar(teclado.ENTER[0])
        self.assertEqual(estado.abierta, 5)
        self.assertNotEqual(estado.abierta, 6)
        self.assertEqual(estilo.quitar_escapes(estado.dibujar(120)).count("B-po"), 1)

    def test_4_cola_ciega_dice_ciego_y_enter_no_inventa_sublineas(self):
        foto = {"proyectos": [resumen("A", gates(ciego=True))], "roles": []}
        texto = panel.render_global(foto, 120, PLANO)
        _, valor = valor_cola(texto, "A")
        self.assertEqual(valor, "CIEGO:gates", texto)
        estado = pestanas(foto)
        estado.cambiar(teclado.ENTER[0])
        abierto = estilo.quitar_escapes(estado.dibujar(120))
        self.assertNotIn("G-", abierto)
        self.assertNotIn("min", abierto.split("A · gestion")[-1])

    @integracion
    @worktree_fixture.lento("binario relay real: la planificación de lanzables corre en Rust (RUST-52)")
    def test_una_lectura_y_vivos_salen_de_la_cola_que_ya_lee_pulso(self):
        with tempfile.TemporaryDirectory() as gestion:
            os.makedirs(os.path.join(gestion, ".sesiones"))
            ruta = registros.ruta(gestion, "gate-cola")
            ts = AHORA.timestamp()
            pedidos = [{"id": "G-1", "estado": "corriendo", "tipo": "entrega",
                        "ticket": "T-1", "pr": 561, "encolado_ts": ts - 900,
                        "inicio_ts": ts - 240},
                       {"id": "G-2", "estado": "encolado", "tipo": "merge",
                        "ticket": "T-2", "pr": None, "encolado_ts": ts - 840}]
            with open(ruta, "w", encoding="utf-8") as f:
                f.write("\n".join(json.dumps(p) for p in pedidos) + "\n")
            original, vistos = gate_cola._leer, []

            def leer(g):
                vistos.append(g)
                return original(g)

            with mock.patch.object(wake_nucleo, "vivos_en", return_value=(0, [])), \
                    mock.patch.object(gate_cola, "_leer", side_effect=leer):
                foto = pulso.foto(gestion, ahora=AHORA)
            self.assertEqual(vistos, [gestion], vistos)
            g = foto["ahora"]["carga"]["gates"]
            self.assertEqual(g["encolados"], 1)
            g["vivos"] = g.get("vivos") or []   # sin el fix no hay clave: falla la aserción, no el index
            self.assertEqual([v["id"] for v in g["vivos"]], ["G-1", "G-2"])
            self.assertEqual([v["min"] for v in g["vivos"]], [4, 14])


if __name__ == "__main__":
    unittest.main()
