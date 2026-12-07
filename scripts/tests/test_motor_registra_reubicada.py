"""MOTOR-REGISTRA-REUBICADA: la PR reubicada hereda el --sin-rojo y avisa una vez por head.

Los dobles de `git` y `gh` son los de `registro_fixture`: sin subprocess ni git
directo en los tests (T1). El criterio 1 (re-registro por el motor) vive en Rust:
`relay-engine/tests/motor_reglas.rs::reubicada_con_head_nuevo_se_re_registra_y_reubicando_no`.
"""
from __future__ import annotations

import contextlib
import json
import sys
import unittest
from pathlib import Path
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import board.pr_close as cierre_pr  # noqa: E402
import worktree.register as despliegue  # noqa: E402
import messaging.mailbox as inbox  # noqa: E402
import worktree.pr_watch as pr_watch  # noqa: E402
import board.status as status  # noqa: E402
from worktree import approvals as aprobaciones; from gate import merge_row as fila_merge; from worktree import register as registro; from gate import red as rojo  # noqa: E402
from worktree import state as nucleo  # noqa: E402
from registro_fixture import PID, RegistroFixture  # noqa: E402

X = "f" * 40          # head viejo, registrado en el recibo
Y = "d" * 40          # head local tras la reubicación (HEAD del doble de git)
MAIN = "c" * 40
MOTIVO = "OK del dueño M-5098: movimiento puro ESTRUCTURA"


class HerenciaTest(unittest.TestCase):
    """Criterio 2: `sin_rojo_vigente` es el único lector del heredado."""

    def _datos(self, **campos):
        datos = {"sin_rojo": MOTIVO, "pr_head": X}
        datos.update(campos)
        return datos

    def test_hereda_el_motivo_validado(self):
        with patch.object(fila_merge, "misma_fusion", return_value=True) as como:
            self.assertEqual(rojo.sin_rojo_vigente("proyecto", self._datos(), MAIN, Y), MOTIVO)
        como.assert_called_once_with("proyecto", X, Y, MAIN)

    def test_motivo_sin_cita_no_hereda(self):
        datos = self._datos(sin_rojo="OK del dueño: movimiento puro")
        with patch.object(fila_merge, "misma_fusion", return_value=True):
            self.assertIsNone(rojo.sin_rojo_vigente("proyecto", datos, MAIN, Y))

    def test_solo_tests_no_hereda(self):
        datos = self._datos(sin_rojo=rojo._puerta().SOLO_TESTS)
        with patch.object(fila_merge, "misma_fusion", return_value=True):
            self.assertIsNone(rojo.sin_rojo_vigente("proyecto", datos, MAIN, Y))

    def test_ultimo_registro_no_fue_la_excepcion_no_hereda(self):
        datos = self._datos(rojo={"base": MAIN, "head": X})
        with patch.object(fila_merge, "misma_fusion", return_value=True):
            self.assertIsNone(rojo.sin_rojo_vigente("proyecto", datos, MAIN, Y))

    def test_conflicto_o_arbol_distinto_no_hereda(self):
        with patch.object(fila_merge, "misma_fusion", return_value=False):
            self.assertIsNone(rojo.sin_rojo_vigente("proyecto", self._datos(), MAIN, Y))

    def test_git_que_falla_no_hereda(self):
        with patch.object(fila_merge, "misma_fusion", side_effect=ValueError("git roto")):
            self.assertIsNone(rojo.sin_rojo_vigente("proyecto", self._datos(), MAIN, Y))

    def test_sin_head_de_pr_no_hereda(self):
        datos = self._datos(pr_head=None)
        with patch.object(fila_merge, "misma_fusion", return_value=True):
            self.assertIsNone(rojo.sin_rojo_vigente("proyecto", datos, MAIN, Y))


