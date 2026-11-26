#!/usr/bin/env python3
"""Candados ENTREGA-SIN-INANICION: una entrega esperada de más sube a registro.

Rojo sin el fix: entrega encolada hace 11 min + registro recién encolado, el
próximo turno hoy es del registro; con el fix es de la entrega. La de 5 min
sigue detrás, `merge` sigue primero y el FIFO se mantiene dentro de cada nivel.
El umbral vive en `umbrales.py` y se lee del mismo config.toml que
`gate_concurrencia`. Unitario: sin procesos, sin login, sin sesión.
"""
import os
import sys
import tempfile
import time
import unittest
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

import gate_cola  # noqa: E402
import umbrales  # noqa: E402


class EntregaSinInanicionTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.gest = os.path.join(tmp.name, "gestion")
        os.makedirs(self.gest)
        self.project = os.path.join(tmp.name, "app")
        os.makedirs(self.project)
        Path(self.project, ".scrum.toml").write_text(
            'gestion = "%s"\n' % self.gest, encoding="utf-8")
        # Sin config de máquina: rige el default del archivo único de umbrales.
        self.dir_cfg = os.path.join(tmp.name, "sin-config")
        entorno = mock.patch.dict(os.environ, {"AGENT_RELAY_DIR": self.dir_cfg})
        entorno.start()
        self.addCleanup(entorno.stop)
        # Estos candados solo miden prioridad: `encolar` no debe arrancar un
        # drenaje en segundo plano que cambie las filas bajo el test.
        self._despierta = mock.patch.object(gate_cola, "_despertar", lambda g: None)
        self._despierta.start()
        self.addCleanup(self._despierta.stop)

    def config(self, texto):
        os.makedirs(self.dir_cfg, exist_ok=True)
        Path(self.dir_cfg, "config.toml").write_text(texto, encoding="utf-8")

    def encolar(self, sha, tipo, espera_s=0):
        pedido = gate_cola.encolar(self.project, sha=sha, tipo=tipo)
        if espera_s:
            with gate_cola._bloqueo(self.gest):
                pedidos = gate_cola._leer(self.gest)
                for fila in pedidos:
                    if fila["id"] == pedido["id"]:
                        fila["encolado_ts"] = time.time() - espera_s
                gate_cola._escribir(self.gest, pedidos)
        return pedido

    def test_umbral_vive_en_umbrales_y_su_default_es_diez_minutos(self):
        self.assertEqual(umbrales.gate_entrega_max_espera_s, 600)
        self.assertEqual(umbrales.gate_entrega_max_espera_s_efectiva(), 600)
        self.assertNotIn("gate_entrega_max_espera_s", umbrales.POR_DEFECTO)

    def test_entrega_de_11_min_pasa_delante_del_registro_reciente(self):
        vieja = self.encolar("a" * 40, "entrega", 11 * 60)
        reciente = self.encolar("b" * 40, "registro")
        self.assertEqual(gate_cola._reclamar(self.gest)["id"], vieja["id"])
        self.assertEqual(gate_cola._reclamar(self.gest)["id"], reciente["id"])

    def test_entrega_de_5_min_sigue_detras_del_registro(self):
        reciente = self.encolar("c" * 40, "registro")
        joven = self.encolar("d" * 40, "entrega", 5 * 60)
        self.assertEqual(gate_cola._reclamar(self.gest)["id"], reciente["id"])
        self.assertEqual(gate_cola._reclamar(self.gest)["id"], joven["id"])

    def test_merge_sigue_primero_y_el_fifo_manda_dentro_del_nivel(self):
        vieja = self.encolar("e" * 40, "entrega", 11 * 60)
        merge = self.encolar("f" * 40, "merge")
        registro = self.encolar("g" * 40, "registro")
        ids = [gate_cola._reclamar(self.gest)["id"] for _ in range(3)]
        # La vieja ya subió a registro: dentro de ese nivel manda el FIFO,
        # así que pasa antes que el registro recién encolado.
        self.assertEqual(ids, [merge["id"], vieja["id"], registro["id"]])

    def test_fifo_entre_entregas_que_suben_de_nivel(self):
        primera = self.encolar("h" * 40, "entrega", 11 * 60)
        segunda = self.encolar("i" * 40, "entrega", 11 * 60)
        ids = [gate_cola._reclamar(self.gest)["id"] for _ in range(2)]
        self.assertEqual(ids, [primera["id"], segunda["id"]])

    def test_el_umbral_se_lee_del_mismo_config_toml(self):
        self.config("[topes]\ngate_entrega_max_espera_s = 120\n")
        self.assertEqual(umbrales.gate_entrega_max_espera_s_efectiva(), 120)
        vieja = self.encolar("j" * 40, "entrega", 3 * 60)
        reciente = self.encolar("k" * 40, "registro")
        self.assertEqual(gate_cola._reclamar(self.gest)["id"], vieja["id"])
        self.assertEqual(gate_cola._reclamar(self.gest)["id"], reciente["id"])

    def test_config_invalido_cae_al_default_sin_tumbar_la_cola(self):
        self.config('[topes]\ngate_entrega_max_espera_s = "mucho"\n')
        self.assertEqual(umbrales.gate_entrega_max_espera_s_efectiva(), 600)
        reciente = self.encolar("l" * 40, "registro")
        joven = self.encolar("m" * 40, "entrega", 5 * 60)
        self.assertEqual(gate_cola._reclamar(self.gest)["id"], reciente["id"])
        self.assertEqual(gate_cola._reclamar(self.gest)["id"], joven["id"])


if __name__ == "__main__":
    unittest.main()
