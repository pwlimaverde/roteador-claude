//! Configuração: esquema v2, migração v1 → v2 e visão interna.

use serde_json::{json, Map, Value};
use thiserror::Error;

pub const VERSAO_ATUAL: i64 = 2;
pub const EXTENSOES: [&str; 4] = ["prevc", "execucao", "entrega_continua", "regras_projeto"];
pub const SKILL_ENTREGA: &str = "entrega-continua";

const DIRETAS: [&str; 15] = [
    "subagentes",
    "economia",
    "modo_padrao",
    "projeto",
    "niveis",
    "nivel_em_falha",
    "limiares",
    "politica",
    "tarefas",
    "janela_tarefa_anterior_min",
    "log_max_bytes",
    "skill_para_especialista",
    "modelo_minimo",
    "pares_concorrentes",
    "continuidade",
];

/// Configuração que não dá para usar.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum ConfigInvalida {
    #[error("versão de configuração desconhecida: {0}")]
    VersaoDesconhecida(i64),
    #[error("configuração sem a chave obrigatória `{0}`")]
    SemChave(&'static str),
    #[error("a configuração não é um objeto JSON")]
    NaoObjeto,
}

/// `versao` (sem ela, 1); aceita número, texto numérico e booleano.
pub fn versao(config: &Value) -> i64 {
    match config.get("versao") {
        None | Some(Value::Null) => 1,
        Some(Value::Number(n)) => n
            .as_i64()
            .or_else(|| n.as_f64().map(|x| x.trunc() as i64))
            .unwrap_or(1),
        Some(Value::String(s)) => s.trim().parse().unwrap_or(1),
        Some(Value::Bool(b)) => i64::from(*b),
        _ => 1,
    }
}

fn tirar(m: &mut Map<String, Value>, chave: &str) -> Option<Value> {
    m.shift_remove(chave)
}

fn verdadeiro_ou(v: Option<Value>, padrao: Value) -> Value {
    match v {
        Some(x) if crate::json::verdadeiro(&x) => x,
        _ => padrao,
    }
}

/// v1 → v2 sem perder informação.
pub fn migrar_v1_para_v2(v1: &Value) -> Value {
    if versao(v1) >= 2 {
        return v1.clone();
    }
    let mut resto = v1.as_object().cloned().unwrap_or_default();
    let mut v2 = Map::new();
    v2.insert("versao".into(), json!(VERSAO_ATUAL));
    for chave in DIRETAS {
        if let Some(valor) = tirar(&mut resto, chave) {
            v2.insert(chave.into(), valor);
        }
    }
    let jev = verdadeiro_ou(tirar(&mut resto, "jev"), json!({}));
    let mut classificador = Map::new();
    classificador.insert("tipo".into(), json!("jev"));
    classificador.insert(
        "url".into(),
        jev.get("url")
            .cloned()
            .unwrap_or(json!("https://api.typesafe.ai/v1/systemone")),
    );
    classificador.insert("modelo_env".into(), json!("ROTEADOR_JEV_MODELO"));
    classificador.insert(
        "timeout_s".into(),
        jev.get("timeout_s").cloned().unwrap_or(json!(4.0)),
    );
    classificador.insert("chave_env".into(), json!("TYPESAFE_API_KEY"));
    if let Some(modelo) = jev.get("modelo").filter(|m| crate::json::verdadeiro(m)) {
        classificador.insert("modelo".into(), modelo.clone());
    }
    v2.insert("classificador".into(), Value::Object(classificador));
    // `skills_manuais` é o nome mais antigo da mesma lista.
    let manuais = tirar(&mut resto, "skills_manuais");
    let com_stub = tirar(&mut resto, "skills_com_stub")
        .or(manuais)
        .unwrap_or(json!([]));
    let catalogo = json!({
        "fontes": ["dotcontext"],
        "fora_do_classificador": tirar(&mut resto, "skills_fora_do_classificador").unwrap_or(json!([])),
        "fora_do_classificador_prefixos": tirar(&mut resto, "skills_fora_do_jev_prefixos").unwrap_or(json!([])),
        "com_stub": com_stub,
    });
    v2.insert("catalogo".into(), catalogo);
    let mut regras = verdadeiro_ou(tirar(&mut resto, "regras"), json!({}))
        .as_object()
        .cloned()
        .unwrap_or_default();
    regras.entry("arquivo").or_insert(Value::Null);
    regras.entry("no_inicio").or_insert(json!(false));
    regras.entry("lembrete_por_mensagem").or_insert(json!(true));
    v2.insert("regras".into(), Value::Object(regras));
    let fase = tirar(&mut resto, "fase_para_skill").unwrap_or(json!({}));
    v2.insert(
        "extensoes".into(),
        json!({
            "prevc": {"ativa": true, "fase_para_skill": fase},
            "execucao": {"ativa": true},
            "entrega_continua": {"ativa": true, "skill": SKILL_ENTREGA},
            "regras_projeto": {"ativa": true},
        }),
    );
    for (chave, valor) in resto {
        v2.entry(chave).or_insert(valor);
    }
    Value::Object(v2)
}

