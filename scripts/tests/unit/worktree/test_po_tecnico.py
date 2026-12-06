"""PO-TECNICO: un rol, un buzón, una firma, sin retoque propio."""
import json
import os
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import core.roles as roles
from worktree import approvals as aprobaciones
from worktree import close as dw_cierre
from config_fixture import config_local  # CONFIG-FIXTURES: helper único
from integracion import integracion  # noqa: E402 -- RUST-61: doble_firma decide en el binario real
from worktree_fixture import lento  # noqa: E402 -- RUST-61: doble_firma decide en el binario real

HEAD = "a" * 40
OTRO = "b" * 40


@integracion  # RUST-61: doble_firma/fusion decide en el binario real
@lento("doble firma en el binario relay")
class PoTecnicoTest(unittest.TestCase):
    def test_frontera_sin_literal_po_fuera_de_roles(self):
        raiz = Path(__file__).resolve().parents[4]
        with_falla = []
        for base in ("scripts", "adapters"):
            for ruta in (raiz / base).rglob("*"):
                if ruta.suffix not in (".py", ".js"):
                    continue
                if ruta.name == "roles.py" or "tests" in ruta.parts:
                    continue
                try:
                    texto = ruta.read_text(encoding="utf-8")
                except OSError as exc:
                    self.fail(f"sin lectura en {ruta}: {exc}")
                if '"PO"' in texto:
                    with_falla.append(str(ruta.relative_to(raiz)))
        self.assertEqual(with_falla, [])

    def test_defecto_preserva_buzon_historico(self):
        with tempfile.TemporaryDirectory() as tmp:
            self.assertEqual(roles.po(tmp), "PO")
            self.assertEqual(roles.tecnica(tmp), "claude")
            self.assertEqual(roles.buzones_del_rol(tmp), ["PO", "claude"])

    def test_config_apunta_el_rol_a_claude(self):
        with tempfile.TemporaryDirectory() as tmp:
            conf = Path(tmp) / ".agent-relay"
            conf.mkdir()
            (conf / "proyecto.toml").write_text('[roles.po]\nbuzon = "claude"\n')
            self.assertEqual(roles.po(tmp), "claude")
            self.assertEqual(roles.tecnica(tmp), "claude")
            self.assertEqual(roles.buzones_del_rol(tmp), ["claude"])

    def test_buzon_invalido_se_rechaza(self):
        with tempfile.TemporaryDirectory() as tmp:
            conf = Path(tmp) / ".agent-relay"
            conf.mkdir()
            (conf / "proyecto.toml").write_text('[roles.po]\nbuzon = "mala!"\n')
            with self.assertRaisesRegex(ValueError, "inválido"):
                roles.po(tmp)

    def test_mergear_sin_pedido_rechaza_y_manda_crear_el_pedido(self):
        with tempfile.TemporaryDirectory() as tmp:
            with patch.object(dw_cierre, "_pedidos_de_pr", return_value=[]):
                with self.assertRaisesRegex(ValueError, "crea el pedido"):
                    dw_cierre.mergear(tmp, None, 7, os.path.join(tmp, "db"))

    def _proyecto(self, base: Path):
        project = base / "app"
        project.mkdir()
        gestion = base / "gestion"
        config_local(project).write_text(
            f'gestion = "{gestion}"\nmerge_autoriza = ["po", "tecnica"]\n')
        return project, gestion

    def _fila(self, gestion: Path, por: str, sha: str = HEAD,
              harness: str = "opencode", sesion: str = "s1"):
        path = gestion / ".sesiones/aprobaciones.jsonl"
        path.parent.mkdir(parents=True, exist_ok=True)
        fila = {"pr": 7, "sha": sha, "por": por,
                "harness": harness, "sesion": sesion}
        with path.open("a", encoding="utf-8") as f:
            f.write(json.dumps(fila) + "\n")

    def test_una_sola_firma_del_rol_cubre_po_y_tecnica(self):
        with tempfile.TemporaryDirectory() as tmp:
            base = Path(tmp)
            project, gestion = self._proyecto(base)
            self._fila(gestion, "po")
            registro = {"PO": {"harness": "opencode", "id": "s1"},
                        "claude": {"harness": "opencode", "id": "s1"}}
            with patch("wakeup.sessions.registry", return_value=registro):
                usadas = aprobaciones.exigir(str(project), tmp, 7, HEAD, ui=True)
            self.assertEqual(len(usadas), 2)
            self.assertIn("cubre tecnica", usadas[1].get("cubre", ""))

    def test_sin_sesion_comun_no_hay_fusion(self):
        with tempfile.TemporaryDirectory() as tmp:
            base = Path(tmp)
            project, gestion = self._proyecto(base)
            self._fila(gestion, "po")
            with patch("wakeup.sessions.registry", return_value={}):
                with self.assertRaisesRegex(ValueError, "faltan aprobaciones tecnica"):
                    aprobaciones.exigir(str(project), tmp, 7, HEAD, ui=True)

    def test_doble_firma_del_mismo_actor_se_rechaza(self):
        with tempfile.TemporaryDirectory() as tmp:
            base = Path(tmp)
            project, gestion = self._proyecto(base)
            self._fila(gestion, "po")
            with self.assertRaisesRegex(ValueError, "nunca dos firmas"):
                aprobaciones._rechazar_doble_firma(
                    tmp, str(project), 7, HEAD, "tecnica", ("opencode", "s1"))
            # Otra sesión distinta no es el mismo actor: no se rechaza.
            aprobaciones._rechazar_doble_firma(
                tmp, str(project), 7, HEAD, "tecnica", ("opencode", "otra"))


if __name__ == "__main__":
    unittest.main()
