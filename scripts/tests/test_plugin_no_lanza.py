#!/usr/bin/env python3
"""PLUGIN-NO-LANZA · el plugin de opencode deja de lanzar el núcleo.

Candado estático: `inbox.js` no nombra el lanzador ni tiene un spawn de Python
para lanzar. Candado funcional: dos instancias del plugin en el mismo proceso,
con un minuto simulado y `spawn` doblado, no crean ningún proceso del lanzador
(antes creaban dos). El despertar por mensaje sigue intacto y el reap sigue en
el plugin hasta REAP-EN-FONDO.

La prueba funcional es de integración: necesita el runtime de node para ejecutar
el plugin real; `spawn` está doblado, así que no se lanza ningún proceso.
"""
import json
import os
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
from integracion import integracion  # noqa: E402
from worktree_fixture import lento  # noqa: E402

INBOX_JS = os.path.realpath(os.path.join(HERE, "../../adapters/opencode/inbox.js"))
LIB = os.path.realpath(os.path.join(HERE, "../../adapters/lib"))
TIENE_NODE = shutil.which("node") is not None

CHILD_IMPORT = 'import { execFileSync, spawn } from "node:child_process";'
FS_IMPORT = ('import { appendFileSync, closeSync, existsSync, fstatSync, openSync, '
             'readFileSync, readSync, watch, writeFileSync } from "node:fs";')
RELAY_IMPORT = 'import { relayCmdPara } from "../lib/relay.js";'


class EstaticoTest(unittest.TestCase):
    def _js(self):
        with open(INBOX_JS, encoding="utf-8") as f:
            return f.read()

    def test_inbox_js_no_nombra_ni_lanza_el_lanzador(self):
        js = self._js()
        for prohibido in ("lanzar.py", 'run("python3"', "LANZAR", "esLider",
                          "barridoRuta", "tieneAgentesOpenCode", "lanzarKick",
                          "armarCola", "watch(qdir", "createHash", "linkSync",
                          "BARRIDO_TTL_S"):
            self.assertNotIn(prohibido, js, prohibido)

    def test_despertar_y_reap_siguen_en_el_plugin(self):
        js = self._js()
        self.assertIn("debeDespertar(root(), m[1])", js)
        self.assertIn("marcarCorreo(root(), m[1])", js)
        self.assertIn("setInterval(() => {", js)
        self.assertIn('relayCmdPara(PROJECT, RELAY, "despertar", "--reap"', js)


@integracion
@lento('node real ejecuta el plugin: dos createInbox y un minuto simulado con spawn doblado')
@unittest.skipUnless(TIENE_NODE, "sin node: no se puede ejecutar el plugin")
class MinutoSimuladoTest(unittest.TestCase):
    """Dos `createInbox` en el mismo proceso; un tick simulado, sin procesos reales."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.gestion = os.path.join(self.tmp.name, "ges")
        self.root = os.path.join(self.gestion, "inbox")
        os.makedirs(os.path.join(self.gestion, ".sesiones"))
        os.makedirs(self.root)
        self._viejo = {k: os.environ.get(k) for k in ("GESTION", "SCRUM_GESTION")}
        os.environ["GESTION"] = self.gestion
        os.environ["SCRUM_GESTION"] = self.gestion
        self.addCleanup(self._restaurar)

    def _restaurar(self):
        for k, v in self._viejo.items():
            if v is None:
                os.environ.pop(k, None)
            else:
                os.environ[k] = v

    @staticmethod
    def _es_lanzador(spawn):
        return ("lanzar.py" in spawn["cmd"]
                or any("lanzar.py" in str(a) for a in spawn["args"]))

    def _modulo_doblado(self, nombre, inyectar_lanzamiento=False):
        with open(INBOX_JS, encoding="utf-8") as f:
            src = f.read()
        self.assertIn(CHILD_IMPORT, src)
        src = src.replace(CHILD_IMPORT,
                          'import { execFileSync } from "node:child_process";\n'
                          'const __spawns = (globalThis.__spawns ||= []);\n'
                          'const spawn = (cmd, args) => { __spawns.push({ cmd, args }); '
                          'return { unref() {} }; };')
        self.assertIn(FS_IMPORT, src)
        src = src.replace(FS_IMPORT, FS_IMPORT.replace(", watch,", ",")
                          + '\nconst watch = () => ({ close() {} });')
        self.assertIn(RELAY_IMPORT, src)
        src = src.replace(RELAY_IMPORT, RELAY_IMPORT
                          + '\nconst setInterval = (fn, ms) => { '
                            '(globalThis.__intervals ||= []).push({ fn, ms }); return 0; };')
        for modulo in ("gestion", "relay"):
            viejo = 'from "../lib/%s.js";' % modulo
            self.assertIn(viejo, src)
            src = src.replace(viejo, "from %r" % Path(LIB, modulo + ".js").as_uri())
        if inyectar_lanzamiento:
            ancla = 'anotarTick(buz, t0, "hizo");'
            self.assertIn(ancla, src)
            src = src.replace(ancla,
                              'run("python3", "adapters/opencode/lanzar.py", buz, "--repo", PROJECT);\n'
                              '      ' + ancla)
        ruta = os.path.join(self.tmp.name, nombre)
        with open(ruta, "w", encoding="utf-8") as f:
            f.write(src)
        return ruta

    def _correr(self, inyectar_lanzamiento=False):
        modulo = self._modulo_doblado("doble.mjs", inyectar_lanzamiento)
        script = (
            "const m = await import(%r);\n"
            "const api = { session: { hook: async () => {} } };\n"
            "const a = m.createInbox(%r), b = m.createInbox(%r);\n"
            "await a.setup(api); await b.setup(api);\n"
            "for (const t of globalThis.__intervals || []) t.fn();\n"
            "console.log(JSON.stringify({ intervals: (globalThis.__intervals || []).length, "
            "spawns: globalThis.__spawns || [] }));\n"
        ) % (modulo, self.gestion, self.gestion)
        done = subprocess.run(["node", "--input-type=module", "-e", script],
                              capture_output=True, text=True, timeout=30)
        self.assertEqual(done.returncode, 0, done.stderr)
        return json.loads(done.stdout)

    def test_dos_instancias_un_minuto_no_crean_el_lanzador(self):
        corrida = self._correr()
        self.assertEqual(corrida["intervals"], 2, "el minuto simulado corrió en ambas instancias")
        spawns = corrida["spawns"]
        self.assertEqual(len(spawns), 2, "solo los dos reap; ningún lanzamiento")
        self.assertEqual([s for s in spawns if self._es_lanzador(s)], [])

    def test_el_candado_no_es_vacio_al_plantar_el_lanzamiento(self):
        corrida = self._correr(inyectar_lanzamiento=True)
        self.assertEqual(len([s for s in corrida["spawns"] if self._es_lanzador(s)]), 2)


if __name__ == "__main__":
    unittest.main()
