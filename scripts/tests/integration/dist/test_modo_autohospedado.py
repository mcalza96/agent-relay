"""Regresiones D-12: modo auto-hospedado del lanzador (T0 de DREAM-F1).

(1) El repo Relay con sus cuatro fuentes versionadas puede lanzar (prepare ok).
(2) Un repo consumidor con un stub ausente o alterado se rechaza antes del CLI,
    aunque el ticket intente activar el modo auto-hospedado.
(E1) Ningún archivo versionado del proyecto autoriza el modo.
(E2) Un SCRUM_SELF_HOSTED global no autoriza ningún checkout: solo la ruta
    listada del checkout autorizado da True.
"""
import json
import os
import shutil
import subprocess
import sys
import tempfile
import unittest

# r2 (rojo-sin-fix): el descubrimiento por ruta mete los paquetes `dist` de
# tests en sys.path y tapan el namespace `dist` de scripts/, del que `install`
# reexporta. Restauramos las rutas reales antes de importar produccion; bajo
# `discover -s scripts/tests` este bloque no cambia nada.
sys.modules.pop("dist", None)
sys.path[:] = [p for p in sys.path if not p.endswith(("/dist", "/integration", "/unit"))]
_RAIZ_TESTS = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
sys.path.insert(0, _RAIZ_TESTS)                   # scripts/tests -> integracion
sys.path.insert(0, os.path.dirname(_RAIZ_TESTS))  # scripts -> dist.install

from integracion import salta_en_rapido
from worktree_fixture import lento
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[3]))
from dw import entrega as dw_entrega, nucleo as dw_nucleo
import install

REPO_SCRIPTS = Path(__file__).resolve().parents[3]


