//! Decide o resultado do teste guiado de uma entrada. Não depende do Windows.

use std::time::{Duration, SystemTime};

use crate::dados::{Entrada, Origem, Registro};
use crate::motor::{Dispositivo, Evento, Tipo};
use crate::portas::atras_de;

/// Tempo para a pessoa plugar algo, contado depois que a entrada fica vazia.
pub const PRAZO: Duration = Duration::from_secs(15);

pub struct Teste {
    /// `dados::Entrada::id`
    pub entrada: u64,
    /// Quando a entrada foi vista vazia. `None`: ainda é preciso tirar o que está ligado nela.
    pub desde: Option<SystemTime>,
    /// `None` com o teste em andamento.
    pub resultado: Option<Resultado>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Resultado {
    /// `reduzida`: o dispositivo é 3.x, mas ligou em velocidade 2.0.
    Funcionou { dispositivo: Dispositivo, reduzida: bool },
    Falhou(Evento),
    NaoReagiu(SystemTime),
    /// Status 6 a 8: o Windows viu o dispositivo e não o ligou, mas não é defeito da entrada.
    Impedida(i32),
    /// `dados::Entrada::id`
    OutraEntrada(u64),
    /// `Porta::local`
    SemCadastro(String),
    Cancelou,
}

/// O que a pessoa disse que plugou, depois de `Falhou` ou `NaoReagiu`.
#[derive(Clone, Debug, PartialEq)]
pub enum Resposta {
    /// Só depois de `NaoReagiu`: a entrada não foi testada.
    NaoPluguei,
    /// "Não sei" ou "Outro".
    NaoSei,
    Dispositivo(Dispositivo),
}

/// Aplica a resposta à linha pendente, a primeira de `espera`. As outras aconteceram durante a
/// pergunta e nunca mudam. Devolve a linha do teste, se ela vale, e tudo que deve ser gravado.
pub fn responder(mut espera: Vec<Registro>, resposta: Resposta) -> (Option<Registro>, Vec<Registro>) {
    if espera.is_empty() {
        return (None, espera);
    }
    match resposta {
        Resposta::NaoPluguei => {
            espera.remove(0);
            return (None, espera);
        }
        Resposta::NaoSei => {}
        Resposta::Dispositivo(dispositivo) => {
            espera[0].dispositivo = dispositivo;
            espera[0].origem = Origem::Informado;
        }
    }
    (espera.first().cloned(), espera)
}

impl Teste {
    pub fn novo(entrada: u64) -> Teste {
        Teste { entrada, desde: None, resultado: None }
    }

    /// `status` é o da entrada testada, com todas as portas dela, ou `None` se ela não pôde ser
    /// lida. Devolve os eventos que vão direto para o histórico: cada tentativa vira uma linha só,
    /// e a da falha espera a pessoa dizer qual era o dispositivo (veja `pendente`).
    pub fn acompanhar(
        &mut self,
        horario: SystemTime,
        status: Option<i32>,
        mut eventos: Vec<Evento>,
        entradas: &[Entrada],
    ) -> Vec<Evento> {
        if self.resultado.is_some() {
            return eventos;
        }
        match self.desde {
            Some(desde) => self.resultado = self.decidir(horario, desde, status, &eventos, entradas),
            None if status == Some(0) => self.desde = Some(horario),
            None => {}
        }
        eventos.retain(|e| {
            // Tirar e plugar de novo, a pedido do teste, não é queda.
            let queda = e.tipo == Tipo::QuedaRapida && dona(e, entradas) == Some(self.entrada);
            !queda && !matches!(&self.resultado, Some(Resultado::Falhou(falha)) if falha == e)
        });
        eventos
    }

