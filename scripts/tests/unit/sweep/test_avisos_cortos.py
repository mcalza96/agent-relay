"""AVISOS-CORTOS: un aviso por buzón, una línea con puntero y solo lo nuevo.

Tres candados (rojo sin el fix):
1. Con `roles.po == roles.tecnica`, `registrar-pr` deja UN mensaje en ese buzón.
2. El aviso mide <= 300 caracteres con la URL incluida y cita reporte y head.
3. Dos pasadas de `check` con los mismos ítems más uno nuevo: la segunda avisa
   solo el nuevo, tanto en `[oportunidades]` como en `[bloqueo] … quieto`.

Todo con dobles: `inbox.send`, `pr_watch._already_delivered`,
`pr_watch.oportunidades_lineas_quietas`, `umbrales.leer` y `quieto_en_linea`.
"""
import datetime
import json
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import tests  # noqa: E402,F401 — aísla el candado global y el turno de suite
import messaging.mailbox as inbox  # noqa: E402
import worktree.pr_watch as pr_watch  # noqa: E402
from worktree import register as dw_registro  # noqa: E402
from config_fixture import config_local  # CONFIG-FIXTURES: helper único

HOY = datetime.datetime(2026, 11, 24, 23, 0, tzinfo=datetime.timezone.utc)
HEAD = "a" * 40
TOKEN = f"[pr:owner/app#7@{HEAD}]"


class AvisosCortosTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.base = Path(tmp.name)
        self.gestion = self.base / "gestion"
        self.root = self.gestion / "inbox"
        (self.root / ".lanzar").mkdir(parents=True)
        (self.root / ".lineas").mkdir()
        epic = self.gestion / "epic-A"
        (epic / "tickets").mkdir(parents=True)
        (epic / "reports").mkdir(parents=True)
        (epic / "tickets" / "AVISOS-CORTOS.md").write_text("# AVISOS-CORTOS\n", encoding="utf-8")
        self.reporte = epic / "reports" / "AVISOS-CORTOS.md"
        self.reporte.write_text("# AVISOS-CORTOS\n\n## Decisiones fuera del ticket\n\nNinguna.\n",
                                encoding="utf-8")
        self.project = self.base / "app"
        self.project.mkdir()
        config_local(self.project).write_text(
            f'gestion = "{self.gestion}"\nmerge_autoriza = ["po", "tecnica"]\n',
            encoding="utf-8")
        (self.gestion / ".sesiones").mkdir()
        self.entry = {"id": "AVISOS-CORTOS--PM-x--001", "project": str(self.project),
                      "branch": "dev/AVISOS-CORTOS--PM-x--001", "base": "0" * 40,
                      "gestion": str(self.gestion), "directory": "/wt",
                      "session": "ses-1", "ticket": "AVISOS-CORTOS", "pm": "PM-x"}
        self.data = {"pr_repo": "owner/app", "pr": 7, "pr_head": HEAD, "commit": HEAD}

    def _roles(self, po, tecnica):
        cfg = self.root / ".agent-relay" / "proyecto.toml"
        cfg.parent.mkdir(exist_ok=True)
        cfg.write_text(f'[roles.po]\nbuzon = "{po}"\n'
                       f'[roles.tecnica]\nbuzon = "{tecnica}"\n', encoding="utf-8")

    def _gate(self, *, resultado="ok", corridos=12, fallidos=0, errores=0):
        fila = {"proyecto": "app", "pr": 7, "sha": HEAD, "resultado": resultado,
                "tests": {"corridos": corridos, "fallidos": fallidos,
                          "errores": errores, "saltados": 0}}
        (self.gestion / ".sesiones" / "gates.jsonl").write_text(
            json.dumps(fila) + "\n", encoding="utf-8")

    def _avisar(self):
        vistos = []
        with patch.object(pr_watch, "_already_delivered", return_value=False), \
                patch.object(inbox, "send",
                             side_effect=lambda r, to, s, x: vistos.append((to, x))
                             or f"M-{len(vistos)}"):
            mid = dw_registro._avisar_pr_al_po(str(self.root), self.entry, self.data)
        return mid, vistos

    # --- 1. una vez por buzón, aunque dos firmas lo ocupen ---
    def test_un_solo_mensaje_por_buzon_y_nombra_todas_las_firmas(self):
        self._roles("UNICO", "UNICO")
        mid, vistos = self._avisar()
        self.assertIsNotNone(mid)
        self.assertEqual([to for to, _ in vistos], ["UNICO"])
        self.assertIn("po+tecnica", vistos[0][1])

    def test_buzones_distintos_siguen_recibiendo_cada_uno(self):
        self._roles("PO", "claude")
        _, vistos = self._avisar()
        self.assertEqual(sorted(to for to, _ in vistos), ["PO", "claude"])

    # --- 2. una línea con puntero ---
    def test_aviso_una_linea_con_url_reporte_head_y_gate(self):
        self._roles("PO", "claude")
        self._gate()
        _, vistos = self._avisar()
        self.assertEqual(len(vistos), 2)
        for to, texto in vistos:
            self.assertLessEqual(len(texto), 300, f"{to}: {texto}")
            self.assertEqual(len(texto.splitlines()), 1)
            self.assertIn(str(self.reporte), texto)
            self.assertIn(HEAD[:12], texto)
            self.assertIn("PR #7", texto)
            self.assertIn("AVISOS-CORTOS", texto)
            self.assertIn("PM PM-x", texto)
            self.assertIn("gate ok 12/0/0", texto)
            self.assertIn("https://github.com/owner/app/pull/7", texto)
            self.assertIn(TOKEN, texto)
            self.assertNotIn("Qué mirar con sesión", texto)
            self.assertNotIn("Preview: python3", texto)
        self.assertIn("firma po", [t for to, t in vistos if to == "PO"][0])
        self.assertIn("firma tecnica", [t for to, t in vistos if to == "claude"][0])

    # --- 3. solo lo nuevo en `check` ---
    def _fila(self, ticket, estado="open 2026-11-24"):
        return ("epic-A", ticket, ["", "", "—", estado, "", "", ""])

    def _lanzable(self, ticket):
        return {"ticket": ticket, "pm": "PM-x", "motivo": None,
                "files": ["scripts/a.py"]}

    def test_oportunidades_segunda_pasada_solo_nombra_lo_nuevo(self):
        self._roles("UNICO", "UNICO")
        estado = {}
        filas = [self._fila(t) for t in ("T-1", "T-2", "T-3")]
        vistos = []

        def corrida(tickets):
            with patch.object(inbox, "send",
                              side_effect=lambda r, to, s, x: vistos.append((to, x))
                              or f"M-{len(vistos)}"), \
                    patch.object(pr_watch, "oportunidades_lineas_quietas",
                                 return_value=([], [])):
                return inbox._oportunidades(str(self.root), str(self.gestion), HOY,
                                            None, estado, filas, {},
                                            [self._lanzable(t) for t in tickets])

        corrida(["T-1", "T-2"])
        # AVISOS-SOLO-CON-ACCION: cada lanzable va a su PM, no un resumen al PO.
        self.assertEqual(len(vistos), 2)
        self.assertEqual({to for to, _ in vistos}, {"PM-x"})
        self.assertTrue(any("T-1" in x for _, x in vistos))
        self.assertTrue(any("T-2" in x for _, x in vistos))
        corrida(["T-1", "T-2", "T-3"])
        self.assertEqual(len(vistos), 3)
        self.assertIn("T-3", vistos[2][1])
        self.assertNotIn("T-1", vistos[2][1])
        self.assertNotIn("T-2", vistos[2][1])
        corrida(["T-1", "T-2", "T-3"])
        self.assertEqual(len(vistos), 3)

    def test_bloqueo_quieto_segunda_pasada_solo_nombra_lo_nuevo(self):
        self._roles("UNICO", "UNICO")
        estado = {"vigilancia": {}}
        filas = [self._fila(t, "STOP: viejo") for t in ("T-1", "T-2")]
        for epic, ticket, celdas in filas:
            estado["vigilancia"][ticket] = {
                "epic": epic, "hash": "|".join(celdas),
                "visto": HOY.timestamp() - 40 * 60, "po": False, "tecnica": False}
        vistos = []

        def corrida():
            with patch.object(inbox, "send",
                              side_effect=lambda r, to, s, x: vistos.append((to, x))
                              or f"M-{len(vistos)}"), \
                    patch.object(inbox, "quieto_en_linea", return_value=""), \
                    patch.object(inbox.umbrales, "leer",
                                 return_value={"dp_stop_min": 30, "dp_po_claude_min": 60, "dp_po_tecnica_min": 60}):
                return inbox._vigilancia(str(self.root), str(self.gestion), HOY, estado, filas)

        def al_po():
            return [t for to, t in vistos if to == "UNICO"]

        corrida()
        self.assertEqual(len(al_po()), 2)  # un aviso por ítem nuevo, no uno por nivel
        for ticket in ("T-1", "T-2"):
            self.assertTrue(any(ticket in texto for texto in al_po()))
        corrida()
        self.assertEqual(len(al_po()), 2)
        celdas = self._fila("T-3", "STOP: viejo")
        estado["vigilancia"]["T-3"] = {
            "epic": "epic-A", "hash": "|".join(celdas[2]),
            "visto": HOY.timestamp() - 40 * 60, "po": False, "tecnica": False}
        filas.append(celdas)
        corrida()
        self.assertEqual(len(al_po()), 3)
        self.assertIn("T-3", al_po()[2])
        self.assertNotIn("T-1", al_po()[2])
        self.assertNotIn("T-2", al_po()[2])

    def test_restos_del_barrido_dedup_por_item_no_por_lista(self):
        import sweep.sweep as barrido  # import perezoso: barrido importa inbox
        self._roles("UNICO", "UNICO")
        restos = ["linea a (open) sin rama ni worktree", "linea b (open) sin rama ni worktree"]
        vistos = []

        def corrida():
            with patch.object(barrido, "restos_de_lineas", side_effect=lambda r, p: restos), \
                    patch.object(inbox, "send",
                                 side_effect=lambda r, to, s, x: vistos.append((to, x)) or "M"):
                return barrido._avisar_restos(str(self.root), str(self.project))

        corrida()
        self.assertEqual(len(vistos), 1)
        for resto in restos:
            self.assertIn(resto, vistos[0][1])
        restos.append("linea c (open) sin rama ni worktree")
        corrida()
        self.assertEqual(len(vistos), 2)
        self.assertIn("linea c", vistos[1][1])
        self.assertNotIn("linea a", vistos[1][1])
        self.assertNotIn("linea b", vistos[1][1])


if __name__ == "__main__":
    unittest.main()
