"""ROLES-CONFIG: fuente única de roles, permisos, harness y modelo."""
import contextlib
import io
import os
from pathlib import Path
import sys
import tempfile
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import roles


class RolesTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.base = Path(self.tmp.name)
        self.config = self.base / ".agent-relay" / "config.toml"
        self.config.parent.mkdir()

    def tearDown(self):
        self.tmp.cleanup()

    def escribir(self, texto):
        self.config.write_text(texto, encoding="utf-8")

    def test_sin_config_vale_el_buzon_historico(self):
        self.assertEqual(roles.po(str(self.base)), "PO")
        self.assertEqual(roles.tecnica(str(self.base)), "claude")
        self.assertTrue(roles.puede("PM-x", "cerrar", str(self.base)))

    def test_config_toml_manda_si_existen_los_dos(self):
        self.escribir('[roles.po]\nbuzon = "desde-config"\n')
        (self.base / ".scrum.toml").write_text('[roles.po]\nbuzon = "desde-reserva"\n')
        self.assertEqual(roles.po(str(self.base)), "desde-config")

    def test_solo_scrum_toml_se_lee_con_aviso(self):
        (self.base / ".scrum.toml").write_text('[roles.po]\nbuzon = "reserva"\n')
        err = io.StringIO()
        with contextlib.redirect_stderr(err):
            self.assertEqual(roles.po(str(self.base)), "reserva")
        self.assertIn("config.toml", err.getvalue())

    def test_accion_desconocida_falla_la_validacion(self):
        self.escribir('[roles.po]\nacciones = ["aprobar:po", "hacer-cafe"]\n')
        with self.assertRaisesRegex(ValueError, "acción desconocida"):
            roles.config(str(self.base))

    def test_harness_desconocido_falla_la_validacion(self):
        self.escribir('[roles.dev]\nharness = "inexistente"\n')
        with self.assertRaisesRegex(ValueError, "harness desconocido"):
            roles.config(str(self.base))

    def test_buzon_sin_accion_recibe_rechazo(self):
        self.escribir('[roles.po]\nbuzon = "PO"\nacciones = ["aprobar:po"]\n'
                      '[roles.tecnica]\nbuzon = "claude"\nacciones = ["mergear"]\n'
                      '[roles.dueno]\nacciones = ["sin-rojo"]\n')
        self.assertTrue(roles.puede("PO", "aprobar:po", str(self.base)))
        self.assertFalse(roles.puede("PO", "mergear", str(self.base)))
        with self.assertRaisesRegex(ValueError, "no tiene la acción"):
            roles.exigir("PO", "mergear", str(self.base))

    def test_harness_y_modelo_del_rol(self):
        self.escribir('[roles.dev]\nharness = "opencode"\nmodelo = "un-modelo"\n')
        self.assertEqual(roles.harness_modelo("dev", str(self.base)),
                         ("opencode", "un-modelo"))

    def test_decision_dueño_citada(self):
        self.escribir('[roles.dueno]\nbuzon = "dueno"\nacciones = ["sin-rojo"]\n')
        decisiones = self.base / "decisiones"
        decisiones.mkdir()
        (decisiones / "d.md").write_text("OK del dueño M-42: autoriza --sin-rojo\n")
        roles.exigir_decision_dueno("dueno", "sin-rojo", "M-42",
                                    root=str(self.base), base=str(self.base))
        with self.assertRaisesRegex(ValueError, "decisión del dueño"):
            roles.exigir_decision_dueno("dueno", "sin-rojo", "sin motivo",
                                        root=str(self.base), base=str(self.base))

    def test_politica_lee_merge_autoriza_de_config_toml(self):
        from dw import aprobaciones
        self.escribir('merge_autoriza = ["tecnica"]\n'
                      '[roles.po]\nbuzon = "PO"\n'
                      '[roles.tecnica]\nbuzon = "claude"\n')
        (self.base / ".scrum.toml").write_text('merge_autoriza = ["po"]\n')
        self.assertEqual(aprobaciones.politica(str(self.base)), ["tecnica"])

    def test_config_heredada_sin_acciones_no_clausura(self):
        self.escribir('[roles.po]\nbuzon = "PO"\n')
        self.assertTrue(roles.puede("cualquiera", "cerrar", str(self.base)))


if __name__ == "__main__":
    unittest.main()
