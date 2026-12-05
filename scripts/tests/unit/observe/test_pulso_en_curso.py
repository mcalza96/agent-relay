"""PULSO-EN-CURSO: una fila por pedido abierto, con su etapa y su sello.

Candados: un pedido por etapa da exactamente esas filas en orden de urgencia;
la PR cuyo último registro terminó en error sale `devuelta` con su detalle;
dos fotos sin cambios abren 0 archivos; un pedido sin sello dice `—` en `hace`.
Sin procesos, sin git y sin capturas: todo son dobles de archivos.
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

AHORA = datetime.datetime(2026, 11, 26, 16, 0, 0,
                          tzinfo=datetime.timezone(datetime.timedelta(hours=-3)))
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

    def iso(self, minutos):
        t = AHORA.timestamp() - minutos * 60
        return datetime.datetime.fromtimestamp(t, AHORA.tzinfo).isoformat()

    def ts(self, minutos):
        return AHORA.timestamp() - minutos * 60

    def escribir(self, nombre, filas):
        path = registros.ruta(self.gestion, nombre)
        os.makedirs(os.path.dirname(path), exist_ok=True)
        with open(path, "w", encoding="utf-8") as f:
            f.write("\n".join(json.dumps(x, ensure_ascii=False) for x in filas) + "\n")

    def entrega(self, id_, **datos):
        with open(os.path.join(self.lanzar, id_ + ".delivery"), "w",
                  encoding="utf-8") as f:
            json.dump({"id": id_, "status": "delivered", **datos}, f)

    def log(self, filas):
        with open(os.path.join(self.lanzar, "log"), "w", encoding="utf-8") as f:
            f.write("\n".join(json.dumps(x, ensure_ascii=False) for x in filas) + "\n")

    def reserva(self, id_, ticket, pm, minutos=None):
        datos = {"id": id_, "ticket": ticket, "pm": pm}
        if minutos is not None:
            datos["created"] = self.iso(minutos)
        with open(os.path.join(self.lanzar, id_ + ".json"), "w",
                  encoding="utf-8") as f:
            json.dump(datos, f)

    def buzon(self, pm, mensajes):
        with open(os.path.join(self.inbox, pm + ".md"), "w", encoding="utf-8") as f:
            f.write("\n".join(
                f"| M-{i} | check | {self.iso(m)} | [aviso] viejo | {estado} |"
                for i, (m, estado) in enumerate(mensajes)) + "\n")
        path = os.path.join(self.inbox, ".pm-sessions.json")
        sesiones = {}
        if os.path.exists(path):
            with open(path, encoding="utf-8") as f:
                sesiones = json.load(f)
        sesiones[pm] = "ses-" + pm
        with open(path, "w", encoding="utf-8") as f:
            json.dump(sesiones, f)

    def foto(self, abrir=None):
        return panel.Panel(self.gestion, abrir=abrir, ahora=AHORA).refresco()

    def reloj(self):
        return lambda: AHORA


class AbridorContado:
    """Cuenta las aperturas y recuerda la ruta, para medir el cuadro quieto."""

    def __init__(self):
        self.rutas = []

    def __call__(self, path, modo="rb", *args, **kwargs):
        self.rutas.append(path)
        real = open(path, modo, *args, **kwargs)

        class Envuelto:
            def read(self, n=-1):
                return real.read(n)

            def seek(self, *a, **k):
                return real.seek(*a, **k)

            def __enter__(self):
                real.__enter__()
                return self

            def __exit__(self, *exc):
                return real.__exit__(*exc)

        return Envuelto()


class EtapasTest(Base):
    def _todas(self):
        self.log([
            {"id": "p-424", "ts": self.iso(160), "pm": "tests",
             "ticket": "DEVUELTA-TICKET"},
            {"id": "p-430", "ts": self.iso(50), "pm": "ejecutable",
             "ticket": "REV-TICKET"},
            {"id": "p-431", "ts": self.iso(8.9), "pm": "urgencias",
             "ticket": "DEV-TICKET"},
        ])
        for id_, pr in (("p-424", 424), ("p-430", 430)):
            self.entrega(id_, pr=pr)
        self.entrega("p-431")
        self.escribir("gate-cola", [
            {"id": "G-1", "tipo": "registro", "pr": 424, "ticket": "DEVUELTA-TICKET",
             "estado": "error", "detalle": "head cambiado",
             "fin": self.iso(150), "encolado_ts": self.ts(153)},
            {"id": "G-2", "tipo": "entrega", "pr": 422, "ticket": "PULSO-TOKENS",
             "quien": "ejecutable", "estado": "encolado",
             "encolado_ts": self.ts(9.1)},
            {"id": "G-3", "tipo": "entrega", "pr": 428, "ticket": "RECIBOS-VIGENTES",
             "quien": "urgencias", "estado": "corriendo", "inicio_ts": self.ts(0.17)},
        ])
        self.escribir("aprobaciones", [
            {"pr": 430, "sha": "a" * 40, "por": "PO", "fecha": self.iso(43.9)}])
        self.reserva("r-1", "POR-LANZAR", "calidad", 11.3)
        self.buzon("PM-tests", [(20, "unread"), (1, "leido")])
        self.buzon("PM-calidad", [(45, "leido")])

    @integracion
    @worktree_fixture.lento("binario relay real: la planificación de lanzables corre en Rust (RUST-52)")
    def test_una_fila_por_etapa_en_orden_de_urgencia(self):
        self._todas()
        filas = self.foto()["ahora"]["en_curso"]
        self.assertEqual([f["etapa"] for f in filas],
                         ["devuelta", "gate cola", "gate corre", "revisión",
                          "dev", "por lanzar", "buzón", "línea"])
        self.assertEqual([f["ticket"] for f in filas[:6]],
                         ["DEVUELTA-TICKET", "PULSO-TOKENS", "RECIBOS-VIGENTES",
                          "REV-TICKET", "DEV-TICKET", "POR-LANZAR"])
        self.assertEqual(filas[0]["detalle"] if "detalle" in filas[0]
                         else filas[0]["nota"], "head cambiado")
        self.assertEqual([f["pm"] for f in filas[6:]], ["PM-tests", "PM-calidad"])
        for f in filas:
            self.assertEqual(set(f), {"ticket", "pr", "pm", "etapa",
                                      "minutos", "nota"})

    @integracion
    @worktree_fixture.lento("binario relay real: la planificación de lanzables corre en Rust (RUST-52)")
    def test_pr_con_ultimo_registro_en_error_es_devuelta_con_detalle(self):
        self.log([{"id": "p-1", "ts": self.iso(200), "pm": "tests",
                   "ticket": "PR-424"}])
        self.entrega("p-1", pr=424)
        self.escribir("gate-cola", [
            {"id": "G-1", "tipo": "registro", "pr": 424, "estado": "ok",
             "encolado_ts": self.ts(120), "detalle": "antes"},
            {"id": "G-2", "tipo": "registro", "pr": 424, "estado": "error",
             "encolado_ts": self.ts(90), "fin": self.iso(85),
             "detalle": "el head del PR cambió durante el gate"},
        ])
        filas = self.foto()["ahora"]["en_curso"]
        self.assertEqual([f["etapa"] for f in filas], ["devuelta"])
        self.assertEqual(filas[0]["nota"], "el head del PR cambió durante el gate")
        self.assertEqual(filas[0]["pr"], 424)
        self.assertEqual(filas[0]["minutos"], 85.0)

    @integracion
    @worktree_fixture.lento("binario relay real: la planificación de lanzables corre en Rust (RUST-52)")
    def test_dos_fotos_sin_cambios_abren_cero_archivos(self):
        self.log([{"id": "p-1", "ts": self.iso(5), "pm": "tests", "ticket": "T"}])
        self.entrega("p-1")
        self.escribir("aprobaciones", [
            {"pr": 1, "sha": "b" * 40, "por": "PO", "fecha": self.iso(3)}])
        abrir = AbridorContado()
        estado = panel.Panel(self.gestion, abrir=abrir, ahora=AHORA)
        estado.refresco()
        self.assertTrue(any(p.endswith("aprobaciones.jsonl") for p in abrir.rutas))
        antes = len(abrir.rutas)
        estado.refresco(AHORA + datetime.timedelta(seconds=1))
        self.assertEqual(len(abrir.rutas), antes, abrir.rutas[antes:])

    @integracion
    @worktree_fixture.lento("binario relay real: la planificación de lanzables corre en Rust (RUST-52)")
    def test_pedido_sin_sello_dice_guion_en_hace(self):
        self.log([{"id": "p-1", "pm": "tests", "ticket": "SIN-SELLO"}])
        self.entrega("p-1")
        filas = self.foto()["ahora"]["en_curso"]
        self.assertEqual(len(filas), 1)
        self.assertIsNone(filas[0]["minutos"])
        fila = next(l for l in panel.render(self.foto(), 120, modo=PLANO).splitlines()
                    if "SIN-SELLO" in l)
        self.assertIn("—", fila)


class VistaTest(Base):
    @integracion
    @worktree_fixture.lento("binario relay real: la planificación de lanzables corre en Rust (RUST-52)")
    def test_marcas_sin_umbral_nuevo(self):
        self.log([
            {"id": "p-1", "ts": self.iso(10), "pm": "tests", "ticket": "DEVUELTA"},
            {"id": "p-2", "ts": self.iso(4), "pm": "urgencias", "ticket": "REVISION"},
        ])
        self.entrega("p-1", pr=1)
        self.entrega("p-2", pr=2)
        self.escribir("aprobaciones", [
            {"pr": 2, "sha": "c" * 40, "por": "PO", "fecha": self.iso(4)}])
        self.escribir("gate-cola", [
            {"id": "G-0", "tipo": "registro", "pr": 1, "estado": "error",
             "encolado_ts": self.ts(30), "fin": self.iso(25), "detalle": "falló"},
            {"id": "G-1", "tipo": "entrega", "ticket": "COLA-LARGA",
             "estado": "encolado", "encolado_ts": self.ts(20)},
            {"id": "G-2", "tipo": "entrega", "ticket": "COLA-CORTA",
             "estado": "encolado", "encolado_ts": self.ts(2)},
        ])
        filas = self.foto()["ahora"]["en_curso"]
        self.assertEqual(filas[0]["etapa"], "devuelta")
        texto = panel.render(self.foto(), 120, modo=PLANO)
        self.assertIn("✖ devuelta", texto)
        self.assertIn("▲ gate cola", texto)
        corta = next(l for l in texto.splitlines() if "COLA-CORTA" in l)
        self.assertNotIn("▲", corta)
        revision = next(l for l in texto.splitlines() if "REVISION" in l)
        self.assertNotIn("✖", revision)
        self.assertNotIn("▲", revision)

    @integracion
    @worktree_fixture.lento("binario relay real: la planificación de lanzables corre en Rust (RUST-52)")
    def test_en_curso_sustituye_a_atascos_con_filas_marcadas(self):
        self.buzon("PM-tests", [(20, "unread"), (1, "leido")])
        filas = self.foto()["ahora"]["en_curso"]
        self.assertEqual([f["etapa"] for f in filas], ["buzón"])
        texto = panel.render(self.foto(), 120, modo=PLANO)
        self.assertIn("EN CURSO", texto)
        self.assertNotIn("sin atascos", texto)
        self.assertIn("PM-tests", texto)

    @integracion
    @worktree_fixture.lento("binario relay real: la planificación de lanzables corre en Rust (RUST-52)")
    def test_ocioso_se_muestra_como_hecho_sin_semáforo(self):
        self.escribir("gate-cola", [
            {"id": "G-1", "tipo": "entrega", "ticket": "COLA",
             "estado": "encolado", "encolado_ts": self.ts(2)}])
        texto = panel.render(self.foto(), 120, modo=PLANO)
        linea = next(l for l in texto.splitlines() if "ocioso" in l)
        self.assertIn("gate sin corriendo con cola", linea)
        self.assertNotIn("✖", linea)
        self.assertNotIn("▲", linea)

    @integracion
    @worktree_fixture.lento("binario relay real: la planificación de lanzables corre en Rust (RUST-52)")
    def test_ninguna_linea_pasa_del_ancho_con_en_curso(self):
        self.buzon("PM-tests", [(20, "unread"), (1, "leido")])
        for ancho in (60, 80, 120):
            texto = panel.render(self.foto(), ancho, modo=PLANO)
            self.assertTrue(all(estilo.ancho_visible(x) <= ancho
                                for x in texto.splitlines()), ancho)

    @integracion
    @worktree_fixture.lento("binario relay real: la planificación de lanzables corre en Rust (RUST-52)")
    def test_json_nuevo_campo_bajo_esquema_1(self):
        self.buzon("PM-tests", [(20, "unread"), (1, "leido")])
        salida = io.StringIO()
        rc = panel.main([self.gestion, "--json", "--una-vez"], reloj=self.reloj(),
                        dormir=lambda s: None, tty=False, salida=salida)
        self.assertEqual(rc, 0)
        foto = json.loads(salida.getvalue().splitlines()[0])
        self.assertEqual(foto["esquema"], 1)
        self.assertEqual(set(foto["ahora"]), {"carga", "atascos", "en_curso"})
        self.assertEqual(foto["ahora"]["en_curso"][0]["etapa"], "buzón")

    def test_orden_de_las_etapas_es_el_mismo_en_datos_y_vista(self):
        self.assertEqual(pulso.ETAPAS_EN_CURSO,
                         ("devuelta", "gate cola", "gate corre", "revisión",
                          "dev", "por lanzar", "buzón", "línea"))


if __name__ == "__main__":
    unittest.main()
