#!/usr/bin/env python3
"""Candados FONDO-PLIST-AL-DIA: el plist instalado sigue a la skill.

`reconciliar_fondo` compara el plist instalado contra el texto que genera
esta skill, usando el python y el PATH del propio plist instalado. Si está
al día no escribe ni carga; si difiere (o no hay plist) reinstala con el
fail-closed de FONDO-SOLO-SKILL intacto. El enganche en `verificar` lanza
el reconciliador en un proceso nuevo y desacoplado tras un avance exitoso.

Todo con `agentes` temporales y dobles de `ejecuta`/`reconciliar`: nunca se
toca `~/Library/LaunchAgents` ni se llama a launchctl de verdad (D-53).
"""
import os
import plistlib
import sys
import tempfile
import unittest
from unittest import mock

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.join(HERE, ".."))
sys.path.insert(0, HERE)
import proyectos  # noqa: E402
import skill_al_dia  # noqa: E402

VIEJO = "a" * 40
NUEVO = "f" * 40


class ReconciliarFondoTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.casa = os.path.join(self.tmp.name, "casa")
        self.agentes = os.path.join(self.tmp.name, "LaunchAgents")
        os.makedirs(self.agentes)
        self.destino = os.path.join(self.agentes, proyectos.ETIQUETA_FONDO + ".plist")

    def tearDown(self):
        self.tmp.cleanup()

    def _escribe_plist(self, texto):
        with open(self.destino, "w", encoding="utf-8") as f:
            f.write(texto)

    def _texto(self, python="/otro/python", path="/otro/bin:/usr/bin"):
        """Texto canónico con python y PATH explícitos (no los del proceso)."""
        return proyectos.texto_plist_fondo(
            python=python, casa=self.casa,
            entorno={"PATH": path, "SCRUM_SELF_HOSTED": "1"}, path=path)

    # -- candado 1: plist con StartInterval (producción) -> reinstala --------

    def test_plist_con_start_interval_se_reinstala(self):
        texto = self._texto().replace(
            "\t<key>RunAtLoad</key>\n\t<true/>",
            "\t<key>RunAtLoad</key>\n\t<true/>\n"
            "\t<key>StartInterval</key>\n\t<integer>120</integer>")
        self._escribe_plist(texto)
        llamadas = []
        self.assertEqual(
            proyectos.reconciliar_fondo(
                agentes=self.agentes, ejecuta=llamadas.append, casa=self.casa),
            "reinstalado")
        self.assertEqual(
            llamadas,
            [["launchctl", "unload", "-w", self.destino],
             ["launchctl", "load", "-w", self.destino]])
        with open(self.destino, "rb") as f:
            datos = plistlib.load(f)
        self.assertNotIn("StartInterval", datos)
        self.assertEqual(datos["ProgramArguments"][0], sys.executable)

    # -- candado 2: plist al día -> "al día" sin escribir ni ejecutar -------

    def test_plist_al_dia_no_escribe_ni_ejecuta_con_otro_path_y_python(self):
        self._escribe_plist(self._texto())
        antes = os.stat(self.destino).st_mtime_ns
        llamadas = []
        with mock.patch.dict(os.environ, {"PATH": "/distinto/bin"}), \
                mock.patch.object(sys, "executable", "/distinto/python"):
            resultado = proyectos.reconciliar_fondo(
                agentes=self.agentes, ejecuta=llamadas.append, casa=self.casa)
        self.assertEqual(resultado, "al día")
        self.assertEqual(llamadas, [])
        self.assertEqual(os.stat(self.destino).st_mtime_ns, antes)

    # -- candado 3: enganche único en verificar tras avanzar ----------------

    def _git(self, atras=1, falla=False):
        head = {"actual": VIEJO}

        def git(skill, *args):
            a = list(args)
            if a == ["rev-parse", "--git-dir"]:
                return ".git"
            if a == ["rev-parse", skill_al_dia.REMOTO]:
                return NUEVO
            if a == ["rev-parse", "HEAD"]:
                return head["actual"]
            if a == ["rev-parse", "--abbrev-ref", "HEAD"]:
                return "main"
            if a == ["status", "--porcelain"]:
                return ""
            if a[:2] == ["rev-list", "--count"]:
                return "1" if (atras and a[2] == VIEJO + ".." + NUEVO) else "0"
            if a[:2] == ["merge", "--ff-only"]:
                if falla:
                    raise ValueError("merge rechazado")
                head["actual"] = NUEVO
                return "ok"
            if a[:2] == ["diff", "--name-only"]:
                return ""
            raise AssertionError("git inesperado: %r" % (a,))

        return git

    def _llama_verificar(self, recon, **kw):
        skill_al_dia.verificar(
            git=self._git(**kw), skill="/skill-instalada",
            enviar=lambda raiz, to, texto: None,
            raiz_buzon=self.tmp.name, en_binario=False,
            reconciliar=recon.append)

    def test_avanzar_llama_al_reconciliador_una_vez_con_el_argv_de_la_skill(self):
        recon = []
        self.assertIsNone(self._llama_verificar(recon))
        self.assertEqual(len(recon), 1)
        argv = recon[0]
        self.assertEqual(argv[-1], "reconciliar")
        self.assertEqual(os.path.basename(argv[1]), "proyectos.py")
        self.assertEqual(argv[1], os.path.join("/skill-instalada", "scripts",
                                               "proyectos.py"))
        self.assertEqual(argv[0], sys.executable)

    def test_sin_atras_o_con_avance_fallido_no_llama_al_reconciliador(self):
        recon = []
        self._llama_verificar(recon, atras=0)
        self._llama_verificar(recon, falla=True)
        self.assertEqual(recon, [])

    # -- candado 4: lo verde sigue (instala_fondo no cambia) ----------------

    def test_instala_fondo_sigue_haciendo_unload_y_load_siempre(self):
        self._escribe_plist(self._texto())
        llamadas = []
        proyectos.instala_fondo(agentes=self.agentes,
                                ejecuta=llamadas.append, casa=self.casa)
        self.assertEqual(
            llamadas,
            [["launchctl", "unload", "-w", self.destino],
             ["launchctl", "load", "-w", self.destino]])

    def test_sin_plist_reinstala_con_fail_closed_intacto(self):
        llamadas = []
        self.assertEqual(
            proyectos.reconciliar_fondo(
                agentes=self.agentes, ejecuta=llamadas.append, casa=self.casa),
            "reinstalado")
        self.assertEqual(
            llamadas,
            [["launchctl", "unload", "-w", self.destino],
             ["launchctl", "load", "-w", self.destino]])
        self.assertTrue(os.path.exists(self.destino))


if __name__ == "__main__":
    unittest.main()