fn objeto_de(v: Option<&Value>) -> Map<String, Value> {
    match v {
        Some(x) if crate::json::verdadeiro(x) => x.as_object().cloned().unwrap_or_default(),
        _ => Map::new(),
    }
}

fn lista_de(v: Option<&Value>) -> Value {
    match v {
        Some(x) if crate::json::verdadeiro(x) => x.clone(),
        _ => json!([]),
    }
}

/// Visão interna a partir da v1 ou da v2 (as chaves que a aplicação lê).
pub fn normalizar(config: &Value) -> Result<Value, ConfigInvalida> {
    if !config.is_object() {
        return Err(ConfigInvalida::NaoObjeto);
    }
    let n = versao(config);
    if n > VERSAO_ATUAL {
        return Err(ConfigInvalida::VersaoDesconhecida(n));
    }
    let v2 = if n < 2 {
        migrar_v1_para_v2(config)
    } else {
        config.clone()
    };
    let mut interna = v2.as_object().cloned().unwrap_or_default();
    interna.shift_remove("versao");

    let mut classificador = objeto_de(v2.get("classificador"));
    classificador.entry("tipo").or_insert(json!("jev"));
    classificador
        .entry("url")
        .or_insert(json!("https://api.typesafe.ai/v1/systemone"));
    classificador.entry("timeout_s").or_insert(json!(4.0));
    classificador
        .entry("modelo_env")
        .or_insert(json!("ROTEADOR_JEV_MODELO"));
    classificador
        .entry("chave_env")
        .or_insert(json!("TYPESAFE_API_KEY"));
    let mut jev = Map::new();
    for chave in ["url", "timeout_s"] {
        if let Some(v) = classificador.get(chave) {
            jev.insert(chave.into(), v.clone());
        }
    }
    if let Some(modelo) = classificador
        .get("modelo")
        .filter(|m| crate::json::verdadeiro(m))
    {
        jev.insert("modelo".into(), modelo.clone());
    }
    interna.insert("classificador".into(), Value::Object(classificador));
    interna.insert("jev".into(), Value::Object(jev));

    let mut catalogo = objeto_de(v2.get("catalogo"));
    catalogo.entry("fontes").or_insert(json!(["dotcontext"]));
    interna.insert(
        "skills_fora_do_classificador".into(),
        lista_de(catalogo.get("fora_do_classificador")),
    );
    interna.insert(
        "skills_fora_do_jev_prefixos".into(),
        lista_de(catalogo.get("fora_do_classificador_prefixos")),
    );
    interna.insert("skills_com_stub".into(), lista_de(catalogo.get("com_stub")));
    interna.insert("catalogo".into(), Value::Object(catalogo));

    let extensoes_v2 = v2.get("extensoes").cloned().unwrap_or(json!({}));
    let mut extensoes = Map::new();
    for nome in EXTENSOES {
        let mut ext = objeto_de(extensoes_v2.get(nome));
        ext.entry("ativa").or_insert(json!(true));
        if nome == "entrega_continua" {
            ext.entry("skill").or_insert(json!(SKILL_ENTREGA));
        }
        extensoes.insert(nome.into(), Value::Object(ext));
    }
    let fase = objeto_de(
        extensoes
            .get("prevc")
            .and_then(|p| p.get("fase_para_skill")),
    );
    interna.insert("extensoes".into(), Value::Object(extensoes));
    interna.insert("fase_para_skill".into(), Value::Object(fase));

    let mut regras = objeto_de(v2.get("regras"));
    regras.entry("arquivo").or_insert(Value::Null);
    regras.entry("no_inicio").or_insert(json!(false));
    regras.entry("lembrete_por_mensagem").or_insert(json!(true));
    interna.insert("regras".into(), Value::Object(regras));
    let mut relatorios = objeto_de(v2.get("relatorios"));
    relatorios.entry("pasta").or_insert(Value::Null);
    relatorios.entry("lembrete").or_insert(json!(true));
    interna.insert("relatorios".into(), Value::Object(relatorios));
    interna.entry("modo_padrao").or_insert(json!("skills"));
    interna.entry("nivel_em_falha").or_insert(json!("rotina"));
    interna
        .entry("skill_para_especialista")
        .or_insert(json!({}));
    interna.entry("pares_concorrentes").or_insert(json!([]));
    interna.entry("politica").or_insert(json!({"versao": 2}));
    interna
        .entry("tarefas")
        .or_insert(json!({"modo": "escolha"}));
    for chave in ["projeto", "niveis", "limiares"] {
        if !interna.contains_key(chave) {
            return Err(ConfigInvalida::SemChave(chave));
        }
    }
    Ok(Value::Object(interna))
}

