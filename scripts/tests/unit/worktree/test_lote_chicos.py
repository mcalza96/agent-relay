"""LOTE-CHICOS: criterios 1-7 de la entrega medida.

Sin git, sin cola y sin buzones: se dobla la única lectura de git del diff
(`git=` en `lineas_produccion`) y se parchean los chokepoints de línea/registro.
Cada test falla con aserción en main porque `worktree/batch.py` no existe: la
importación es perezosa y `self.fail` convierte su ausencia en aserción.
"""
from __future__ import annotations

import json
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

from worktree import state as _nucleo  # noqa: E402


class LoteChicosTest(unittest.TestCase):
    def setUp(self):
        temporal = tempfile.TemporaryDirectory(prefix="lote-chicos-")
        self.addCleanup(temporal.cleanup)
        base = Path(temporal.name)
        self.project = base / "app"
        (self.project / ".agent-relay").mkdir(parents=True)
        self.root = str(base / "gestion" / "inbox")
        (Path(self.root) / ".lanzar").mkdir(parents=True)
        (Path(self.root) / ".lineas").mkdir()
        self.gestion = str(base / "gestion")
        self._config("[lote]\nmax_lineas = 60\nmax_lineas_lote = 300\nespera_max_min = 45\n")
        self.addCleanup(patch.stopall)

    def _lote(self):
        try:
            from worktree import batch
        except ImportError as exc:
            self.fail(f"falta worktree/batch.py: {exc}")
        return batch

    def _config(self, texto):
        (self.project / ".agent-relay" / "proyecto.toml").write_text(texto, encoding="utf-8")

    def _ticket(self, nombre, texto):
        carpeta = Path(self.gestion) / "epic-x" / "tickets"
        carpeta.mkdir(parents=True, exist_ok=True)
        (carpeta / f"{nombre}.md").write_text(texto, encoding="utf-8")

    # 1 · 40 líneas de producción + 200 de tests van al lote, sin PR propia.
    def test_01_chico_va_al_lote_y_no_abre_pr_propia(self):
        lote = self._lote()
        numstat = ("40\t0\tworktree/nuevo.py\n"
                   "0\t200\tscripts/tests/test_nuevo.py\n"
                   "0\t0\tworktree/antes.py => worktree/despues.py\n")
        medidas = lote.lineas_produccion(str(self.project), "b" * 40, "c" * 40,
                                         git=lambda *_args: numstat)
        self.assertEqual(medidas, 40)
        decision = lote.decidir({"ticket": "T-1"}, lineas=medidas,
                                topes=lote.umbrales(str(self.project)))
        self.assertEqual(decision["destino"], "lote")
        with patch.object(lote, "decidir_entrega", return_value=decision), \
             patch.object(lote, "preparar", return_value="lote-pm-ejecutable") as preparar, \
             patch("worktree.register.register_pr", side_effect=AssertionError("PR propia")):
            resultado = lote.al_entregar(
                self.root, {"pm": "PM-ejecutable", "project": str(self.project)}, "c" * 40)
        self.assertEqual(resultado["linea"], "lote-pm-ejecutable")
        self.assertEqual(lote.campos({}, resultado)["linea"], "lote-pm-ejecutable")
        preparar.assert_called_once()

    # 2 · 61 líneas abre su propia PR.
    def test_02_61_lineas_abre_pr_propia(self):
        lote = self._lote()
        decision = lote.decidir({"ticket": "T-2"}, lineas=61,
                                topes=lote.umbrales(str(self.project)))
        self.assertEqual(decision["destino"], "propio")
        with patch.object(lote, "decidir_entrega", return_value=decision), \
             patch.object(lote, "preparar", side_effect=AssertionError("no hay línea")):
            resultado = lote.al_entregar(
                self.root, {"pm": "PM-ejecutable", "project": str(self.project)}, "c" * 40)
        self.assertNotIn("linea", resultado)

    # 3 · Urgente: ticket del PM-urgencias o cabecera `urgencia: sí`.
    def test_03_urgente_pasa_directo(self):
        lote = self._lote()
        self._ticket("T-3", "# T-3\n\nurgencia: sí\n")
        entry = {"ticket": "T-3", "pm": "PM-ejecutable", "gestion": self.gestion}
        self.assertTrue(lote.es_urgente({"pm": "PM-urgencias"}))
        self.assertTrue(lote.es_urgente(entry))
        decision = lote.decidir(entry, lineas=10, urgente=True,
                                topes=lote.umbrales(str(self.project)))
        self.assertEqual(decision["destino"], "propio")
        self.assertIn("urgente", decision["motivo"])

    # 4 · Cada exclusión deja la entrega sola.
    def test_04_exclusiones_van_solas(self):
        lote = self._lote()
        self.assertTrue(lote.toca_compartido(str(self.project), ["scripts/frontera.txt"]))
        self.assertTrue(lote.toca_compartido(str(self.project), ["scripts/capas.txt"]))
        casos = [
            lote.exclusiones(["worktree/a.py"], project=str(self.project), asserts=True),
            lote.exclusiones(["scripts/frontera.txt"], project=str(self.project)),
            lote.exclusiones(["worktree/a.py"], project=str(self.project),
                             dependencia_fuera=True),
            lote.exclusiones(["worktree/a.py"], project=str(self.project), conflicto=True),
        ]
        self.assertEqual(len(casos), 4)
        for excluidas in casos:
            self.assertTrue(excluidas)
            decision = lote.decidir({"ticket": "T-4"}, lineas=5, excluidas=excluidas,
                                    topes=lote.umbrales(str(self.project)))
            self.assertEqual(decision["destino"], "propio")

    # 5 · El lote abre su PR con 5 pedidos, 300 líneas, 45 min o pedido del PM.
    def test_05_apertura_de_pr_por_tope_lineas_tiempo_o_pm(self):
        lote = self._lote()
        topes = lote.umbrales(str(self.project))
        ahora = 1_000_000.0
        cuatro = [{"lote_ts": ahora - 60} for _ in range(4)]
        self.assertFalse(lote.listo_para_pr(cuatro, lineas_totales=299,
                                           ahora=ahora, topes=topes))
        self.assertTrue(lote.listo_para_pr(cuatro + [{"lote_ts": ahora}],
                                          lineas_totales=299, ahora=ahora, topes=topes))
        self.assertTrue(lote.listo_para_pr(cuatro, lineas_totales=300,
                                          ahora=ahora, topes=topes))
        self.assertTrue(lote.listo_para_pr([{"lote_ts": ahora - 45 * 60}],
                                          lineas_totales=10, ahora=ahora, topes=topes))
        self.assertFalse(lote.listo_para_pr([{"lote_ts": ahora - 60}],
                                           lineas_totales=10, ahora=ahora, topes=topes))
        self.assertTrue(lote.listo_para_pr([{"lote_ts": ahora}],
                                          lineas_totales=10, ahora=ahora,
                                          forzar=True, topes=topes))
        # Antes de eso, `registrar-pr` no corre: el motor reintenta en su pasada.
        entry = {"project": str(self.project)}
        with patch("worktree.lines.line_requests", return_value=[{"linea_integrada": "sha"}]), \
             patch("worktree.lines.line", return_value={}):
            with self.assertRaises(_nucleo.Espera):
                lote.exigir_listo(self.root, entry, "lote-pm-ejecutable", ahora=ahora)

    # 6 · Devolver uno lo saca; el resto del lote sigue.
    def test_06_devolver_saca_uno_y_el_resto_sigue(self):
        lote = self._lote()
        entry = {"id": "T-6--PM-ejecutable--006", "linea": "lote-pm-ejecutable"}
        otro = {"id": "T-7--PM-ejecutable--007", "status": "delivered"}
        ruta_otro = _nucleo.receipt(self.root, otro["id"])
        ruta_otro.write_text(json.dumps(otro), encoding="utf-8")
        antes = ruta_otro.read_text(encoding="utf-8")
        with patch("worktree.lines.revertir_integra", return_value="a" * 40) as revertir:
            sha = lote.sacar(self.root, entry, "firma devuelta")
        self.assertEqual(sha, "a" * 40)
        revertir.assert_called_once_with(self.root, entry, "firma devuelta")
        self.assertEqual(ruta_otro.read_text(encoding="utf-8"), antes)
        self.assertIn("firma devuelta", lote.nota_salida(self.root, entry["id"], "firma devuelta"))
        cierre = lote.registrar_cierre(self.root, "lote-pm-ejecutable", "b" * 40,
                                       [entry["id"], otro["id"]])
        self.assertEqual(len(cierre["cerrados"]), 2)

    # 7 · Umbrales de proyecto.toml, defaults y apagado con max_lineas = 0.
    def test_07_umbrales_de_toml_defaults_y_apagado(self):
        lote = self._lote()
        self.assertEqual(lote.umbrales(str(self.project)),
                         {"max_lineas": 60, "max_lineas_lote": 300, "espera_max_min": 45})
        self._config("[lote]\nmax_lineas = 10\n")
        self.assertEqual(lote.umbrales(str(self.project)),
                         {"max_lineas": 10, "max_lineas_lote": 300, "espera_max_min": 45})
        self._config("[lote]\nmax_lineas = 0\n")
        self.assertTrue(lote.habilitado(str(self.project)))
        decision = lote.decidir({"ticket": "T-7"}, lineas=5,
                                topes=lote.umbrales(str(self.project)))
        self.assertEqual(decision["destino"], "propio")
        self.assertIn("apagado", decision["motivo"])
        self._config("[lote]\nmax_lineas = 99\nespera_max_min = -1\n")
        self.assertEqual(lote.umbrales(str(self.project))["espera_max_min"], 45)
        self._config("motor = true\n")
        self.assertFalse(lote.habilitado(str(self.project)))

    # 8 · LOTE-RETRY-PROPIO: el retry de una PR abierta nunca entra al lote.
    def test_08_retry_de_pr_abierta_sigue_en_su_pr(self):
        lote = self._lote()
        topes = lote.umbrales(str(self.project))
        retry = {"ticket": "T-8", "id": "T-8--PM--2", "branch": "dev/T-8--PM--1"}
        decision = lote.decidir(retry, lineas=5, topes=topes)
        self.assertEqual(decision["destino"], "propio")
        self.assertIn("dev/T-8--PM--1", decision["motivo"])
        con_campos = {"ticket": "T-8", "id": "T-8--PM--3", "pr_retry": 928}
        self.assertEqual(lote.decidir(con_campos, lineas=5, topes=topes)["destino"], "propio")
        nuevo = {"ticket": "T-9", "id": "T-9--PM--1", "branch": "dev/T-9--PM--1"}
        self.assertEqual(lote.decidir(nuevo, lineas=5, topes=topes)["destino"], "lote")


if __name__ == "__main__":
    unittest.main()
