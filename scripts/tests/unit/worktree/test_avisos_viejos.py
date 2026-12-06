"""Candados AVISOS-VIEJOS: no escalar avisos citados ni pendientes ya resueltos,
y registrar-pr cita solo la última entrega.

Rojo sin el fix: cada test falla con el código anterior (`.search` sobre todo
el texto, sin registro de mergeadas, `_seccion` sobre el reporte completo).
"""
import datetime
import json
import os
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import messaging.mailbox as inbox  # noqa: E402
import messaging.to_owner as al_dueno  # noqa: E402
import worktree.pr_watch as pr_watch  # noqa: E402
from worktree import state as dw_nucleo  # noqa: E402
from worktree import register as dw_registro  # noqa: E402
from config_fixture import config_local  # CONFIG-FIXTURES: helper único
from integracion import integracion  # noqa: E402 -- RUST-61: _avisar_pr_al_po (request.policy) decide en el binario real
from worktree_fixture import lento  # noqa: E402 -- RUST-61: _avisar_pr_al_po (request.policy) decide en el binario real

TZ = datetime.timezone(datetime.timedelta(hours=-3))
HOY = datetime.datetime(2026, 11, 19, 12, 0, tzinfo=TZ)


def _cuando(hace_horas):
    return (HOY - datetime.timedelta(hours=hace_horas)).strftime(inbox.FMT)


