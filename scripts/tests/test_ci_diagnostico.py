import importlib.util
import platform
import shutil
import sys
import unittest


class TestCIDiagnostico(unittest.TestCase):
    """Diagnóstico de plataforma para la matriz de CI (EJEC-0A, T1).

    Solo imprime la foto (intérprete, SO, arquitectura, disponibilidad de `fcntl` y
    herramientas externas) para clasificar fallos por sistema. El diagnóstico vive en
    el log de la corrida; las aserciones verifican que la línea salió completa.
    """

    def test_diagnostico_plataforma(self):
        fcntl_ok = importlib.util.find_spec("fcntl") is not None
        linea = ("CI-diagnostico "
                 f"python={sys.version.split()[0]} "
                 f"sistema={platform.system()} "
                 f"maquina={platform.machine()} "
                 f"fcntl={fcntl_ok} "
                 + " ".join(
                     f"{h}={shutil.which(h) is not None}"
                     for h in ("git", "gh", "node", "npm")
                 ))
        print(linea)
        self.assertIn("CI-diagnostico", linea)
        self.assertIn(f"fcntl={fcntl_ok}", linea)


if __name__ == "__main__":
    unittest.main()