    fn decidir(
        &self,
        horario: SystemTime,
        desde: SystemTime,
        status: Option<i32>,
        eventos: &[Evento],
        entradas: &[Entrada],
    ) -> Option<Resultado> {
        let aqui = || eventos.iter().filter(|e| dona(e, entradas) == Some(self.entrada));
        // Um hub 3.x conecta nas duas metades: vale a mais rápida.
        let conexao = aqui()
            .filter_map(|e| match e.tipo {
                Tipo::Conectou { reduzida } => Some((reduzida, &e.dispositivo)),
                _ => None,
            })
            .min_by_key(|(reduzida, _)| *reduzida);
        if let Some((reduzida, dispositivo)) = conexao {
            return Some(Resultado::Funcionou { dispositivo: dispositivo.clone(), reduzida });
        }
        if let Some(falha) = aqui().find(|e| matches!(e.tipo, Tipo::Falhou { .. })) {
            return Some(Resultado::Falhou(falha.clone()));
        }
        let plugou = eventos.iter().find(|e| {
            matches!(e.tipo, Tipo::Conectou { .. } | Tipo::Falhou { .. })
                // Caiu e voltou sozinho: não foi a pessoa que plugou.
                && !eventos.iter().any(|o| o.tipo == Tipo::QuedaRapida && o.porta == e.porta)
                // Veio junto com um hub: vale a porta do hub.
                && !eventos.iter().any(|o| atras_de(&e.porta, &o.porta))
        });
        if let Some(e) = plugou {
            return Some(match dona(e, entradas) {
                Some(id) => Resultado::OutraEntrada(id),
                None => Resultado::SemCadastro(e.porta.clone()),
            });
        }
        match status {
            Some(status @ 6..=8) => Some(Resultado::Impedida(status)),
            // Só com a entrada vazia: reconhecendo (9), ainda pode conectar ou falhar. Sem leitura,
            // não dá para dizer que ela não reagiu.
            Some(0) if horario.duration_since(desde).is_ok_and(|t| t >= PRAZO) => Some(Resultado::NaoReagiu(horario)),
            _ => None,
        }
    }

    /// Não muda um resultado que já saiu.
    pub fn cancelar(&mut self) {
        self.resultado.get_or_insert(Resultado::Cancelou);
    }

