"""Candado DEV-INACTIVO: aviso al PM cuando un dev termina sin entregar.

Dobles en memoria (`adapters/falso`): sin procesos ni API. Cubre codex
(«inactiva») y opencode (idle -> «inactiva») con la misma logica del nucleo,
sin codigo especifico por harness. Determinista y sin suite completa.
"""
import importlib.util
import json
import os
import sys
import tempfile
import unittest

HERE = os.path.dirname(__file__)
SCRIPTS = os.path.join(HERE, "..")
ADAPTERS = os.path.join(HERE, "../../adapters")
sys.path.insert(0, SCRIPTS)
import inbox  # noqa: E402
import vigilar  # noqa: E402


def _cargar_falso():
    spec = importlib.util.spec_from_file_location(
        "puerto_falso_dev_inactivo", os.path.join(ADAPTERS, "falso", "harness.py"))
    mod = importlib.util.module_from_spec(spec)
    sys.modules["puerto_falso_dev_inactivo"] = mod
    spec.loader.exec_module(mod)
    return mod


class DobleHarness:
    """Doble minimo del puerto para un harness: delega en el falso y lleva nombre."""

    def __init__(self, nombre, falso):
        self.nombre = nombre
        self._falso = falso

    def sesiones(self, root):
        return self._falso.sesiones(root)

    def estado(self, sid):
        return self._falso.estado(sid)

    def ultimo_turno(self, sid):
        return self._falso.ultimo_turno(sid)


class DevInactivoTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.project = os.path.join(self.tmp.name, "proj")
        self.root = os.path.join(self.project, "inbox")
        os.makedirs(os.path.join(self.root, ".lanzar"))
        os.makedirs(os.path.join(self.project, ".git"), exist_ok=True)
        with open(os.path.join(self.project, ".scrum.toml"), "w") as f:
            f.write('gestion = "."\n')
        with open(os.path.join(self.root, "PM-t.md"), "w") as f:
            f.write("# PM-t\n")
        self.mod = _cargar_falso()
        self.h = self.mod.crear(self.root)

    def tearDown(self):
        self.tmp.cleanup()

    def dev(self, ticket="T-1", buzon="PM-t"):
        sid = self.h.lanzar({"buzon": buzon, "rol": "dev", "ticket": ticket,
                             "directorio": "/tmp/wt-1", "prompt": f"haz {ticket}"})
        with open(os.path.join(self.root, ".lanzar", "log"), "a", encoding="utf-8") as f:
            f.write(json.dumps({"session": sid, "pm": buzon, "id": f"ped-{sid}"}) + "\n")
        return sid

    def avisos(self, buzon="PM-t"):
        return [m.text for m in inbox.messages(self.root, buzon) if m.unread]

    def _idle(self, sid, mensaje="commit 243fcd6 listo, falta el recibo"):
        """Turno con ultimo mensaje y luego sesion idle/inactiva, sin .delivery."""
        self.h.enviar(sid, mensaje)   # abre turno con prompt
        self.h.interrumpir(sid)       # vuelve a inactiva (idle), sin recibo
        self.assertEqual(self.h.estado(sid)["estado"], "inactiva")

    # -- candado 1 --------------------------------------------------------
    def test_inactiva_sin_delivery_avisa_una_vez_con_ultimo_mensaje(self):
        sid = self.dev()
        self._idle(sid)
        lines = vigilar.avisar_terminados(self.h, self.root)
        self.assertEqual(len(lines), 1, lines)
        avisos = self.avisos()
        self.assertEqual(len(avisos), 1, avisos)
        self.assertIn("terminó sin entregar", avisos[0])
        self.assertIn("commit 243fcd6", avisos[0])  # ultimo mensaje del dev
        # no se repite en el barrido siguiente
        self.assertEqual(vigilar.avisar_terminados(self.h, self.root), [])
        self.assertEqual(len(self.avisos()), 1)

    # -- candado 2 --------------------------------------------------------
    def test_inactiva_con_recibo_delivery_no_avisa(self):
        sid = self.dev()
        self._idle(sid)
        with open(os.path.join(self.root, ".lanzar", f"ped-{sid}.delivery"), "w") as f:
            f.write("{}")
        self.assertEqual(vigilar.avisar_terminados(self.h, self.root), [])
        self.assertEqual(self.avisos(), [])

    def test_inactiva_que_escribio_al_pm_no_avisa(self):
        sid = self.dev()
        self._idle(sid)
        self.h._sesiones[sid]["turno"]["shell"] = ["inbox send --to PM-t entregue"]
        self.assertEqual(vigilar.avisar_terminados(self.h, self.root), [])
        self.assertEqual(self.avisos(), [])

    # -- candado 3 --------------------------------------------------------
    def _doble_sin_delivery_un_aviso(self, nombre):
        falso = self.mod.crear(self.root)
        h = DobleHarness(nombre, falso)
        sid = falso.lanzar({"buzon": "PM-t", "rol": "dev", "ticket": "T-1",
                            "directorio": "/tmp/wt-1", "prompt": "haz T-1"})
        with open(os.path.join(self.root, ".lanzar", "log"), "a", encoding="utf-8") as f:
            f.write(json.dumps({"session": sid, "pm": "PM-t", "id": f"ped-{sid}"}) + "\n")
        falso.enviar(sid, f"idle {nombre} sin recibo")
        falso.interrumpir(sid)  # codex 'inactiva' / opencode idle -> 'inactiva'
        self.assertEqual(h.estado(sid)["estado"], "inactiva")
        lines = vigilar.avisar_terminados(h, self.root)
        self.assertEqual(len(lines), 1, lines)
        avisos = self.avisos()
        self.assertEqual(len(avisos), 1, avisos)
        self.assertIn(f"idle {nombre} sin recibo", avisos[0])
        self.assertEqual(vigilar.avisar_terminados(h, self.root), [])
        self.assertEqual(len(self.avisos()), 1)
        return avisos

    def test_doble_codex_inactiva_sin_delivery_un_aviso(self):
        avisos = self._doble_sin_delivery_un_aviso("codex")
        self.assertIn("codex", avisos[0])

    def test_doble_opencode_idle_sin_delivery_un_aviso(self):
        avisos = self._doble_sin_delivery_un_aviso("opencode")
        self.assertIn("opencode", avisos[0])

    # -- regresiones del caso muerta / ocupada -----------------------------
    def test_muerta_sigue_avizando(self):
        sid = self.dev()
        self.h.enviar(sid, "trabajo")
        self.h.terminar(sid)
        lines = vigilar.avisar_terminados(self.h, self.root)
        self.assertEqual(len(lines), 1, lines)
        self.assertEqual(len(self.avisos()), 1)

    def test_ocupada_no_avisa(self):
        sid = self.dev()
        self.h.enviar(sid, "trabajando")
        self.assertEqual(self.h.estado(sid)["estado"], "ocupada")
        self.assertEqual(vigilar.avisar_terminados(self.h, self.root), [])
        self.assertEqual(self.avisos(), [])

    def test_inactiva_sin_turno_no_avisa(self):
        # recien lanzado, nunca arranco un turno: no hay ultimo mensaje que avisar
        sid = self.dev()
        self.assertEqual(self.h.estado(sid)["estado"], "inactiva")
        self.assertEqual(vigilar.avisar_terminados(self.h, self.root), [])
        self.assertEqual(self.avisos(), [])

    # -- punto 2: lanzamiento bloqueado -----------------------------------
    def bloqueado(self, ticket="BLOQ-1", id_=None,
                  error="instala las entradas canónicas antes de lanzar"):
        id_ = id_ or f"{ticket}--PM-t--20261123000000-1"
        dato = {"id": id_, "pm": "PM-t", "ticket": ticket,
                "prompt": "/tmp/prompt-dev.md", "project": "/tmp/repo-app",
                "status": "blocked", "error": error}
        with open(os.path.join(self.root, ".lanzar", id_ + ".json.blocked"),
                  "w", encoding="utf-8") as f:
            json.dump(dato, f)
        return id_, dato

    def avisos_po(self):
        return [m.text for m in inbox.messages(self.root, "PO") if m.unread]

    def marca(self):
        with open(os.path.join(self.root, ".lanzar", ".aviso-bloqueado"),
                  encoding="utf-8") as f:
            return [line.strip() for line in f if line.strip()]

    # -- candado 1 --------------------------------------------------------
    def test_bloqueado_nuevo_avisa_pm_y_po_una_vez_con_error_y_reintento(self):
        self.assertEqual(vigilar.avisar_bloqueados(self.root), [])  # barrido inicial
        id_, dato = self.bloqueado()
        lines = vigilar.avisar_bloqueados(self.root)
        self.assertEqual(len(lines), 1, lines)
        pm = self.avisos()
        po = self.avisos_po()
        self.assertEqual(len(pm), 1, pm)
        self.assertEqual(len(po), 1, po)
        self.assertEqual(pm[0], po[0])
        self.assertIn(dato["error"], pm[0])  # motivo literal
        self.assertIn("scripts/inbox.py lanzar", pm[0])
        for campo in (dato["ticket"], dato["pm"], dato["prompt"],
                      dato["project"], "--retry"):
            self.assertIn(campo, pm[0])
        self.assertIn(id_, self.marca())
        # el barrido siguiente no lo repite
        self.assertEqual(vigilar.avisar_bloqueados(self.root), [])
        self.assertEqual(len(self.avisos()), 1)
        self.assertEqual(len(self.avisos_po()), 1)

    # -- candado 2 --------------------------------------------------------
    def test_bloqueado_historico_no_avisa(self):
        id_, _ = self.bloqueado()
        self.assertEqual(vigilar.avisar_bloqueados(self.root), [])  # lo marca sin avisar
        self.assertEqual(self.avisos(), [])
        self.assertEqual(self.avisos_po(), [])
        self.assertIn(id_, self.marca())
        self.assertEqual(vigilar.avisar_bloqueados(self.root), [])
        self.assertEqual(self.avisos(), [])
        self.assertEqual(self.avisos_po(), [])

    # -- candado 3 --------------------------------------------------------
    def test_solo_bloqueados_nuevos_avisan_tras_el_barrido_inicial(self):
        self.bloqueado(ticket="HIST", id_="HIST--PM-t--1")
        self.assertEqual(vigilar.avisar_bloqueados(self.root), [])
        _, dato = self.bloqueado(ticket="NUEVO", id_="NUEVO--PM-t--2",
                                 error="fallo de preparación")
        self.assertEqual(len(vigilar.avisar_bloqueados(self.root)), 1)
        pm = self.avisos()
        self.assertEqual(len(pm), 1, pm)
        self.assertIn("NUEVO", pm[0])
        self.assertIn(dato["error"], pm[0])
        self.assertNotIn("HIST--PM-t--1", pm[0])  # el historico no se reavisa
        self.assertEqual(len(self.avisos_po()), 1)
        self.assertEqual(vigilar.avisar_bloqueados(self.root), [])
        self.assertEqual(len(self.avisos()), 1)
        self.assertEqual(len(self.avisos_po()), 1)

    def test_bloqueado_en_seco_no_envia_ni_marca(self):
        self.assertEqual(vigilar.avisar_bloqueados(self.root), [])  # inicializa la marca
        id_, _ = self.bloqueado()
        lines = vigilar.avisar_bloqueados(self.root, en_seco=True)
        self.assertEqual(len(lines), 1, lines)
        self.assertEqual(self.avisos(), [])
        self.assertEqual(self.avisos_po(), [])
        self.assertNotIn(id_, self.marca())
        # la corrida real avisa una vez y marca
        self.assertEqual(len(vigilar.avisar_bloqueados(self.root)), 1)
        self.assertEqual(len(self.avisos()), 1)
        self.assertEqual(len(self.avisos_po()), 1)
        self.assertIn(id_, self.marca())


if __name__ == "__main__":
    unittest.main()
