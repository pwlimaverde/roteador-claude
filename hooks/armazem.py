"""Casca de compatibilidade: o armazém mora em `roteador_motor.adaptadores.armazem_arquivos`.

Mantém `import armazem` funcionando nos ganchos de `hooks/` (plano 49, 4.1): o
módulo real substitui esta casca em `sys.modules`, então patches e chamadas
valem sobre um objeto só.
"""

import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import caminhos  # noqa: E402,F401 - põe o pacote no sys.path
from roteador_motor.adaptadores import armazem_arquivos as _real  # noqa: E402

sys.modules[__name__] = _real
