"""AGENT-RELAY-DIR / ORG-ESTABLE: carpeta generada solo de lo versionado.

Tests unitarios: ni un proceso real. La gestión y el repo son temporales y se
pasan por parámetro (la suite aísla `gestion.raiz_gestion` del checkout).
Lo vivo de la gestión (líneas, foco, decisiones) NO entra en la fuente.
"""
import contextlib
import importlib.util
import io
import json
import sys
import tempfile
import tomllib
import unittest
from pathlib import Path

_TESTS = Path(__file__).resolve().parent
_SCRIPTS = _TESTS.parent
for _ruta in (_SCRIPTS, _TESTS):
    if str(_ruta) not in sys.path:
        sys.path.insert(0, str(_ruta))

import relay  # noqa: E402

_REPO_REAL = _SCRIPTS.parent
_CONFIG_ROLES = ('[roles.po]\nharness = "codex"\n'
                 '[roles.tecnica]\nharness = "claude"\n')


def _install_del_repo():
    """Carga `install.py` del repo bajo prueba, nunca el módulo ya en caché.

    El puente del cronómetro del gate precarga `install` desde la herramienta
    antes de que arranque la suite: `import install` devolvería esa copia
    vieja, sin las entradas de una línea, y el candado fallaría por una copia
    que no es la que entrega el ticket (G-780).
    """
    espec = importlib.util.spec_from_file_location(
        "install_bajo_prueba", _SCRIPTS / "install.py")
    modulo = importlib.util.module_from_spec(espec)
    espec.loader.exec_module(modulo)
    return modulo


class AgentRelayDirTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.base = Path(self.tmp.name)
        self.repo = self.base / "repo"
        self.gestion = self.base / "gestion"
        (self.repo / ".agent-relay").mkdir(parents=True)
        (self.gestion / "inbox" / ".lineas").mkdir(parents=True)
        (self.gestion / "focus" / "lines").mkdir(parents=True)
        (self.gestion / "decisiones").mkdir(parents=True)
        (self.repo / ".scrum.toml").write_text(
            f'gestion = "{self.gestion}"\ngate = "gate de prueba"\n',
            encoding="utf-8")
        (self.repo / ".agent-relay" / "proyecto.toml").write_text(
            _CONFIG_ROLES, encoding="utf-8")
        self.linea("ejecutable", "PM-ejecutable")
        (self.gestion / "focus" / "lines" / "ejecutable.md").write_text(
            "# Focus of line ejecutable\n\n## Objective\n\n"
            "> piloto en /Users/mcalzadilla/agent-relay con sesión ses_abc123 (M-3)\n",
            encoding="utf-8")
        (self.gestion / "decisiones" / "d.md").write_text(
            "# Una decisión vigente\n\nestado: vigente\n\nTexto M-1399.\n",
            encoding="utf-8")
        (self.gestion / "inbox" / "PM-ejecutable.md").write_text(
            "SECRETO_DEL_BUZON_QUE_NO_DEBE_SALIR\n", encoding="utf-8")
        self.cambios = relay.generar(self.repo)

    def tearDown(self):
        self.tmp.cleanup()

    def linea(self, nombre, pm, raiz=None):
        raiz = raiz or self.gestion
        (raiz / "inbox" / ".lineas" / f"{nombre}.json").write_text(
            json.dumps({"linea": nombre, "pm": pm,
                        "project": "/Users/mcalzadilla/agent-relay",
                        "sesion": "ses_privada_123"}),
            encoding="utf-8")

    def texto(self, nombre):
        return (self.repo / ".agent-relay" / nombre).read_text(encoding="utf-8")

    def test_genera_los_tres_archivos_y_completa_la_config(self):
        self.assertEqual(sorted(self.cambios),
                         ["FLUJO.md", "ORG.md", "README.md", "proyecto.toml"])
        for nombre in relay.ARCHIVOS_GENERADOS:
            self.assertTrue((self.repo / ".agent-relay" / nombre).is_file())
        datos = tomllib.loads(self.texto("proyecto.toml"))
        self.assertEqual(datos["gate"], "gate de prueba")
        self.assertEqual(datos["skill_min"], "0.10.0")

    def test_org_sale_de_lo_versionado_y_sin_datos_privados(self):
        org = self.texto("ORG.md")
        self.assertIn("claude", org)
        self.assertIn("PO", org)
        self.assertIn("PMs, líneas y decisiones vivas", org)
        self.assertNotIn("PM-ejecutable", org)
        self.assertNotIn("inbox/PM-ejecutable.md", org)
        self.assertNotIn("ejecutable", org)
        self.assertNotIn("Una decisión vigente", org)
        self.assertNotIn("SECRETO_DEL_BUZON_QUE_NO_DEBE_SALIR", org)
        self.assertNotIn("ses_privada_123", org)
        self.assertNotIn("ses_", org)
        self.assertNotIn("/Users/", org)

    def test_regeneracion_idempotente_mismo_hash(self):
        primero = relay.hash_archivos(self.repo)
        self.assertEqual(relay.generar(self.repo), [])
        self.assertEqual(relay.hash_archivos(self.repo), primero)
        self.assertTrue(relay.vigente(self.repo))

    # CANDADO 2 (reemplaza 1:1 a test_cambia_la_fuente_cambia_el_hash):
    # dos gestiones con líneas y decisiones distintas dan texto y hash iguales.
    def test_org_no_depende_de_la_gestion(self):
        otro = self.base / "repo2"
        otra_gestion = self.base / "gestion2"
        (otro / ".agent-relay").mkdir(parents=True)
        (otra_gestion / "inbox" / ".lineas").mkdir(parents=True)
        (otra_gestion / "decisiones").mkdir(parents=True)
        (otro / ".scrum.toml").write_text(
            f'gestion = "{otra_gestion}"\ngate = "gate de prueba"\n',
            encoding="utf-8")
        (otro / ".agent-relay" / "proyecto.toml").write_text(
            _CONFIG_ROLES, encoding="utf-8")
        self.linea("urgencias", "PM-urgencias", raiz=otra_gestion)
        (otra_gestion / "decisiones" / "otra.md").write_text(
            "# Otra decisión vigente\n\nestado: vigente\n\nTexto M-2000.\n",
            encoding="utf-8")
        self.assertEqual(relay.contenidos(otro), relay.contenidos(self.repo))
        self.assertEqual(relay.hash_fuente(otro), relay.hash_fuente(self.repo))

    # CANDADO 3: lo commiteado está al día con la fuente del repo real.
    def test_lo_commiteado_esta_al_dia(self):
        versionados = {nombre: (_REPO_REAL / ".agent-relay" / nombre).read_text(
            encoding="utf-8") for nombre in relay.ARCHIVOS_GENERADOS}
        self.assertEqual(relay.contenidos(_REPO_REAL), versionados)
        self.assertEqual(relay.hash_archivos(_REPO_REAL),
                         relay.hash_fuente(_REPO_REAL))

    # CANDADO 4: abrir una línea en la gestión no invalida el hash registrado.
    def test_registrar_tras_abrir_una_linea(self):
        previo = relay.exigir_hash(self.repo)
        self.linea("urgencias", "PM-urgencias")
        self.assertEqual(relay.exigir_hash(self.repo, previo), previo)

    def test_registrar_rechaza_sin_carpeta_y_con_hash_viejo(self):
        actual = relay.exigir_hash(self.repo)
        self.assertEqual(relay.exigir_hash(self.repo, actual), actual)
        with self.assertRaisesRegex(ValueError, "hash viejo"):
            relay.exigir_hash(self.repo, "viejazo")
        (self.repo / ".agent-relay" / "ORG.md").unlink()
        with self.assertRaisesRegex(ValueError, "sin `.agent-relay/` vigente"):
            relay.exigir_hash(self.repo)

    def test_cli_registrar_rechaza_hash_viejo_con_los_tres_pasos(self):
        err = io.StringIO()
        with contextlib.redirect_stderr(err):
            rc = relay.main(["registrar", "--rol", "po", "--hash", "viejazo",
                             str(self.repo)])
        self.assertEqual(rc, 1)
        self.assertIn("1)", err.getvalue())
        self.assertIn("2)", err.getvalue())
        self.assertIn("3)", err.getvalue())

    def test_entradas_por_harness_son_una_linea_al_readme(self):
        entries = _install_del_repo().entries()
        for ruta in ("AGENTS.md", "CLAUDE.md", ".opencode/plugin/agent-relay.js"):
            self.assertIn(ruta, entries)
            self.assertEqual(len(entries[ruta].splitlines()), 1)
            self.assertIn(".agent-relay/README.md", entries[ruta])


if __name__ == "__main__":
    unittest.main()
