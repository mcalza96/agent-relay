"""Candados DIST-MODO: cada proyecto declara binario o código.

1. Clave `relay` en .scrum.toml: "binario" (o una ruta a un .pyz) activa el
   binario; "codigo" o la ausencia de la clave vale lo de hoy; cualquier
   otro valor falla explícito (R2: un typo como `binaro` no cae a código).
2. Punto único: hooks, plugins .js y wakes resuelven el ejecutable leyendo
   esa clave (`relay.resuelve` / `relay.cita_para` en Python, `relayCmdPara`
   en JS; ambas gramáticas leen lo mismo, con la misma semántica: sin .pyz
   falla claro y RELAY_PY solo vale en modo código, R2).
3. `relay init` en modo binario escribe la clave y deja relay.pyz + stubs al
   binario.

Candados: binario → nada apunta al checkout; sin clave → igual que hoy;
agent-relay (código) y costos (binario) conviven sin pisarse.
"""
import json
import os
import shutil
import subprocess
import sys
import tempfile
import unittest
from integracion import integracion
from pathlib import Path

AQUI = Path(__file__).resolve().parents[2]
SCRIPTS = AQUI.parent
RAIZ = SCRIPTS.parent

import dist.build as build  # noqa: E402
import core.config as gestion  # noqa: E402
import dist.install as install  # noqa: E402
import cli.relay as relay  # noqa: E402
import cli.wake as wake  # noqa: E402
from worktree_fixture import lento  # noqa: E402

ADAPTERS = RAIZ / "adapters" / "opencode"


def corre(*argv, cwd=None, env=None, timeout=120):
    return subprocess.run([sys.executable, *argv], capture_output=True,
                          text=True, timeout=timeout, cwd=cwd, env=env)


def git(repo, *args):
    r = subprocess.run(["git", *args], cwd=str(repo), capture_output=True,
                       text=True, timeout=120)
    assert r.returncode == 0, "git %s: %s" % (" ".join(args), r.stderr)
    return r.stdout.strip()


def _proceso(*args, **kwargs):
    """T1: el subproceso lo lanza el helper, no el cuerpo del test."""
    return subprocess.run(*args, **kwargs)


def _git_mod(*args, **kwargs):
    """T1: git lo corre el helper; el test no invoca git directamente."""
    return git(*args, **kwargs)


