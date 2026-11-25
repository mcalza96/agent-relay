"""Candados de `scripts/status.py marcar`: solo decisiones a mano se escriben.

Los estados derivados (`pending`, `in progress`, `reported`, `closed`) se
rechazan con un mensaje que lo explica; los calcula `estado_derivado`.
"""
import os
import sys
import tempfile
import unittest
from unittest.mock import patch

HERE = os.path.dirname(__file__)
sys.path.insert(0, os.path.join(HERE, ".."))
import cierre_auto  # noqa: E402
import status  # noqa: E402

CABECERA = "| Ticket | Lane | Depends on | State | Agent | Report | Updated |\n|---|---|---|---|---|---|---|\n"


class MarcarTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        env = patch.dict(os.environ, {"SCRUM_GESTION": self.tmp.name})
        env.start()
        self.addCleanup(env.stop)
        os.makedirs(os.path.join(self.tmp.name, "epic-x"))
        self.ruta = os.path.join(self.tmp.name, "epic-x", "STATUS.md")

    def tablero(self, *estados):
        with open(self.ruta, "w", encoding="utf-8") as f:
            f.write(CABECERA + "".join(f"| TMP-{i} mapeo | solo lectura | — | {e} | — | — | 2026-11-01 |\n"
                                       for i, e in enumerate(estados, 1)))

    def estado(self, n):
        with open(self.ruta, encoding="utf-8") as f:
            fila = [l for l in f if l.startswith(f"| TMP-{n} ")][0]
        celdas = cierre_auto._celdas(fila)
        return celdas[3], celdas[6]

    def test_rechaza_los_cuatro_derivados_y_no_toca_la_celda(self):
        self.tablero("pending", "in progress", "reported", "closed")
        for i, derivado in enumerate(status.DERIVADOS, 1):
            with self.subTest(derivado=derivado):
                with self.assertRaisesRegex(ValueError, "se deriva de los recibos y de main"):
                    status.marcar(self.tmp.name, f"TMP-{i}", derivado)
        self.assertEqual([self.estado(i)[0] for i in (1, 2, 3, 4)],
                         ["pending", "in progress", "reported", "closed"])

    def test_rechaza_vocabulario_fuera_del_flujo(self):
        self.tablero("reported")
        for malo in ("descartado", "done", "todo", "merged"):
            with self.assertRaisesRegex(ValueError, "no es un estado a mano"):
                status.marcar(self.tmp.name, "TMP-1", malo)
        self.assertEqual(self.estado(1)[0], "reported")

    def test_rechaza_reescribir_un_derivado_y_salir_de_dropped(self):
        self.tablero("pending", "dropped 2026-11-01 (ya no)")
        with self.assertRaisesRegex(ValueError, "se deriva"):
            status.marcar(self.tmp.name, "TMP-1", "in progress")
        with self.assertRaisesRegex(ValueError, "dropped es final"):
            status.marcar(self.tmp.name, "TMP-2", "deferred")

    def test_dropped_de_cualquier_vivo_con_nota_y_es_final(self):
        self.tablero("pending", "in progress", "deferred (sin cupo)", "reported", "closed 2026-11-01")
        for n in (1, 2, 3, 4):
            with self.assertRaisesRegex(ValueError, "exige --nota"):
                status.marcar(self.tmp.name, f"TMP-{n}", "dropped", "  ")
            status.marcar(self.tmp.name, f"TMP-{n}", "dropped", "lo cubre TMP-9", hoy="2026-11-17")
            self.assertEqual(self.estado(n), ("dropped 2026-11-17 (lo cubre TMP-9)", "2026-11-17"))
        status.marcar(self.tmp.name, "TMP-5", "dropped", "ya cubierto", hoy="2026-11-17")
        with self.assertRaisesRegex(ValueError, "dropped es final"):
            status.marcar(self.tmp.name, "TMP-5", "dropped", "otra vez")
        with self.assertRaisesRegex(ValueError, "se deriva"):
            status.marcar(self.tmp.name, "TMP-1", "pending")
        for malo in ("superseded", "descartado"):
            with self.assertRaisesRegex(ValueError, "no es un estado a mano"):
                status.marcar(self.tmp.name, f"TMP-{malo.count('s') + 1}", malo, "x")

    def test_fila_ya_fuera_del_flujo_no_se_mueve(self):
        self.tablero("done 2026-11-17 (PM: 6 filas)")
        with self.assertRaisesRegex(ValueError, "fuera del flujo; corrígela a mano"):
            status.marcar(self.tmp.name, "TMP-1", "deferred")

    def test_cli_sale_con_2_y_explica(self):
        self.tablero("reported")
        self.assertEqual(status.main(["marcar", self.tmp.name, "TMP-1", "closed"]), 2)
        self.assertEqual(status.main(["marcar", self.tmp.name, "TMP-1", "returned", "--nota", "M-9"]), 0)
        self.assertTrue(self.estado(1)[0].startswith("returned "))


if __name__ == "__main__":
    unittest.main()
