"""AGENT-RELAY-DIR / ORG-ESTABLE: carpeta generada solo de lo versionado.

Tests unitarios: ni un proceso real. La gestión y el repo son temporales y se
pasan por parámetro (la suite aísla `gestion.raiz_gestion` del checkout).
Lo vivo de la gestión (líneas, foco, decisiones) NO entra en la fuente.
"""
from core.paths import fuente  # noqa: E402
import contextlib
import importlib
import importlib.util
import io
import json
import os
import sys
import tempfile
import tomllib
import unittest
from pathlib import Path
from unittest import mock

_TESTS = Path(__file__).resolve().parents[2]
_SCRIPTS = _TESTS.parent

import cli.relay as relay  # noqa: E402
from core.paths import script  # noqa: E402 -- fuente del módulo movido
from config_fixture import config_local  # CONFIG-FIXTURES: helper único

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
        "install_bajo_prueba", script("install"))
    modulo = importlib.util.module_from_spec(espec)
    espec.loader.exec_module(modulo)
    return modulo


class AgentRelayDirTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.base = Path(self.tmp.name)
        self.repo = self.base / "repo"
        self.gestion = self.base / "gestion"
        (self.repo / ".agent-relay").mkdir(parents=True, exist_ok=True)
        (self.gestion / "inbox" / ".lineas").mkdir(parents=True)
        (self.gestion / "focus" / "lines").mkdir(parents=True)
        (self.gestion / "decisiones").mkdir(parents=True)
        config_local(self.repo).write_text(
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
        (otro / ".agent-relay").mkdir(parents=True, exist_ok=True)
        (otra_gestion / "inbox" / ".lineas").mkdir(parents=True)
        (otra_gestion / "decisiones").mkdir(parents=True)
        config_local(otro).write_text(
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

    # CANDADOS ENTRADA-CONTIENE-PUNTERO (nivel install, sin git ni sesión).
    def _proyecto_de_entradas(self, nombre, agentes=None, claude=None):
        inst = _install_del_repo()
        proyecto = self.base / nombre
        proyecto.mkdir()
        for nombre_archivo, texto in (("AGENTS.md", agentes), ("CLAUDE.md", claude)):
            if texto is not None:
                (proyecto / nombre_archivo).write_text(texto, encoding="utf-8")
        return inst, proyecto

    @staticmethod
    def _ajeno(n=33, final=""):
        return "".join(f"línea ajena {i}\n" for i in range(n)) + final

    def test_candado_1_puntero_con_contenido_propio_pasa_check(self):
        inst, p = self._proyecto_de_entradas("c1")
        (p / "AGENTS.md").write_text(self._ajeno(final=inst.PUNTERO), encoding="utf-8")
        (p / "CLAUDE.md").write_text(self._ajeno(3) + inst.PUNTERO, encoding="utf-8")
        original = (p / "AGENTS.md").read_text(encoding="utf-8")
        self.assertEqual(inst.install(p), [])  # crea el resto; no toca lo ajeno
        self.assertEqual((p / "AGENTS.md").read_text(encoding="utf-8"), original)
        self.assertEqual(inst.install(p, check=True), [])

    def test_candado_2_sin_puntero_falla_check(self):
        inst, p = self._proyecto_de_entradas("c2")
        inst.install(p)  # crea el resto con entradas canónicas
        casi = self._ajeno(final="Ver .agent-relay/README.md sin el resto\n")
        (p / "AGENTS.md").write_text(casi, encoding="utf-8")
        self.assertIn("AGENTS.md", inst.install(p, check=True))
        self.assertFalse(inst.entrada_vigente("AGENTS.md", casi, inst.PUNTERO))

    def test_candado_3_agrega_puntero_sin_borrar_y_es_idempotente(self):
        inst, p = self._proyecto_de_entradas("c3")
        original = self._ajeno()
        (p / "AGENTS.md").write_text(original, encoding="utf-8")
        self.assertNotIn("AGENTS.md", inst.install(p))
        final = (p / "AGENTS.md").read_text(encoding="utf-8")
        self.assertTrue(final.startswith(original))
        self.assertIn("\n\n" + inst.PUNTERO, final)
        self.assertTrue(final.endswith(inst.PUNTERO))
        self.assertEqual(final.count(inst.PUNTERO.strip()), 1)
        inst.install(p)
        self.assertEqual((p / "AGENTS.md").read_text(encoding="utf-8"), final)
        (p / "AGENTS.md").write_text(original, encoding="utf-8")
        inst.install(p, replace=True)
        self.assertTrue((p / "AGENTS.md").read_text(encoding="utf-8").startswith(original))

    def test_candado_4_generado_alterado_sigue_fallando(self):
        inst, p = self._proyecto_de_entradas("c4")
        inst.install(p)
        plugin = ".opencode/plugin/agent-relay.js"
        ruta = p / plugin
        ruta.write_text(ruta.read_text() + inst.PUNTERO + "// código ajeno\n", encoding="utf-8")
        self.assertIn(plugin, inst.install(p, check=True))
        stub = "scripts/inbox.py"  # stub generado en el proyecto consumidor
        ruta = p / stub
        ruta.write_text(ruta.read_text() + "# ajeno\n", encoding="utf-8")
        self.assertIn(stub, inst.install(p, check=True))

    def test_candado_6_un_solo_punto_de_comparacion(self):
        for relativo in (script("install"), "worktree/delivery.py"):
            texto = (_SCRIPTS / relativo).read_text(encoding="utf-8")
            self.assertNotIn("old == content", texto, relativo)
            self.assertNotIn("!= expected.strip()", texto, relativo)

    def _validar_con_blob(self, inst, proyecto, cambios=None, fuentes=None, auto=False):
        """Blob de main simulado: canónico salvo lo que el caso cambia (sin git)."""
        from worktree import delivery as dw_entrega
        canonico = inst.entries()
        cambios, fuentes = cambios or {}, fuentes or {}

        def blob(project, ref, relative):
            if relative.startswith("scripts/") and relative[8:] in fuentes:
                return fuentes[relative[8:]].strip()
            return cambios.get(relative, canonico.get(relative, "")).strip()

        with mock.patch.object(dw_entrega, "_blob", side_effect=blob):
            if auto:
                dw_entrega._validar_base_auto_hospedada(str(proyecto), "HEAD", "HEAD")
            else:
                dw_entrega._validar_base_consumidor(str(proyecto), "HEAD")

    def test_candado_1_base_acepta_contenido_propio_con_puntero(self):
        inst, p = self._proyecto_de_entradas("c1b")
        inst.install(p)
        ajeno = self._ajeno(final=inst.PUNTERO)
        (p / "AGENTS.md").write_text(ajeno, encoding="utf-8")
        self.assertEqual(inst.install(p, check=True), [])
        self._validar_con_blob(inst, p, {"AGENTS.md": ajeno})

    def test_candado_2_base_sin_puntero_lanza(self):
        inst, p = self._proyecto_de_entradas("c2b")
        inst.install(p)
        casi = self._ajeno(final="Ver .agent-relay/README.md sin el resto\n")
        (p / "AGENTS.md").write_text(casi, encoding="utf-8")
        self.assertIn("AGENTS.md", inst.install(p, check=True))
        with self.assertRaisesRegex(ValueError, "entrada canónica"):
            self._validar_con_blob(inst, p, {"AGENTS.md": casi})

    def test_candado_4_base_rechaza_generado_con_puntero_y_codigo(self):
        inst, p = self._proyecto_de_entradas("c4b")
        inst.install(p)
        plugin = ".opencode/plugin/agent-relay.js"
        alterado = inst.entries()[plugin] + inst.PUNTERO + "// código ajeno\n"
        (p / plugin).write_text(alterado, encoding="utf-8")
        self.assertIn(plugin, inst.install(p, check=True))
        with self.assertRaisesRegex(ValueError, "entrada canónica"):
            self._validar_con_blob(inst, p, {plugin: alterado})

    def test_candado_5_base_auto_hospedada_acepta_contenido_propio(self):
        inst, p = self._proyecto_de_entradas("c5")
        inst.install(p)
        ajeno = self._ajeno(final=inst.PUNTERO)
        (p / "AGENTS.md").write_text(ajeno, encoding="utf-8")
        self.assertTrue(inst.entrada_vigente("AGENTS.md", ajeno, inst.PUNTERO))
        # Puentes retirados: la fuente real vive en su paquete (`ruta_fuente`).
        from core import installation
        fuentes = {installation.ruta_fuente(name)[len("scripts/"):]: fuente(name).read_text(encoding="utf-8")
                   for name in inst.MODULOS_FUENTE}
        for nombre, texto in fuentes.items():
            (p / "scripts" / nombre).parent.mkdir(parents=True, exist_ok=True)
            (p / "scripts" / nombre).write_text(texto, encoding="utf-8")
        previos = {c: os.environ.get(c) for c in ("SCRUM_SELF_HOSTED", "SCRUM_SKILL")}
        os.environ["SCRUM_SELF_HOSTED"] = str(p.resolve())
        os.environ["SCRUM_SKILL"] = str(_SCRIPTS.parent)
        try:
            self._validar_con_blob(inst, p, {"AGENTS.md": ajeno}, fuentes=fuentes, auto=True)
        finally:
            for clave, valor in previos.items():
                if valor is None:
                    os.environ.pop(clave, None)
                else:
                    os.environ[clave] = valor


class MovimientoDist(unittest.TestCase):
    """Detector del movimiento a `dist/`: sin él, la carpeta no existe."""

    def test_dist_existe_y_puentes_son_los_modulos_nuevos(self):
        self.assertTrue((_SCRIPTS / "dist").is_dir())
        pares = (("publicar", "dist.publish"), ("build", "dist.build"),
                 ("update", "dist.update"), ("install", "dist.install"))
        for viejo, nuevo in pares:
            self.assertIs(importlib.import_module(viejo),
                          importlib.import_module(nuevo), f"{viejo} -> {nuevo}")


if __name__ == "__main__":
    unittest.main()
