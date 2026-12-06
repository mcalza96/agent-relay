"""PANEL-GATES-EN-COLA: la fila `gates` de la tabla MAQUINA en Global.

Candados: dos gestiones (1 corriendo + 2 encolados; 1 encolado) con tope 3
dan `1/3 corriendo · 3 en cola`; encolados sin corriendo dejan la fila en
alerta; con la cola ilegible la celda dice `CIEGO:gates` y la tabla sigue en
pie. Todo sin sesión, sin git y sin capturas: la cola que PULSO ya lee por
proyecto se suma una sola vez por gestión.
"""
import json
import os
import sys
import unittest
import worktree_fixture  # noqa: E402  # RUST-52
from integracion import integracion  # noqa: E402  # RUST-52
from unittest import mock

HERE = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
import observe.style as estilo       # noqa: E402
import gate.queue as gate_cola    # noqa: E402
import observe.panel as panel        # noqa: E402
import core.records as registros    # noqa: E402
import core.thresholds as umbrales     # noqa: E402
import wakeup.wake_loop as wake_nucleo  # noqa: E402
from unit.observe.test_panel_maquina import AHORA  # noqa: E402
from unit.observe.test_panel_maquina import BaseMaquina  # noqa: E402

PLANO = estilo.Modo(color=False, unicode=True)


@integracion
@worktree_fixture.lento("binario relay real: el panel se decide en Rust (RUST-80)")
class GatesTest(BaseMaquina):
    def pedido(self, id_, estado, minutos):
        return {"id": id_, "ticket": id_, "estado": estado,
                "encolado_ts": AHORA.timestamp() - minutos * 60}

    def cola(self, gestion, pedidos):
        ruta = registros.ruta(gestion, "gate-cola")
        os.makedirs(os.path.dirname(ruta), exist_ok=True)
        with open(ruta, "w", encoding="utf-8") as f:
            f.write("\n".join(json.dumps(p, ensure_ascii=False)
                              for p in pedidos) + "\n")

    def foto(self):
        return panel.PanelMaquina(casa=self.casa, ahora=AHORA).refresco()

    def fila(self, texto):
        return next(l for l in texto.splitlines() if l.strip().startswith("gates"))

    def test_dos_gestiones_suman_corriendo_y_encolados(self):
        self.dos()
        self.escribir("gate-cola", [self.pedido("A1", "corriendo", 30),
                                    self.pedido("A2", "encolado", 12),
                                    self.pedido("A3", "encolado", 5)])
        self.cola(self.otra, [self.pedido("B1", "encolado", 8)])
        with mock.patch.object(umbrales, "gate_concurrencia_efectiva", return_value=3):
            foto = self.foto()
            texto = panel.render_global(foto, 120, PLANO)
        self.assertIsNotNone(foto["maquina"].get("gates"))
        self.assertEqual(foto["maquina"]["gates"],
                         {"corriendo": 1, "tope": 3, "encolados": 3,
                          "mas_antiguo_min": 12.0, "alerta": True, "ciego": False})
        fila = self.fila(texto)
        self.assertIn("1/3 corriendo · 3 en cola", fila)
        self.assertIn("más antiguo 12 min", fila)
        self.assertIn("██▋░░░░░", fila)  # 1 de 3 turnos

    def test_encolados_sin_corriendo_queda_en_alerta(self):
        self.una()
        self.escribir("gate-cola", [self.pedido("A1", "encolado", 7)])
        with mock.patch.object(umbrales, "gate_concurrencia_efectiva", return_value=3):
            foto = self.foto()
            texto = panel.render_global(foto, 120, PLANO)
        gates = foto["maquina"].get("gates")
        self.assertIsNotNone(gates)
        self.assertEqual((gates["corriendo"], gates["encolados"],
                          gates["alerta"]), (0, 1, True))
        fila = self.fila(texto)
        self.assertIn("0/3 corriendo · 1 en cola", fila)
        self.assertIn("▲", fila)

    def test_cola_ilegible_dice_ciego_y_no_tumba_la_tabla(self):
        self.una()
        with mock.patch.object(umbrales, "gate_concurrencia_efectiva", return_value=3), \
                mock.patch.object(gate_cola, "_leer", side_effect=OSError("ilegible")):
            foto = self.foto()
            texto = panel.render_global(foto, 120, PLANO)
        self.assertIsNotNone(foto["maquina"].get("gates"))
        self.assertTrue(foto["maquina"]["gates"]["ciego"])
        self.assertIn("CIEGO:gates", self.fila(texto))
        self.assertIn("MAQUINA", texto)
        self.assertIn("proy-a", texto)

    def test_una_lectura_de_cola_por_gestion(self):
        self.dos()
        self.escribir("gate-cola", [self.pedido("A1", "corriendo", 30)])
        self.cola(self.otra, [self.pedido("B1", "encolado", 8)])
        original, vistos = gate_cola._leer, []

        def leer(gestion):
            vistos.append(gestion)
            return original(gestion)

        with mock.patch.object(umbrales, "gate_concurrencia_efectiva", return_value=3), \
                mock.patch.object(wake_nucleo, "vivos_en", return_value=(0, [])), \
                mock.patch.object(gate_cola, "_leer", side_effect=leer):
            self.foto()
        self.assertEqual(sorted(vistos), sorted([self.gestion, self.otra]))


if __name__ == "__main__":
    unittest.main()
