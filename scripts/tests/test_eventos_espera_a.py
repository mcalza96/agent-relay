"""EVENTOS-ESPERA-A: la espera es estado del recibo y el motor la re-evalúa en sus pasadas.

Dobles de `git`, `gh` y `register_pr` reutilizados de `test_motor_registrar` vía
`_MotorFixture` (`test_motor_pr_por_pedido`); reloj con `reloj_simulado`. Sin
subprocess, git directo ni time.sleep (T1/T2).
"""
from __future__ import annotations

import contextlib
import sys
import time
import unittest
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import messaging.state_notices as estado_avisos  # noqa: E402
import messaging.mailbox as inbox  # noqa: E402
import worktree.engine as motor  # noqa: E402
import worktree.pr_watch as pr_watch  # noqa: E402
from worktree import engine_register as motor_registrar; from worktree import engine_reconcile as motor_reconciliar; from worktree import state as nucleo; from worktree import register as registro  # noqa: E402
from unit.cli.test_motor_pr_por_pedido import _MotorFixture  # noqa: E402
from unit.worktree.test_motor_registrar import HEAD, PID, SHA  # noqa: E402
from worktree_fixture import reloj_simulado  # noqa: E402

SCRIPTS = Path(__file__).resolve().parents[1]
ERROR_504 = "HTTP 504: 504 Gateway Timeout (https://api.github.com/graphql)"


class ClasificadorTest(unittest.TestCase):
    """Criterio 1 y 7: señal tipada, fail-closed y sin solape reintroducido."""

    def test_1_clasificador_fail_closed(self):
        transitorio = nucleo.fallo("gh repo view", ERROR_504)
        self.assertIsInstance(transitorio, nucleo.Espera)
        self.assertIsInstance(transitorio, ValueError)
        self.assertEqual(transitorio.tipo, "transitorio")
        self.assertEqual(str(transitorio), f"gh repo view: {ERROR_504}")

        for comando, motivo in (("gh x", "gh: red caída"),
                                ("git push", "! [rejected] dev/x -> dev/x (non-fast-forward)")):
            definitivo = nucleo.fallo(comando, motivo)
            self.assertIsInstance(definitivo, ValueError)
            self.assertNotIsInstance(definitivo, nucleo.Espera)
            self.assertEqual(str(definitivo), f"{comando}: {motivo}")

    def test_7_sin_espera_merge_por_solape(self):
        self.assertFalse(hasattr(registro, "_solapado_con_otro_pr"))
        self.assertNotIn("Espera", (SCRIPTS / "worktree/register.py").read_text(encoding="utf-8"))


