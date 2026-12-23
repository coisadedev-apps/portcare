//! Junção das portas em entradas e textos de status. Não depende do Windows.

/// Uma porta lógica de um hub. Uma entrada 3.x física são duas destas.
pub struct Porta {
    /// Link simbólico do hub, já passado por `normalizar_hub`.
    pub hub: String,
    pub numero: u32,
    /// Caminho físico da porta (controladora + portas), estável entre reinícios.
    pub local: String,
    pub conexao: Result<Conexao, String>,
    pub protocolos: Result<u32, String>,
    /// `Flags` da leitura EX_V2. `None` se ela falhou; o erro está em `protocolos`.
    pub flags: Option<u32>,
    pub conector: Result<Conector, String>,
    pub dispositivo: Option<String>,
    /// O dispositivo é, ou alimenta, um teclado ou mouse. Falso para hub e Bluetooth.
    pub teclado: bool,
    pub mouse: bool,
    /// Valores originais, para `--bruto`.
    pub bruto: Vec<String>,
}

#[derive(Clone, Copy)]
pub struct Conexao {
    pub status: i32,
    pub vid: u16,
    pub pid: u16,
    pub hub: bool,
}

pub struct Conector {
    pub propriedades: u32,
    /// (hub normalizado, número da porta)
    pub companheiras: Vec<(String, u32)>,
}

const USB110: u32 = 1;
const USB200: u32 = 2;
const USB300: u32 = 4;
const ACESSIVEL: u32 = 1;
pub const VARIAS_COMPANHEIRAS: u32 = 4;
const TIPO_C: u32 = 8;

/// O mesmo hub aparece como `\\?\USB#...`, `\??\USB#...` ou `USB#...`.
pub fn normalizar_hub(link: &str) -> String {
    let link = link.to_lowercase();
    for prefixo in [r"\\?\", r"\??\", r"\\.\"] {
        if let Some(resto) = link.strip_prefix(prefixo) {
            return resto.to_string();
        }
    }
    link
}

pub struct Entrada<'a> {
    pub portas: Vec<&'a Porta>,
}

/// Junta cada porta às companheiras. Basta um dos lados indicar o outro.
pub fn juntar(portas: &[Porta]) -> Vec<Entrada<'_>> {
    let mut grupo: Vec<usize> = (0..portas.len()).collect();
    for (i, porta) in portas.iter().enumerate() {
        let Ok(conector) = &porta.conector else { continue };
        for (hub, numero) in &conector.companheiras {
            let par = portas.iter().position(|p| p.hub == *hub && p.numero == *numero);
            if let Some(j) = par {
                let (de, para) = (grupo[j], grupo[i]);
                grupo.iter_mut().filter(|g| **g == de).for_each(|g| *g = para);
            }
        }
    }

    let mut entradas: Vec<(usize, Entrada)> = Vec::new();
    for (porta, g) in portas.iter().zip(grupo) {
        match entradas.iter_mut().find(|(id, _)| *id == g) {
            Some((_, e)) => e.portas.push(porta),
            None => entradas.push((g, Entrada { portas: vec![porta] })),
        }
    }
    entradas.into_iter().map(|(_, e)| e).collect()
}

impl Entrada<'_> {
    /// Local da metade 2.0, que toda entrada comum tem.
    pub fn id(&self) -> &str {
        let chave = |p: &&&Porta| (p.protocolos.as_ref().map_or(true, |x| x & USB200 == 0), p.local.clone());
        &self.portas.iter().min_by_key(chave).unwrap().local
    }

    /// Sem a leitura do conector não dá para saber: melhor mostrar do que esconder.
    pub fn acessivel(&self) -> bool {
        self.portas
            .iter()
            .any(|p| p.conector.as_ref().map_or(true, |c| c.propriedades & ACESSIVEL != 0))
    }

    pub fn tipo(&self) -> String {
        let usb = match self.versao() {
            // Sinal de que a junção não achou a outra metade.
            Some("3.x") if self.protocolos() & USB200 == 0 => "3.x (sem par 2.0)",
            Some(versao) => versao,
            None => "desconhecido",
        };
        if self.usb_c() { format!("USB-C {usb}") } else { usb.to_string() }
    }

    fn protocolos(&self) -> u32 {
        self.portas.iter().filter_map(|p| p.protocolos.as_ref().ok()).fold(0, |a, b| a | b)
    }

    /// O maior USB que a entrada aceita.
    pub fn versao(&self) -> Option<&'static str> {
        let protocolos = self.protocolos();
        [(USB300, "3.x"), (USB200, "2.0"), (USB110, "1.1")]
            .into_iter()
            .find(|(bit, _)| protocolos & bit != 0)
            .map(|(_, versao)| versao)
    }

    /// O que a placa informa, e ela pode errar.
    pub fn usb_c(&self) -> bool {
        self.portas.iter().any(|p| p.conector.as_ref().is_ok_and(|c| c.propriedades & TIPO_C != 0))
    }

    /// O status mais importante entre as metades.
    pub fn status(&self) -> Option<i32> {
        self.portas
            .iter()
            .filter_map(|p| p.conexao.as_ref().ok())
            .map(|c| c.status)
            .max_by_key(|s| match s {
                0 => 0,
                1 => 2,
                2..=8 => 3,
                _ => 1,
            })
    }

    /// Falha ao reconhecer, falha geral, excesso de corrente ou falta de energia.
    pub fn em_alerta(&self) -> bool {
        matches!(self.status(), Some(2..=5))
    }

    /// Status, dispositivos conectados e erros de leitura.
    pub fn situacao(&self) -> String {
        let mut partes = Vec::new();
        if let Some(status) = self.status() {
            partes.push(texto_status(status));
        }
        for porta in &self.portas {
            if let Ok(c) = &porta.conexao
                && c.status != 0
            {
                let ids = format!("{:04X}:{:04X}", c.vid, c.pid);
                let nome = match &porta.dispositivo {
                    Some(nome) => format!("{nome} [{ids}]"),
                    None => format!("[{ids}]"),
                };
                if !partes.contains(&nome) {
                    partes.push(nome);
                }
            }
        }
        for porta in &self.portas {
            let erros = [
                ("conexão", porta.conexao.as_ref().err()),
                ("protocolos", porta.protocolos.as_ref().err()),
                ("conector", porta.conector.as_ref().err()),
            ];
            for (leitura, erro) in erros {
                if let Some(erro) = erro {
                    partes.push(format!("ERRO ao ler {leitura} da porta {}: {erro}", porta.numero));
                }
            }
        }
        partes.join(" | ")
    }
}

