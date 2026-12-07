"""FIRMA-CON-CANDADOS-OK · aviso y autorización antes de la firma, con dobles.

Sin git, gh, suites ni subprocesos reales: reales son `register_pr`, `aprobar`,
`candados_ok_vigente`, `linea_aviso_pr`, `ruteo.enviar` y los recibos.
"""
import contextlib
import json
import os
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import gate.lock_scan as candados  # noqa: E402
from worktree import approvals as aprobaciones  # noqa: E402
from worktree import register as dw_registro  # noqa: E402
import messaging.mailbox as inbox  # noqa: E402
import messaging.routing as ruteo  # noqa: E402
import worktree_fixture  # noqa: E402
from config_fixture import config_local  # CONFIG-FIXTURES: helper único
from integracion import integracion  # noqa: E402 -- RUST-61: aprobar/candados deciden en el binario real
from worktree_fixture import lento  # noqa: E402 -- RUST-61: aprobar/candados deciden en el binario real

CANDADO_GLOBAL = True
PR = 7
PID = "FCCK--PM-x--001"
HEAD = "a" * 40
PM = "PM-x"
BORRADO = (HEAD, "scripts/tests/unit/worktree/test_x.py", "self.assertTrue(viejo)")
MOTIVO = "OK del dueño M-1: el assert se reemplaza por el del nombre nuevo"


class Base(unittest.TestCase):
    def setUp(self):
        worktree_fixture.sin_precheck(self)
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        base = Path(self.temp.name)
        self.project = base / "app"
        self.project.mkdir()
        self.gestion = base / "gestion"
        self.gestion.mkdir()
        self.root = self.gestion / "inbox"
        (self.root / ".lanzar").mkdir(parents=True)
        config_local(self.project).write_text(
            f'gestion = "{self.gestion}"\n'
            'merge_autoriza = ["po", "tecnica"]\n', encoding="utf-8")
        self.entry = {"id": PID, "project": str(self.project), "branch": f"dev/{PID}",
                      "base": "0" * 40, "gestion": str(self.gestion), "pm": PM,
                      "directory": str(base / PID), "session": "ses-fcck"}
        (self.root / ".lanzar" / "log").write_text(
            json.dumps(self.entry) + "\n", encoding="utf-8")
        self._receipt()

    def _receipt(self):
        path = self.root / ".lanzar" / f"{PID}.delivery"
        path.write_text(json.dumps(dict(self.entry, status="delivered")), encoding="utf-8")
        return path

    def _recibo(self):
        return json.loads((self.root / ".lanzar" / f"{PID}.delivery").read_text())

    def _dobles_gate(self):
        """Registro real hasta `completar`, sin red, git, suite ni merge."""
        observado = {"pr": PR, "pr_head": HEAD, "pr_repo": "owner/app",
                     "pr_branch": self.entry["branch"]}
        return [
            patch.object(dw_registro, "_entry", return_value=self.entry),
            patch.object(dw_registro, "_pr_registration", return_value=observado),
            patch.object(dw_registro, "git", side_effect=lambda repo, *a:
                         "git@github.com:owner/app.git\n" if a[:1] == ("config",) else ""),
            patch.object(dw_registro, "_traer_revision", return_value=None),
            patch.object(dw_registro, "_cambia_matriz_harness", return_value=False),
            patch.object(dw_registro, "_rechazo_congela", return_value=None),
            patch.object(dw_registro, "_exigir_frontera", return_value=None),
            patch.object(dw_registro, "_ancestor", return_value=True),
            patch.object(dw_registro, "_rojo_sin_fix", return_value=None),
            patch("board.status.frenar", return_value=("ok", "")),
            patch("worktree.pr_watch.pull_identity", return_value=observado),
            patch("worktree.pr_watch._gh", side_effect=lambda repo, *a: "owner/app\n"
                  if a[:2] == ("repo", "view") else json.dumps([[]])),
            patch("worktree.register._cupo_despliegue", return_value=0),
            patch("worktree.register._aviso_despliegue", return_value=None),
            patch.object(aprobaciones, "merge_si_cumple", return_value=None),
            patch("worktree.pr_watch._already_delivered", return_value=False),
        ]

    def _registrar(self, borrados):
        with contextlib.ExitStack() as pila:
            for parche in self._dobles_gate():
                pila.enter_context(parche)
            pila.enter_context(patch.object(candados, "borrados_de_pr", return_value=borrados))
            pila.enter_context(patch.object(candados, "_resumen",
                                            return_value="1 assert borrado en test_x.py"))
            return dw_registro.register_pr(str(self.root), PID, PR, HEAD)