class _RelojFixture(_MotorFixture):
    """La fixture compartida más un reloj que solo avanza cuando el test lo pide."""

    INICIO = 1_700_000_000.0

    def _reloj(self):
        self.reloj = reloj_simulado(self.INICIO)
        # Inyecta el reloj en `motor.time` (equivalente a patch("motor.time.time"));
        # `create=True` deja correr el árbol sin fix, donde motor aún no importa time.
        reloj = SimpleNamespace(time=self.reloj.ahora, strftime=time.strftime,
                                localtime=time.localtime)
        return patch.object(motor, "time", reloj, create=True)

    def _sin_linea(self):
        self.entry.pop("linea", None)
        self.entry["branch"] = f"dev/{PID}"

    def _pedido(self, **campos):
        datos = {k: self.entry[k] for k in
                 ("id", "project", "branch", "base", "gestion", "directory", "session")}
        datos.update(id=PID, status="delivered", commit=SHA, ticket="T-1",
                     pm="PM-test")
        datos.update(campos)
        inbox.write_request(str(nucleo.receipt(self.root, PID)), datos)

    def _bloqueante(self, pr=711):
        pid = f"T-1--PM-test--{pr}"
        datos = {"id": pid, "project": self.entry["project"], "branch": f"dev/{pr}",
                 "base": "b" * 40, "gestion": str(self.gestion),
                 "directory": str(Path(self.tmp.name) / f"wt-{pr}"),
                 "session": f"ses_{pr}", "status": "delivered", "commit": "7" * 40,
                 "pr": pr}
        inbox.write_request(str(nucleo.receipt(self.root, pid)), datos)
        return datos

    def _cerrar_bloqueante(self, datos):
        datos["status"] = "closed"
        inbox.write_request(str(nucleo.receipt(self.root, datos["id"])), datos)

    @contextlib.contextmanager
    def _gh_que_falla_una_vez(self):
        original = self._gh
        llamadas = []

        def gh(repo, *args):
            llamadas.append(args)
            if len(llamadas) == 1:
                raise nucleo.fallo(f"gh {' '.join(args)}", ERROR_504)
            return original(repo, *args)

        with patch.object(pr_watch, "_gh", side_effect=gh):
            yield llamadas

    @contextlib.contextmanager
    def _gh_que_siempre_falla(self):
        llamadas = []

        def gh(repo, *args):
            llamadas.append(args)
            raise nucleo.fallo(f"gh {' '.join(args)}", ERROR_504)

        with patch.object(pr_watch, "_gh", side_effect=gh):
            yield llamadas

    @contextlib.contextmanager
    def _registro_que_espera_merge(self, de):
        original = self._registrar
        llamadas = []
        self.vivo = True

        def registrar(root, pedido, pr, sha, *, via_linea=False):
            llamadas.append((pedido, pr, sha, via_linea))
            if self.vivo:
                raise nucleo.Espera(
                    f"registrar-pr no registra el PR #{pr}: solapa archivos con el PR "
                    f"#{de} registrado y abierto; espera el merge de PR {de}, "
                    "sincroniza y re-registra",
                    tipo="merge", de=de)
            return original(root, pedido, pr, sha, via_linea=via_linea)

        with patch.object(registro, "register_pr", side_effect=registrar):
            yield llamadas


