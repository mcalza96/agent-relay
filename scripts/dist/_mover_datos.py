"""Resultados del planificador MOVER y helpers puros de detección (R5)."""
import ast
from dataclasses import dataclass, field


@dataclass(frozen=True)
class Edicion:
    archivo: str
    linea: int
    regla: str
    antes: str
    despues: str
    inicio: int
    fin: int


@dataclass(frozen=True)
class Hallazgo:
    archivo: str
    linea: int
    regla: str
    fragmento: str


@dataclass(frozen=True)
class Par:
    viejo: str
    vieja: str
    nueva: str
    estado: str


@dataclass
class Plan:
    paquete: str
    pares: list = field(default_factory=list)
    mv: list = field(default_factory=list)
    ediciones: list = field(default_factory=list)
    puentes: list = field(default_factory=list)
    pendientes: list = field(default_factory=list)
    avisos: list = field(default_factory=list)
    textos: dict = field(default_factory=dict)
    codigo: int = 0

    @property
    def por_mover(self):
        return [p for p in self.pares if p.estado == "a"]

    def editadas(self):
        return {e.archivo for e in self.ediciones}

    def con_puente(self):
        return {vieja for vieja, _ in self.puentes}

    def lineas(self):
        """Salida humana: una línea por sitio, ordenada y determinista."""
        filas = []
        for e in self.ediciones:
            filas.append((e.archivo, e.linea, "EDIT", f"{e.regla}: {e.antes} → {e.despues}"))
        for h in self.pendientes:
            filas.append((h.archivo, h.linea, "PENDIENTE", f"{h.regla}: {h.fragmento}"))
        for h in self.avisos:
            filas.append((h.archivo, h.linea, "AVISO", f"{h.regla}: {h.fragmento}"))
        return [f"{tipo} {archivo}:{linea} {texto}"
                for archivo, linea, tipo, texto in sorted(filas,
                                                          key=lambda f: (f[0], f[1], f[2], f[3]))]


def con_base(valor, ctx):
    """¿El nombre PELADO pertenece a una ruta vieja CON carpeta (`dw/x.py`)?"""
    return "/" not in valor and any(
        "/" in v.removeprefix("scripts/") and v.endswith("/" + valor)
        for v in ctx.rutas_viejas)


def _escribe(llamada):
    if isinstance(llamada.func, ast.Attribute) and llamada.func.attr in (
            "write_text", "write_bytes", "write", "mkdir", "touch"):
        return True
    if isinstance(llamada.func, ast.Name) and llamada.func.id == "open":
        modo = llamada.args[1].value if len(llamada.args) > 1 \
            and isinstance(llamada.args[1], ast.Constant) else ""
        return any(m in str(modo) for m in ("w", "a", "x"))
    return False


def escrituras(arbol):
    """Literales de path usados para ESCRIBIR en un fixture (no se reescriben)."""
    llamadas = [n for n in ast.walk(arbol) if isinstance(n, ast.Call)
                and n.args and _escribe(n)]
    nombres = {n.func.value.id for n in llamadas
               if isinstance(n.func, ast.Attribute) and isinstance(n.func.value, ast.Name)}
    raices = [n.args[0] for n in llamadas]
    raices += [n.func.value for n in llamadas if isinstance(n.func, ast.Attribute)]
    for n in ast.walk(arbol):
        if isinstance(n, ast.Assign):
            raices += [n.value for d in n.targets
                       if isinstance(d, ast.Name) and d.id in nombres]
    return {id(h) for r in raices for h in ast.walk(r)
            if isinstance(h, ast.Constant) and isinstance(h.value, str)}
