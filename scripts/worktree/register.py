"""Request lookup by PR; registration itself is native (`relay dev_worktree registrar-pr`)."""
from __future__ import annotations

from core.records import pedidos_de_pr  # CORTE-CAPAS-MAILBOX: capa 0


_pedidos_de_pr = pedidos_de_pr  # CORTE-CAPAS-MAILBOX: single definition, in core.records
