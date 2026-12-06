"""PREVIEW-SOLO-UI (R2) · una sola regla de UI, leída de la config de origin/main.

Siete criterios, con `git` doblado: ningún subproceso real. Los criterios 1 y 2
son el rojo reproducido antes del fix (config del checkout atrasado y puerta que
exigía `preview` sin mirar la declaración). R2 porta el cuerpo a
`core/receipt_contract.py`, que toma el git del puerto que ya usa
`comando_rojo`: sin imports por cadena ni arista nueva en capas.txt.
"""
import json
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))  # noqa: E402
from core import main as refmain  # noqa: E402
from worktree import approvals as aprobaciones; from core import receipt_contract as contrato; from gate import runner as dw_gate; from worktree import state as dw_nucleo; from worktree import merged_pr as pr_mergeada  # noqa: E402
from config_fixture import config_local  # CONFIG-FIXTURES: helper único
from integracion import integracion  # noqa: E402 -- RUST-61: request.ui lo decide el binario real
from worktree_fixture import lento  # noqa: E402 -- RUST-61: request.ui lo decide el binario real

PR = 7
HEAD = "a" * 40
BASE = "0" * 40
PID = "PID--PM-x--001"


class GitFalso:
    """Doble de `dw.nucleo.git`: config versionada en REF y diff base...head."""

    def __init__(self, base):
        self.config = {".scrum.toml": base}
        self.archivos = []
        self.llamadas = []
        self.falla = False

    def __call__(self, project, *args):
        self.llamadas.append((project, args))
        if self.falla:
            raise ValueError("no es un repo")
        if args[0] == "show":
            ref, ruta = args[1].split(":", 1)
            if ref != refmain.REF:
                raise ValueError(f"ref inesperado: {ref}")
            if ruta not in self.config:
                raise ValueError(f"sin {ruta} en {ref}")
            return self.config[ruta]
        if args[0] == "diff":
            return "\n".join(self.archivos)
        raise ValueError(f"git inesperado: {args}")


class Base(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        base = Path(self.tmp.name)
        self.project = base / "app"
        self.project.mkdir()
        (self.project / ".git").mkdir()  # para que `ui` consulte REF (git está doblado)
        self.gestion = base / "gestion"
        self.root = self.gestion / "inbox"
        (self.root / ".lanzar").mkdir(parents=True)
        self.base_config = (f'gestion = "{self.gestion}"\n'
                            'merge_autoriza = ["po", "tecnica"]\n')
        # Checkout compartido atrasado: sin la línea `ui = false` en el árbol.
        config_local(self.project).write_text(self.base_config, encoding="utf-8")
        self.git = GitFalso(self.base_config)
        for modulo in (dw_nucleo, dw_gate):
            parche = patch.object(modulo, "git", self.git)
            parche.start()
            self.addCleanup(parche.stop)
        # CORTE-CAPAS-CORE: `ui()` ya no importa el puerto; toma el git del
        # contrato. El candado sigue al punto único, no al módulo viejo.
        parche = patch.object(contrato, "_git_texto", self.git)
        parche.start()
        self.addCleanup(parche.stop)

    def recibo(self, **extra):
        datos = {"id": PID, "project": str(self.project), "gestion": str(self.gestion),
                 "pr": PR, "pr_head": HEAD, "base": BASE, "status": "delivered"}
        datos.update(extra)
        (self.root / ".lanzar" / f"{PID}.delivery").write_text(
            json.dumps(datos), encoding="utf-8")
        return datos

    def leyo_de_main(self):
        return any(args[0] == "show" and args[1].startswith(refmain.REF + ":")
                   for _, args in self.git.llamadas)


@integracion  # RUST-61: ui_de_pr/_puerta_mergear deciden en el binario real
@lento("ui de la PR en el binario relay")
class PreviewSoloUiTest(Base):
    def test_criterio_1_ui_false_en_main_con_arbol_atrasado(self):
        self.git.config[".scrum.toml"] += "ui = false\n"
        self.recibo()
        self.assertIs(aprobaciones.ui_de_pr(str(self.root), PR), False)
        self.assertTrue(self.leyo_de_main())

    def test_criterio_2_puerta_no_frena_por_preview_y_sigue_exigiendo_rojo(self):
        self.git.config[".scrum.toml"] += "ui = false\n"
        datos = self.recibo()
        self.assertNotIn("preview", datos)
        with patch.object(pr_mergeada, "_atajo_pr_mergeada", return_value=None):
            with self.assertRaisesRegex(ValueError, "sin rojo"):
                pr_mergeada._puerta_mergear(str(self.project), datos, PR, False)
            self.assertIsNone(pr_mergeada._puerta_mergear(
                str(self.project), {**datos, "rojo": {"head": HEAD}}, PR, False))

    def test_criterio_3_ui_true_o_sin_declarar_sigue_fail_closed(self):
        for config in ("ui = true\n", ""):
            with self.subTest(config=config):
                self.git.config[".scrum.toml"] = self.base_config + config
                datos = self.recibo()
                with patch.object(pr_mergeada, "_atajo_pr_mergeada", return_value=None):
                    with self.assertRaisesRegex(ValueError, "registra el preview"):
                        pr_mergeada._puerta_mergear(str(self.project), datos, PR, False)

    def test_criterio_4_globs_por_diff_de_la_pr(self):
        self.git.config[".scrum.toml"] += 'ui = ["app/**"]\n'
        self.recibo()
        self.git.archivos = ["scripts/x.py"]
        self.assertIs(aprobaciones.ui_de_pr(str(self.root), PR), False)
        self.git.archivos = ["app/page.tsx"]
        self.assertIs(aprobaciones.ui_de_pr(str(self.root), PR), True)

    def test_criterio_5_ticket_con_preview_si_vence_ui_false(self):
        self.git.config[".scrum.toml"] += "ui = false\n"
        self.recibo(ticket="CON-UI")
        tickets = self.gestion / "epic-prueba" / "tickets"
        tickets.mkdir(parents=True)
        (tickets / "CON-UI.md").write_text(
            "# CON-UI\n\npreview: si\n**clase:** mejora\n", encoding="utf-8")
        self.assertIs(aprobaciones.ui_de_pr(str(self.root), PR), True)

    def test_criterio_6_sin_git_cae_al_arbol_de_trabajo(self):
        self.git.falla = True
        config_local(self.project).write_text(
            self.base_config + "ui = false\n", encoding="utf-8")
        self.assertIs(contrato.ui(str(self.project)), False)

    def test_criterio_7_valores_invalidos(self):
        for valor in ('"no"', "[]"):
            with self.subTest(valor=valor):
                self.git.config[".scrum.toml"] = self.base_config + f"ui = {valor}\n"
                with self.assertRaisesRegex(ValueError, "ui"):
                    contrato.ui(str(self.project))

    def test_una_sola_regla_y_alias_privado(self):
        self.assertIs(aprobaciones._ui_de_pr, aprobaciones.ui_de_pr)


if __name__ == "__main__":
    unittest.main()