@integracion  # RUST-61: _avisar_pr_al_po (request.policy) decide en el binario real
@lento("aviso de registrar-pr en el binario relay")
class AvisosViejosTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.gestion = Path(self.tmp.name) / "gestion"
        self.gestion.mkdir()
        self.root = self.gestion / "inbox"
        (self.root / ".lanzar").mkdir(parents=True)
        (self.root / ".lineas").mkdir(parents=True)

    def _corte(self):
        return HOY - datetime.timedelta(hours=4)

    def pendientes(self):
        return inbox._decisiones_pendientes(str(self.root), self._corte())

    def _mergeada(self, pr):
        recibo = {"id": "X--PM-a--1", "status": "closed", "pr": pr}
        (self.root / ".lanzar" / "X--PM-a--1.delivery").write_text(
            json.dumps(recibo), encoding="utf-8")

    # --- 1. la etiqueta es el prefijo ---
    def test_aviso_con_bloqueo_en_cuerpo_no_es_pendiente(self):
        inbox.send(str(self.root), "PO", "PO",
                   "[aviso] el PO contó que hubo un [bloqueo] ayer en otro lado",
                   _cuando(2))
        self.assertEqual(self.pendientes(), [])

    def test_bloqueo_real_sigue_escalando(self):
        # AVISOS-SOLO-CON-ACCION: un [bloqueo] al PO sin '?' ya no exige; el
        # candado sigue probando que uno que sí pregunta escala.
        mid = inbox.send(str(self.root), "PO", "PO",
                         "[bloqueo] PM-a sin respuesta, escalar ¿cuál?", _cuando(2))
        pendientes = self.pendientes()
        self.assertEqual([(pm, m.id) for pm, m in pendientes], [("PO", mid)])

    def test_decision_citada_en_cuerpo_no_es_pendiente(self):
        inbox.send(str(self.root), "PO", "PO",
                   "[aviso] retomamos lo de [decisión-dueño] que citó claude",
                   _cuando(2))
        self.assertEqual(self.pendientes(), [])

    # --- 2. pendiente sobre PR mergeada se da por resuelto ---
    def test_bloqueo_sobre_pr_mergeada_no_escala(self):
        self._mergeada(290)
        inbox.send(str(self.root), "PO", "PO",
                   "[bloqueo] sigue caído el PR 290, revisar", _cuando(2))
        self.assertEqual(self.pendientes(), [])

    def test_bloqueo_sobre_pr_mergeada_con_pr_dos_puntos_no_escala(self):
        self._mergeada(290)
        inbox.send(str(self.root), "PO", "PO",
                   "[bloqueo] sigue caído pr:owner/app#290, revisar", _cuando(2))
        self.assertEqual(self.pendientes(), [])

    def test_bloqueo_sobre_pr_no_registrada_sigue_escalando(self):
        mid = inbox.send(str(self.root), "PO", "PO",
                         "[bloqueo] sigue caído el PR 999, ¿lo revisas?", _cuando(2))
        pendientes = self.pendientes()
        self.assertEqual([(pm, m.id) for pm, m in pendientes], [("PO", mid)])

    # --- 1b. al_dueno responde solo con la etiqueta inicial ---
    def test_decision_en_cuerpo_no_responde_pregunta(self):
        inbox.send(str(self.root), "PO", "PM-a",
                   "[al-dueño] ¿descartamos el ticket? opciones: sí / no",
                   _cuando(3))
        inbox.send(str(self.root), "PO", "PO",
                   "[aviso] PM-a M-1 citó [decisión-dueño] en el cuerpo",
                   _cuando(1))
        pendientes = [x for x in
                      al_dueno.preguntas_pendientes(str(self.root), self._corte())
                      if x[0] == "PO"]
        self.assertEqual(len(pendientes), 1)

    def test_decision_real_si_responde_pregunta(self):
        inbox.send(str(self.root), "PO", "PM-a",
                   "[al-dueño] ¿descartamos el ticket? opciones: sí / no",
                   _cuando(3))
        inbox.send(str(self.root), "PO", "PO",
                   "[decisión-dueño] PO M-1: sí, descartar", _cuando(1))
        pendientes = al_dueno.preguntas_pendientes(str(self.root), self._corte())
        self.assertEqual(pendientes, [])

    # --- 3. registrar-pr cita solo la última entrega ---
    def _reporte_rondas(self, r5_decisiones):
        epic = self.gestion / "epic-T"
        (epic / "tickets").mkdir(parents=True)
        (epic / "reports").mkdir(parents=True)
        (epic / "tickets" / "T-1.md").write_text("# T-1\n", encoding="utf-8")
        commit = "c" * 40
        r5 = (f"## R5 — última entrega\n\nSHA entregado: {commit}\n\n"
              + (f"### Decisiones fuera del ticket\n\n{r5_decisiones}\n\n"
                 if r5_decisiones is not None else "\n")
              + "### Qué mirar con sesión\n\nNada.\n\n")
        r3 = ("## R3 — entrega anterior\n\n"
              "### Decisiones fuera del ticket\n\n- A la de R3\n\n")
        (epic / "reports" / "T-1.md").write_text(
            "# T-1\n\n" + r5 + r3, encoding="utf-8")
        return commit

    def _aviso_registro(self, commit):
        project = Path(self.tmp.name) / "app"
        project.mkdir(exist_ok=True)
        config_local(project).write_text(
            'gestion = "x"\nmerge_autoriza = ["po", "tecnica"]\n',
            encoding="utf-8")
        entry = {"id": "T-1--PM-x--001", "project": str(project),
                 "branch": "dev/T-1--PM-x--001", "base": "0" * 40,
                 "gestion": str(self.gestion), "directory": "/wt",
                 "session": "ses-1", "ticket": "T-1", "pm": "PM-x"}
        head = "d" * 40
        data = {"pr_repo": "owner/app", "pr": 7, "pr_head": head,
                "commit": commit}
        vistos = []
        with patch.object(pr_watch, "_already_delivered", return_value=False), \
                patch.object(inbox, "send",
                             side_effect=lambda r, to, s, x: vistos.append(x)
                             or f"M-{len(vistos)}"):
            dw_registro._avisar_pr_al_po(str(self.root), entry, data)
        return " ".join(vistos)

    def test_registrar_pr_cita_solo_ultima_entrega(self):
        commit = self._reporte_rondas("- B la de R5")
        texto = self._aviso_registro(commit)
        self.assertIn("B la de R5", texto)
        self.assertNotIn("A la de R3", texto)

    def test_registrar_pr_sin_decisiones_en_head_dice_ver_reporte(self):
        commit = self._reporte_rondas(None)
        texto = self._aviso_registro(commit)
        self.assertNotIn("A la de R3", texto)
        self.assertIn("ver reporte", texto)

    # --- 4. escala muestra la clase, no la función ---
    def test_escala_muestra_clase_y_no_function(self):
        inbox.send(str(self.root), "PO", "PO",
                   "[bloqueo] espero la base sin respuesta, ¿cuál?", _cuando(3))
        pendientes = self.pendientes()
        self.assertEqual(len(pendientes), 1)
        al_dueno.escala(str(self.root), pendientes, HOY, "claude")
        avisos = [m.text for m in inbox.messages(str(self.root), "claude")
                  if m.sender == "check" and "escalar a claude" in m.text]
        self.assertEqual(len(avisos), 1)
        self.assertIn("bloqueo", avisos[0])
        self.assertNotIn("<function", avisos[0])


if __name__ == "__main__":
    unittest.main()
