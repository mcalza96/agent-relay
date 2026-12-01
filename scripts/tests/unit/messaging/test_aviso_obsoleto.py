"""AVISO-OBSOLETO-SE-CIERRA: el recordatorio de un hecho ya resuelto no se envía.

Los casos de decisión usan dobles: ni red, ni cliente, ni git real. El R5 añade
un caso con git real: `_es_ancestro` debe leer la ref de `core/main.py` (donde
se llama `REMOTO`, no `REMOTE`) o el cierre por sha nunca se dispara.
"""

import subprocess
import tempfile
import unittest
from pathlib import Path
from unittest import mock

from tests.integracion import integracion  # noqa: E402
from tests.worktree_fixture import lento  # noqa: E402
from messaging import resuelto  # noqa: E402


class Mensaje:
    """Doble mínimo del mensaje de un buzón."""

    def __init__(self, texto, mid="M-1", unread=True):
        self.id = mid
        self.text = texto
        self.unread = unread


class AvisoObsoletoTest(unittest.TestCase):
    def setUp(self):
        self.root = "/tmp/buzon-aviso-obsoleto"
        self.buzon = "PM-calidad"

    def revisar(self, texto, mid="M-1", marcar=True):
        return resuelto.revisar(self.root, [(self.buzon, Mensaje(texto, mid))],
                                marcar=marcar)

    # --- resuelto: no se envía y el original queda con la nota ---

    @mock.patch.object(resuelto, "_marcar")
    @mock.patch.object(resuelto, "_pr_estado", return_value="MERGED")
    def test_pr_mergeada_no_se_envia_y_deja_nota(self, pr, marcar):
        vigentes, resueltos = self.revisar("[aviso] PR lista [pr:owner/repo#256@abc1234]")
        self.assertEqual(vigentes, [])
        self.assertEqual(len(resueltos), 1)
        self.assertIn("PR owner/repo#256 merged", resueltos[0][2])
        marcar.assert_called_once_with(self.root, self.buzon, mock.ANY, resueltos[0][2])

    @mock.patch.object(resuelto, "_marcar")
    @mock.patch.object(resuelto, "_es_ancestro", return_value=True)
    def test_sha_en_main_no_se_envia_y_deja_nota(self, ancestro, marcar):
        vigentes, resueltos = self.revisar("[aviso] revisa el sha abc1234")
        self.assertEqual(vigentes, [])
        self.assertEqual(len(resueltos), 1)
        self.assertIn("abc1234", resueltos[0][2])
        self.assertIn("origin/main", resueltos[0][2])
        marcar.assert_called_once_with(self.root, self.buzon, mock.ANY, resueltos[0][2])

    @mock.patch.object(resuelto, "_marcar")
    @mock.patch.object(resuelto, "_estado_ticket", return_value="closed")
    def test_ticket_cerrado_no_se_envia_y_deja_nota(self, estado, marcar):
        vigentes, resueltos = self.revisar("[aviso] sigue AVISO-25 pendiente")
        self.assertEqual(vigentes, [])
        self.assertEqual(len(resueltos), 1)
        self.assertIn("ticket AVISO-25 closed", resueltos[0][2])
        marcar.assert_called_once_with(self.root, self.buzon, mock.ANY, resueltos[0][2])

    @mock.patch("inbox.ack")
    @mock.patch.object(resuelto, "_pr_estado", return_value="MERGED")
    def test_la_nota_es_resuelto_evidencia_en_el_original(self, pr, ack):
        self.revisar("[aviso] PR [pr:owner/repo#256]")
        self.assertEqual(ack.call_count, 1)
        self.assertEqual(ack.call_args.args[1], self.buzon)
        nota = ack.call_args.kwargs["when"]
        self.assertTrue(nota.startswith("resuelto: "), nota)

    # --- vigente: se envía ---

    @mock.patch.object(resuelto, "_marcar")
    @mock.patch.object(resuelto, "_pr_estado", return_value="OPEN")
    def test_pr_abierta_se_envia(self, pr, marcar):
        vigentes, resueltos = self.revisar("[aviso] PR [pr:owner/repo#256]")
        self.assertEqual(len(vigentes), 1)
        self.assertEqual(resueltos, [])
        marcar.assert_not_called()

    @mock.patch.object(resuelto, "_marcar")
    @mock.patch.object(resuelto, "_es_ancestro", return_value=False)
    def test_sha_fuera_de_main_se_envia(self, ancestro, marcar):
        vigentes, resueltos = self.revisar("[aviso] revisa sha abc1234")
        self.assertEqual(len(vigentes), 1)
        self.assertEqual(resueltos, [])
        marcar.assert_not_called()

    @mock.patch.object(resuelto, "_marcar")
    @mock.patch.object(resuelto, "_estado_ticket", return_value="open")
    def test_ticket_abierto_se_envia(self, estado, marcar):
        vigentes, resueltos = self.revisar("[aviso] sigue AVISO-25")
        self.assertEqual(len(vigentes), 1)
        self.assertEqual(resueltos, [])
        marcar.assert_not_called()

    # --- R2 (3): un hexadecimal suelto no es sha ---

    @mock.patch.object(resuelto, "_marcar")
    @mock.patch.object(resuelto, "_es_ancestro", return_value=True)
    def test_numero_o_palabra_hex_suelta_no_es_sha(self, ancestro, marcar):
        for texto in ("[aviso] revisa abc1234 sin etiqueta",
                      "[aviso] paso el número 1234567"):
            with self.subTest(texto=texto):
                vigentes, resueltos = self.revisar(texto)
                self.assertEqual(len(vigentes), 1)
                self.assertEqual(resueltos, [])
        ancestro.assert_not_called()  # nunca se consultó como sha
        marcar.assert_not_called()

    # --- R2 (2): una sola consulta de PR por pasada ---

    @mock.patch.object(resuelto, "_marcar")
    @mock.patch.object(resuelto, "_pr_estado", return_value="MERGED")
    def test_una_sola_consulta_por_pr_por_pasada(self, pr, marcar):
        pares = [(self.buzon, Mensaje("[aviso] PR [pr:owner/repo#256]", f"M-{i}"))
                 for i in range(3)]
        memo = {}
        vigentes, resueltos = resuelto.revisar(self.root, pares, memo=memo)
        self.assertEqual(vigentes, [])
        self.assertEqual(len(resueltos), 3)
        pr.assert_called_once_with("owner/repo", 256)

    # --- falla o sin referencia: se envía (fail-open) ---

    @mock.patch.object(resuelto, "_marcar")
    @mock.patch.object(resuelto, "_pr_estado", side_effect=RuntimeError("sin red"))
    def test_consulta_fallida_se_envia(self, pr, marcar):
        vigentes, resueltos = self.revisar("[aviso] PR [pr:owner/repo#256]")
        self.assertEqual(len(vigentes), 1)
        self.assertEqual(resueltos, [])
        marcar.assert_not_called()

    @mock.patch.object(resuelto, "_marcar")
    def test_sin_referencia_se_envia(self, marcar):
        vigentes, resueltos = self.revisar("[aviso] sin nada que consultar")
        self.assertEqual(len(vigentes), 1)
        self.assertEqual(resueltos, [])
        marcar.assert_not_called()

    # --- cada referencia se consulta en su repo ---

    @mock.patch.object(resuelto, "_marcar")
    @mock.patch.object(resuelto, "_pr_estado", return_value="MERGED")
    def test_referencia_de_otro_repo_se_consulta_en_ese_repo(self, pr, marcar):
        vigentes, resueltos = self.revisar("[aviso] mec#256 ya mergeada")
        self.assertEqual(vigentes, [])
        pr.assert_called_once_with("mec", 256)
        self.assertIn("mec#256", resueltos[0][2])

    @mock.patch.object(resuelto, "_marcar")
    @mock.patch.object(resuelto, "_es_ancestro", return_value=True)
    @mock.patch.object(resuelto, "_pr_estado", return_value="OPEN")
    def test_sha_de_otro_repo_se_consulta_en_ese_repo(self, pr, ancestro, marcar):
        vigentes, resueltos = self.revisar("[aviso] [pr:otro/repo#9@abc1234] abierta")
        self.assertEqual(vigentes, [])
        pr.assert_called_once_with("otro/repo", 9)
        ancestro.assert_called_once_with("otro/repo", "abc1234", self.root)
        self.assertIn("abc1234", resueltos[0][2])