class RegistroHeredaTest(RegistroFixture, unittest.TestCase):
    """Criterio 3: `register_pr` entrega el motivo a `_rojo_sin_fix`."""

    def _pasar_sin_rojo(self, *, sin_rojo=None):
        self.entry.pop("linea", None)
        self._recibo(pr=17, pr_head=X, commit=Y, linea=None, sin_rojo=MOTIVO,
                     reubicada=[{"desde": X}])
        observado = {"pr": 17, "pr_repo": "owner/app",
                     "pr_branch": f"dev/{PID}", "pr_head": Y}
        capturado = {}

        def falso_rojo(*args, **kw):
            capturado["sin_rojo"] = kw.get("sin_rojo")
            return MOTIVO

        parches = (
            patch.object(registro, "_entry", side_effect=lambda root, rid: dict(self.entry)),
            patch.object(registro, "_pr_registration", return_value=dict(observado)),
            patch.object(registro, "_pedidos_de_pr", return_value=[]),
            patch.object(registro, "git", side_effect=self._git),
            patch.object(registro, "_traer_revision"),
            patch.object(registro, "_cambia_matriz_harness", return_value=False),
            patch.object(registro, "_rechazo_congela", return_value=None),
            patch.object(registro, "_exigir_frontera"),
            patch.object(registro, "_ancestor", return_value=True),
            patch.object(registro, "_rojo_sin_fix", side_effect=falso_rojo),
            patch.object(cierre_pr, "declara_parte", return_value=None),
            patch.object(status, "frenar", return_value=("ok", "")),
            patch.object(pr_watch, "pull_identity", return_value=dict(observado)),
            patch.object(pr_watch, "_gh", side_effect=lambda repo, *a: "owner/app\n"
                         if a[:2] == ("repo", "view") else json.dumps([[]])),
            patch.object(despliegue, "_cupo_despliegue", return_value=0),
            patch.object(registro, "completar", return_value=dict(observado)),
            patch.object(fila_merge, "misma_fusion", return_value=True),
        )
        with contextlib.ExitStack() as pila:
            for parche in parches:
                pila.enter_context(parche)
            registro.register_pr(self.root, PID, 17, Y, sin_rojo=sin_rojo)
        return capturado["sin_rojo"]

    def test_pasa_el_motivo_heredado(self):
        self.assertEqual(self._pasar_sin_rojo(), MOTIVO)

    def test_el_sin_rojo_explicito_gana(self):
        explicito = "OK del dueño M-7777: revisado a mano"
        self.assertEqual(self._pasar_sin_rojo(sin_rojo=explicito), explicito)


class AvisoFirmaTest(RegistroFixture, unittest.TestCase):
    """Criterio 4 (candado): un `[encargo]` nuevo por head, sin duplicar el viejo."""

    def _completar(self, head, *, excepcion):
        self.entry.pop("linea", None)
        datos = self._leer()
        datos.update(pr=17, pr_repo="owner/app", pr_head=head, commit=Y, linea=None)
        inbox.write_request(str(nucleo.receipt(self.root, PID)), datos)
        observado = {"pr": 17, "pr_repo": "owner/app",
                     "pr_branch": f"dev/{PID}", "pr_head": head}
        parches = (
            patch.object(registro, "_entry", side_effect=lambda root, rid: dict(self.entry)),
            patch.object(despliegue, "_aviso_despliegue", return_value=""),
            patch.object(aprobaciones, "merge_si_cumple", return_value=None),
            patch.object(aprobaciones, "_ui_de_pr", return_value=True),
            patch.object(aprobaciones, "politica", return_value=["po", "tecnica"]),
        )
        with contextlib.ExitStack() as pila:
            for parche in parches:
                pila.enter_context(parche)
            registro.completar(self.root, PID, pr=17, observado=observado,
                               data=dict(datos), reciente={"pr_head": head},
                               base=MAIN, cupo=0, cambia_matriz=False,
                               excepcion=excepcion)

    def test_aviso_por_head_nuevo_sin_duplicar(self):
        self._recibo(pr=17, pr_repo="owner/app", pr_head=X, commit=Y, linea=None)
        enviados = []

        def ya_entregado(root, token):
            return any(token in texto for _buzon, texto in enviados)

        def enviar(root, buzon, de, texto):
            enviados.append((buzon, texto))
            return f"M-{len(enviados)}"

        with patch.object(pr_watch, "_already_delivered", side_effect=ya_entregado), \
                patch.object(inbox, "send", side_effect=enviar):
            self._completar(X, excepcion=MOTIVO)
            self._completar(Y, excepcion=MOTIVO)
            self._completar(Y, excepcion=MOTIVO)

        tokens = [f"[pr:owner/app#17@{head}]" for head in (X, Y)]
        for token in tokens:
            self.assertEqual(sorted(b for b, t in enviados if token in t),
                             ["PO", "claude"], token)
        self.assertEqual(len(enviados), 4, enviados)


if __name__ == "__main__":
    unittest.main()
