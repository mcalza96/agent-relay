#!/usr/bin/env python3
"""CHECKOUT-AL-DIA: el checkout principal avanza con la sincronización de la skill.

Candados deterministas con git real en repos temporales (un bare como origin,
sin red y sin tocar el registro ni la skill del dueño): remoto adelantado con
checkout limpio, cambio con seguimiento, sin seguimiento sin choque y main
divergente. El avance pasa por `dw.nucleo._traer_main` (fetch + `_avanzar_main`),
el mismo punto que ya usan `mergear`/`cerrar`; aquí no se copia esa lógica.
"""
import os
import subprocess
import sys
import tempfile
import unittest
from unittest import mock

HERE = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))

import sweep.sweep as barrido  # noqa: E402
import core.projects as proyectos  # noqa: E402
import repo_base  # noqa: E402
import sweep.skill_sync as skill_al_dia  # noqa: E402
import wakeup.wake_loop as wake_nucleo  # noqa: E402
from integracion import integracion  # noqa: E402
from worktree_fixture import lento  # noqa: E402

PREFIJO = "checkout-al-dia:"


@integracion
@lento('git real: repos temporales con bare como origin y checkout de main')
class CheckoutAlDiaTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.tmp_plantilla = tempfile.TemporaryDirectory(prefix="checkout-al-dia-plantilla-")
        base = cls.tmp_plantilla.name
        origin = os.path.join(base, "origin.git")
        proj = os.path.join(base, "proj")
        subprocess.run(["git", "init", "--bare", "-q", origin],
                       check=True, capture_output=True)
        subprocess.run(["git", "--git-dir", origin, "symbolic-ref",
                        "HEAD", "refs/heads/main"], check=True, capture_output=True)
        subprocess.run(["git", "init", "-q", "-b", "main", proj],
                       check=True, capture_output=True)
        subprocess.run(["git", "-C", proj, "config", "user.name", "t"],
                       check=True, capture_output=True)
        subprocess.run(["git", "-C", proj, "config", "user.email", "t@t"],
                       check=True, capture_output=True)
        with open(os.path.join(proj, "app.txt"), "w", encoding="utf-8") as f:
            f.write("base\n")
        subprocess.run(["git", "-C", proj, "add", "app.txt"],
                       check=True, capture_output=True)
        subprocess.run(["git", "-C", proj, "commit", "-qm", "base"],
                       check=True, capture_output=True)
        subprocess.run(["git", "-C", proj, "remote", "add", "origin", origin],
                       check=True, capture_output=True)
        subprocess.run(["git", "-C", proj, "push", "-q", "-u", "origin", "main"],
                       check=True, capture_output=True)
        cls.tpl_base_sha = subprocess.run(
            ["git", "-C", proj, "rev-parse", "HEAD"],
            check=True, capture_output=True, text=True).stdout.strip()
        cls.tpl_origin = origin
        cls.tpl_proj = proj

    @classmethod
    def tearDownClass(cls):
        cls.tmp_plantilla.cleanup()

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        base = self.tmp.name
        self.proj = os.path.join(base, "proj")
        self.origin = os.path.join(base, "origin.git")
        repo_base.clonar(self.origin, origen=self.tpl_origin)
        repo_base.clonar(self.proj, origen=self.tpl_proj)
        repo_base.configurar_remote(self.proj, self.origin)
        self.casa = os.path.join(base, "casa")
        self.ges = os.path.join(base, "gestion")
        self.root = os.path.join(self.ges, "inbox")
        os.makedirs(self.root)
        os.makedirs(self.casa)
        self.base_sha = self.tpl_base_sha

        proyectos.registrar(self.proj, self.ges, casa=self.casa)
        self.assertIn(os.path.realpath(self.proj), proyectos.leer(casa=self.casa))
        # La skill instalada no se toca: este ticket solo mira el checkout.
        parche = mock.patch.object(skill_al_dia, "sincronizar", return_value=None)
        parche.start()
        self.addCleanup(parche.stop)

    def git(self, cwd, *args):
        return subprocess.run(["git", "-C", cwd, *args], check=True,
                              capture_output=True, text=True).stdout.strip()

    def _escribir(self, nombre, texto, anexar=False):
        modo = "a" if anexar else "w"
        with open(os.path.join(self.proj, nombre), modo, encoding="utf-8") as f:
            f.write(texto)

    def head(self):
        return self.git(self.proj, "rev-parse", "HEAD")

    def _subir_commit(self, texto):
        """Deja origin/main adelantado y el checkout en el SHA anterior."""
        self._escribir("app.txt", texto + "\n")
        self.git(self.proj, "add", "app.txt")
        self.git(self.proj, "commit", "-qm", texto)
        nuevo = self.head()
        self.git(self.proj, "push", "-q", "origin", "main")
        self.git(self.proj, "reset", "--hard", "-q", self.base_sha)
        self.assertEqual(self.head(), self.base_sha)
        return nuevo

    def _pasada(self):
        return barrido._sincronizar_skill(self.root, self.proj, casa=self.casa)

    def _avisos(self, salidas):
        return [s for s in salidas if s.startswith(PREFIJO)]

    # -- candado 1: remoto adelantado + checkout limpio -> HEAD = remoto ------

    def test_remoto_adelantado_y_checkout_limpio_head_igual_al_remoto(self):
        remoto = self._subir_commit("del remoto")
        self.assertEqual(self._pasada(), [])
        self.assertEqual(self.head(), remoto)

    # -- candado 2: cambio con seguimiento -> no se toca + aviso -------------

    def test_cambio_con_seguimiento_no_se_toca_y_avisa_una_vez(self):
        remoto = self._subir_commit("del remoto")
        self._escribir("app.txt", "cambio local\n", anexar=True)
        enviados = []
        with mock.patch.object(
                barrido.ruteo, "enviar",
                side_effect=lambda root, clase, de, texto: enviados.append((clase, de, texto))) as enviar:
            salidas = self._pasada()
        self.assertEqual(self.head(), self.base_sha)
        self.assertNotEqual(self.head(), remoto)
        avisos = self._avisos(salidas)
        self.assertEqual(len(avisos), 1, salidas)
        self.assertIn("cambios", avisos[0])
        self.assertIn("checkout", avisos[0])
        enviar.assert_called_once()
        self.assertEqual(enviados[0][:2], ("decision", "barrido"))
        self.assertIn("trabado", enviados[0][2])

    # -- candado 3: sin seguimiento sin choque -> avanza igual --------------

    def test_sin_seguimiento_sin_choque_avanza_igual(self):
        remoto = self._subir_commit("del remoto")
        self._escribir("notas.txt", "nota local\n")
        self.assertEqual(self._pasada(), [])
        self.assertEqual(self.head(), remoto)
        self.assertTrue(os.path.isfile(os.path.join(self.proj, "notas.txt")))

    # -- criterio 2: main divergente -> no se reescribe historia -------------

    def _commit_local(self, texto):
        self._escribir("app.txt", texto)
        self.git(self.proj, "add", "app.txt")
        self.git(self.proj, "commit", "-qm", texto)
        return self.head()

    def _subir_commit_desde_clon(self):
        otro = os.path.join(self.tmp.name, "otro")
        self.git(self.tmp.name, "clone", "-q", self.origin, "otro")
        self.git(otro, "config", "user.name", "t")
        self.git(otro, "config", "user.email", "t@t")
        with open(os.path.join(otro, "otro.txt"), "w", encoding="utf-8") as f:
            f.write("otro\n")
        self.git(otro, "add", "otro.txt")
        self.git(otro, "commit", "-qm", "otro")
        self.git(otro, "push", "-q", "origin", "main")

    def test_main_divergente_no_se_toca_y_deja_aviso(self):
        local = self._commit_local("local\n")
        self._subir_commit_desde_clon()

        enviados = []
        with mock.patch.object(
                barrido.ruteo, "enviar",
                side_effect=lambda root, clase, de, texto: enviados.append((clase, de, texto))):
            avisos = self._avisos(self._pasada())
        self.assertEqual(self.head(), local)
        self.assertEqual(len(avisos), 1, avisos)
        self.assertIn("diverge", avisos[0])
        self.assertEqual(len(enviados), 1, enviados)
        self.assertIn("diverge", enviados[0][2])
        self.assertIn("commits detrás de origin/main", enviados[0][2])

    # -- CHECKOUT-TRABADO-AVISA: dedup por causa y borrado de marca -----------

    def _staged(self, texto):
        self._escribir("app.txt", texto + "\n", anexar=True)
        self.git(self.proj, "add", "app.txt")

    def _reset(self):
        self.git(self.proj, "reset", "--hard", "-q", self.base_sha)

    def _cached(self):
        return self.git(self.proj, "diff", "--cached")

    def test_trabado_avisa_una_vez_y_la_segunda_pasada_no_repite(self):
        remoto = self._subir_commit("del remoto")
        self._staged("cambio staged")
        antes = self._cached()
        enviados = []
        with mock.patch.object(
                barrido.ruteo, "enviar",
                side_effect=lambda root, clase, de, texto: enviados.append((clase, de, texto))):
            primera = self._pasada()
            segunda = self._pasada()

        self.assertEqual(len(enviados), 1, enviados)
        clase, de, texto = enviados[0]
        self.assertEqual((clase, de), ("decision", "barrido"))
        self.assertTrue(texto.startswith("[decisión]"), texto)
        self.assertIn(self.proj, texto)
        self.assertIn("trabado", texto)
        self.assertIn("commits detrás de origin/main", texto)
        self.assertIn("git diff / git diff --cached", texto)
        self.assertIn("respáldalos y sincroniza; nunca stash", texto)
        self.assertEqual(len(self._avisos(primera)), 1, primera)  # línea del log se conserva
        self.assertEqual(len(self._avisos(segunda)), 1, segunda)
        self.assertEqual(self.head(), self.base_sha)
        self.assertNotEqual(self.head(), remoto)
        self.assertEqual(self._cached(), antes)
        self.assertTrue(os.path.isfile(os.path.join(self.root, barrido._CHECKOUT_AVISO)))

    def test_causa_cambia_reavisa(self):
        self._subir_commit("del remoto")
        self._staged("cambio staged")
        enviados = []
        with mock.patch.object(
                barrido.ruteo, "enviar",
                side_effect=lambda root, clase, de, texto: enviados.append((clase, de, texto))):
            self._pasada()
            self._reset()
            self._commit_local("local\n")
            self._subir_commit_desde_clon()
            self._pasada()
        self.assertEqual(len(enviados), 2, enviados)
        self.assertIn("cambios", enviados[0][2])
        self.assertIn("diverge", enviados[1][2])

    def test_checkout_limpio_avanza_y_borra_la_marca(self):
        remoto = self._subir_commit("del remoto")
        self._staged("cambio staged")
        marca = os.path.join(self.root, barrido._CHECKOUT_AVISO)
        with mock.patch.object(barrido.ruteo, "enviar", return_value=None):
            self._pasada()
        self.assertTrue(os.path.isfile(marca))

        self._reset()
        self.assertEqual(self._pasada(), [])
        self.assertFalse(os.path.exists(marca))
        self.assertEqual(self.head(), remoto)

    # -- enganche: corre en la misma pasada que sincroniza la skill ---------

    def test_barrer_llama_al_punto_unico_con_el_repo_de_la_pasada(self):
        parches = [
            mock.patch.object(wake_nucleo, "repo_arg", side_effect=lambda p: p),
            mock.patch.object(wake_nucleo, "mailbox_root", return_value=self.root),
            mock.patch.object(barrido.pm_sessions, "registry", return_value={}),
            mock.patch.object(barrido, "verificar_harnesses", return_value=[]),
            mock.patch.object(barrido.motor, "despertar", return_value=None),
            mock.patch.object(barrido, "_avisar_restos", return_value=[]),
            mock.patch.object(barrido, "_commitear_pendiente", return_value=[]),
            mock.patch.object(barrido, "check_y_archivar", return_value=[]),
        ]
        for parche in parches:
            parche.start()
            self.addCleanup(parche.stop)
        with mock.patch.object(barrido, "_avanzar_checkout_registrado",
                               return_value=[]) as avanzar:
            barrido.barrer(self.proj)
        avanzar.assert_called_once_with(self.proj, casa=None)


if __name__ == "__main__":
    unittest.main()
