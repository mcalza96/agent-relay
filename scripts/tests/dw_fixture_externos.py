"""RUST-66: the doubles the native close reads from outside Python.

The session states go to `session_v2` of `OPENCODE_DB`; the `gh` double sits on
the fixture's PATH for the deploy state.
"""
import json
import sys

_GH_FALSO = '''import json, sys
estado = json.load(open({estado!r}))
args = sys.argv[1:]
if args[:2] == ["api", "--paginate"]:
    print(json.dumps([[]])); sys.exit(0)
if args and args[0] == "api":
    ruta = args[-1]
    if ruta.endswith("/statuses"):
        print(json.dumps(estado["statuses"])); sys.exit(0)
    if "deployments" in ruta:
        print(json.dumps(estado["deployments"])); sys.exit(0)
    clave = "api " + ruta
    if clave in estado:
        print(json.dumps(estado[clave])); sys.exit(0)
print("gh falso: sin respuesta para " + " ".join(args), file=sys.stderr); sys.exit(1)
'''


class _EstadosEnBase(dict):
    """Estados del doble, reflejados en `session_v2` de `OPENCODE_DB` para el binario
    (RUST-66-CERRAR: `cerrar` nativo lee la sesión de la base de opencode)."""

    def __init__(self, database):
        super().__init__()
        self.database = database

    def _volcar(self):
        if self.database is None:
            return
        import sqlite3
        import contextlib
        with contextlib.closing(sqlite3.connect(self.database)) as db, db:
            db.execute("create table if not exists session_v2 (id text primary key,"
                       " time_archived int, time_busy int, time_idle int)")
            db.execute("delete from session_v2")
            db.executemany("insert into session_v2 values (?, null, ?, ?)",
                           [(sid, *((2, 1) if e == "ocupada" else (1, 2))) for sid, e in self.items()])

    def __setitem__(self, k, v):
        super().__setitem__(k, v)
        self._volcar()

    def __delitem__(self, k):
        super().__delitem__(k)
        self._volcar()

    def pop(self, *a):
        v = super().pop(*a)
        self._volcar()
        return v

    def setdefault(self, k, v=None):
        r = super().setdefault(k, v)
        self._volcar()
        return r


def _escribir_gh(caso, statuses=None):
    """RUST-66: the `gh` double on the fixture's PATH; the native close asks it for deploys."""
    if statuses is not None:
        caso.statuses = statuses
    estado = caso.base / 'gh-estado.json'
    estado.write_text(json.dumps({'deployments': getattr(caso, 'deployments', []),
                                  'statuses': getattr(caso, 'statuses', [])}))
    gh = caso.base / 'bin' / 'gh'
    gh.write_text(f'#!{sys.executable}\n' + _GH_FALSO.format(estado=str(estado)))
    gh.chmod(0o755)


class HarnessEstadoFixture:
    """Doble mínimo del puerto para los estados que consulta el núcleo."""

    def __init__(self, database=None):
        self.estados = _EstadosEnBase(database)

    def crear(self, root):
        return self

    def estado(self, sid):
        if sid not in self.estados:
            raise KeyError(sid)
        return {"estado": self.estados[sid]}

    def lanzar(self, pedido):
        pedido["ejecutar"]([], pedido["prompt"], pedido["directorio"],
                           pedido["al_observar"],
                           lambda line: json.loads(line).get("sessionID"))