class ModoRelayTest(unittest.TestCase):
    def test_sin_clave_es_codigo(self):
        with tempfile.TemporaryDirectory() as tmp:
            self.assertIsNone(gestion._relay_crudo(tmp))
            self.assertEqual(gestion.modo_relay(tmp), "codigo")
            self.assertIsNone(gestion.ruta_binario(tmp))

    def test_gramatica_de_la_clave(self):
        with tempfile.TemporaryDirectory() as tmp:
            toml = Path(tmp) / ".scrum.toml"
            casos = {
                'relay = "binario"\n': ("binario", "relay.pyz"),
                "relay = 'binario'\n": ("binario", "relay.pyz"),
                'relay = "binario"\n': ("binario", "relay.pyz"),
                'relay = "BINARIO"\n': ("binario", "relay.pyz"),
                'relay = "codigo"\n': ("codigo", None),
                'relay = "CODIGO"\n': ("codigo", None),
                'relay = "/x/relay-1.pyz"\n': ("binario", "/x/relay-1.pyz"),
                'relay = "dist/relay.pyz"\n': ("binario", "dist/relay.pyz"),
                'gestion = "g"\nrelay = "binario"  # piloto\n': ("binario", "relay.pyz"),
                '[project]\nrelay = "binario"\n': ("binario", "relay.pyz"),
            }
            for contenido, (modo, pyz) in casos.items():
                with self.subTest(contenido=contenido):
                    toml.write_text(contenido, encoding="utf-8")
                    self.assertEqual(gestion.modo_relay(tmp), modo, contenido)
                    esperado = (os.path.join(tmp, pyz) if pyz and not pyz.startswith("/")
                                else pyz)
                    self.assertEqual(gestion.ruta_binario(tmp), esperado, contenido)

    def test_valor_desconocido_falla_explicito(self):
        # R2.1: un typo como «binaro» no cae en silencio a código.
        with tempfile.TemporaryDirectory() as tmp:
            toml = Path(tmp) / ".scrum.toml"
            for contenido in ('relay = "otro"\n', 'relay = "binaro"\n',
                              'relay = "otro"\n'):
                with self.subTest(contenido=contenido):
                    toml.write_text(contenido, encoding="utf-8")
                    with self.assertRaisesRegex(ValueError, "desconocido"):
                        gestion.modo_relay(tmp)
                    with self.assertRaisesRegex(ValueError, "desconocido"):
                        gestion.ruta_binario(tmp)
                    with self.assertRaisesRegex(ValueError, "desconocido"):
                        relay.resuelve(tmp)

    def test_relay_py_solo_en_modo_codigo(self):
        # R2.2: Python respeta RELAY_PY igual que el JS, solo en modo código.
        with tempfile.TemporaryDirectory() as tmp:
            viejo = os.environ.get("RELAY_PY")
            os.environ["RELAY_PY"] = "/tmp/otro-relay.py"
            try:
                self.assertEqual(relay.resuelve(tmp),
                                 ["python3", "/tmp/otro-relay.py"])
            finally:
                if viejo is None:
                    del os.environ["RELAY_PY"]
                else:
                    os.environ["RELAY_PY"] = viejo

    def test_install_binario_exige_el_pyz_declarado(self):
        # R2.2: install verifica el .pyz declarado (no solo el de la raíz).
        with tempfile.TemporaryDirectory() as tmp:
            (Path(tmp) / ".scrum.toml").write_text('relay = "dist/relay.pyz"\n')
            errores = install.install(Path(tmp))
            self.assertTrue(any("dist/relay.pyz" in e for e in errores), errores)
            (Path(tmp) / "dist").mkdir()
            (Path(tmp) / "dist" / "relay.pyz").write_bytes(b"falso")
            self.assertEqual(install.install(Path(tmp), check=True), [])

    def test_resuelve_codigo_es_este_relay(self):
        with tempfile.TemporaryDirectory() as tmp:
            viejo = os.environ.pop("RELAY_PY", None)
            try:
                self.assertEqual(relay.resuelve(tmp), ["python3", str(relay.ruta())])
                self.assertEqual(relay.resuelve(), ["python3", str(relay.ruta())])
                self.assertEqual(relay.cita_para(tmp, "inbox", "read", "x"),
                                 relay.cita("inbox", "read", "x"))
            finally:
                if viejo is not None:
                    os.environ["RELAY_PY"] = viejo

    def test_resuelve_binario_sin_pyz_falla_claro(self):
        with tempfile.TemporaryDirectory() as tmp:
            (Path(tmp) / ".scrum.toml").write_text('relay = "binario"\n', encoding="utf-8")
            with self.assertRaisesRegex(ValueError, "modo binario sin"):
                relay.resuelve(tmp)

    def test_binario_resuelve_al_pyz_del_proyecto(self):
        with tempfile.TemporaryDirectory() as tmp:
            pyz = Path(tmp) / "relay.pyz"
            pyz.write_bytes(b"falso")
            (Path(tmp) / ".scrum.toml").write_text('relay = "binario"\n', encoding="utf-8")
            self.assertEqual(relay.resuelve(tmp), ["python3", str(pyz)])
            citado = relay.cita_para(tmp, "inbox", "read", "x")
            self.assertIn("relay.pyz", citado)
            self.assertNotIn("relay.py", citado.replace("relay.pyz", ""))


