//! Pausa antes do limite: a linha de status recebe o uso da cota e o guarda; perto do fim, a
//! sessão é avisada para salvar o ponto e parar, e o verificador a retoma depois da reabertura.

use crate::armazem::{gravar_json, ler_json};
use crate::caminhos::Caminhos;
use crate::continuidade::{de_iso, num};
use crate::relogio::{agora, hora_local};
use roteador_nucleo::json::campo;
use roteador_nucleo::tempo::escrever_iso;
use serde_json::{json, Map, Value};
use std::path::PathBuf;

/// Janelas que o Claude Code informa à linha de status, com o nome mostrado.
const JANELAS: [(&str, &str); 2] = [("five_hour", "5 horas"), ("seven_day", "7 dias")];
/// A leitura mais velha que isto não diz nada sobre agora.
const VALIDADE_S: i64 = 15 * 60;
/// A linha de status roda a cada resposta: a mesma leitura só é regravada depois disto.
const REGRAVAR_S: i64 = 60;

/// Janela perto do fim.
#[derive(Debug, PartialEq)]
pub struct NoFim {
    pub nome: &'static str,
    pub usado: f64,
    pub reset: i64,
}

/// Da conta, e não do projeto: fica na pasta da continuidade.
fn arquivo(c: &Caminhos) -> PathBuf {
    c.continuidade.join("cota.json")
}

/// Guarda o uso que veio na entrada da linha de status. Sem `rate_limits`, nada muda.
pub fn guardar(c: &Caminhos, entrada: &Value) {
    let mut janelas = Map::new();
    for (chave, _) in JANELAS {
        let j = campo(campo(entrada, "rate_limits"), chave);
        if let (Some(usado), Some(reset)) = (
            campo(j, "used_percentage").as_f64(),
            campo(j, "resets_at").as_f64(),
        ) {
            janelas.insert(
                chave.into(),
                json!({"usado": usado, "reset_em": escrever_iso(reset as i64)}),
            );
        }
    }
    if janelas.is_empty() {
        return;
    }
    let janelas = Value::Object(janelas);
    let arq = arquivo(c);
    let repetida = ler_json(&arq).is_some_and(|v| {
        campo(&v, "janelas") == &janelas
            && de_iso(campo(&v, "em")).is_some_and(|em| (0..REGRAVAR_S).contains(&(agora() - em)))
    });
    if !repetida {
        let _ = gravar_json(
            &arq,
            &json!({"em": escrever_iso(agora()), "janelas": janelas}),
        );
    }
}

/// A janela que passou de `pausa_cota_pct` (0 desliga). Com as duas no fim, a que reabre por
/// último: retomar antes dela só pararia de novo.
pub fn no_fim(c: &Caminhos, cfg: &Map<String, Value>) -> Option<NoFim> {
    let limite = num(cfg, "pausa_cota_pct");
    if limite <= 0.0 {
        return None;
    }
    let lida = ler_json(&arquivo(c))?;
    let em = de_iso(campo(&lida, "em"))?;
    let momento = agora();
    if !(0..VALIDADE_S).contains(&(momento - em)) {
        return None;
    }
    JANELAS
        .iter()
        .filter_map(|(chave, nome)| {
            let j = campo(campo(&lida, "janelas"), chave);
            Some(NoFim {
                nome,
                usado: campo(j, "usado").as_f64()?,
                reset: de_iso(campo(j, "reset_em"))?,
            })
        })
        .filter(|j| j.usado >= limite && j.reset > momento)
        .max_by_key(|j| j.reset)
}

/// O pedido à sessão. `relatar` diz como gravar o relatório da tarefa.
pub fn texto(j: &NoFim, relatar: Option<&str>) -> String {
    let ponto = match relatar {
        Some(como) => format!(
            "grave o ponto da tarefa com o pedido do usuário, os arquivos alterados, a branch, o estado do git \
             e os próximos passos (em Pendências), nos tópicos {como}. Com o ponto gravado, a tarefa é \
             retomada sozinha depois da reabertura"
        ),
        None => "diga ao usuário o que foi feito, os arquivos alterados, o estado do git e os próximos \
                 passos"
            .into(),
    };
    format!(
        "[cota] O uso da janela de {} está em {:.0}% e reabre às {}. Conclua só o passo atual, não abra \
         subagentes novos, {ponto}. Depois pare e avise o usuário. Se faltar muito pouco para terminar, \
         termine em vez de pausar.",
        j.nome,
        j.usado,
        hora_local(Some(j.reset))
    )
}
