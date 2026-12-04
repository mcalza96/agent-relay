"""C5: línea base del CLI con un método fijo y uno solo.

`cli_baseline.json` se generó una vez sobre el main de partida: `{comando:
código}` de `relay <cmd> --help`, más `install`. No guarda salida ni hashes:
un texto de ayuda distinto no rompe el candado; sí lo hace que un comando
desaparezca o que cambie su código (por ejemplo si `core/consumer.py` apunta
a `ruta_nueva("relay")` y el descubrimiento se reduce a `scripts/cli/`).

Códigos recapturados sobre la entrada canónica: `barrido --help` no es una
opción del comando (rc 2) y `proyectos`/`trinquete` muestran su ayuda sin
gestión (rc 0); el candado sigue detectando comandos que desaparecen o cambian.
"""
import json
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

from core import turn  # noqa: E402
import core.session_archive as archivo_sesiones  # noqa: E402
from integracion import integracion  # noqa: E402
from worktree_fixture import lento  # noqa: E402

TESTS = Path(__file__).resolve().parents[2]
SCRIPTS = TESTS.parent
RAIZ = SCRIPTS.parent
BASELINE = TESTS / "fixtures" / "cli_baseline.json"


def _codigo(argv, entorno):
    """Único límite con el subproceso, como en los otros tests de integración."""
    return subprocess.run(argv, cwd=RAIZ, env=entorno, stdin=subprocess.DEVNULL,
                          stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL).returncode


@integracion  # 39 subprocesos reales de --help (protocolo-tests)
@lento("39 subprocesos reales de --help; no caben en el presupuesto por test")
class CliBaseline(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.linea = json.loads(BASELINE.read_text(encoding="utf-8"))
        # Mismo entorno aislado que usó la generación: la suite inyecta
        # SCRUM_* y un HOME temporal; ninguno debe decidir el código de --help.
        cls.temp = tempfile.TemporaryDirectory()
        cls.entorno = {k: v for k, v in os.environ.items()
                       if not k.startswith(("AGENT_RELAY_", "SCRUM_"))}
        cls.entorno["HOME"] = cls.temp.name
        cls.entorno["SCRUM_SKILL"] = os.path.join(cls.temp.name, "skill")
        # La línea base se capturó sin sesión registrada: fija una identidad
        # ajena al registro real para que `--help` no dependa de la máquina.
        cls.entorno["AGENT_RELAY_SESION"] = "ses_sin_registro_baseline"
        # CONFIG-RETIRO: la gestión ya no viene versionada (antes `.scrum.toml`
        # apuntaba a la gestión real del dueño). La línea base mide el CLI con
        # el registro activo, así que el test trae su propia gestión con una
        # sesión ajena registrada: la de la baseline queda sin registro, igual que antes.
        gestion = Path(cls.temp.name) / "gestion"
        registro = Path(archivo_sesiones.ruta_registro(str(gestion)))
        registro.parent.mkdir(parents=True)
        registro.write_text(json.dumps({"sesion": "ses_ajena_baseline", "buzon": "PM-x",
                                        "hash": "0" * 64}) + "\n", encoding="utf-8")
        cls.entorno["SCRUM_GESTION"] = str(gestion)

    @classmethod
    def tearDownClass(cls):
        cls.temp.cleanup()

    def test_comandos_de_la_linea_base_siguen_descubiertos(self):
        comandos = set(turn.modulos())
        self.assertLessEqual(set(self.linea) - {"install"}, comandos,
                             "ningún comando de la línea base puede desaparecer")

    def test_native_cli_declares_english_subcommands(self):
        """RUST-IDIOMA (RUST-44): the native CLI exposes English names only."""
        source = (RAIZ / "crates/relay-cli/src/main.rs").read_text(encoding="utf-8")
        for name in ("request", "transition", "show"):
            with self.subTest(name=name):
                self.assertIn(f'"{name}"', source, name)
        # RUST-44: `log import|verify` vive en `cmd/log.rs` (los literales
        # `"import"`/`"verify"` salieron de `main.rs` con la tabla ALIAS_LOG).
        log = (RAIZ / "crates/relay-cli/src/cmd/log.rs").read_text(encoding="utf-8")
        for name in ("import", "verify"):
            with self.subTest(name=name):
                self.assertIn(f'"{name}"', log, name)
        for legacy in ("pedido", "transicionar", "importar", "verificar", "mostrar"):
            with self.subTest(legacy=legacy):
                self.assertNotIn(f'"{legacy}"', source, legacy)

    def test_codigos_de_help_no_cambian(self):
        for comando, esperado in sorted(self.linea.items()):
            with self.subTest(comando=comando):
                # ESTRUCTURA-ENTRADA-UNICA: también `install` entra por relay.
                argv = [sys.executable, "scripts/relay.py", comando, "--help"]
                self.assertEqual(_codigo(argv, self.entorno), esperado, " ".join(argv))


if __name__ == "__main__":
    unittest.main()
