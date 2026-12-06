"""REVISOR-UNA-VUELTA: una vuelta, roles configurables, grupo A/B, veredicto fail-closed y guarda."""
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest import mock

from core import receipt_contract as contrato
from integracion import integracion
from worktree_fixture import lento  # noqa: E402 -- el gate lo declara como integración
import core.roles as roles
from worktree import reviewer


CONFIG = """\
gate = "python3 -c pass"
[roles.po]
harness = "codex"
modelo = "gpt-6.2-sol"
[roles.dev]
harness = "opencode"
modelo = "gpt-6-luna"
[roles.revisor_po]
harness = "claude"
modelo = "claude-sonnet-5-5"
[roles.revisor_pm]
harness = "opencode"
modelo = "opencode-go/muse-spark-1.3-contributor"
[revisor]
activo = true
fraccion = 0.5
"""


def _node(script, payload):
    """Un proceso node por lote: la_regla es JS y se prueba con su runtime real."""
    out = subprocess.run(["node", "--input-type=module", "-e", script, json.dumps(payload)],
                         capture_output=True, text=True, timeout=60)
    if out.returncode:
        raise AssertionError(f"node falló: {out.stderr}")
    return json.loads(out.stdout)


@integracion  # RUST-61: debe_revisar agrupa en el binario real
@lento("grupo estable en el binario relay")
class ConfigTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.base = Path(self.tmp.name)
        self.config = self.base / ".agent-relay" / "proyecto.toml"
        self.config.parent.mkdir()
        getattr(contrato, "_RESERVA_AVISADA", set()).clear()

    def tearDown(self):
        self.tmp.cleanup()

    def escribir(self, texto):
        self.config.write_text(texto, encoding="utf-8")

    def test_roles_y_modelos_configurados_sin_tocar_codigo(self):
        self.escribir(CONFIG)
        self.assertEqual(roles.harness_modelo("revisor_po", str(self.base)),
                         ("claude", "claude-sonnet-5-5"))
        self.assertEqual(roles.harness_modelo("revisor_pm", str(self.base)),
                         ("opencode", "opencode-go/muse-spark-1.3-contributor"))
        self.assertEqual(reviewer.lanzamiento("po", str(self.base)),
                         ("claude", "claude-sonnet-5-5"))
        self.assertEqual(reviewer.lanzamiento("pm", str(self.base)),
                         ("opencode", "opencode-go/muse-spark-1.3-contributor"))
        self.escribir(CONFIG.replace("claude-sonnet-5-5", "otro-modelo-del-dueno"))
        self.assertEqual(reviewer.lanzamiento("po", str(self.base))[1],
                         "otro-modelo-del-dueno")

    def test_harness_invalido_falla_al_cargar_config(self):
        self.escribir(CONFIG.replace('harness = "claude"\nmodelo = "claude-sonnet-5-5"',
                                     'harness = "inexistente"\nmodelo = "claude-sonnet-5-5"'))
        with self.assertRaisesRegex(ValueError, "harness desconocido"):
            roles.config(str(self.base))

    def test_sin_seccion_revisor_todo_sigue_igual(self):
        self.escribir(CONFIG.split("[revisor]")[0])
        self.assertEqual(roles.revisor(str(self.base)),
                         {"activo": False, "fraccion": 0.0})
        self.assertFalse(reviewer.debe_revisar("PEDIDO-1", str(self.base)))


@integracion  # RUST-61: el grupo lo decide el binario real
@lento("grupo estable en el binario relay")
class GrupoTest(unittest.TestCase):
    def test_cero_nunca_y_uno_siempre(self):
        for fraccion, esperado in ((0.0, False), (1.0, True)):
            with mock.patch.object(reviewer, "config",
                                   return_value={"activo": True, "fraccion": fraccion}):
                for pedido in ("A", "B", "C", "PEDIDO-LARGO"):
                    self.assertEqual(reviewer.debe_revisar(pedido), esperado)

    def test_media_estable_entre_corridas_y_ambos_grupos(self):
        pedidos = [f"PEDIDO-{i}" for i in range(60)]
        with mock.patch.object(reviewer, "config",
                               return_value={"activo": True, "fraccion": 0.5}):
            grupos = [reviewer.grupo(p) for p in pedidos]
            self.assertEqual(grupos, [reviewer.grupo(p) for p in pedidos])
        self.assertIn("revisor", grupos)
        self.assertIn("hoy", grupos)

    def test_apagado_nunca_aunque_fraccion_uno(self):
        with mock.patch.object(reviewer, "config",
                               return_value={"activo": False, "fraccion": 1.0}):
            self.assertFalse(reviewer.debe_revisar("A"))


