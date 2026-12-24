"""Agendadores do verificador da continuidade (porta `Agendador`; plano 49, 4.6 e 4.8).

O timer roda fora do Claude Code e não recebe `${CLAUDE_PLUGIN_ROOT}` nem
`${CLAUDE_PLUGIN_DATA}`: cada arquivo gerado grava o caminho resolvido do
executável e do estado. Depois de `claude plugin update` (a pasta do plugin muda
a cada versão), rode o `instalar --agendador` de novo.

Os adaptadores só geram texto e a lista de comandos de ativação; quem grava e
quem executa é o instalador (`--aplicar`), para o teste rodar sem tocar no SO.
"""

from __future__ import annotations

import shlex
from pathlib import Path
from xml.sax.saxutils import escape

NOME = "roteador-continuidade"


def _linha_env_systemd(nome: str, valor: str) -> str:
    # Aspas duplas e barra invertida escapadas: valor com espaço continua inteiro.
    return 'Environment="{}={}"'.format(nome, valor.replace("\\", "\\\\").replace('"', '\\"'))


class AgendadorSystemd:
    """Service oneshot + timer. `KillMode=process`: o trabalhador destacado sobrevive ao serviço (D11)."""

    nome = "systemd"

    def __init__(self, usuario: bool = False):
        self.usuario = usuario

    def destino_padrao(self) -> Path:
        return Path.home() / ".config" / "systemd" / "user" if self.usuario else Path("/etc/systemd/system")

    def arquivos(self, executavel: list[str], ambiente: dict[str, str], intervalo_min: int) -> dict[str, str]:
        envs = "\n".join(_linha_env_systemd(k, v) for k, v in sorted(ambiente.items()))
        comando = " ".join(shlex.quote(p) for p in executavel)
        service = f"""# Gerado por `roteador instalar --agendador systemd`; não edite à mão.
# Verificador da continuidade após limite de uso do Claude Code.
[Unit]
Description=Roteador: verificador da continuidade apos limite de uso
After=network-online.target
Wants=network-online.target

[Service]
Type=oneshot
{envs}
ExecStart={comando}
# O trabalhador destacado de cada retomada precisa sobreviver ao fim do oneshot.
KillMode=process
TimeoutStartSec=5h
Nice=5
# Sob pressão de memória, o kernel mata a retomada antes de qualquer serviço do sistema.
OOMScoreAdjust=900
"""
        timer = f"""# Gerado por `roteador instalar --agendador systemd`; não edite à mão.
[Unit]
Description=Roteador: agenda o verificador da continuidade

[Timer]
OnBootSec=3min
OnCalendar=*:0/{intervalo_min}
Persistent=true
AccuracySec=30s

[Install]
WantedBy=timers.target
"""
        return {f"{NOME}.service": service, f"{NOME}.timer": timer}

    def _systemctl(self) -> list[str]:
        return ["systemctl", "--user"] if self.usuario else ["systemctl"]

    def comandos_ativar(self, destino: Path) -> list[list[str]]:
        return [self._systemctl() + ["daemon-reload"], self._systemctl() + ["enable", "--now", f"{NOME}.timer"]]

    def comandos_remover(self, destino: Path) -> list[list[str]]:
        return [self._systemctl() + ["disable", "--now", f"{NOME}.timer"], self._systemctl() + ["daemon-reload"]]


class AgendadorCron:
    """Uma linha de crontab; a ativação junta a linha ao crontab do usuário sem duplicar."""

    nome = "cron"
    MARCA = "# roteador-continuidade"

    def destino_padrao(self) -> Path:
        return Path.home() / ".claude" / "roteador-continuidade" / "agendador"

    def arquivos(self, executavel: list[str], ambiente: dict[str, str], intervalo_min: int) -> dict[str, str]:
        envs = " ".join(f"{k}={shlex.quote(v)}" for k, v in sorted(ambiente.items()))
        comando = " ".join(shlex.quote(p) for p in executavel)
        linha = f"*/{intervalo_min} * * * * {envs} {comando} >/dev/null 2>&1 {self.MARCA}\n"
        return {f"{NOME}.cron": linha}

    def comandos_ativar(self, destino: Path) -> list[list[str]]:
        arquivo = shlex.quote(str(destino / f"{NOME}.cron"))
        return [["sh", "-c", f"(crontab -l 2>/dev/null | grep -v '{self.MARCA}'; cat {arquivo}) | crontab -"]]

    def comandos_remover(self, destino: Path) -> list[list[str]]:
        return [["sh", "-c", f"crontab -l 2>/dev/null | grep -v '{self.MARCA}' | crontab -"]]


class AgendadorSchtasks:
    """Tarefa agendada do Windows (XML do Agendador de Tarefas)."""

    nome = "schtasks"
    TAREFA = "\\Roteador\\Continuidade"

    def destino_padrao(self) -> Path:
        return Path.home() / ".claude" / "roteador-continuidade" / "agendador"

    def arquivos(self, executavel: list[str], ambiente: dict[str, str], intervalo_min: int) -> dict[str, str]:
        # O Agendador não tem variáveis por tarefa: o comando passa por `cmd /c set ... &&`.
        sets = " && ".join(f'set "{k}={v}"' for k, v in sorted(ambiente.items()))
        programa = " ".join(f'"{p}"' if " " in p else p for p in executavel)
        argumentos = escape(f"/c {sets} && {programa}" if sets else f"/c {programa}")
        xml = f"""<?xml version="1.0" encoding="UTF-16"?>
<!-- Gerado por `roteador instalar --agendador schtasks`; não edite à mão. -->
<Task version="1.4" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo><Description>Roteador: verificador da continuidade</Description></RegistrationInfo>
  <Triggers>
    <TimeTrigger>
      <Repetition><Interval>PT{intervalo_min}M</Interval><StopAtDurationEnd>false</StopAtDurationEnd></Repetition>
      <StartBoundary>2026-01-01T00:00:00</StartBoundary>
      <Enabled>true</Enabled>
    </TimeTrigger>
  </Triggers>
  <Settings>
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <ExecutionTimeLimit>PT5H</ExecutionTimeLimit>
    <Priority>7</Priority>
  </Settings>
  <Actions Context="Author">
    <Exec><Command>cmd.exe</Command><Arguments>{argumentos}</Arguments></Exec>
  </Actions>
</Task>
"""
        return {f"{NOME}.xml": xml}

    def comandos_ativar(self, destino: Path) -> list[list[str]]:
        return [["schtasks", "/Create", "/TN", self.TAREFA, "/XML", str(destino / f"{NOME}.xml"), "/F"]]

    def comandos_remover(self, destino: Path) -> list[list[str]]:
        return [["schtasks", "/Delete", "/TN", self.TAREFA, "/F"]]


def agendador(nome: str, usuario: bool = False):
    if nome == "systemd":
        return AgendadorSystemd(usuario=usuario)
    if nome == "cron":
        return AgendadorCron()
    if nome == "schtasks":
        return AgendadorSchtasks()
    raise ValueError(f"agendador desconhecido: {nome} (use systemd, cron ou schtasks)")
