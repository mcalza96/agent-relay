"""Resultados del planificador MOVER/RETIRO y helpers puros de detección (R5)."""
import ast
import re
from dataclasses import dataclass, field


def _segmento(texto, nodo):
    return ast.get_source_segment(texto, nodo) or ast.unparse(nodo)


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
    borrados: list = field(default_factory=list)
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

    def conteos(self):
        """Conteos por regla, para que el revisor no tenga que leer el diff."""
        contados = {}
        for e in self.ediciones:
            clave = f"EDIT {e.regla}"
            contados[clave] = contados.get(clave, 0) + 1
        for h in self.pendientes:
            clave = f"PENDIENTE {h.regla}"
            contados[clave] = contados.get(clave, 0) + 1
        for ruta in self.borrados:
            contados["BORRADO X7"] = contados.get("BORRADO X7", 0) + 1
        return [f"{clave}: {contados[clave]}" for clave in sorted(contados)]


class Decisiones:
    """Decisiones del manifiesto: literales, casos revisados, modo y retirar."""

    def __init__(self, crudo=None):
        crudo = crudo or {}
        self.literales = list(crudo.get("literal", []))
        self.revisados = list(crudo.get("revisado", []))
        self.usadas = set()
        self.paquete = crudo.get("paquete")
        self.ticket = crudo.get("ticket")
        self.modo = crudo.get("modo")
        self.retirar = crudo.get("retirar", False)

    def literal(self, ctx, nodo, valor):
        """Aplica un `[[literal]]` si calza; devuelve True si consumió el sitio."""
        linea = ctx.linea_de(nodo)
        texto_linea = ctx.texto.splitlines()[linea - 1]
        for i, dec in enumerate(self.literales):
            if dec.get("archivo") != ctx.ruta or valor != dec.get("literal"):
                continue
            if dec.get("contexto") and dec["contexto"] not in texto_linea:
                continue
            self.usadas.add(("literal", i))
            forma = dec.get("forma")
            if forma == "conservar":
                return True
            nuevo = _valor_decision(forma, valor, dec, ctx)
            if nuevo is None:
                ctx.pendientes.append(Hallazgo(ctx.ruta, linea, "D1",
                                               f"decisión {forma!r} no resuelve {valor!r}"))
                return True
            segmento = _segmento(ctx.texto, nodo)
            inicio = ctx.texto.find(segmento, ctx.offset(nodo))
            if inicio < 0:
                inicio, fin = ctx.offset(nodo), ctx.offset(nodo) + len(segmento)
            else:
                fin = inicio + len(segmento)
            if re.match(r'(?i)[rbu]*["\']', segmento):
                despues = f'"{nuevo}"'
            else:
                despues = nuevo  # parte de un f-string: no trae comillas
            ctx.plan.ediciones.append(Edicion(ctx.ruta, ctx.linea_de(nodo), "D1",
                                              f'"{valor}"', despues, inicio, fin))
            return True
        return False

    def suprime(self, ctx, regla, fragmento):
        for i, dec in enumerate(self.revisados):
            if dec.get("archivo") != ctx.ruta or dec.get("regla") != regla:
                continue
            if dec.get("contexto") and dec["contexto"] not in fragmento:
                continue
            self.usadas.add(("revisado", i))
            return True
        return False

    def muertas(self):
        todas = {("literal", i) for i in range(len(self.literales))}
        todas |= {("revisado", i) for i in range(len(self.revisados))}
        return sorted(todas - self.usadas, key=str)


def _valor_decision(forma, literal, dec, ctx):
    """Valor nuevo de un `[[literal]]`: sin adivinar, solo desde la tabla."""
    for par in ctx.pares:
        vieja, nueva, viejo = par.vieja, par.nueva, par.viejo
        cola = vieja.split("/")[-1]
        prefijo = vieja[:-len(cola)]
        if literal == cola:
            return f"{ctx.tabla[viejo][0]}/{ctx.tabla[viejo][1]}.py" if forma == "ruta" \
                else f'{ctx.tabla[viejo][1]}.py'
        if literal == prefijo + cola:
            objetivo = f"{ctx.tabla[viejo][0]}/{ctx.tabla[viejo][1]}.py"
            return (prefijo + objetivo) if forma == "ruta" else \
                (prefijo + f'{ctx.tabla[viejo][1]}.py' if prefijo else f'{ctx.tabla[viejo][1]}.py')
    if forma == "ruta":
        for par in ctx.pares:
            for vieja in (par.vieja, par.vieja[len("scripts/"):]):
                if vieja in literal:
                    return literal.replace(vieja, par.nueva)
    # Un literal que no es nombre de archivo de la tabla solo puede conservarse.
    return None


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
