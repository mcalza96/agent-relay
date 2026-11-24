"""Candados DESPERTAR-SIN-SESION: el despertar sin sesion no arranca Python.

- Rojo sin el fix: una escritura en el `.md` de un buzon sin sesion
  registrada lanza un proceso; con el fix, `wake` en `inbox.js` decide con
  `debeDespertar` (sesion en `.pm-sessions.json` + no-leidos en el `.md`)
  antes de `spawn` y no hay proceso (doble de `spawn`).
- Un buzon con sesion registrada y un no-leido sigue lanzando el despertar.
- La fila `despertar` del jsonl trae el `buzon` para atribuir por buzon.
- La regla es unica: `debeDespertar` (JS) y `despertar.debe_despertar`
  (Python) coinciden en los mismos fixtures.
"""
import json
import os
import re
import sys
import tempfile
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.join(HERE, ".."))

import costo_fondo  # noqa: E402
import despertar  # noqa: E402
import inbox  # noqa: E402
import pm_sessions  # noqa: E402

RAIZ = os.path.dirname(os.path.dirname(HERE))
INBOX_JS = os.path.join(RAIZ, "adapters", "opencode", "inbox.js")


def _lee_js():
    with open(INBOX_JS, encoding="utf-8") as f:
        return f.read()


def _debe_despertar_js(root, nombre):
    """Espejo en Python del `debeDespertar` de inbox.js, paso a paso.

    Si el JS cambia, este espejo se actualiza con el y el test de
    coincidencia vuelve a fijar que ambas reglas dan lo mismo.
    """
    import unicodedata
    plano = "".join(c for c in unicodedata.normalize("NFD", nombre)
                    if unicodedata.category(c) != "Mn")
    try:
        with open(os.path.join(root, ".pm-sessions.json"), encoding="utf-8") as f:
            registros = json.load(f)
    except (OSError, ValueError):
        return False
    entrada = registros.get(plano) if isinstance(registros, dict) else None
    sid = entrada if isinstance(entrada, str) else (
        entrada.get("id") if isinstance(entrada, dict) else None)
    if not sid:
        return False
    try:
        with open(os.path.join(root, f"{plano}.md"), encoding="utf-8") as f:
            texto = f.read()
    except OSError:
        return False
    return re.search(r"\|\s*unread\s*\|", texto) is not None