@integracion  # RUST-61: el veredicto lo normaliza el binario real
@lento("veredicto fail-closed en el binario relay")
class VeredictoTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.gestion = Path(self.tmp.name)
        self.sha = "a" * 40
        self.criterios = [{"id": "C1", "texto": "uno"}, {"id": "C2", "texto": "dos"}]

    def tearDown(self):
        self.tmp.cleanup()

    def escribir(self, datos):
        ruta = reviewer.ruta_veredicto(str(self.gestion), "PEDIDO-1", self.sha)
        ruta.parent.mkdir(parents=True, exist_ok=True)
        ruta.write_text(json.dumps(datos), encoding="utf-8")

    def completo(self, **cambios):
        datos = {"veredicto": "firmo", "sha": self.sha,
                 "criterios": [{"id": "C1", "cumple": True, "evidencia": "a.py:1"},
                               {"id": "C2", "cumple": True, "evidencia": "b.py:2"}],
                 "hallazgos": [], "leido": ["a.py", "b.py"]}
        datos.update(cambios)
        return datos

    def test_ausente_invalido_y_sha_distinto_devuelven(self):
        v = reviewer.leer_veredicto(str(self.gestion), "PEDIDO-1", self.sha, self.criterios)
        self.assertEqual((v["veredicto"], v["motivo"], v["detalle"]),
                         ("devuelvo", "revisión incompleta", "veredicto ausente"))
        ruta = reviewer.ruta_veredicto(str(self.gestion), "PEDIDO-1", self.sha)
        ruta.parent.mkdir(parents=True, exist_ok=True)
        ruta.write_text("{no es json", encoding="utf-8")
        v = reviewer.leer_veredicto(str(self.gestion), "PEDIDO-1", self.sha, self.criterios)
        self.assertEqual(v["detalle"], "JSON inválido")
        self.escribir(self.completo(sha="b" * 40))
        v = reviewer.leer_veredicto(str(self.gestion), "PEDIDO-1", self.sha, self.criterios)
        self.assertEqual((v["veredicto"], v["detalle"]),
                         ("devuelvo", "sha distinto del head"))

    def test_criterio_faltante_cuenta_como_devuelvo(self):
        datos = self.completo(veredicto="firmo")
        datos["criterios"] = datos["criterios"][:1]
        self.escribir(datos)
        v = reviewer.leer_veredicto(str(self.gestion), "PEDIDO-1", self.sha, self.criterios)
        self.assertEqual(v["veredicto"], "devuelvo")
        self.assertEqual(v["motivo"], "revisión incompleta")
        self.assertEqual(v["detalle"], "criterio faltante: C2")

    def test_completo_y_firmo_con_aviso_al_que_decide(self):
        self.escribir(self.completo())
        with mock.patch.object(reviewer, "avisar", return_value="M-1") as aviso:
            v = reviewer.veredicto_de(str(self.gestion), "po", "PEDIDO-1", self.sha,
                                     self.criterios)
        self.assertEqual(v["veredicto"], "firmo")
        self.assertIsNone(v["motivo"])
        aviso.assert_called_once()
        with mock.patch("messaging.mailbox.send", return_value="M-1") as enviar:
            reviewer.avisar(str(self.gestion), "po", "PEDIDO-1", self.sha, v)
            enviar.assert_called_once()
            self.assertIn("{clase:veredicto}", enviar.call_args.args[3])


class PromptTest(unittest.TestCase):
    def test_prompt_con_ticket_reporte_diff_ancla_y_sin_conversacion_del_pm(self):
        with tempfile.TemporaryDirectory() as tmp:
            gestion = Path(tmp)
            (gestion / "epic-x" / "tickets").mkdir(parents=True)
            (gestion / "epic-x" / "reports").mkdir(parents=True)
            (gestion / "epic-x" / "tickets" / "T-1.md").write_text(
                "# T-1\n## Criterios\n- Test: algo verificable\n", encoding="utf-8")
            (gestion / "epic-x" / "reports" / "T-1.md").write_text(
                "REPORTE-UNICO-DISCO: 40 líneas\n", encoding="utf-8")
            (gestion / "inbox").mkdir()
            (gestion / "inbox" / "PM-x.md").write_text(
                "SECRETO-DE-LA-CONVERSACION-DER-PM-NO-DEBE-APARECER", encoding="utf-8")
            texto = reviewer.armar_prompt(
                str(gestion), "T-1", "c" * 40, reporte="REPORTE-PASADO-A-MANO",
                diff="+CAMBIO-DEL-DIFF", ancla="ANCLA-DER-PROYECTO",
                criterios=[{"id": "C1", "texto": "algo verificable"}],
                destino="PM-x")
            self.assertIn("# T-1", texto)
            self.assertIn("REPORTE-PASADO-A-MANO", texto)
            self.assertIn("+CAMBIO-DEL-DIFF", texto)
            self.assertIn("ANCLA-DER-PROYECTO", texto)
            self.assertIn("- C1: algo verificable", texto)
            self.assertNotIn("{{ticket}}", texto)
            self.assertNotIn("SECRETO-DE-LA-CONVERSACION-DER-PM-NO-DEBE-APARECER", texto)


