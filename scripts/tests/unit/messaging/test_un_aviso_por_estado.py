"""UN-AVISO-POR-ESTADO: un despertar por cambio de estado, no uno por emisor.

Buzones reales en un `TemporaryDirectory`; el único doble es `proyectos.suelto`
(para contar despertares) y el reloj que el motor ya usa (`motor.time.time`).
Ni procesos ni sleep: los tres emisores son `ruteo.enviar` con la clave del
índice de hechos, y el recordatorio es el camino real del motor.
"""
import json
import tempfile
import unittest
from pathlib import Path
from unittest import mock

import messaging.mailbox as inbox  # noqa: E402
import worktree.engine as motor  # noqa: E402
import core.projects as proyectos  # noqa: E402
import messaging.routing as ruteo  # noqa: E402
import core.thresholds as umbrales  # noqa: E402
from worktree import state as nucleo  # noqa: E402

PID = "T-1--PM-x--001"
SHA, SHA_NUEVO = "a" * 40, "b" * 40
TOPE = 100


class UnAvisoPorEstadoTest(unittest.TestCase):
    def setUp(self):
        temporal = tempfile.TemporaryDirectory()
        self.addCleanup(temporal.cleanup)
        base = Path(temporal.name)
        self.proyecto = base / "proyecto"
        (self.proyecto / ".agent-relay").mkdir(parents=True)
        (self.proyecto / ".agent-relay" / "proyecto.toml").write_text(
            'motor = true\n[roles.po]\nbuzon = "PO"\n[roles.tecnica]\nbuzon = "claude"\n',
            encoding="utf-8")
        self.root = str(base / "gestion" / "inbox")
        (Path(self.root) / ".lanzar").mkdir(parents=True)
        recibo = nucleo.receipt(self.root, PID)
        recibo.parent.mkdir(parents=True, exist_ok=True)
        recibo.write_text(json.dumps({"id": PID, "status": "delivered",
                                      "commit": SHA, "project": str(self.proyecto)}),
                          encoding="utf-8")
        self.entry = {"id": PID, "pm": "PM-x", "ticket": "T-1",
                      "project": str(self.proyecto)}
        self.addCleanup(mock.patch.stopall)
        mock.patch.object(nucleo, "_entry", lambda root, rid: dict(self.entry)).start()
        mock.patch.object(motor, "despertar").start()
        self.suelto = mock.patch.object(proyectos, "suelto").start()

    def filas(self):
        return inbox.messages(self.root, "PM-x")

    def hechos(self):
        ruta = Path(self.root, ruteo._INDICE)
        return [json.loads(l) for l in ruta.read_text(encoding="utf-8").splitlines()] \
            if ruta.exists() else []

    def aviso_inicial(self, commit=SHA, motivo="conflicto"):
        datos = {"id": PID, "commit": commit}
        return motor._aviso_excepcion(
            self.root, self.entry, datos, "integrar", motivo,
            hecho="motor:integrar", objeto=PID, head=commit)

    # Criterio 1: tres emisores, un solo mensaje y un solo despertar.
    def test_01_tres_emisores_un_despertar_con_tres_hechos(self):
        for emisor, hecho, texto in (
                ("gate-cola", "rojo:gate", "gate vio el rojo de T-1"),
                ("mergear", "rojo:merge", "merge vio el rojo de T-1"),
                ("motor", "rojo:motor", "motor vio el rojo de T-1")):
            ruteo.enviar(self.root, "tecnico", emisor, f"[encargo] {texto}",
                         pm="PM-x", ticket="T-1", hecho=hecho,
                         objeto="T-1", head=SHA)
        self.assertEqual(self.suelto.call_count, 1)
        self.assertEqual(len(self.filas()), 1)
        for hecho in ("gate vio", "merge vio", "motor vio"):
            self.assertIn(hecho, self.filas()[0].text)
        self.assertEqual(len(self.hechos()), 1)

    # Criterio 2a: el recordatorio del mismo pendiente no abre otro turno.
    def test_02_recordatorio_estado_igual_no_despierta(self):
        self.aviso_inicial()
        self.assertEqual(self.suelto.call_count, 1)
        datos = {"id": PID, "commit": SHA, "avisado_ts": 0,
                 "excepcion": {"regla": "integrar", "motivo": "conflicto", "commit": SHA}}
        ahora = TOPE + 1
        with mock.patch.object(motor.time, "time", return_value=ahora):
            motor._seguimiento(self.root, self.entry, dict(datos), ahora, TOPE)
            motor._seguimiento(self.root, self.entry, dict(datos), ahora, TOPE)
        self.assertEqual(self.suelto.call_count, 1)
        self.assertEqual(len(self.filas()), 1)

    # Criterio 2b: un head nuevo sí es estado nuevo y despierta.
    def test_03_estado_nuevo_si_despierta(self):
        self.aviso_inicial()
        datos = {"id": PID, "commit": SHA, "avisado_ts": 0,
                 "excepcion": {"regla": "integrar", "motivo": "conflicto", "commit": SHA}}
        ahora = TOPE + 1
        with mock.patch.object(motor.time, "time", return_value=ahora):
            motor._seguimiento(self.root, self.entry, dict(datos), ahora, TOPE)
        self.assertEqual(self.suelto.call_count, 1)
        motor._excepcion(self.root, self.entry, dict(datos, commit=SHA_NUEVO),
                         "integrar", "rojo nuevo")
        self.assertEqual(self.suelto.call_count, 2)
        vivos = [m for m in self.filas() if m.unread]
        self.assertEqual(len(vivos), 1)
        self.assertIn("rojo nuevo", vivos[0].text)
        self.assertEqual([f["head"] for f in self.hechos()], [SHA_NUEVO])

    # Criterio 3: la ventana sale de la configuración de relojes, no del código.
    def test_04_ventana_viene_de_la_configuracion_de_relojes(self):
        self.assertIsInstance(umbrales.POR_DEFECTO["aviso_ventana_s"], (int, float))
        for ventana, esperado in ((0, 2), (120, 1)):
            with self.subTest(ventana=ventana):
                for nombre in (ruteo._INDICE, "PM-x.md", "PM-x.md.seq"):
                    ruta = Path(self.root, nombre)
                    if ruta.exists():
                        ruta.unlink()
                with mock.patch.object(umbrales, "leer",
                                       return_value={"aviso_ventana_s": ventana}):
                    for hecho in ("hecho:a", "hecho:b"):
                        ruteo.enviar(self.root, "tecnico", "check", f"[encargo] {hecho}",
                                     pm="PM-x", ticket="T-1", hecho=hecho,
                                     objeto="T-1", head=SHA)
                self.assertEqual(len(self.filas()), esperado)

    # R2 · avisos perdidos: la fila leída no se toca; el hecho nuevo abre su grupo.
    def test_05_fila_leida_del_grupo_envia_mensaje_nuevo_y_despierta(self):
        with mock.patch.object(ruteo.time, "time", return_value=1000):
            ruteo.enviar(self.root, "tecnico", "gate-cola", "[encargo] rojo de gate",
                         pm="PM-x", ticket="T-1", hecho="rojo:gate",
                         objeto="T-1", head=SHA)
        self.assertEqual(self.suelto.call_count, 1)
        self.assertEqual(inbox.ack(self.root, "PM-x", [self.filas()[0].id],
                                   when="2026-11-30 10:00 -0300"), [])
        self.assertFalse(self.filas()[0].unread)
        with mock.patch.object(ruteo.time, "time", return_value=1001):
            ruteo.enviar(self.root, "tecnico", "mergear", "[encargo] rojo de merge",
                         pm="PM-x", ticket="T-1", hecho="rojo:merge",
                         objeto="T-1", head=SHA)
        self.assertEqual(self.suelto.call_count, 2)
        self.assertEqual(len(self.filas()), 2)
        self.assertIn("rojo de merge", self.filas()[-1].text)
        self.assertEqual(len(self.hechos()), 2)

    # R2 · regresión UN-MENSAJE-POR-HECHO: el mismo texto nunca se reenvía.
    def test_06_mismo_texto_fuera_de_la_ventana_no_se_reenvia(self):
        texto = "[encargo] rojo de gate en T-1"
        with mock.patch.object(ruteo.time, "time", return_value=1000):
            ruteo.enviar(self.root, "tecnico", "gate-cola", texto,
                         pm="PM-x", ticket="T-1", hecho="rojo:gate",
                         objeto="T-1", head=SHA)
        with mock.patch.object(ruteo.time, "time", return_value=1121):
            ruteo.enviar(self.root, "tecnico", "mergear", texto,
                         pm="PM-x", ticket="T-1", hecho="rojo:merge",
                         objeto="T-1", head=SHA)
        self.assertEqual(self.suelto.call_count, 1)
        self.assertEqual(len(self.filas()), 1)
        self.assertEqual(len(self.hechos()), 1)

    # R2 · la ventana solo decide juntar textos distintos.
    def test_07_textos_distintos_dentro_de_la_ventana_se_juntan(self):
        with mock.patch.object(ruteo.time, "time", return_value=1000):
            ruteo.enviar(self.root, "tecnico", "gate-cola", "[encargo] rojo de gate",
                         pm="PM-x", ticket="T-1", hecho="rojo:gate",
                         objeto="T-1", head=SHA)
            ruteo.enviar(self.root, "tecnico", "mergear", "[encargo] rojo de merge",
                         pm="PM-x", ticket="T-1", hecho="rojo:merge",
                         objeto="T-1", head=SHA)
        self.assertEqual(self.suelto.call_count, 1)
        self.assertEqual(len(self.filas()), 1)
        self.assertIn("rojo de gate", self.filas()[0].text)
        self.assertIn("rojo de merge", self.filas()[0].text)
        self.assertEqual(len(self.hechos()), 1)
        self.assertEqual(len(self.hechos()[0]["textos"]), 2)


if __name__ == "__main__":
    unittest.main()