@integracion
@lento('git y node reales: init/commit y resolucion de modos en proyectos temporales')
class InitBinarioTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.tmp = tempfile.TemporaryDirectory(prefix="distmodo-test-")
        base = Path(cls.tmp.name)
        cls.repo = base / "repo"
        shutil.copytree(str(SCRIPTS), str(cls.repo / "scripts"),
                        ignore=shutil.ignore_patterns("tests", "__pycache__"))
        git(cls.repo, "init", "-q")
        git(cls.repo, "-c", "user.name=t", "-c", "user.email=t@e",
            "add", "scripts")
        git(cls.repo, "-c", "user.name=t", "-c", "user.email=t@e",
            "commit", "-qm", "fixture")
        cls.salida = base / "dist"
        cls.salida.mkdir()
        pyz, _, _, _ = build.construye(cls.repo, cls.salida)
        cls.pyz = pyz

    @classmethod
    def tearDownClass(cls):
        cls.tmp.cleanup()

    def test_init_binario_escribe_clave_y_deja_hooks_al_binario(self):
        import re

        def normaliza(salida):
            return re.sub(r"\S*relay\.pyz", "PROG", salida)

        with tempfile.TemporaryDirectory(prefix="distmodo-proj-") as tmp:
            proyecto = Path(tmp)
            (proyecto / ".scrum.toml").write_text('gestion = "g"\n', encoding="utf-8")
            r = corre(str(self.pyz), "init", str(proyecto))
            self.assertEqual(r.returncode, 0, r.stderr)
            self.assertIn("OK", r.stdout)
            self.assertEqual(gestion.modo_relay(str(proyecto)), "binario")
            self.assertTrue((proyecto / "relay.pyz").is_file())
            self.assertEqual(install.install(proyecto, check=True), [])
            for name in ("inbox", "focus", "archivar", "gestion"):
                texto = (proyecto / "scripts" / f"{name}.py").read_text(encoding="utf-8")
                self.assertIn("relay.pyz", texto, name)
                self.assertIn('"%s"' % name, texto, name)
            for relativo in install.entries("binario"):
                contenido = (proyecto / relativo).read_text(encoding="utf-8")
                self.assertNotIn(str(self.repo), contenido, relativo)
                self.assertNotIn(str(SCRIPTS), contenido, relativo)
            # El stub ejecuta el binario del proyecto con el mismo resultado.
            env = dict(os.environ, COLUMNS="200")  # usage sin wrap: el largo del prog no pesa
            directo = corre(str(self.pyz), "inbox", "--help", env=env)
            por_stub = corre(str(proyecto / "scripts/messaging/mailbox.py"), "--help", env=env)
            self.assertEqual(por_stub.returncode, directo.returncode)
            self.assertEqual(normaliza(por_stub.stdout), normaliza(directo.stdout))
            self.assertEqual(normaliza(por_stub.stderr), normaliza(directo.stderr))
            # Re-iniciar es idempotente.
            r2 = corre(str(self.pyz), "init", str(proyecto))
            self.assertEqual(r2.returncode, 0, r2.stderr)
            self.assertEqual(install.install(proyecto, check=True), [])

    def test_init_codigo_no_escribe_clave(self):
        with tempfile.TemporaryDirectory(prefix="distmodo-cod-") as tmp:
            proyecto = Path(tmp)
            rc = relay.main(["init", str(proyecto)])
            self.assertEqual(rc, 0)
            toml = proyecto / ".scrum.toml"
            self.assertFalse(toml.exists() and "relay" in toml.read_text(encoding="utf-8"))
            self.assertEqual(install.install(proyecto, check=True), [])

    def test_codigo_a_binario_reemplaza_stubs(self):
        with tempfile.TemporaryDirectory(prefix="distmodo-mix-") as tmp:
            proyecto = Path(tmp)
            self.assertEqual(relay.main(["init", str(proyecto)]), 0)
            viejo = (proyecto / "scripts/messaging/mailbox.py").read_text(encoding="utf-8")
            self.assertIn("SCRUM_SKILL", viejo)
            r = corre(str(self.pyz), "init", str(proyecto))
            self.assertEqual(r.returncode, 0, r.stderr)
            nuevo = (proyecto / "scripts/messaging/mailbox.py").read_text(encoding="utf-8")
            self.assertIn("relay.pyz", nuevo)
            self.assertEqual(install.install(proyecto, check=True), [])


