"""PERMANENCIA-POR-ESTADO: diez candados unitarios (tmp + ahora inyectado).

Sin procesos, sin sleep y sin gestión real: la cola y los recibos se escriben en
un temporal y `revisar` recibe `ahora` explícito.
"""
import datetime
import json
import sys
import tempfile
import time
import unittest
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import tests  # noqa: E402,F401 — aísla el candado global, el turno y los procesos
import al_dueno  # noqa: E402
import estado_avisos  # noqa: E402
import gate_cola  # noqa: E402
import inbox  # noqa: E402
import permanencia  # noqa: E402
import roles  # noqa: E402
import umbrales  # noqa: E402
import wake_nucleo  # noqa: E402

MIN = umbrales.SEG_POR_MIN
AHORA = float(int(time.time()))  # entero: el `fin` ISO redondea a segundos


class PermanenciaTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.base = Path(tmp.name)
        self.gestion = self.base / "gestion"
        self.root = self.gestion / "inbox"
        (self.root / ".lanzar").mkdir(parents=True)
        (self.gestion / ".sesiones").mkdir(parents=True)
        self.cola = self.gestion / ".sesiones" / "gate-cola.jsonl"
        self.fin = AHORA - 21 * MIN
        self.fin_iso = datetime.datetime.fromtimestamp(
            self.fin, datetime.timezone.utc).isoformat(timespec="seconds")
        vivos = mock.patch.object(wake_nucleo, "vivos_en", return_value=(2, []))
        vivos.start()
        self.addCleanup(vivos.stop)

    def gate(self, *, gid="G-1203", tipo="entrega", estado="ok",
             pedido="M-4930", ticket="M-4930", fin="__sin_fin__",
             seq=1, detalle=""):
        fila = {"id": gid, "seq": seq, "tipo": tipo, "estado": estado,
                "request_id": pedido, "ticket": ticket, "detalle": detalle}
        if fin != "__sin_fin__":
            fila["fin"] = fin
        with self.cola.open("a", encoding="utf-8") as archivo:
            archivo.write(json.dumps(fila, ensure_ascii=False) + "\n")
        return fila

    def recibo(self, pedido="M-4930", **campos):
        datos = {"id": pedido, "status": "delivered", "pr": "",
                 "retenido": False}
        datos.update(campos)
        (self.root / ".lanzar" / f"{pedido}.delivery").write_text(
            json.dumps(datos, ensure_ascii=False), encoding="utf-8")
        return datos

    def filas_estado(self):
        return estado_avisos.filas(str(self.root))

    def avisos_dueno(self):
        asis = al_dueno.asistente(str(self.root))
        return [m for m in inbox.messages(str(self.root), asis)
                if "[al-dueño]" in (m.text or "")]

    def mensajes_tecnica(self, marca):
        buzon = roles.tecnica(str(self.root))
        return [m for m in inbox.messages(str(self.root), buzon)
                if marca in (m.text or "")]

    def test_gate_verde_sin_pr_a_los_20_min_anota_estado(self):
        self.gate(fin=self.fin_iso)
        self.gate(gid="G-1204", tipo="registro", estado="error", seq=2,
                  detalle="ESTADO-SIN-RETROCESO: derivación falló\nsegunda línea")
        self.recibo()
        salidas = permanencia.revisar(str(self.root), ahora=AHORA)
        self.assertEqual(len(salidas), 1)
        filas = self.filas_estado()
        self.assertEqual(len(filas), 1)
        self.assertEqual(filas[0]["desde"], self.fin)
        self.assertIn("ticket:M-4930", filas[0]["clave"])
        self.assertIn("hace 21 min", filas[0]["texto"])
        self.assertIn("gate G-1203", filas[0]["texto"])
        self.assertIn("error ESTADO-SIN-RETROCESO: derivación falló",
                      filas[0]["texto"])
        self.assertNotIn("segunda línea", filas[0]["texto"])

    def test_antes_de_20_min_no_anota(self):
        fin = datetime.datetime.fromtimestamp(
            AHORA - 19 * MIN, datetime.timezone.utc).isoformat(timespec="seconds")
        self.gate(fin=fin)
        self.recibo()
        self.assertEqual(permanencia.revisar(str(self.root), ahora=AHORA), [])
        self.assertEqual(self.filas_estado(), [])

    def test_con_pr_o_no_delivered_no_anota(self):
        self.gate(fin=self.fin_iso)
        for campos in ({"pr": 123}, {"status": "pendiente"}, {"retenido": True}):
            with self.subTest(campos=campos):
                self.recibo(**campos)
                salidas = permanencia.revisar(str(self.root), ahora=AHORA)
                self.assertEqual([s for s in salidas if "gate-verde" in s], [])
                self.assertEqual(self.filas_estado(), [])

    def test_alarma_al_dueno_sale_en_la_misma_pasada_y_una_sola_vez(self):
        self.gate(fin=self.fin_iso)
        self.recibo()
        permanencia.revisar(str(self.root), ahora=AHORA)
        emitidas = estado_avisos.revisar_alarma(str(self.root), ahora=AHORA)
        self.assertEqual(len(emitidas), 1)
        self.assertEqual(len(self.avisos_dueno()), 1)
        permanencia.revisar(str(self.root), ahora=AHORA + 5 * MIN)
        emitidas = estado_avisos.revisar_alarma(
            str(self.root), ahora=AHORA + 5 * MIN)
        self.assertEqual(emitidas, [])
        self.assertEqual(len(self.avisos_dueno()), 1)

    def test_se_apaga_sola_al_aparecer_la_pr(self):
        self.gate(fin=self.fin_iso)
        self.recibo()
        permanencia.revisar(str(self.root), ahora=AHORA)
        self.assertEqual(len(estado_avisos.activos(str(self.root), AHORA)), 1)
        ultimo = self.filas_estado()[0]["ultimo"]
        self.recibo(pr=321)
        salidas = permanencia.revisar(str(self.root), ahora=AHORA + MIN)
        self.assertEqual([s for s in salidas if "gate-verde" in s], [])
        self.assertEqual(self.filas_estado()[0]["ultimo"], ultimo)
        self.assertEqual(estado_avisos.activos(
            str(self.root), AHORA + MIN + 5 * MIN), [])

    def test_dos_errores_de_registro_en_pedidos_distintos_avisan_a_tecnica_una_vez(self):
        self.gate(gid="G-1204", tipo="registro", estado="error",
                  pedido="M-4930", seq=1, detalle="linea uno\nlinea dos",
                  fin=self.fin_iso)
        self.gate(gid="G-1205", tipo="registro", estado="error",
                  pedido="M-4931", seq=2, detalle="ultima linea",
                  fin=self.fin_iso)
        salidas = permanencia.revisar(str(self.root), ahora=AHORA)
        self.assertTrue(any("registro-error-racha" in s for s in salidas))
        mensajes = self.mensajes_tecnica("racha-registro G-1204")
        self.assertEqual(len(mensajes), 1)
        self.assertIn("[bloqueo] registrar-pr falla por infraestructura en "
                      "2 pedidos seguidos (G-1204, G-1205): ultima linea",
                      mensajes[0].text)
        self.assertIn("ticket:REGISTRO-PR", self.filas_estado()[0]["clave"])
        permanencia.revisar(str(self.root), ahora=AHORA + MIN)
        self.assertEqual(len(self.mensajes_tecnica("racha-registro G-1204")), 1)

    def test_rojo_no_es_infraestructura_y_reintento_no_es_racha(self):
        casos = (
            (("rojo", "M-4930", "G-1"), ("rojo", "M-4931", "G-2")),
            (("error", "M-4930", "G-3"), ("error", "M-4930", "G-4")),
            (("error", "M-4930", "G-5"), ("ok", "M-4931", "G-6"),
             ("error", "M-4932", "G-7")),
        )
        for caso in casos:
            with self.subTest(caso=caso):
                self.cola.write_text("")
                for n, (estado, pedido, gid) in enumerate(caso, 1):
                    self.gate(gid=gid, tipo="registro", estado=estado,
                              pedido=pedido, seq=n, fin=self.fin_iso)
                salidas = permanencia.revisar(str(self.root), ahora=AHORA)
                self.assertEqual([s for s in salidas
                                  if "registro-error-racha" in s], [])
                self.assertEqual(self.mensajes_tecnica("racha-registro"), [])

    def test_anotar_sin_desde_no_cambia(self):
        estado_avisos.anotar(str(self.root), "permanencia", "[aviso] uno",
                             ticket="T", ahora=AHORA)
        fila = self.filas_estado()[0]
        self.assertEqual(fila["desde"], AHORA)
        self.assertEqual(fila["ultimo"], AHORA)
        estado_avisos.anotar(str(self.root), "permanencia", "[aviso] dos",
                             ticket="T", ahora=AHORA + MIN)
        filas = self.filas_estado()
        self.assertEqual(len(filas), 1)
        self.assertEqual(filas[0]["desde"], AHORA)
        self.assertEqual(filas[0]["ultimo"], AHORA + MIN)

    def test_reglas_son_tabla(self):
        tabla = {nombre: umbral
                 for nombre, umbral, _detector in permanencia.REGLAS}
        self.assertEqual(tabla, {
            "gate-verde-sin-pr": umbrales.gate_verde_sin_pr_min,
            "registro-error-racha": umbrales.registro_error_racha,
        })
        self.assertEqual(umbrales.gate_verde_sin_pr_min, 20)
        self.assertEqual(umbrales.registro_error_racha, 2)
        self.assertNotIn("gate_verde_sin_pr_min", umbrales.POR_DEFECTO)
        self.assertNotIn("registro_error_racha", umbrales.POR_DEFECTO)

    def test_lectura_rota_no_tumba_el_barrido(self):
        with mock.patch.object(gate_cola, "_leer",
                               side_effect=OSError("cola rota")):
            salidas = permanencia.revisar(str(self.root), ahora=AHORA)
        self.assertEqual(len(salidas), 1)
        self.assertIn("error", salidas[0])
        self.assertIn("OSError", salidas[0])
        self.assertIn("cola rota", salidas[0])


if __name__ == "__main__":
    unittest.main()
