"""ROLES-CONFIG: config única `.agent-relay/proyecto.toml` (enmienda 19:4x)."""
import contextlib
import io
import os
from pathlib import Path
import sys
import tempfile
import tomllib
import unittest

import core.roles as roles
from core import config as gestion
from core import receipt_contract as contrato
from config_fixture import config_local  # CONFIG-FIXTURES: helper único
from integracion import integracion  # noqa: E402 -- RUST-61: politica decide en el binario real
from worktree_fixture import lento  # noqa: E402 -- RUST-61: politica decide en el binario real


@integracion  # RUST-61: politica (request.policy) decide en el binario real
@lento("politica de firmas en el binario relay")
class RolesTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.base = Path(self.tmp.name)
        self.config = self.base / ".agent-relay" / "proyecto.toml"  # config única
        self.proyecto = self.config
        self.config.parent.mkdir()
        getattr(gestion, "_RESERVA_AVISADA", set()).clear()  # aviso virgen

    def tearDown(self):
        self.tmp.cleanup()

    def escribir(self, texto):
        self.config.write_text(texto, encoding="utf-8")

    def escribir_proyecto(self, texto):
        self.proyecto.write_text(texto, encoding="utf-8")

    def test_sin_config_vale_el_buzon_historico(self):
        self.assertEqual(roles.po(str(self.base)), "PO")
        self.assertEqual(roles.tecnica(str(self.base)), "claude")
        self.assertTrue(roles.puede("PM-x", "cerrar", str(self.base)))

    def test_proyecto_toml_manda_si_existen_los_dos(self):
        # [roles] viene de proyecto.toml (config única), no de la reserva.
        self.escribir('[roles.po]\nbuzon = "desde-config"\n')
        config_local(self.base).write_text('[roles.po]\nbuzon = "desde-reserva"\n')
        self.assertEqual(roles.po(str(self.base)), "desde-config")

    def test_proyecto_toml_manda_sobre_reserva_sin_aviso(self):
        # Candado 4 con la ruta de la enmienda: proyecto.toml, no config.toml.
        self.escribir('merge_autoriza = ["tecnica"]\n'
                      '[roles.po]\nbuzon = "desde-config"\n')
        config_local(self.base).write_text(
            'merge_autoriza = ["po"]\n[roles.po]\nbuzon = "desde-reserva"\n')
        err = io.StringIO()
        with contextlib.redirect_stderr(err):
            cfg = roles.config(str(self.base))
        self.assertEqual(cfg["datos"]["merge_autoriza"], ["tecnica"])
        self.assertEqual(err.getvalue(), "")

    def test_solo_scrum_toml_se_lee_con_aviso(self):
        # Legacy sin config única: el aviso nombra `.scrum.toml`, la fuente de [roles].
        (self.base / ".scrum.toml").write_text(
            'merge_autoriza = ["po"]\n[roles.po]\nbuzon = "reserva"\n',
            encoding="utf-8")
        err = io.StringIO()
        with contextlib.redirect_stderr(err):
            self.assertEqual(roles.po(str(self.base)), "reserva")
        self.assertIn(".scrum.toml", err.getvalue())
        getattr(gestion, "_RESERVA_AVISADA", set()).clear()  # 2a lectura: otro proceso
        self.escribir('merge_autoriza = ["po"]\n[roles.po]\nbuzon = "desde-config"\n')
        err2 = io.StringIO()
        with contextlib.redirect_stderr(err2):
            cfg = roles.config(str(self.base))
        self.assertEqual(cfg["datos"]["merge_autoriza"], ["po"])
        self.assertEqual(err2.getvalue(), "")  # con config única, el legacy calló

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

    def test_defaults_del_proyecto_completan_la_instalacion(self):
        self.escribir('[roles.po]\nbuzon = "claude"\n'
                      '[por_defecto.po]\nharness = "codex"\n'
                      'modelo = "gpt-6.2-sol"\nacciones = ["aprobar:po"]\n')
        self.assertEqual(roles.harness_modelo("po", str(self.base)),
                         ("codex", "gpt-6.2-sol"))
        self.assertTrue(roles.puede("claude", "aprobar:po", str(self.base)))
        self.assertFalse(roles.puede("claude", "mergear", str(self.base)))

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

    def test_politica_lee_merge_autoriza_de_proyecto_toml(self):
        from worktree import approvals as aprobaciones
        self.escribir('merge_autoriza = ["tecnica"]\n'
                      '[roles.po]\nbuzon = "PO"\n[roles.tecnica]\nbuzon = "claude"\n')
        config_local(self.base).write_text('merge_autoriza = ["po"]\n')
        self.assertEqual(aprobaciones.politica(str(self.base)), ["tecnica"])

    def test_config_heredada_sin_acciones_no_clausura(self):
        self.escribir('[roles.po]\nbuzon = "PO"\n')
        self.assertTrue(roles.puede("cualquiera", "cerrar", str(self.base)))

    # Decisión del dueño 19:4x invierte M-1511: el repo SÍ versiona [roles] en
    # proyecto.toml. Se retira con motivo; el reemplazo de abajo afirma la
    # config única sin borrar ningún aserto (candados.py sale vacío).
    @unittest.skip("enmienda 19:4x: [roles] pasa a proyecto.toml; reemplazado abajo")
    def test_repo_versiona_proyecto_toml_sin_roles(self):
        raiz = Path(__file__).resolve().parents[4]
        datos = tomllib.loads((raiz / ".agent-relay" / "proyecto.toml").read_text(encoding="utf-8"))
        self.assertNotIn("roles", datos)
        self.assertIn("por_defecto", datos)
        self.assertFalse((raiz / ".agent-relay" / "config.toml").exists())

    def test_repo_versiona_config_unica_con_roles(self):
        from core import receipt_contract as contrato
        raiz = Path(__file__).resolve().parents[4]
        self.assertTrue((raiz / ".agent-relay" / "proyecto.toml").is_file())
        efectos = contrato.leer(str(raiz))
        self.assertIn("roles", efectos)
        self.assertEqual(efectos["roles"]["po"]["harness"], "codex")
        self.assertNotIn("buzon", efectos["roles"]["po"])  # M-1511: sin buzones en el repo
        self.assertFalse((raiz / ".agent-relay" / "config.toml").exists())

    # R6 (M-4288): la matriz del contrato es igual antes y después de migrar.
    # Sin la fusión de la reserva, `rojo` cae a `pendiente` y esto falla.
    def test_matriz_igual_antes_y_despues_de_la_migracion(self):
        reserva = (
            'gestion = "/tmp/gestion"\n'
            'gate = "gate versionado"\n'
            'merge_autoriza = ["po"]\n'
            'junit = "junit.xml"\n'
            'rojo = "rojo {tests}"\n'
            'tests_glob = "scripts/tests/test_*.py"\n'
            '[project]\n'
            'compartidos = "de-la-reserva"\n'
        )
        self.config.unlink(missing_ok=True)
        config_local(self.base).write_text(reserva, encoding="utf-8")
        with contextlib.redirect_stderr(io.StringIO()):
            antes = contrato.matriz(str(self.base))

        self.config.write_text(
            'gate = "gate versionado"\n'
            'merge_autoriza = ["tecnica"]\n'
            '[project]\n'
            'junit = "junit.xml"\n'
            '[roles.po]\n'
            'buzon = "desde-config"\n',
            encoding="utf-8")
        config_local(self.base).write_text(
            reserva + '[roles.po]\nbuzon = "desde-reserva"\n', encoding="utf-8")
        despues = contrato.matriz(str(self.base))

        self.assertEqual(despues, antes)
        efectos = contrato.leer(str(self.base))
        self.assertEqual(efectos["rojo"], "rojo {tests}")
        self.assertEqual(efectos["tests_glob"], "scripts/tests/test_*.py")
        self.assertEqual(efectos["gate"], "gate versionado")  # config manda
        self.assertEqual(efectos["merge_autoriza"], ["tecnica"])  # config gana a la reserva
        self.assertEqual(efectos["compartidos"], "de-la-reserva")  # [project] reserva
        self.assertEqual(efectos["junit"], "junit.xml")  # [project] config
        self.assertEqual(efectos["roles"]["po"]["buzon"], "desde-config")

    def test_es_pm_une_el_predicado_y_sin_cambiar_conducta(self):
        with tempfile.TemporaryDirectory() as base:
            conf = Path(base) / ".agent-relay"
            conf.mkdir()
            (conf / "proyecto.toml").write_text('[roles.po]\nbuzon = "claude"\n',
                                                encoding="utf-8")
            self.assertTrue(roles.es_pm("claude", base))  # el rol PO
            self.assertTrue(roles.es_pm("PM-linea", base))
            self.assertFalse(roles.es_pm("dev", base))
            self.assertFalse(roles.es_pm(None, base))


if __name__ == "__main__":
    unittest.main()