class EventosEsperaTest(_RelojFixture, unittest.TestCase):
    """Criterios 2 a 6: el motor guarda, espacia, agota y re-evalúa la espera."""

    def test_2_transitorio_que_se_resuelve(self):
        self._sin_linea()
        self._pedido()
        with self._parches(), self._gh_que_falla_una_vez() as llamadas, self._reloj():
            self.assertTrue(motor.avanzar(self.root))
            espera = self._leer()["espera"]
            self.assertEqual(espera["tipo"], "transitorio")
            self.assertEqual(espera["intentos"], 1)
            self.assertEqual(espera["proximo"], self.INICIO + 60)
            self.assertEqual(espera["de"], ERROR_504)
            self.assertNotIn("excepcion", self._leer())
            self.assertEqual(self._encargos(), [])

            self.reloj.avanzar(30)
            self.assertFalse(motor.avanzar(self.root))
            self.assertEqual(len(llamadas), 1)  # gh no se llama antes de proximo

            self.reloj.avanzar(31)
            self.assertTrue(motor.avanzar(self.root))
        self.assertEqual(self.registros, [(PID, 17, HEAD, False)])
        self.assertNotIn("espera", self._leer())
        self.assertEqual(self._encargos(), [])

    def test_3_transitorio_que_se_agota(self):
        self._sin_linea()
        self._pedido()
        with self._parches(), self._gh_que_siempre_falla() as llamadas, self._reloj():
            anterior = 0
            for marca, intentos in ((0, 1), (61, 2), (182, 3)):
                self.reloj.avanzar(marca - anterior)
                anterior = marca
                self.assertTrue(motor.avanzar(self.root))
                self.assertEqual(self._leer()["espera"]["intentos"], intentos)
                self.assertEqual(self._encargos(), [])
            self.reloj.avanzar(423 - anterior)
            self.assertTrue(motor.avanzar(self.root))
            datos = self._leer()
            self.assertNotIn("espera", datos)
            self.assertIn("fallo transitorio tras 4 intentos", datos["excepcion"]["motivo"])
            self.assertEqual(len(self._encargos()), 1)
            self.assertEqual(len(llamadas), 4)

            self.reloj.avanzar(1)
            self.assertFalse(motor.avanzar(self.root))
            self.assertEqual(len(llamadas), 4)
            self.assertEqual(len(self._encargos()), 1)

    def test_4_merge_se_revisa_en_cada_pasada(self):
        self._sin_linea()
        self._pedido()
        bloqueante = self._bloqueante()
        with self._parches(), self._registro_que_espera_merge(711) as llamadas, self._reloj():
            self.assertTrue(motor.avanzar(self.root))
            espera = self._leer()["espera"]
            self.assertEqual(espera["tipo"], "merge")
            self.assertEqual(espera["de"], 711)
            self.assertEqual(espera["proximo"], self.INICIO + 600)
            self.assertEqual(self._encargos(), [])
            filas = estado_avisos.filas(self.root)
            self.assertEqual(len(filas), 1)
            self.assertEqual(filas[0]["clave"], f"motor:{PID}")
            self.assertIn("espera el merge de la PR #711", filas[0]["texto"])

            self.reloj.avanzar(30)
            self.assertFalse(motor.avanzar(self.root))
            self.assertEqual(len(llamadas), 1)

            self._cerrar_bloqueante(bloqueante)
            self.vivo = False
            self.reloj.avanzar(31)
            self.assertTrue(motor.avanzar(self.root))
        self.assertEqual(len(llamadas), 2)
        self.assertNotIn("espera", self._leer())
        self.assertEqual(self._leer()["pr"], 17)
        self.assertEqual(self._encargos(), [])

    def test_5_merge_resuelto_con_conflicto(self):
        self._sin_linea()
        self._pedido()
        bloqueante = self._bloqueante()
        with self._parches(), self._registro_que_espera_merge(711), self._reloj():
            self.assertTrue(motor.avanzar(self.root))
            self._cerrar_bloqueante(bloqueante)
            self.vivo = False
            self.reloj.avanzar(601)

            def conflicto(root, pedido, pr, sha, *, via_linea=False):
                raise ValueError("registrar-pr no registra el PR #17: atrasa origin/main "
                                 "con conflicto en (scripts/x.py)")

            with patch.object(registro, "register_pr", side_effect=conflicto):
                self.assertTrue(motor.avanzar(self.root))
        datos = self._leer()
        self.assertIn("atrasa origin/main con conflicto", datos["excepcion"]["motivo"])
        self.assertIn("el motor empuja y re-registra solo", datos["excepcion"]["motivo"])
        avisos = self._encargos()
        self.assertEqual(len(avisos), 1)
        self.assertIn("el motor empuja y re-registra solo", avisos[0].text)

    def test_6_excepcion_vigente_y_reconciliar_eximida(self):
        self._sin_linea()
        self._pedido(excepcion={"regla": "registrar", "motivo": "x", "commit": SHA})
        with self._parches():
            self.assertFalse(motor.avanzar(self.root))
        self.assertEqual(self.creadas, [])
        self.assertEqual(self.registros, [])

        self._pedido(commit="c" * 40,
                     excepcion={"regla": "registrar", "motivo": "x", "commit": SHA})
        with self._parches():
            self.assertTrue(motor.avanzar(self.root))
        self.assertNotIn("excepcion", self._leer())
        self.assertEqual(len(self.registros), 1)

        self._pedido(excepcion={"regla": "reconciliar", "motivo": "x", "commit": SHA})
        cerrados = []
        with patch.object(motor_registrar, "aplica", return_value=False), \
                patch.object(motor_reconciliar, "aplica", return_value=True), \
                patch.object(motor_reconciliar, "avanzar",
                             side_effect=lambda root, entry, data: cerrados.append(data["id"])):
            motor.avanzar(self.root)
        self.assertEqual(cerrados, [PID])


if __name__ == "__main__":
    unittest.main()
