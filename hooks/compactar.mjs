// Ponte da compactação. O Claude Code só aceita trocar as mensagens da conversa a partir de um
// módulo JavaScript; toda a lógica está no binário (`rust/cli/src/compactador.rs`). Qualquer
// falha, ou um `/compact` com instruções, segue para o resumo do próprio Claude Code.
export function register(on) {
  // Pasta em que a sessão nasceu: é dela a configuração, mesmo depois de um `cd`.
  let projeto
  on('session.start', async ($, e, next) => {
    projeto ??= e.cwd
    return next(e)
  })
  on('session.compact', async ($, e, next) => {
    if (e.instructions) return next(e)
    try {
      const { stdout } = await $.process.run([`${$.plugin.root}/bin/roteador`, 'compactar'], {
        stdin: JSON.stringify(e),
        env: projeto ? { CLAUDE_PROJECT_DIR: projeto } : {},
        timeoutMs: 25000,
      })
      const { mensagens, aviso } = JSON.parse(stdout)
      if (mensagens) {
        $.ui.log(`roteador: ${aviso}`)
        return { messages: mensagens.map((m) => (typeof m === 'number' ? e.messages[m] : m)) }
      }
    } catch {
      // Sem binário, prazo esgotado ou saída inválida.
    }
    return next(e)
  })
}