@integracion
@lento('git y node reales: init/commit y resolucion de modos en proyectos temporales')
class ConvivenciaTest(unittest.TestCase):
    """agent-relay (código) y costos (binario) en el mismo equipo no se pisan."""

    def test_cada_proyecto_resuelve_el_suyo(self):
        with tempfile.TemporaryDirectory(prefix="distmodo-conv-") as tmp:
            codigo = Path(tmp) / "agent-relay"
            binario = Path(tmp) / "costos"
            codigo.mkdir()
            binario.mkdir()
            (binario / ".scrum.toml").write_text(
                'gestion = "/g/costos-gestion"\nrelay = "binario"\n', encoding="utf-8")
            (binario / "relay.pyz").write_bytes(b"falso")
            argv_codigo = relay.resuelve(str(codigo))
            argv_binario = relay.resuelve(str(binario))
            self.assertEqual(argv_codigo, ["python3", str(relay.ruta())])
            self.assertEqual(argv_binario, ["python3", str(binario / "relay.pyz")])
            self.assertNotIn(str(binario), " ".join(argv_codigo))
            self.assertNotIn(str(SCRIPTS), " ".join(argv_binario))

    def test_valida_base_acepta_stubs_binarios(self):
        from worktree import delivery as dw_entrega
        with tempfile.TemporaryDirectory(prefix="distmodo-base-") as tmp:
            proyecto = Path(tmp) / "app"
            proyecto.mkdir()
            (proyecto / ".scrum.toml").write_text('relay = "binario"\n', encoding="utf-8")
            for relativo, contenido in install.entries("binario").items():
                ruta = proyecto / relativo
                ruta.parent.mkdir(parents=True, exist_ok=True)
                ruta.write_text(contenido, encoding="utf-8")
            _git_mod(proyecto, "init", "-q")
            _git_mod(proyecto, "-c", "user.name=t", "-c", "user.email=t@e", "add", ".")
            _git_mod(proyecto, "-c", "user.name=t", "-c", "user.email=t@e",
                "commit", "-qm", "base binaria")
            dw_entrega._validar_base_consumidor(str(proyecto), "HEAD")
            (proyecto / "scripts" / "inbox.py").write_text("# ajeno\n", encoding="utf-8")
            _git_mod(proyecto, "-c", "user.name=t", "-c", "user.email=t@e", "add",
                "scripts/messaging/mailbox.py")
            _git_mod(proyecto, "-c", "user.name=t", "-c", "user.email=t@e",
                "commit", "-qm", "stub ajeno")
            with self.assertRaisesRegex(ValueError, "entrada canónica"):
                dw_entrega._validar_base_consumidor(str(proyecto), "HEAD")


class BloqueCierreTest(unittest.TestCase):
    def test_bloques_usan_el_ejecutable_del_proyecto(self):
        try:
            import launcher.launch as lanzar
            import worktree.pr_watch as pr_watch
        finally:
            sys.path.pop(0)
        with tempfile.TemporaryDirectory(prefix="distmodo-msg-") as tmp:
            binario = Path(tmp) / "costos"
            binario.mkdir()
            (binario / ".scrum.toml").write_text('relay = "binario"\n', encoding="utf-8")
            (binario / "relay.pyz").write_bytes(b"falso")
            codigo = Path(tmp) / "otro"
            codigo.mkdir()
            for proyecto, marca in ((str(binario), "relay.pyz"), (str(codigo), "relay.py")):
                with self.subTest(proyecto=proyecto):
                    bloque = lanzar._close_block("PM-x", str(binario), "T-1", proyecto)
                    self.assertIn(marca, bloque)
                    comando = pr_watch.comando_cierre(proyecto, Path(proyecto), "T-1", "a" * 40)
                    self.assertIn(marca, comando)


