"""AVISOS-SISTEMA-SIN-DESPERTAR: para SISTEMA manda el modo de la clase, no la etiqueta.

Candados unitarios: ningún proceso real. El despertar se observa en el único
evento que `inbox.send` dispara (`proyectos.suelto('despertar', ...)`), igual
que lo observa el wake. Los emisores se fijan por su literal de clase.
"""
import os
import tempfile
import unittest
from unittest import mock

import messaging.mailbox as inbox  # noqa: E402
import messaging.routing as ruteo  # noqa: E402

HERE = os.path.dirname(os.path.abspath(__file__))
SCRIPTS = os.path.dirname(os.path.dirname(os.path.dirname(HERE)))


class AvisosSistemaSinDespertarTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = os.path.join(self.tmp.name, "inbox")
        os.makedirs(self.root)
        suelto = mock.patch.object(inbox.proyectos, "suelto")
        self.suelto = suelto.start()
        self.addCleanup(suelto.stop)

    def fuente(self, relativa):
        with open(os.path.join(SCRIPTS, relativa), encoding="utf-8") as f:
            return f.read()

    def test_01_resultado_solo_informa_y_no_despierta_aunque_diga_encargo(self):
        """gate-cola: `[encargo] ... entrega ok` es un resultado, no un encargo."""
        ruteo.enviar(self.root, "resultado", "gate-cola",
                     "[encargo] G-188 entrega T-1: ok · sin gate_entrega: integra y lanza el siguiente",
                     pm="PM-x")
        self.assertEqual(len(inbox.messages(self.root, "PM-x")), 1)  # llega igual
        self.suelto.assert_not_called()

    def test_02_tecnico_pide_accion_y_despierta_aunque_diga_aviso(self):
        """motor: `[aviso] reubica ...` pide acción; la etiqueta no decide."""
        ruteo.enviar(self.root, "tecnico", "motor",
                     "[aviso] reubica el pedido T-2: el SHA revisado no corresponde al head",
                     pm="PM-x")
        self.suelto.assert_called_once_with("despertar", self.root, "PM-x")

    def test_03_bloqueo_de_sistema_que_solo_informa_no_despierta(self):
        """lanzador: un dev muerto por modelo deprecated solo informa."""
        ruteo.enviar(self.root, "resultado", "lanzador",
                     "[bloqueo] T-3 dev murió sin reportar: model deprecated",
                     pm="PM-x")
        self.assertEqual(len(inbox.messages(self.root, "PM-x")), 1)
        self.suelto.assert_not_called()

    def test_04_humanos_y_po_no_cambian(self):
        inbox.send(self.root, "PM-x", "PM-y", "[encargo] haz X")
        inbox.send(self.root, "PM-x", "PO", "[decisión-dueño] decide Y")
        inbox.send(self.root, "PM-x", "PO", "[aviso] solo informo")
        # El [decisión-dueño] además llega al asistente (ASISTENTE-DUENO): 3 wakes.
        self.assertEqual(self.suelto.call_count, 3)
        self.assertEqual([c.args[2] for c in self.suelto.call_args_list],
                         ["PM-x", "PM-x", "claude"])

    def test_05_emisores_de_accion_llevan_clase_que_despierta(self):
        """Los tres avisos que piden acción del día pasan a `tecnico`."""
        self.assertTrue('ruteo.enviar(root, "tecnico", "lanzador", texto, pm=buzon)'
                        in self.fuente("sweep/watch.py"), "falta clase tecnico en sweep/watch.py")
        self.assertTrue('ruteo.enviar(root, "tecnico", "check", f"[encargo] {texto} [{clave}]", pm=pm)'
                        in self.fuente("messaging/opportunities.py"), "falta clase tecnico en messaging/opportunities.py")
        # El merge ok que solo informa baja a `resultado`.
        self.assertTrue('else "resultado" if pedido.get("tipo") == "entrega" or estado == "ok" else "tecnico"'
                        in self.fuente("gate/queue.py"), "falta clase resultado para merge ok en gate/queue.py")


if __name__ == "__main__":
    unittest.main()
