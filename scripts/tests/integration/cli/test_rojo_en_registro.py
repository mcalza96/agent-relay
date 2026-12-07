"""Candados ROJO-EN-REGISTRO: el rojo-sin-fix corre en registrar-pr, acotado.

- Solo los módulos de test que el PR agrega o modifica sobre la base, nunca la
  suite completa (la corrida con el gate completo tiene 0 llamadas).
- Caché por (base, head): el segundo registro del mismo par hace 0 corridas;
  base o head distintos invalidan la caché.
- Sin tests nuevos o modificados → rechazo o excepción declarada; si los tests
  pasan sin el fix → rechazo (salvo excepción de refactor con --sin-rojo).
- Si la corrida acotada no corrió ningún test (QTEST-4 fusionado: código 5 o
  "Ran 0 tests") → rechazo "vacia" sin cachear: un pase vacuo no confirma rojo.
- En mergear, --sin-rojo deja de existir como flag; un registro sin rojo y sin
  excepción no se mergea.
- La revalidación del head (pull_identity) corre fuera del candado.

Los unitarios usan dobles (sin git ni CLI reales); la integración que necesita
la máquina real va marcada con @salta_en_rapido.
"""
import os
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import cli.dev_worktree as dw  # noqa: E402
from gate import runner as dw_gate  # noqa: E402
from worktree import close as dw_cierre  # noqa: E402
from worktree import state as dw_nucleo  # noqa: E402


BASE = "a" * 40
HEAD = "b" * 40
MAIN = "c" * 40


class RojoEnRegistroTest(unittest.TestCase):
    """Unitarios con dobles: ni git ni unittest reales."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.commondir = Path(self.tmp.name) / "common"
        self.commondir.mkdir()
        self.temporal = Path(self.tmp.name) / "temporal"
        self.temporal.mkdir()
        self.difflines = []
        self.headfiles = []
        self.corridas = []
        self.envs = []
        self.salida_acotada = ""
        self.politica = None  # resumen del JUnit de la corrida acotada
        self.codigo = 1
        self.filas = []
        git_gate = patch.object(dw_gate, "git", side_effect=self.git_falso)
        git_gate.start()
        self.addCleanup(git_gate.stop)
        git_nucleo = patch.object(dw_nucleo, "git", side_effect=self.git_falso)
        git_nucleo.start()
        self.addCleanup(git_nucleo.stop)
        correr = patch.object(dw_gate, "_correr_en_temporal", side_effect=self.correr_falso)
        correr.start()
        self.addCleanup(correr.stop)
        fila = patch.object(dw_gate, "_registrar_gate",
                             side_effect=lambda proyecto, f: self.filas.append(f))
        fila.start()
        self.addCleanup(fila.stop)
        gate = patch.object(dw_gate, "gate", side_effect=AssertionError("el rojo nunca corre la suite completa"))
        gate.start()
        self.addCleanup(gate.stop)

    def git_falso(self, repo, *args):
        if args == ("rev-parse", "--path-format=absolute", "--git-common-dir"):
            return str(self.commondir)
        if args[0] == "rev-parse" and args[1].endswith("^{commit}"):
            return args[1][:-9]
        if args[0] == "rev-parse" and ":" in args[1]:
            # ROJO-REUSO R2: el reúso compara blobs (`H:ruta`); el doble
            # modela blob = rev:ruta: mismo rev → mismo blob, rev distinto
            # (par distinto) → blob distinto → invalida, como antes.
            return "blob-de-" + args[1]
        if args[0] == "diff":
            return "\n".join(self.difflines)
        if args[0] == "ls-tree":
            return "\n".join(self.headfiles)
        if args[0] == "show":
            return "import unittest\n"
        raise AssertionError(f"git inesperado: {args}")

    def correr_falso(self, project, tip, comando, extra_env=None, superponer=None):
        self.corridas.append(comando)
        self.envs.append(extra_env)
        for ruta in (superponer or ("", []))[1]:  # the tree run writes these files of the head
            (self.temporal / ruta).parent.mkdir(parents=True, exist_ok=True)
            (self.temporal / ruta).write_text("")
        return self.codigo, self.salida_acotada, self.politica

    def rojo(self, **kwargs):
        return dw_gate._rojo_sin_fix("proyecto", BASE, HEAD, **kwargs)

    def test_mergear_acciones_dueno_sin_decision_rechaza(self):
        # Reemplaza al obsoleto `test_mergear_sin_rojo_es_opcion_desconocida`:
        # `mergear` ya declara `--sin-rojo`/`--candados-ok` (enmienda D-51).
        # Con el permiso del dueño declarado pero sin decisión que lo cite,
        # el comando rechaza con el error de `roles.exigir_decision_dueno`.
        config = self.temporal / ".agent-relay" / "proyecto.toml"
        config.parent.mkdir(parents=True, exist_ok=True)
        config.write_text('[roles.dueno]\nbuzon = "dueno"\n'
                          'acciones = ["sin-rojo", "candados-ok"]\n')
        with patch.dict(os.environ, {"AGENT_RELAY_BUZON": "dueno"}):
            for flag in ("--sin-rojo", "--candados-ok"):
                with self.assertRaisesRegex(ValueError, "exige una decisión del dueño"):
                    dw.main(["mergear", str(self.temporal), "--pr", "1",
                             flag, "M-42: motivo sin decisión registrada"])

    def test_mergear_exige_rojo_o_excepcion(self):
        with self.assertRaisesRegex(ValueError, "sin rojo"):
            dw_cierre._exigir_rojo_registrado({"pr": 1, "pr_head": HEAD}, 1)
        dw_cierre._exigir_rojo_registrado({"pr": 1, "pr_head": HEAD,
                                    "rojo": {"base": BASE, "head": HEAD}}, 1)
        dw_cierre._exigir_rojo_registrado({"pr": 1, "pr_head": HEAD, "sin_rojo": "refactor"}, 1)
        with self.assertRaisesRegex(ValueError, "sin rojo"):
            dw_cierre._exigir_rojo_registrado({"pr": 1, "pr_head": HEAD,
                                        "rojo": {"base": BASE, "head": "f" * 40}}, 1)


if __name__ == "__main__":
    unittest.main()