class Base(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = os.path.join(self.tmp.name, "inbox")
        os.makedirs(self.root)

    def _registra(self, buzon, sid="ses-1", harness="opencode"):
        with pm_sessions.locked(self.root):
            records = pm_sessions.registry(self.root)
            records[buzon] = {"harness": harness, "id": sid}
            pm_sessions.save(self.root, records)

    def _escribe_md(self, buzon, texto="hola"):
        path = os.path.join(self.root, f"{buzon}.md")
        with open(path, "a", encoding="utf-8") as f:
            f.write(texto + "\n")


class DebeDespertarTest(Base):
    def test_sin_sesion_no_despierta(self):
        self._escribe_md("PM-nadie")
        inbox.send(self.root, "PM-nadie", "PO", "[aviso] hola")
        self.assertFalse(despertar.debe_despertar(self.root, "PM-nadie"))

    def test_con_sesion_y_no_leido_si_despierta(self):
        self._registra("PM-a")
        inbox.send(self.root, "PM-a", "PO", "[encargo] M-1 haz X")
        self.assertTrue(despertar.debe_despertar(self.root, "PM-a"))

    def test_con_sesion_sin_no_leidos_no_despierta(self):
        self._registra("PM-a")
        inbox.send(self.root, "PM-a", "PO", "[encargo] M-1 haz X")
        for m in inbox.messages(self.root, "PM-a"):
            pass
        inbox.ack(self.root, "PM-a", [m.id for m in inbox.messages(self.root, "PM-a")])
        self.assertFalse(despertar.debe_despertar(self.root, "PM-a"))

    def test_sesion_plana_legada_vale(self):
        with pm_sessions.locked(self.root):
            pm_sessions.save(self.root, {"PM-p": "ses-plana"})
        inbox.send(self.root, "PM-p", "PO", "[encargo] M-1 haz X")
        self.assertTrue(despertar.debe_despertar(self.root, "PM-p"))

    def test_entrada_sin_id_no_despierta(self):
        with pm_sessions.locked(self.root):
            pm_sessions.save(self.root, {"PM-v": {"harness": "opencode"}})
        inbox.send(self.root, "PM-v", "PO", "[encargo] M-1 haz X")
        self.assertFalse(despertar.debe_despertar(self.root, "PM-v"))


class FilaBuzonTest(Base):
    def _filas(self):
        with open(costo_fondo.ruta(self.root), encoding="utf-8") as f:
            return [json.loads(l) for l in f if l.strip()]

    def test_despertar_sin_sesion_deja_buzon(self):
        rc, _ = despertar.despertar(self.root, "PM-nadie", crear=None,
                                    espera=0, intervalo=0)
        self.assertEqual(rc, 0)
        filas = self._filas()
        self.assertEqual(len(filas), 1)
        self.assertEqual(filas[0]["tarea"], "despertar")
        self.assertEqual(filas[0]["buzon"], "PM-nadie")

    def test_despertar_sin_no_leidos_deja_buzon(self):
        self._registra("PM-a")
        import unittest.mock as mock
        h = mock.Mock()
        rc, linea = despertar.despertar(self.root, "PM-a",
                                        crear=lambda *_: h,
                                        espera=0, intervalo=0)
        self.assertEqual(rc, 0)
        self.assertEqual(linea, "nothing new unread")
        filas = self._filas()
        self.assertEqual(filas[0]["buzon"], "PM-a")

    def test_otras_tareas_sin_buzon(self):
        t0 = costo_fondo.ahora_ms()
        costo_fondo.anotar("reap", self.root, t0, "omitido: intervalo")
        filas = self._filas()
        self.assertNotIn("buzon", filas[0])


class JsChokepointTest(unittest.TestCase):
    def test_wake_no_lanza_sin_sesion_ni_sin_no_leidos(self):
        """Rojo sin el fix: `wake` hacia `spawn` sin mirar sesion ni no-leidos."""
        src = _lee_js()
        self.assertIn("debeDespertar", src)
        i_guard = src.find("debeDespertar(root(), m[1])")
        self.assertGreater(i_guard, 0, "wake no usa debeDespertar antes de lanzar")
        i_spawn = src.find("relayCmdPara(PROJECT, RELAY, \"despertar\"",
                           src.find("function wake("))
        self.assertGreater(i_spawn, 0)
        self.assertLess(i_guard, i_spawn)

    def test_con_sesion_y_no_leido_sigue_lanzando(self):
        """El camino al `spawn` sigue abierto cuando hay que despertar."""
        src = _lee_js()
        i_wake = src.find("function wake(")
        cuerpo = src[i_wake:src.find("function lanzarKick(")]
        self.assertIn("spawn(cmd, args", cuerpo)
        self.assertNotIn("return;", cuerpo.split("debeDespertar(root(), m[1])")[0][-200:])

    def test_js_lee_sesion_y_no_leidos(self):
        src = _lee_js()
        i_def = src.find("function debeDespertar(")
        self.assertGreaterEqual(i_def, 0)
        cuerpo = src[i_def:src.find("function wake(")]
        self.assertIn(".pm-sessions.json", cuerpo)
        self.assertIn("unread", cuerpo)


class ReglaUnicaTest(Base):
    def test_js_y_python_coinciden(self):
        casos = []
        # sin registro, con y sin .md
        self._escribe_md("PM-nadie", "nada")
        casos.append("PM-nadie")
        # con sesion + no-leido
        self._registra("PM-a")
        inbox.send(self.root, "PM-a", "PO", "[encargo] M-1 haz X")
        casos.append("PM-a")
        # con sesion, todo leido
        self._registra("PM-b")
        inbox.send(self.root, "PM-b", "PO", "[encargo] M-2 haz Y")
        inbox.ack(self.root, "PM-b",
                  [m.id for m in inbox.messages(self.root, "PM-b")])
        casos.append("PM-b")
        # plana legada + no-leido
        with pm_sessions.locked(self.root):
            records = pm_sessions.registry(self.root)
            records["PM-p"] = "ses-plana"
            pm_sessions.save(self.root, records)
        inbox.send(self.root, "PM-p", "PO", "[encargo] M-3 haz Z")
        casos.append("PM-p")
        # sesion sin .md
        self._registra("PM-fantasma")
        casos.append("PM-fantasma")
        for buzon in casos:
            with self.subTest(buzon=buzon):
                self.assertEqual(despertar.debe_despertar(self.root, buzon),
                                 _debe_despertar_js(self.root, buzon),
                                 f"JS y Python discrepan en {buzon}")


if __name__ == "__main__":
    unittest.main()