@integracion  # corre la regla JS con node real: no es unitario
@lento("ejecuta la regla del guard con node real")  # T3
class GuardTest(unittest.TestCase):
    SCRIPT = """
import { aplicarReglasCompartidas } from %s;
const casos = JSON.parse(process.argv[1]);
console.log(JSON.stringify(casos.map(c => {
  const ev = { tool: c.tool, sessionID: "revisor-1",
    input: (c.tool === "shell" || c.tool === "bash")
      ? { command: c.cmd, workdir: c.wd } : { path: c.path } };
  try { aplicarReglasCompartidas(c.root, ev, c.wd, "", {}); return { bloquea: false }; }
  catch (e) { return { bloquea: true, regla: String(e.message).slice(0, 48) }; }
})));
"""

    def test_guarda_rechaza_git_y_escritura_fuera_de_revisiones(self):
        with tempfile.TemporaryDirectory() as tmp:
            raiz = Path(tmp)
            wd = raiz / "worktree"
            gitdir = raiz / "gitdir"
            wd.mkdir(); gitdir.mkdir()
            (wd / ".git").write_text(f"gitdir: {gitdir}\n", encoding="utf-8")
            gestion = raiz / "gestion"
            revisiones = gestion / "inbox" / ".revisiones"
            revisiones.mkdir(parents=True)
            (gitdir / "scrum-dev.json").write_text(json.dumps({
                "id": "revisor-pm-P-1", "project": str(raiz), "branch": "dev/x",
                "base": "a" * 40, "gestion": str(gestion), "directory": str(wd),
                "sha": "a" * 40, "rol": "revisor"}), encoding="utf-8")
            permitido = str(revisiones / "P-1@aaa.json")
            fuera = str(raiz / "codigo.py")
            guard = Path(__file__).resolve().parents[4] / "adapters" / "lib" / "shell_guard.js"
            casos = [
                {"tool": "shell", "cmd": "git commit -m x", "wd": str(wd), "root": str(gestion)},
                {"tool": "shell", "cmd": "git push origin main", "wd": str(wd), "root": str(gestion)},
                {"tool": "shell", "cmd": "echo x > " + fuera, "wd": str(wd), "root": str(gestion)},
                {"tool": "write", "path": fuera, "wd": str(wd), "root": str(gestion)},
                {"tool": "edit", "path": str(raiz / "reporte.md"), "wd": str(wd), "root": str(gestion)},
                {"tool": "shell", "cmd": "git status --short", "wd": str(wd), "root": str(gestion)},
                {"tool": "shell", "cmd": "echo x > " + permitido, "wd": str(wd), "root": str(gestion)},
                {"tool": "write", "path": permitido, "wd": str(wd), "root": str(gestion)},
            ]
            script = self.SCRIPT % json.dumps("file://" + str(guard))
            resultado = _node(script, casos)
            self.assertEqual([r["bloquea"] for r in resultado],
                             [True, True, True, True, True, False, False, False])


class DisparoTest(unittest.TestCase):
    """M-2286: el disparo vive en el hook de entrega, no en `delivery.py`."""

    def test_el_hook_de_entrega_dispara_al_revisor(self):
        from worktree import batch
        entry = {"id": "P-1", "project": "/tmp/proyecto", "base": "b" * 40}
        with mock.patch.object(batch, "habilitado", return_value=True), \
             mock.patch.object(batch, "decidir_entrega", return_value={"destino": "propio"}), \
             mock.patch.object(reviewer, "disparar_pm", return_value=None) as disparar:
            batch.al_entregar("/tmp/gestion", entry, "c" * 40)
        disparar.assert_called_once()
        self.assertEqual(disparar.call_args.args[2], {"commit": "c" * 40})

    def test_delivery_sin_disparo_y_con_las_formas_de_main(self):
        texto = (Path(__file__).resolve().parents[3] / "worktree" / "delivery.py").read_text()
        self.assertNotIn("disparar_pm", texto)
        self.assertIn("    from worktree.state import _lote_de\n", texto)


if __name__ == "__main__":
    unittest.main()
