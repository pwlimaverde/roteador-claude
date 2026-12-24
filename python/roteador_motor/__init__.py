"""Motor do roteador: núcleo puro, portas, adaptadores e extensões (plano 49, 4.1).

Regra de dependência:
- `nucleo/` não importa nada de `portas/`, `adaptadores/` nem `extensoes/`, nem
  faz E/S (sem arquivo, rede, relógio ou ambiente);
- `portas/` só define contratos (Protocol) e pode usar tipos do `nucleo`;
- `adaptadores/` implementam as portas e podem usar `nucleo` e `portas`;
- `extensoes/` recebem o contexto por uma interface fixa e não acessam internos.

A aplicação em transição (os ganchos de `hooks/`) usa o pacote; a verificação
das camadas fica em `ferramentas/checar_camadas.py`.
"""

VERSAO_MOTOR = "0.5.0"