    /// A linha que `acompanhar` não devolveu e que ainda precisa ir para o histórico.
    pub fn pendente(&self) -> Option<Registro> {
        let (horario, tipo, dispositivo) = match &self.resultado {
            Some(Resultado::Falhou(e)) => (e.horario, e.tipo, e.dispositivo.clone()),
            Some(Resultado::NaoReagiu(horario)) => {
                (*horario, Tipo::NaoReagiu, Dispositivo { vid: 0, pid: 0, nome: None })
            }
            _ => return None,
        };
        Some(Registro { horario, entrada: self.entrada, tipo, dispositivo, origem: Origem::Lido })
    }
}

/// Id da entrada cadastrada que tem a porta do evento.
fn dona(evento: &Evento, entradas: &[Entrada]) -> Option<u64> {
    entradas.iter().find(|e| e.portas.contains(&evento.porta)).map(|e| e.id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dados::Local;

    const CONECTOU: Tipo = Tipo::Conectou { reduzida: false };
    const REDUZIDA: Tipo = Tipo::Conectou { reduzida: true };
    const FALHOU: Tipo = Tipo::Falhou { status: 2 };

    fn em(ms: u64) -> SystemTime {
        SystemTime::UNIX_EPOCH + Duration::from_millis(ms)
    }

    fn pendrive() -> Dispositivo {
        Dispositivo { vid: 0x0781, pid: 0x5581, nome: Some("Pendrive".into()) }
    }

    fn evento(porta: &str, tipo: Tipo) -> Evento {
        let dispositivo =
            if tipo == FALHOU { Dispositivo { vid: 0, pid: 0, nome: None } } else { pendrive() };
        Evento { horario: em(0), porta: porta.into(), dispositivo, tipo }
    }

    /// Testa a entrada 1, que tem as portas P1 e P4. A 2 tem a P2.
    /// Uma leitura por item: (milissegundos, status, eventos). Devolve o teste e o que foi gravado.
    fn rodar(leituras: &[(u64, Option<i32>, &[(&str, Tipo)])]) -> (Teste, Vec<(String, Tipo)>) {
        let entrada = |id, portas: &[&str]| Entrada {
            id,
            nome: String::new(),
            local: Local::Frente,
            usb_c: false,
            portas: portas.iter().map(|p| p.to_string()).collect(),
        };
        let entradas = [entrada(1, &["P1", "P4"]), entrada(2, &["P2"])];
        let mut teste = Teste::novo(1);
        let mut gravados = vec![];
        for (ms, status, eventos) in leituras {
            let eventos = eventos.iter().map(|(p, t)| evento(p, *t)).collect();
            gravados.extend(teste.acompanhar(em(*ms), *status, eventos, &entradas));
        }
        (teste, gravados.into_iter().map(|e| (e.porta, e.tipo)).collect())
    }

    /// Com a entrada vazia desde o começo, uma leitura com estes eventos.
    fn plugar(eventos: &[(&str, Tipo)]) -> (Teste, Vec<(String, Tipo)>) {
        rodar(&[(0, Some(0), &[]), (1_000, Some(1), eventos)])
    }

    fn funcionou(reduzida: bool) -> Option<Resultado> {
        Some(Resultado::Funcionou { dispositivo: pendrive(), reduzida })
    }

    #[test]
    fn funcionou_em_qualquer_porta_da_entrada() {
        for porta in ["P1", "P4"] {
            let (teste, gravados) = plugar(&[(porta, CONECTOU)]);
            assert_eq!(teste.resultado, funcionou(false));
            assert_eq!(gravados, [(porta.to_string(), CONECTOU)]);
            assert_eq!(teste.pendente(), None);
        }
    }

    #[test]
    fn ligou_em_velocidade_2_0() {
        assert_eq!(plugar(&[("P1", REDUZIDA)]).0.resultado, funcionou(true));
        // Hub 3.x, nas duas metades.
        assert_eq!(plugar(&[("P1", REDUZIDA), ("P4", CONECTOU)]).0.resultado, funcionou(false));
    }

    #[test]
    fn falha_espera_a_resposta_antes_de_ser_gravada() {
        let (teste, gravados) = plugar(&[("P4", FALHOU)]);
        assert_eq!(teste.resultado, Some(Resultado::Falhou(evento("P4", FALHOU))));
        assert_eq!(gravados, []);
        let pendente = teste.pendente().unwrap();
        assert_eq!((pendente.entrada, pendente.tipo, pendente.dispositivo.vid), (1, FALHOU, 0));
    }

    #[test]
    fn nao_reagiu_so_depois_de_15_s_vazia() {
        assert_eq!(rodar(&[(1_000, Some(0), &[]), (15_999, Some(0), &[])]).0.resultado, None);
        let (teste, _) = rodar(&[(1_000, Some(0), &[]), (16_000, Some(0), &[])]);
        assert_eq!(teste.resultado, Some(Resultado::NaoReagiu(em(16_000))));
        assert_eq!(teste.pendente().unwrap().tipo, Tipo::NaoReagiu);
        // Ainda reconhecendo, ou sem leitura.
        assert_eq!(rodar(&[(0, Some(0), &[]), (16_000, Some(9), &[])]).0.resultado, None);
        assert_eq!(rodar(&[(0, Some(0), &[]), (16_000, None, &[])]).0.resultado, None);
        // Uma leitura demorada, que passou do prazo, ainda mostra o que aconteceu.
        assert_eq!(rodar(&[(0, Some(0), &[]), (20_000, Some(1), &[("P1", CONECTOU)])]).0.resultado, funcionou(false));
    }

    #[test]
    fn ocupada_o_prazo_so_conta_depois_de_tirar() {
        let tirar: [(&str, Tipo); 1] = [("P1", Tipo::Desconectou)];
        let (teste, _) = rodar(&[(0, Some(1), &[]), (60_000, Some(1), &[])]);
        assert_eq!((teste.desde, teste.resultado), (None, None));
        // O que acontece antes de ela ficar vazia vai para o histórico, mas não decide.
        let (teste, gravados) = rodar(&[(0, Some(1), &[]), (250, Some(2), &[("P1", FALHOU)])]);
        assert_eq!((teste.resultado, gravados.len()), (None, 1));

        let vazia = [(0, Some(1), &[][..]), (60_000, Some(0), &tirar[..]), (74_999, Some(0), &[])];
        let (teste, gravados) = rodar(&vazia);
        assert_eq!((teste.desde, teste.resultado), (Some(em(60_000)), None));
        assert_eq!(gravados, [("P1".to_string(), Tipo::Desconectou)]);
        // Plugou de novo em menos de 2 s: uma linha só, sem queda.
        let volta: [(&str, Tipo); 2] = [("P1", Tipo::QuedaRapida), ("P1", CONECTOU)];
        let (teste, gravados) = rodar(&[vazia[0], vazia[1], (61_000, Some(1), &volta)]);
        assert_eq!(teste.resultado, funcionou(false));
        assert_eq!(gravados, [("P1".to_string(), Tipo::Desconectou), ("P1".to_string(), CONECTOU)]);
    }

    #[test]
    fn plugou_em_outra_entrada() {
        for tipo in [CONECTOU, FALHOU] {
            let (teste, gravados) = plugar(&[("P2", tipo)]);
            assert_eq!(teste.resultado, Some(Resultado::OutraEntrada(2)));
            assert_eq!(gravados, [("P2".to_string(), tipo)]);
            assert_eq!(teste.pendente(), None);
        }
        // Um hub: vale a porta dele, em qualquer ordem.
        let (teste, _) = plugar(&[("P2#USB(1)", CONECTOU), ("P2", CONECTOU)]);
        assert_eq!(teste.resultado, Some(Resultado::OutraEntrada(2)));
        // Os dois ao mesmo tempo: vale a entrada testada.
        assert_eq!(plugar(&[("P2", CONECTOU), ("P1", CONECTOU)]).0.resultado, funcionou(false));
        // Um dispositivo que caiu e voltou sozinho em outra entrada não encerra o teste.
        let (teste, gravados) = plugar(&[("P2", Tipo::QuedaRapida), ("P2", CONECTOU)]);
        assert_eq!((teste.resultado, gravados.len()), (None, 2));
    }

    #[test]
    fn plugou_em_porta_sem_cadastro() {
        let (teste, _) = plugar(&[("P9", CONECTOU)]);
        assert_eq!(teste.resultado, Some(Resultado::SemCadastro("P9".into())));
        assert_eq!(teste.pendente(), None);
    }

    #[test]
    fn o_windows_nao_ligou_o_dispositivo() {
        let (teste, _) = rodar(&[(0, Some(0), &[]), (1_000, Some(6), &[])]);
        assert_eq!(teste.resultado, Some(Resultado::Impedida(6)));
        assert_eq!(teste.pendente(), None);
    }

    #[test]
    fn resposta_decide_se_o_teste_e_gravado() {
        let (teste, _) = rodar(&[(0, Some(0), &[]), (15_000, Some(0), &[])]);
        let pendente = teste.pendente().unwrap();
        // Conectou em outra entrada com a pergunta aberta.
        let outra = Registro { entrada: 2, tipo: CONECTOU, dispositivo: pendrive(), ..pendente.clone() };
        let espera = || vec![pendente.clone(), outra.clone()];

        assert_eq!(responder(espera(), Resposta::NaoPluguei), (None, vec![outra.clone()]));
        assert_eq!(responder(espera(), Resposta::NaoSei), (Some(pendente.clone()), espera()));
        let informado = Registro { dispositivo: pendrive(), origem: Origem::Informado, ..pendente.clone() };
        assert_eq!(
            responder(espera(), Resposta::Dispositivo(pendrive())),
            (Some(informado.clone()), vec![informado, outra.clone()])
        );
    }

    #[test]
    fn cancelar_nao_grava_nem_muda_o_resultado() {
        let (mut teste, _) = rodar(&[(0, Some(0), &[])]);
        teste.cancelar();
        assert_eq!(teste.acompanhar(em(20_000), Some(0), vec![], &[]), []);
        assert_eq!(teste.resultado, Some(Resultado::Cancelou));
        assert_eq!(teste.pendente(), None);

        let (mut teste, _) = plugar(&[("P1", CONECTOU)]);
        teste.cancelar();
        assert_eq!(teste.resultado, funcionou(false));
    }
}