@integracion  # RUST-61: registrar/aprobar leen ui del binario real
@lento("ui y candados de la PR en el binario relay")
class AvisoConCandadosTest(Base):
    def test_registrar_con_borrados_avisa_resumen_comando_y_encarga_al_pm(self):
        self.enviados = []

        def enviar(root, clase, remitente, texto, **kw):
            self.enviados.append((clase, texto, kw))
            return "M-1"

        with patch.object(ruteo, "enviar", side_effect=enviar):
            self._registrar([BORRADO])
        firmas = [t for c, t, _ in self.enviados if c == "firma"]
        tecnicos = [(t, kw) for c, t, kw in self.enviados if c == "tecnico"]
        self.assertTrue(firmas)
        self.assertIn("1 assert borrado", firmas[0])
        self.assertIn(f"aprobar --pr {PR} --sha {HEAD} --candados-ok", firmas[0])
        self.assertEqual(len(tecnicos), 1)
        self.assertIn("[encargo]", tecnicos[0][0])
        self.assertIn("--pide candados-ok", tecnicos[0][0])
        self.assertEqual(tecnicos[0][1]["pm"], PM)
        self.assertEqual(tecnicos[0][1]["head"], HEAD)

    def test_segundo_registro_del_mismo_head_no_repite_el_encargo(self):
        with patch("core.projects.suelto", return_value=None):
            self._registrar([BORRADO])
            self._registrar([BORRADO])
        mensajes = inbox.messages(str(self.root), PM)
        encargos = [m for m in mensajes if "--pide candados-ok" in m.text]
        self.assertEqual(len(encargos), 1)

    def test_sin_borrados_el_aviso_es_igual_al_de_hoy(self):
        self.enviados = []

        def enviar(root, clase, remitente, texto, **kw):
            self.enviados.append((clase, texto, kw))
            return "M-1"

        with patch.object(ruteo, "enviar", side_effect=enviar):
            self._registrar([])
        self.assertFalse([c for c, _, _ in self.enviados if c == "tecnico"])
        self.assertFalse(any("candados:" in t for c, t, _ in self.enviados if c == "firma"))

    def test_con_candados_ok_no_pide_ni_agrega_el_aviso(self):
        self.enviados = []

        def enviar(root, clase, remitente, texto, **kw):
            self.enviados.append((clase, texto, kw))
            return "M-1"

        with contextlib.ExitStack() as pila:
            for parche in self._dobles_gate():
                pila.enter_context(parche)
            pila.enter_context(patch.object(candados, "borrados_de_pr", return_value=[BORRADO]))
            pila.enter_context(patch.object(candados, "_resumen",
                                            return_value="1 assert borrado en test_x.py"))
            pila.enter_context(patch.object(ruteo, "enviar", side_effect=enviar))
            dw_registro.register_pr(str(self.root), PID, PR, HEAD, candados_ok=MOTIVO)
        self.assertFalse([c for c, _, _ in self.enviados if c == "tecnico"])
        self.assertFalse(any("candados:" in t for c, t, _ in self.enviados if c == "firma"))


@integracion  # RUST-61: aprobar (request.approve) decide en el binario real
@lento("firma de la PR en el binario relay")
class FirmaConMotivoTest(Base):
    def test_aprobar_fija_head_y_el_merge_hereda_el_motivo(self):
        datos = self._recibo()
        datos.update(pr=PR, pr_head=HEAD)
        (self.root / ".lanzar" / f"{PID}.delivery").write_text(json.dumps(datos), encoding="utf-8")
        recibido = {}

        def encolar(entry, **kw):
            recibido.update(kw)
            return {"estado": "merge-encolado", "gate_pedido": "G-1"}

        with patch.dict(os.environ, {"AGENT_RELAY_BUZON": "tecnica"}), \
             patch.object(aprobaciones, "_identidad", return_value={"tecnica"}), \
             patch.object(aprobaciones, "_sesion_firma", return_value=None), \
             patch.object(aprobaciones, "merge_si_cumple", return_value=None), \
             patch.object(aprobaciones, "encolar_merge", side_effect=encolar):
            fila = aprobaciones.aprobar(str(self.root), PR, HEAD, candados_ok=MOTIVO)
        recibo = self._recibo()
        self.assertEqual(fila["pr"], PR)
        self.assertEqual(recibo["candados_ok"], MOTIVO)
        self.assertEqual(recibo["candados_ok_head"], HEAD)
        self.assertEqual(aprobaciones.candados_ok_vigente(str(self.root), PR, None, HEAD), MOTIVO)

        def capturar(*args, **kw):
            recibido.update(kw)
            return {"id": "G-1"}

        with patch("gate.queue.encolar", side_effect=capturar):
            aprobaciones.encolar_merge(
                {"project": str(self.project), "ticket": PID}, root=str(self.root),
                candados_ok=None, head=HEAD, pr=PR)
        self.assertEqual(recibido["candados_ok"], MOTIVO)


if __name__ == "__main__":
    unittest.main()