@salta_en_rapido
class ModoAutoHospedadoTest(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.base = Path(self.temp.name).resolve()
        self.project = self.base / "app"
        self.project.mkdir()
        self.root = self.base / "gestion" / "inbox"
        (self.root / ".lanzar").mkdir(parents=True)
        # Skill instalada aislada: congela las cuatro fuentes del repo bajo prueba.
        self.fake_skill = self.base / "skill"
        (self.fake_skill / "scripts").mkdir(parents=True)
        for name in install.MODULOS_FUENTE:
            fuente = (REPO_SCRIPTS / f"{name}.py").read_text(encoding="utf-8")
            (self.fake_skill / "scripts" / f"{name}.py").write_text(fuente, encoding="utf-8")
        self._old_skill = os.environ.get("SCRUM_SKILL")
        self._old_self = os.environ.get("SCRUM_SELF_HOSTED")
        os.environ["SCRUM_SKILL"] = str(self.fake_skill)
        os.environ.pop("SCRUM_SELF_HOSTED", None)
        self.corre_git("init", "-q", "-b", "main")
        self.corre_git("config", "user.email", "fixture@example.test")
        self.corre_git("config", "user.name", "Fixture")
        self.corre_git("config", "core.hooksPath", "/dev/null")

    def tearDown(self):
        if self._old_skill is None:
            os.environ.pop("SCRUM_SKILL", None)
        else:
            os.environ["SCRUM_SKILL"] = self._old_skill
        if self._old_self is None:
            os.environ.pop("SCRUM_SELF_HOSTED", None)
        else:
            os.environ["SCRUM_SELF_HOSTED"] = self._old_self
        self.temp.cleanup()

    def corre_git(self, *args, repo=None):
        result = subprocess.run(["git", "-C", str(repo or self.project), *args],
                                capture_output=True, text=True, check=True)
        return result.stdout.strip()

    def init_repo(self, auto=False, fuentes=False):
        """Checkout principal operativo con su origin local (sin red)."""
        (self.project / ".scrum.toml").write_text(
            f'gestion = "{self.root.parent}"\n' + ("auto_hospedado = true\n" if auto else ""))
        (self.project / ".gitignore").write_text("node_modules/\n")
        if fuentes:
            for relative, content in install.entradas_plugins().items():
                path = self.project / relative
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_text(content, encoding="utf-8")
            for name in install.MODULOS_FUENTE:
                path = self.project / "scripts" / f"{name}.py"
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_text((self.fake_skill / "scripts" / f"{name}.py").read_text(encoding="utf-8"),
                                encoding="utf-8")
        else:
            install.install(self.project)
        self.corre_git("add", ".")
        self.corre_git("commit", "-qm", "Base del fixture")
        origin = self.base / "origin.git"
        subprocess.run(["git", "init", "-q", "--bare", str(origin)], check=True)
        self.corre_git("remote", "add", "origin", str(origin))
        self.corre_git("push", "-q", "origin", "main")

    def entry(self, request="T-1--PM-test--001", **extra):
        data = {"id": request, "project": str(self.project), "ticket": "T-1",
                "pm": "PM-test", "session": "ses_" + request}
        data.update(extra)
        return data

    def assert_sin_worktree(self, request):
        directory, _ = dw_nucleo._location(str(self.project), request)
        self.assertFalse(Path(directory).exists())
        self.assertEqual(self.corre_git("branch", "--list", "dev/*"), "")

    def cleanup_worktree(self, directory):
        subprocess.run(["git", "-C", str(self.project), "worktree", "unlock", directory],
                       capture_output=True)
        subprocess.run(["git", "-C", str(self.project), "worktree", "remove", "--force", directory],
                       capture_output=True)
        container = self.project.parent / ".scrum-worktrees" / self.project.name
        shutil.rmtree(container, ignore_errors=True)

    def autorizar(self, *rutas):
        os.environ["SCRUM_SELF_HOSTED"] = os.pathsep.join(str(r) for r in rutas)

    @lento("prepare real: fetch de origin y creación del worktree")
    def test_relay_con_fuentes_puede_lanzar(self):
        """D-12: solo la ruta listada en el entorno autoriza; el ticket no trae flag."""
        self.init_repo(auto=False, fuentes=True)
        self.autorizar(self.project)
        self.assertTrue(install.modo_auto_hospedado(str(self.project)))
        data = dw_entrega.prepare(str(self.root), self.entry())
        try:
            self.assertTrue(Path(data["directory"]).is_dir())
            self.assertEqual(data["base"], self.corre_git("rev-parse", "main"))
            self.assertEqual(dw_nucleo.metadata(data["directory"])["gestion"], str(self.root.parent))
        finally:
            self.cleanup_worktree(data["directory"])

    @lento("prepare real: rama de línea con rework y worktree")
    def test_linea_con_inbox_modificado_por_su_ticket_lanza(self):
        """D12-BASE (1): la línea cambia inbox.py en su ticket y aun así lanza.

        La comparación de fuentes va contra origin/main, no contra la skill:
        la skill está al día y la base de la línea trae el rework.
        """
        self.init_repo(auto=False, fuentes=True)
        self.autorizar(self.project)
        self.corre_git("checkout", "-qb", "pm/base")
        with open(self.project / "scripts" / "inbox.py", "a", encoding="utf-8") as f:
            f.write("\n# rework del ticket de la línea\n")
        self.corre_git("add", "scripts/inbox.py")
        self.corre_git("commit", "-qm", "Rework de inbox en la línea")
        # El principal vuelve a main limpio: el rework vive en pm/base,
        # como el rework de una línea vive en su worktree, no en el principal.
        self.corre_git("checkout", "-q", "main")
        (self.root / ".lineas").mkdir(exist_ok=True)
        (self.root / ".lineas" / "base.json").write_text(
            json.dumps({"linea": "base", "pm": "PM-test",
                        "project": str(self.project), "branch": "pm/base",
                        "status": "open"}), encoding="utf-8")
        data = dw_entrega.prepare(str(self.root), self.entry("T-9--PM-test--009", linea="base"))
        try:
            self.assertTrue(Path(data["directory"]).is_dir())
            self.assertEqual(data["base"], self.corre_git("rev-parse", "pm/base"))
        finally:
            self.cleanup_worktree(data["directory"])

    @lento("prepare real: fetch de origin y worktree")
    def test_checkout_atrasado_con_skill_al_dia_lanza(self):
        """CHECKOUT-NO-EXIGIDO: main avanzó por un merge externo (GitHub) y la
        skill ya está en origin/main, pero el checkout principal no se
        sincronizó. Rojo sin el fix: «instala las entradas canónicas antes de
        lanzar: scripts/archivar.py» (ROLES-CONFIG y PANEL-TABLA, 2026-11-26)."""
        self.init_repo(auto=False, fuentes=True)
        self.autorizar(self.project)
        # El checkout trae el archivar.py de antes del merge; skill = origin/main.
        with open(self.project / "scripts" / "archivar.py", "a", encoding="utf-8") as f:
            f.write("\n# version previa al merge externo\n")
        data = dw_entrega.prepare(str(self.root), self.entry())
        try:
            self.assertTrue(Path(data["directory"]).is_dir())
        finally:
            self.cleanup_worktree(data["directory"])

    @lento("prepare real: compara la skill contra origin/main del fixture")
    def test_skill_desfasada_de_main_sigue_rechazando(self):
        """D12-BASE (2): skill con un módulo distinto de origin/main ⇒ rechaza."""
        self.init_repo(auto=False, fuentes=True)
        self.autorizar(self.project)
        # Skill desfasada: su inbox.py ya no es el de origin/main. El principal
        # trae ese mismo contenido en el árbol de trabajo (pasa el gate de
        # install) para que el rechazo lo decida la validación de la base.
        with open(self.fake_skill / "scripts" / "inbox.py", "a", encoding="utf-8") as f:
            f.write("\n# skill vieja\n")
        with open(self.project / "scripts" / "inbox.py", "a", encoding="utf-8") as f:
            f.write("\n# skill vieja\n")
        with self.assertRaisesRegex(ValueError, "desfasada de origin/main"):
            dw_entrega.prepare(str(self.root), self.entry())
        self.assert_sin_worktree("T-1--PM-test--001")

    @lento("prepare real: commits y push al origin del fixture antes del rechazo")
    def test_consumidor_con_stub_ausente_o_alterado_se_rechaza_antes_del_cli(self):
        """El ticket no puede activar el modo auto-hospedado para colar stubs malos."""
        self.init_repo(auto=False, fuentes=False)
        contrabando = {"auto_hospedado": True, "self-hosted": "true"}
        self.assertFalse(install.modo_auto_hospedado(str(self.project)))
        # Stub ausente en la base: el árbol de trabajo lo trae, origin/main no.
        self.corre_git("rm", "-q", "scripts/gestion.py")
        self.corre_git("commit", "-qm", "Fixture sin stub")
        self.corre_git("push", "-q", "origin", "main")
        (self.project / "scripts" / "gestion.py").write_text(
            install.entries()["scripts/gestion.py"], encoding="utf-8")
        with self.assertRaisesRegex(ValueError, "commiteada en main"):
            dw_entrega.prepare(str(self.root), self.entry(**contrabando))
        self.assert_sin_worktree("T-1--PM-test--001")
        # Stub restaurado en la base y luego alterado: también se rechaza.
        self.corre_git("add", "scripts/gestion.py")
        self.corre_git("commit", "-qm", "Restaura stub")
        self.corre_git("push", "-q", "origin", "main")
        with open(self.project / "scripts" / "gestion.py", "a", encoding="utf-8") as f:
            f.write("\n# toqueteo local\n")
        self.corre_git("add", "scripts/gestion.py")
        self.corre_git("commit", "-qm", "Fixture con stub alterado")
        self.corre_git("push", "-q", "origin", "main")
        (self.project / "scripts" / "gestion.py").write_text(
            install.entries()["scripts/gestion.py"], encoding="utf-8")
        with self.assertRaisesRegex(ValueError, "commiteada en main"):
            dw_entrega.prepare(str(self.root), self.entry("T-2--PM-test--002", **contrabando))
        self.assert_sin_worktree("T-2--PM-test--002")

    @lento("setUp monta un repo git real (init y config)")
    def test_archivo_versionado_no_autoriza(self):
        """E1: auto_hospedado/self-hosted en scrum.toml versionado da False."""
        self.assertNotIn("SCRUM_SELF_HOSTED", os.environ)
        for nombre in ("scrum.toml", ".scrum.toml"):
            for clave in ("auto_hospedado", "auto-hospedado", "self-hosted", "self_hosted"):
                with self.subTest(archivo=nombre, clave=clave):
                    (self.project / nombre).write_text(
                        f'gestion = "{self.root.parent}"\n{clave} = true\n',
                        encoding="utf-8")
                    self.assertFalse(install.modo_auto_hospedado(str(self.project)))
        with self.subTest(archivo=".scrum.toml", clave="auto_hospedado entrecomillado"):
            (self.project / ".scrum.toml").write_text(
                f'gestion = "{self.root.parent}"\nauto_hospedado = "true"\n',
                encoding="utf-8")
            self.assertFalse(install.modo_auto_hospedado(str(self.project)))

    @lento("setUp monta un repo git real (init y config)")
    def test_ruta_windows_con_unidad_autoriza_checkout(self):
        """E4: el ":" de la unidad (C:\\) no parte la ruta; ese checkout da True."""
        proyecto = "C:\\Users\\equipo\\agent-relay"
        os.environ["SCRUM_SELF_HOSTED"] = proyecto
        self.assertTrue(install.modo_auto_hospedado(proyecto))
        self.assertFalse(install.modo_auto_hospedado(str(self.project)))
        # En lista con ";" las unidades tampoco se parten.
        otro = "D:\\Repos\\otro"
        os.environ["SCRUM_SELF_HOSTED"] = proyecto + ";" + otro
        self.assertTrue(install.modo_auto_hospedado(proyecto))
        self.assertTrue(install.modo_auto_hospedado(otro))

    @lento("prepare real: commits y push al origin del fixture antes del rechazo")
    def test_env_global_no_autoriza_fuera_del_checkout(self):
        """E2: "true" global da False; solo la ruta listada autoriza su checkout."""
        fuente = self.base / "fuente"
        fuente.mkdir()
        os.environ["SCRUM_SELF_HOSTED"] = "true"
        self.assertFalse(install.modo_auto_hospedado(str(self.project)))
        self.autorizar(fuente)
        self.assertFalse(install.modo_auto_hospedado(str(self.project)))
        self.assertTrue(install.modo_auto_hospedado(str(fuente)))
        os.environ["SCRUM_SELF_HOSTED"] = "true" + os.pathsep + str(fuente)
        self.assertFalse(install.modo_auto_hospedado(str(self.project)))
        self.assertTrue(install.modo_auto_hospedado(str(fuente)))
        # Nivel prepare: aun con "true" global el consumidor con stub ausente
        # se rechaza por la validación de stubs, no entra al modo auto-hospedado.
        os.environ["SCRUM_SELF_HOSTED"] = "true"
        self.init_repo(auto=False, fuentes=False)
        self.corre_git("rm", "-q", "scripts/gestion.py")
        self.corre_git("commit", "-qm", "Fixture sin stub")
        self.corre_git("push", "-q", "origin", "main")
        (self.project / "scripts" / "gestion.py").write_text(
            install.entries()["scripts/gestion.py"], encoding="utf-8")
        with self.assertRaisesRegex(ValueError, "commiteada en main"):
            dw_entrega.prepare(str(self.root), self.entry())
        self.assert_sin_worktree("T-1--PM-test--001")


if __name__ == "__main__":
    unittest.main()


class DeudaTRepetidaTest(unittest.TestCase):
    """r2: sobre la base el rojo debe fallar con mensaje claro, no con un error de import."""

    def test_entradas_t_borradas(self):
        nombre = Path(__file__).name
        frontera = Path(__file__).resolve().parents[3] / "frontera.txt"
        propias = [linea for linea in frontera.read_text(encoding="utf-8").splitlines()
                   if linea.startswith("T") and nombre in linea]
        self.assertFalse(
            propias,
            "sin el fix no existe 'integracion' en esta ruta: "
            f"la base aún tiene {len(propias)} entradas T de {nombre} en 'frontera.txt'",
        )
