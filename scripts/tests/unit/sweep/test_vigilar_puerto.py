"""Bateria de vigilancia del nucleo contra el puerto (paso 3 WAKE-PUERTO).

La politica (`scripts/vigilar.py`: turno trabado, busy largo, pregunta
colgada, sesion muerta, reap) corre contra `adapters/ficticio/harness.py`:
especificacion ejecutable sin procesos ni API externas. Determinista con
reloj inyectado (`ahora_ms`).
"""
import datetime
import importlib.util
import json
import os
import sys
import tempfile
import unittest

HERE = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
SCRIPTS = os.path.join(HERE, "..")
ADAPTERS = os.path.join(HERE, "../../adapters")
import harness as puerto  # noqa: E402
import messaging.mailbox as inbox  # noqa: E402
import core.thresholds as umbrales  # noqa: E402
import sweep.watch as vigilar  # noqa: E402
from doble_ficticio import con_controles
from config_fixture import config_local  # CONFIG-FIXTURES: helper único


def _cargar_falso():
    spec = importlib.util.spec_from_file_location(
        "puerto_ficticio_vigilar", os.path.join(ADAPTERS, "ficticio", "harness.py"))
    mod = importlib.util.module_from_spec(spec)
    sys.modules[spec.name] = mod
    spec.loader.exec_module(mod)
    return mod


def _iso(ms: int) -> str:
    return datetime.datetime.fromtimestamp(ms / 1000,
                                          tz=datetime.timezone.utc).isoformat(timespec="seconds")


class VigilarPuertoTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.project = os.path.join(self.tmp.name, "proj")
        self.root = os.path.join(self.project, "inbox")
        os.makedirs(os.path.join(self.root, ".lanzar"))
        os.makedirs(os.path.join(self.project, ".git"), exist_ok=True)
        with open(str(config_local(self.project)), "w") as f:
            f.write('gestion = "."\n')
        for box in ("PO", "claude", "PM-x"):
            with open(os.path.join(self.root, box + ".md"), "w") as f:
                f.write("# " + box + "\n")
        falso = _cargar_falso()
        self.h = con_controles(falso).crear(self.root)
        self.base = umbrales.ahora_ms()

    def tearDown(self):
        self.tmp.cleanup()

    def dev(self, buzon="PM-x", rol="dev", ticket="T-1", padre=None):
        sid = self.h.lanzar({"buzon": buzon, "rol": rol, "ticket": ticket,
                             "padre": padre, "directorio": "/tmp/wt-1",
                             "prompt": f"haz {ticket}"})
        with open(os.path.join(self.root, ".lanzar", "log"), "a", encoding="utf-8") as f:
            f.write(json.dumps({"session": sid, "pm": buzon}) + "\n")
        return sid

    def test_pregunta_colgada_se_cancela_entrega_y_avisa(self):
        sid = self.dev()
        self.h.enviar(sid, "aviso 1")
        self.h.simular_pregunta(sid, "¿sigo?", desde=_iso(self.base - 6 * 60_000))
        entregas = []
        lines = vigilar.barrer_forms_colgados(self.h, self.root, ahora_ms=self.base,
                                              entregar=lambda s, b: entregas.append((s, b)))
        self.assertEqual(len(lines), 1, lines)
        self.assertIn("cancelado", lines[0])
        self.assertEqual(entregas, [(sid, "PM-x")])
        self.assertEqual(self.h.preguntas(sid), [])
        for box in ("PO", "claude"):
            avisos = [m.text for m in inbox.messages(self.root, box) if m.unread]
            self.assertTrue(any("[bloqueo]" in t and sid in t for t in avisos), (box, avisos))
        self.assertEqual(vigilar.barrer_forms_colgados(self.h, self.root,
                                                       ahora_ms=self.base), [])

    def test_pregunta_reciente_no_se_cancela(self):
        sid = self.dev()
        self.h.enviar(sid, "aviso 1")
        self.h.simular_pregunta(sid, "¿sigo?")
        self.assertEqual(vigilar.barrer_forms_colgados(self.h, self.root,
                                                       ahora_ms=self.base), [])
        self.assertEqual(len(self.h.preguntas(sid)), 1)

    def test_sesion_muerta_avisa_archiva_y_borra_con_hijas(self):
        madre = self.dev(ticket="T-9")
        hija = self.dev(ticket="T-9", padre=madre)
        self.h.enviar(madre, "aviso 1")
        self.h.terminar(madre)
        self.assertEqual(self.h.estado(madre)["estado"], "muerta")
        lines = vigilar.avisar_terminados(self.h, self.root)
        self.assertEqual(len(lines), 1, lines)
        self.assertIn("aviso lanzador", lines[0])
        futuro = self.base + 2 * 3600_000
        lines = vigilar.reap_borrados(self.h, self.root, ahora_ms=futuro)
        self.assertTrue(any("borrada" in l and madre in l for l in lines), lines)
        self.assertEqual(self.h.sesiones(self.root), [])
        with self.assertRaises(KeyError):
            self.h.estado(hija)
        self.assertEqual(vigilar.avisar_terminados(self.h, self.root), [])

    def test_pm_reemplazado_se_borra_y_vigente_no(self):
        nueva = self.dev(buzon="PM-x", rol="pm", ticket="T-3")
        vieja = self.dev(buzon="PM-x", rol="pm", ticket="T-2")
        # encontrar devuelve la primera viva: la vigente es la nueva
        self.assertEqual(self.h.encontrar(self.root, "PM-x"), nueva)
        lines = vigilar.reap_borrados(self.h, self.root,
                                      ahora_ms=self.base + 2 * 3600_000)
        self.assertTrue(any(l.startswith("borrada") and vieja in l for l in lines),
                        lines)
        sids = [s["id"] for s in self.h.sesiones(self.root)]
        self.assertIn(nueva, sids)
        self.assertNotIn(vieja, sids)

    def test_pm_vigente_no_se_borra_mientras_hija_viva(self):
        vieja = self.dev(buzon="PM-x", rol="pm", ticket="T-2")
        hija = self.dev(ticket="T-2", padre=vieja)
        self.h.enviar(hija, "trabajo")
        lines = vigilar.reap_borrados(self.h, self.root,
                                      ahora_ms=self.base + 2 * 3600_000)
        sids = [s["id"] for s in self.h.sesiones(self.root)]
        self.assertIn(vieja, sids)  # hija ocupada la protege
        self.assertIn(hija, sids)

    def test_en_seco_de_reap_solo_anuncia(self):
        sid = self.dev()
        self.h.enviar(sid, "aviso 1")
        self.h.terminar(sid)
        lines = vigilar.avisar_terminados(self.h, self.root, en_seco=True)
        self.assertTrue(any("avisaría" in l for l in lines), lines)
        lines = vigilar.reap_borrados(self.h, self.root, en_seco=True,
                                      ahora_ms=self.base + 2 * 3600_000)
        self.assertEqual(lines, [])  # sin aviso previo no hay borrado
        self.assertEqual(self.h.estado(sid)["estado"], "muerta")

    def test_sin_soporte_se_declara_y_no_se_finge(self):
        mod = _cargar_falso()
        sin_corte = con_controles(mod).crear(self.root, capacidades={puerto.BASICA, puerto.HISTORIAL,
                                                      puerto.LANZAR})
        sid = sin_corte.lanzar({"buzon": "PM-x", "rol": "dev", "ticket": "T-1",
                                "padre": None, "directorio": "/tmp/wt-1",
                                "prompt": "haz T-1"})
        sin_hist = con_controles(mod).crear(self.root, capacidades={puerto.BASICA, puerto.LANZAR})
        sid2 = sin_hist.lanzar({"buzon": "PM-x", "rol": "dev", "ticket": "T-1",
                                "padre": None, "directorio": "/tmp/wt-1",
                                "prompt": "haz T-1"})
        sin_hist.enviar(sid2, "aviso 1")
        lines = vigilar.barrer_forms_colgados(sin_hist, self.root, ahora_ms=self.base)
        self.assertTrue(any("sin soporte" in l for l in lines), lines)
        with self.assertRaises(puerto.NoSoportado):
            sin_hist.interrumpir(sid2)
        with self.assertRaises(puerto.NoSoportado):
            sin_hist.archivar(sid2, "/tmp/x")


if __name__ == "__main__":
    unittest.main()
