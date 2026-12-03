"""IMPORT-SIN-EFECTOS: ningún módulo del núcleo lee config al importarse.

El hijo corre sobre una copia de `scripts/` sin `.scrum.toml`, sin
`.agent-relay/`, sin `adapters/` y sin variables de gestión: importa la fuente
canónica de cada entrada de `core.layout.MODULES` y solo reporta los que
levantan excepción. Sin lista de exentos: el esperado es `{}`.

Sin sesión ni red: un único `python -I -c` por test, lanzado por el fixture.
"""
import sys
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
sys.path.insert(0, str(HERE.parent))

from core import layout  # noqa: E402
from core import paths  # noqa: E402
from integracion import integracion  # noqa: E402
from worktree_fixture import importar_aislado, lento  # noqa: E402


# La sonda se escribe en la copia del temporal y falla al importarse: prueba
# que el candado detecta efectos y no pasa vacío por no importar nada.
SONDA_EFECTO = "raise ValueError('efecto')"

# La otra sonda verifica, dentro del hijo, que los nombres de config que manda
# `contrato.NOMBRES` no existen en la copia ni en el temporal que la contiene.
SONDA_SIN_CONFIG = '''\
from pathlib import Path
from core import receipt_contract as contrato
assert contrato.NOMBRES, "contrato.NOMBRES vacío: la sonda no verificó nada"
directorio = Path(__file__).resolve().parent
for carpeta in (directorio, directorio.parent):
    for nombre in contrato.NOMBRES:
        candidato = carpeta / nombre
        if candidato.exists():
            raise AssertionError(f"config en el temporal: {candidato}")
'''


def _modulos():
    """Nombres importables de la fuente real de cada entrada canónica."""
    nombres = set()
    for viejo in layout.MODULES:
        partes = list(paths.fuente(viejo).relative_to(paths.SCRIPTS).with_suffix("").parts)
        if partes[-1] == "__init__":
            partes.pop()
        nombres.add(".".join(partes))
    return sorted(nombres)


@integracion
@lento("un hijo python que importa todo el núcleo")
class ImportSinEfectosTest(unittest.TestCase):
    def test_todo_modulo_importa_sin_config_ni_adapters(self):
        self.assertEqual(importar_aislado(_modulos()), {})

    def test_el_helper_ve_un_efecto_al_importar(self):
        fallos = importar_aislado(_modulos(),
                                  extra={"sonda_efecto": SONDA_EFECTO})
        self.assertEqual(fallos, {"sonda_efecto": "ValueError: efecto"})

    def test_aislado_no_ve_config_del_repo(self):
        fallos = importar_aislado(_modulos(),
                                  extra={"sonda_sin_config": SONDA_SIN_CONFIG})
        self.assertEqual(fallos, {})


if __name__ == "__main__":
    unittest.main()
