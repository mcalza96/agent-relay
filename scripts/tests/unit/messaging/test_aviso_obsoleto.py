"""AVISO-OBSOLETO-SE-CIERRA: el recordatorio de un hecho ya resuelto no se envía.

Todos los casos usan dobles: ni red, ni cliente, ni git real. Se comprueba la
decisión de `revisar` (lo que llega a enviarse) y la nota que queda en el
original ('resuelto: <evidencia>'), sin mensaje nuevo.
"""

import unittest
from unittest import mock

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


if __name__ == "__main__":
    unittest.main()