pub fn texto_status(status: i32) -> String {
    match status {
        0 => "vazia",
        1 => "dispositivo conectado",
        2 => "falha ao reconhecer o dispositivo",
        3 => "falha geral do dispositivo",
        4 => "excesso de corrente",
        5 => "falta de energia",
        6 => "falta de banda USB",
        7 => "hubs demais em sequência",
        8 => "dispositivo em hub antigo incompatível",
        9 => "reconhecendo dispositivo",
        10 => "reiniciando dispositivo",
        _ => return format!("status desconhecido ({status})"),
    }
    .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn porta(hub: &str, numero: u32, protocolos: u32, propriedades: u32, par: Option<(&str, u32)>) -> Porta {
        Porta {
            hub: normalizar_hub(hub),
            numero,
            local: format!("{hub}#USB({numero})"),
            conexao: Ok(Conexao { status: 0, vid: 0, pid: 0, hub: false }),
            protocolos: Ok(protocolos),
            flags: Some(0),
            conector: Ok(Conector {
                propriedades,
                companheiras: par.iter().map(|(h, n)| (normalizar_hub(h), *n)).collect(),
            }),
            dispositivo: None,
            teclado: false,
            mouse: false,
            bruto: vec![],
        }
    }

    #[test]
    fn junta_companheiras_no_mesmo_hub_e_em_outro() {
        let portas = [
            // Metades no mesmo hub, uma indicando a outra.
            porta("RAIZ", 1, 3, 1, Some(("RAIZ", 17))),
            // Só 2.0, sem companheira.
            porta("RAIZ", 2, 3, 1, None),
            // Interna.
            porta("RAIZ", 3, 3, 0, None),
            porta("RAIZ", 17, 4, 1, Some(("RAIZ", 1))),
            // Metades em hubs diferentes: só um lado indica, com outro prefixo e caixa.
            porta("HUB2", 1, 3, 1 | TIPO_C, Some((r"\??\hub3", 1))),
            porta(r"\\?\HUB3", 1, 4, 1, None),
        ];
        let entradas = juntar(&portas);
        let resumo: Vec<_> = entradas
            .iter()
            .map(|e| (e.id(), e.tipo(), e.portas.len(), e.acessivel()))
            .collect();
        assert_eq!(
            resumo,
            [
                ("RAIZ#USB(1)", "3.x".to_string(), 2, true),
                ("RAIZ#USB(2)", "2.0".to_string(), 1, true),
                ("RAIZ#USB(3)", "2.0".to_string(), 1, false),
                ("HUB2#USB(1)", "USB-C 3.x".to_string(), 2, true),
            ]
        );
    }

    #[test]
    fn companheira_inexistente_nao_junta() {
        let portas = [porta("RAIZ", 17, 4, 1, Some(("SUMIU", 1)))];
        let entradas = juntar(&portas);
        assert_eq!(entradas.len(), 1);
        assert_eq!(entradas[0].tipo(), "3.x (sem par 2.0)");
    }

    #[test]
    fn falha_em_uma_metade_prevalece_e_erro_aparece() {
        let mut portas = [
            porta("RAIZ", 1, 3, 1, Some(("RAIZ", 17))),
            porta("RAIZ", 17, 4, 1, None),
        ];
        portas[0].conexao = Ok(Conexao { status: 1, vid: 1, pid: 2, hub: false });
        portas[1].conexao = Ok(Conexao { status: 2, vid: 0, pid: 0, hub: false });
        assert!(juntar(&portas)[0].em_alerta());

        portas[1].conexao = Err("acesso negado".into());
        let entradas = juntar(&portas);
        assert_eq!(entradas[0].status(), Some(1));
        assert!(entradas[0].situacao().contains("ERRO ao ler conexão da porta 17: acesso negado"));
    }
}
