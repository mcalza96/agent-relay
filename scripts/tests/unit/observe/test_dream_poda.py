"""DREAM-PODA: el dream ve errores, gates y ciclo completo, sin ruido.

Un candado por cada viñeta del ticket. Rojos verificados por saboteo:
cada test muere si se revierte el cambio que lo pone en verde.
"""
import io
import json
import os
import sys
import tempfile
import unittest

HERE = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
RAIZ = os.path.join(HERE, "..", "..")
import core.session_archive as archivo_sesiones  # noqa: E402
import observe.dream as dream  # noqa: E402
import core.signatures as firmas  # noqa: E402
import observe.observe as observa  # noqa: E402

I1 = "2026-11-18T09:33:06-03:00"


def _fila_gestion(tmp, metricas_filas=None, gates_filas=None):
    gestion = os.path.join(tmp, "gestion")
    os.makedirs(os.path.join(gestion, ".sesiones"), exist_ok=True)
    if metricas_filas is not None:
        with open(os.path.join(gestion, ".sesiones", "metricas.jsonl"),
                  "w", encoding="utf-8") as f:
            for fila in metricas_filas:
                f.write(json.dumps(fila, ensure_ascii=False) + "\n")
    if gates_filas is not None:
        with open(os.path.join(gestion, ".sesiones", "gates.jsonl"),
                  "w", encoding="utf-8") as f:
            for fila in gates_filas:
                f.write(json.dumps(fila, ensure_ascii=False) + "\n")
    return gestion


class CandadosPodaTest(unittest.TestCase):
    def test_rojo_sin_fix_cache_no_suma_rojo(self):
        filas = [
            {"inicio": "2026-11-19T20:14:06-03:00", "proyecto": "p",
             "ticket": None, "pr": None, "duracion_s": 128,
             "resultado": "cache"},
            {"inicio": "2026-11-19T21:14:06-03:00", "proyecto": "p",
             "ticket": None, "pr": None, "duracion_s": 130,
             "resultado": "rojo"},
        ]
        r = observa.observa_gates(filas)
        self.assertEqual(r["rojos"], 1)
        self.assertEqual(observa.gates_resumen(filas)["rojos"], 1)

    def test_sesion_con_error_de_cuota_da_error_turno(self):
        datos = {"content": [],
                 "error": {"type": "provider.go-limit",
                           "message": "weekly usage limit reached"}}
        tipos = archivo_sesiones._errores_turno([datos])
        out = firmas.error_turno(tipos)
        self.assertEqual(len(out), 1)
        self.assertEqual(out[0]["clase"], "error_turno")
        self.assertEqual(out[0]["clave"], "provider.go-limit")

    def test_edit_fallido_da_error_herramienta_oldstring(self):
        parte = {"type": "tool", "name": "edit",
                 "state": {"status": "error",
                           "input": {"path": "/tmp/x.py"},
                           "content": [],
                           "error": {"type": "tool.execution",
                                     "message": "Could not find oldString "
                                                "in /tmp/x.py"}},
                 "time": {}}
        evento = archivo_sesiones._evento("edit", parte)
        out = firmas.error_herramienta([evento])
        self.assertEqual(len(out), 1)
        self.assertEqual(out[0]["clase"], "error_herramienta")
        self.assertEqual(out[0]["clave"], "edit:oldString")

    def test_un_sleep_umbral_no_da_firma_dos_si(self):
        una = '2026-11-18T10:00:00 ses_a "sleep 30" sleep-umbral d\n'
        dos = (una
               + '2026-11-18T10:01:00 ses_a "sleep 60" sleep-umbral d\n')
        self.assertEqual(firmas.bloqueo_guard(una, "ses_a"), [])
        out = firmas.bloqueo_guard(dos, "ses_a")
        self.assertEqual(len(out), 1)
        self.assertEqual(out[0]["n"], 2)

    def test_tres_sesiones_con_relanzamientos_no_suman_9(self):
        total = 0
        for i in range(3):
            fila = {"gen_ai.conversation.id": f"ses_{i}",
                    "firmas": [{"clase": "relanzamiento", "clave": "T",
                                "n": 3,
                                "evidencia": ["a", "b", "c"]},
                               {"clase": "repeticion", "clave": "x",
                                "n": 3, "evidencia": []}]}
            nuevas, _ = dream._firmas_desde_archivo(
                fila, [], [], 0, "", False)
            rela = [f for f in nuevas if f["clase"] == "relanzamiento"]
            self.assertEqual(rela, [])
            total += sum(f["n"] for f in nuevas
                         if f["clase"] == "relanzamiento")
        self.assertEqual(total, 0)

    def test_validar_deja_de_existir_y_el_uso_lo_dice(self):
        self.assertFalse(hasattr(dream, "validar"))
        self.assertNotIn("validar", dream.DESPACHO)
        texto = dream.USO.format(prog="dream.py")
        self.assertNotIn("validar", texto)
        for cmd in ("estado", "preparar", "ciclo", "recalcular", "efecto",
                    "umbrales", "pmpo", "observa"):
            self.assertIn(cmd, texto)
        buf = io.StringIO()
        vieja = sys.stderr
        sys.stderr = buf
        try:
            rc = dream.main(["validar", "paquete.json"])
        finally:
            sys.stderr = vieja
        self.assertEqual(rc, 2)
        self.assertIn("Uso:", buf.getvalue())

    def test_paquete_incluye_gates_y_descarta_propuestas_y_causas(self):
        with tempfile.TemporaryDirectory() as tmp:
            gestion = _fila_gestion(
                tmp,
                metricas_filas=[{
                    "gen_ai.conversation.id": "ses_a", "inicio": I1,
                    "ticket": "DREAM-F1",
                    "archivo": ".sesiones/2026-11/ses_a.jsonl.gz",
                    "firmas": [], "bloqueo_primera_vez": 1}],
                gates_filas=[
                    {"inicio": I1, "proyecto": "p", "ticket": "DREAM-F1",
                     "pr": 1, "duracion_s": 100, "resultado": "cache"},
                    {"inicio": I1, "proyecto": "p", "ticket": "DREAM-F1",
                     "pr": 2, "duracion_s": 200, "resultado": "rojo",
                     "fallos": ["FAIL: test_x"]}],
            )
            dream.preparar(gestion)
            with open(os.path.join(
                    gestion, ".sesiones", "dream",
                    "2026-11-18", "0-1.json"), encoding="utf-8") as f:
                paquete = json.load(f)
        self.assertNotIn("propuestas_previas", paquete)
        self.assertNotIn("atipicos", paquete)
        self.assertEqual(paquete["gates"]["rojos"], 1)
        self.assertEqual(paquete["gates"]["sin_fallos"], 0)
        self.assertEqual(paquete["bloqueo_primera_vez"], 1)
        self.assertIn("ciclo:", paquete["ciclo"])
        self.assertIn("pmpo", paquete["pmpo"].lower())


if __name__ == "__main__":
    unittest.main()
