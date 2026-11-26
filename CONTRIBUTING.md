# Cómo contribuir

Este proyecto se distribuye bajo **AGPL-3.0-only**. Al enviar un cambio aceptas
que tu contribución entre bajo esa misma licencia; el texto completo está en
[LICENSE](LICENSE).

## DCO 1.1: `Signed-off-by`

Cada commit debe incluir una línea `Signed-off-by` con tu nombre y correo. Esa
línea certifica, según el [Developer Certificate of Origin 1.1](https://developercertificate.org),
que tienes derecho a enviar la contribución bajo la licencia del proyecto.

La forma más simple de generarla es:

```sh
git commit -s -m "Describe el cambio"
```

El resultante queda así:

```
Signed-off-by: Nombre Apellido <nombre@ejemplo.cl>
```

Un commit sin esa línea no se acepta: se puede corregir con
`git commit --amend -s` antes de enviarlo.

## Flujo de pull requests

Las PRs siguen el flujo del proyecto: trabajo en un worktree propio, un commit
por encargo con su reporte y evidencia, gates en verde y verificación del PM.
El PM abre la PR, el PO la presenta al dueño y ejecuta el merge una vez
verificado el cierre.