/// `relatorios.pasta`, relativa ao projeto; `None` é a pasta padrão. Recusa caminho absoluto (nas
/// formas do Linux e do Windows) e com `..`: a gravação nunca sai do projeto.
pub fn pasta_dos_relatorios(config: &Value) -> Result<Option<String>, String> {
    let texto = match config.get("relatorios").and_then(|r| r.get("pasta")) {
        None | Some(Value::Null) => return Ok(None),
        Some(Value::String(s)) => s.trim(),
        Some(_) => return Err("relatorios.pasta deve ser um texto".into()),
    };
    if texto.is_empty() {
        return Ok(None);
    }
    let fora = texto.starts_with(['/', '\\', '~'])
        || texto.contains([':', '\0'])
        || texto.split(['/', '\\']).any(|p| p == "..");
    if fora {
        return Err(format!(
            "relatorios.pasta deve ser relativa ao projeto, sem `..`: '{texto}'"
        ));
    }
    Ok(Some(texto.to_string()))
}

/// Extensão ligada (sem a chave `extensoes`, todas ligadas, como na v1).
pub fn extensao_ativa(config: &Value, nome: &str) -> bool {
    match config.get("extensoes").and_then(|e| e.get(nome)) {
        None | Some(Value::Null) => true,
        Some(ext) => ext
            .get("ativa")
            .map(crate::json::verdadeiro)
            .unwrap_or(true),
    }
}

/// Fontes do catálogo (v1 sem a chave: só o dotcontext).
pub fn fontes_catalogo(config: &Value) -> Vec<String> {
    config
        .get("catalogo")
        .and_then(|c| c.get("fontes"))
        .and_then(Value::as_array)
        .filter(|f| !f.is_empty())
        .map(|f| {
            f.iter()
                .filter_map(|x| x.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_else(|| vec!["dotcontext".to_string()])
}

#[cfg(test)]
mod testes {
    use super::*;

    fn v1() -> Value {
        json!({"jev": {"url": "u", "modelo": "m", "timeout_s": 4.0}, "projeto": "p", "niveis": {}, "limiares": {},
               "fase_para_skill": {"P": "prevc-planning"}, "skills_com_stub": ["a"], "outra": 1})
    }

    #[test]
    fn migracao_preserva_a_visao_interna() {
        let v2 = migrar_v1_para_v2(&v1());
        assert_eq!(v2["versao"], 2);
        assert!(v2.get("jev").is_none());
        assert_eq!(v2["outra"], 1);
        assert_eq!(normalizar(&v1()), normalizar(&v2));
        let interna = normalizar(&v1()).unwrap_or_default();
        assert_eq!(interna["jev"]["modelo"], "m");
        assert_eq!(interna["fase_para_skill"]["P"], "prevc-planning");
        assert!(extensao_ativa(&interna, "prevc"));
    }

    #[test]
    fn nome_antigo_das_skills_com_stub() {
        let mut antiga = v1();
        antiga["skills_manuais"] = json!(["b"]);
        // As duas chaves: vale a nova.
        assert_eq!(
            migrar_v1_para_v2(&antiga)["catalogo"]["com_stub"],
            json!(["a"])
        );
        if let Some(m) = antiga.as_object_mut() {
            m.shift_remove("skills_com_stub");
        }
        let v2 = migrar_v1_para_v2(&antiga);
        assert_eq!(v2["catalogo"]["com_stub"], json!(["b"]));
        assert!(v2.get("skills_manuais").is_none());
    }

    #[test]
    fn erros() {
        assert_eq!(
            normalizar(&json!({"versao": 3})),
            Err(ConfigInvalida::VersaoDesconhecida(3))
        );
        assert_eq!(
            normalizar(&json!({"versao": 2, "niveis": {}, "limiares": {}})),
            Err(ConfigInvalida::SemChave("projeto"))
        );
    }

    #[test]
    fn pasta_dos_relatorios_fica_no_projeto() {
        let p = |v: Value| pasta_dos_relatorios(&json!({"relatorios": {"pasta": v}}));
        assert_eq!(
            p(json!("docs/relatorios")),
            Ok(Some("docs/relatorios".into()))
        );
        assert_eq!(p(Value::Null), Ok(None));
        assert_eq!(pasta_dos_relatorios(&json!({})), Ok(None));
        for fora in [
            "/tmp/x",
            "../x",
            "a/../../x",
            r"C:\x",
            r"\\srv\x",
            r"a\..\x",
            "~/x",
        ] {
            assert!(p(json!(fora)).is_err(), "{fora}");
        }
    }
}
