"""Armazém em arquivos: trava do sistema operacional, gravação atômica e log privado.

Usado pelo roteador (estado por sessão, rotação do log sob trava) e pela
continuidade. Só biblioteca padrão; funciona no Linux (flock) e no Windows
(msvcrt).
"""

from __future__ import annotations

import json
import os
import tempfile
import time
from contextlib import contextmanager
from pathlib import Path


def _tentar_travar(fd: int) -> bool:
    try:
        if os.name == "nt":
            import msvcrt

            os.lseek(fd, 0, os.SEEK_SET)
            msvcrt.locking(fd, msvcrt.LK_NBLCK, 1)
        else:
            import fcntl

            fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
        return True
    except OSError:
        return False


def _destravar(fd: int) -> None:
    try:
        if os.name == "nt":
            import msvcrt

            os.lseek(fd, 0, os.SEEK_SET)
            msvcrt.locking(fd, msvcrt.LK_UNLCK, 1)
        else:
            import fcntl

            fcntl.flock(fd, fcntl.LOCK_UN)
    except OSError:
        pass


@contextmanager
def trava(caminho: Path, espera_s: float):
    """Trava exclusiva sobre um arquivo fixo; `TimeoutError` se não vier em `espera_s`.

    O SO solta a trava quando o processo morre, então não há trava "velha" a
    adivinhar; o arquivo nunca é removido.
    """
    caminho.parent.mkdir(parents=True, exist_ok=True)
    fd = os.open(caminho, os.O_RDWR | os.O_CREAT, 0o600)
    try:
        limite = time.monotonic() + espera_s
        while not _tentar_travar(fd):
            if time.monotonic() >= limite:
                raise TimeoutError(str(caminho))
            time.sleep(0.02)
        try:
            yield
        finally:
            _destravar(fd)
    finally:
        os.close(fd)


def ler_json(caminho: Path) -> dict | None:
    try:
        dado = json.loads(caminho.read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return None
    return dado if isinstance(dado, dict) else None


def gravar_json(caminho: Path, dado: dict, *, indent: int | None = 1) -> None:
    """Gravação atômica (temporário + `os.replace`), modo 600."""
    caminho.parent.mkdir(parents=True, exist_ok=True)
    fd, tmp = tempfile.mkstemp(prefix=f".{caminho.name}.", suffix=".tmp", dir=caminho.parent)
    try:
        with os.fdopen(fd, "w", encoding="utf-8") as arq:
            arq.write(json.dumps(dado, ensure_ascii=False, indent=indent))
            arq.write("\n")
        for tentativa in range(20):
            try:
                os.replace(tmp, caminho)
                return
            except PermissionError:  # Windows: leitor com o arquivo aberto
                time.sleep(0.05 * (tentativa + 1))
        os.replace(tmp, caminho)
    except BaseException:
        try:
            os.unlink(tmp)
        except OSError:
            pass
        raise


def abrir_log_privado(caminho: Path):
    """Abre o log para acréscimo com modo 600: ele cita pedidos e comandos do dono."""
    caminho.parent.mkdir(parents=True, exist_ok=True)
    fd = os.open(caminho, os.O_WRONLY | os.O_APPEND | os.O_CREAT, 0o600)
    if hasattr(os, "fchmod"):  # arquivo antigo, criado com 644 antes desta regra
        try:
            os.fchmod(fd, 0o600)
        except OSError:
            pass
    return os.fdopen(fd, "a", encoding="utf-8")


def acrescentar_jsonl(caminho: Path, linha: dict, *, max_bytes: int, espera_s: float = 2.0) -> None:
    """Acrescenta uma linha ao JSONL, girando para `<nome>.1` acima de `max_bytes`.

    A rotação e a escrita ficam sob a mesma trava (`<nome>.lock`): duas sessões em
    paralelo não perdem linhas na troca (N8 do plano 49). Sem a trava no prazo, a
    linha é escrita sem girar (append é atômico para linhas curtas).
    """
    texto = json.dumps(linha, ensure_ascii=False) + "\n"
    try:
        with trava(caminho.with_name(caminho.name + ".lock"), espera_s):
            if caminho.exists() and caminho.stat().st_size > max_bytes:
                os.replace(caminho, caminho.with_name(caminho.name + ".1"))
            with abrir_log_privado(caminho) as arq:
                arq.write(texto)
    except TimeoutError:
        with abrir_log_privado(caminho) as arq:
            arq.write(texto)