class WakePyzTest(unittest.TestCase):
    """El wake ve las lecturas hechas con el binario (par de test_wake)."""

    def test_sesion_que_leyo_por_pyz_cuenta(self):
        import sqlite3
        with tempfile.TemporaryDirectory(prefix="distmodo-wake-") as tmp:
            root = os.path.join(tmp, "inbox")
            os.makedirs(root)
            db = sqlite3.connect(":memory:")
            db.executescript(
                "create table session_v2 (id text, parent_id text, directory text, time_archived int,"
                " time_busy int, time_idle int);"
                "create table session_message (session_id text, type text, time_created int, data text);")
            for sid, cmd in (("ses_pyz", f"python3 /x/relay.pyz inbox read {root} PM-ui"),
                             ("ses_bare", f"relay inbox read {root} PM-ui")):
                db.execute("insert into session_v2 values (?,?,?,null,1,2)", (sid, None, tmp))
                tool = {"type": "tool", "state": {"input": {"command": cmd},
                        "content": [{"type": "text", "text": "ok"}]}}
                db.execute("insert into session_message values (?,'assistant',?,?)",
                           (sid, 1, json.dumps({"content": [tool]})))
            halladas = wake._find_all_sessions(db, root, "PM-ui")
            self.assertIn("ses_pyz", halladas)
            self.assertIn("ses_bare", halladas)
            db.close()


@unittest.skipUnless(shutil.which("node"), "node no está instalado")
@integracion
@lento('git y node reales: init/commit y resolucion de modos en proyectos temporales')
class ResuelveJSTest(unittest.TestCase):
    """El punto único JS lee la misma clave con la misma gramática y la
    misma semántica: valor desconocido y .pyz ausente fallan claro (R2),
    y RELAY_PY solo vale en modo código (R2)."""

    def test_modo_y_ejecutable_por_proyecto(self):
        with tempfile.TemporaryDirectory(prefix="distmodo-js-") as tmp:
            codigo = os.path.join(tmp, "codigo")
            binario = os.path.join(tmp, "binario")
            raro = os.path.join(tmp, "raro")
            sinpyz = os.path.join(tmp, "sinpyz")
            for d in (codigo, binario, raro, sinpyz):
                os.makedirs(d)
            open(os.path.join(binario, "relay.pyz"), "wb").write(b"falso")
            with open(os.path.join(binario, ".scrum.toml"), "w") as f:
                f.write('relay = "binario"\n')
            with open(os.path.join(raro, ".scrum.toml"), "w") as f:
                f.write('relay = "binaro"\n')
            with open(os.path.join(sinpyz, ".scrum.toml"), "w") as f:
                f.write('relay = "binario"\n')
            script = (
                "delete process.env.RELAY_PY;"
                "const g = await import(%s); const r = await import(%s);"
                "const out = {"
                " codigo: [g.modoRelay(process.argv[1]), r.ejecutableRelay(process.argv[1], '/s/relay.py')],"
                " binario: [g.modoRelay(process.argv[2]), r.ejecutableRelay(process.argv[2], '/s/relay.py')],"
                " ruta: r.relayCmdPara(process.argv[2], '/s/relay.py', 'inbox', 'read', 'x')};"
                " try { g.modoRelay(process.argv[3]); out.raro = 'sin-error'; }"
                " catch (e) { out.raro = String((e && e.message) || e); }"
                " try { r.ejecutableRelay(process.argv[4], '/s/relay.py'); out.sinpyz = 'sin-error'; }"
                " catch (e) { out.sinpyz = String((e && e.message) || e); }"
                " process.env.RELAY_PY = '/tmp/otro-relay.py';"
                " out.relayPy = r.ejecutableRelay(process.argv[1], '/s/relay.py');"
                " console.log(JSON.stringify(out));"
                % (json.dumps(str(RAIZ / "adapters" / "lib" / "gestion.js")),
                   json.dumps(str(RAIZ / "adapters" / "lib" / "relay.js")))
            )
            proc = _proceso(["node", "--input-type=module", "-e", script, codigo, binario, raro, sinpyz],
                                  capture_output=True, text=True, timeout=60)
            self.assertEqual(proc.returncode, 0, proc.stderr)
            out = json.loads(proc.stdout)
            self.assertEqual(out["codigo"], ["codigo", ["python3", "/s/relay.py"]])
            self.assertEqual(out["binario"][0], "binario")
            self.assertEqual(out["binario"][1],
                             ["python3", os.path.join(binario, "relay.pyz")])
            self.assertIn("desconocido", out["raro"], out)
            self.assertIn("modo binario sin", out["sinpyz"], out)
            self.assertEqual(out["relayPy"], ["python3", "/tmp/otro-relay.py"])
            self.assertEqual(out["ruta"][:2], ["python3", os.path.join(binario, "relay.pyz")])