@integracion
@lento('git real: repo temporal con sha ancestral y sha fuera de origin/main')
class AncestroRepoRealTest(unittest.TestCase):
    """R5: `_es_ancestro` contra un repo git real, sin dobles.

    `hecho_resuelto` traga con fail-open cualquier excepción, así que un test
    que pasara por él no delataría el bug: con `refmain.REMOTE` (inexistente)
    devuelve None igual que con un sha vigente. Llamar a `_es_ancestro` directo
    levanta `AttributeError` sin el fix y pasa con él.
    """

    def worktree_fixture(self):
        """Repo temporal con origin/main en el segundo commit; git pasa por aquí."""
        temporal = tempfile.TemporaryDirectory(prefix="aviso-ancestro-")
        self.addCleanup(temporal.cleanup)
        raiz = Path(temporal.name)

        def ejecutar_git(*argv):
            return subprocess.run(["git", "-C", str(raiz), *argv], check=True,
                                  capture_output=True, text=True).stdout.strip()

        ejecutar_git("init", "-qb", "main")
        ejecutar_git("config", "user.name", "Fixture")
        ejecutar_git("config", "user.email", "fixture@example.invalid")
        (raiz / "base.txt").write_text("base\n", encoding="utf-8")
        ejecutar_git("add", ".")
        ejecutar_git("commit", "-qm", "base")
        base = ejecutar_git("rev-parse", "HEAD")
        (raiz / "main.txt").write_text("main\n", encoding="utf-8")
        ejecutar_git("add", ".")
        ejecutar_git("commit", "-qm", "en main")
        en_main = ejecutar_git("rev-parse", "HEAD")
        ejecutar_git("update-ref", "refs/remotes/origin/main", en_main)
        return raiz, base, en_main, ejecutar_git

    def test_es_ancestro_con_repo_git_real(self):
        raiz, base, en_main, ejecutar_git = self.worktree_fixture()
        # El sha que sí está en origin/main y su punta son ancestros.
        self.assertTrue(resuelto._es_ancestro(None, base, str(raiz)))
        self.assertTrue(resuelto._es_ancestro(None, en_main, str(raiz)))
        # Un commit que nació después de origin/main no es ancestro.
        (raiz / "fuera.txt").write_text("fuera\n", encoding="utf-8")
        ejecutar_git("add", ".")
        ejecutar_git("commit", "-qm", "fuera de main")
        fuera = ejecutar_git("rev-parse", "HEAD")
        self.assertFalse(resuelto._es_ancestro(None, fuera, str(raiz)))

    def test_el_cierre_por_sha_no_queda_tragado_por_fail_open(self):
        raiz, _base, en_main, _git = self.worktree_fixture()
        # Sin el fix, `hecho_resuelto` traga el AttributeError y devuelve None:
        # el recordatorio se envía aunque el sha ya esté en main.
        self.assertIn("en origin/main", resuelto.hecho_resuelto(
            en_main, root=str(raiz)))
        self.assertIsNone(resuelto.hecho_resuelto("1" * 40, root=str(raiz)))


if __name__ == "__main__":
    unittest.main()