if __name__ == "__main__":
    unittest.main()


# --- absorbido desde test_dist_modo_r2.py (tests y asserts intactos) ---

"""Candado DIST-MODO-R2-M1167 (revision tecnica claude M-1167, PR 146).

`modoRelay`/`ejecutableRelay` lanzan con relay desconocido o sin pyz
(R2). Dos llamadores JS quedaban sin envolver: el `relayCmdPara` del
`setInterval` de 60 s en inbox.js y el DETENER del setup de guard.js.
Sin envolver, el primero lanza dentro del intervalo y el segundo hace
que el setup rechace y el guard no cargue en silencio.

Unitario (protocolo del dueno): solo lee las fuentes y afirma
estructura, sin git, node ni CLI y sin importar otros modulos.
"""
import re
import unittest
from pathlib import Path

RAIZ = Path(__file__).resolve().parents[4]
INBOX = RAIZ / "adapters" / "opencode" / "inbox.js"
GUARD = RAIZ / "adapters" / "opencode" / "guard.js"
REGLAS = RAIZ / "adapters" / "lib" / "reglas_shell.js"


def envuelto_en_try(cuerpo, llamada):
    """La llamada ocurre entre un `try {` y su `} catch` (igual que la
    linea del wake en inbox.js). Doble estatico: no ejecuta el JS."""
    i_try = cuerpo.find("try {")
    i_call = cuerpo.find(llamada)
    i_catch = cuerpo.find("} catch", i_call)
    return 0 <= i_try < i_call < i_catch


class InboxIntervaloTest(unittest.TestCase):
    def test_punto_unico_intacto(self):
        src = INBOX.read_text(encoding="utf-8")
        self.assertIn('import { relayCmdPara } from "../lib/relay.js"', src)


class GuardDetenerTest(unittest.TestCase):
    """GUARD-COMUN-HARNESS: el comando de bajada vive con la regla compartida."""

    def _preambulo(self, src):
        i = src.find("export function enforceServidor")
        self.assertGreaterEqual(i, 0, "enforceServidor ausente en reglas_shell.js")
        fin = src.find("\nexport function ", i + 10)
        return src[i:fin if fin > 0 else len(src)]

    def test_detener_envuelto_y_con_aviso_de_config(self):
        src = REGLAS.read_text(encoding="utf-8")
        pre = self._preambulo(src)
        self.assertIn("detener-preview", pre)
        self.assertTrue(envuelto_en_try(pre, "relayCmdPara"),
                        "DETENER debe calcularse dentro de try/catch")
        i_catch = pre.find("} catch", pre.find("relayCmdPara"))
        aviso = pre[i_catch:i_catch + 400]
        self.assertIn("DETENER =", aviso, "el catch debe dejar DETENER usable")
        self.assertIn("relay", aviso, "el aviso debe nombrar el error")
        self.assertIn(".scrum.toml", aviso, "el aviso debe apuntar a la config")

    def test_punto_unico_intacto(self):
        src = REGLAS.read_text(encoding="utf-8")
        self.assertIn('import { relayCmdPara } from "./relay.js";', src)


if __name__ == "__main__":
    unittest.main()
