//! Compara leituras seguidas e devolve o que aconteceu em cada porta. Não depende do Windows.

use std::collections::BTreeMap;
use std::time::{Duration, SystemTime};

use crate::portas::Porta;

const LIMITE_QUEDA_RAPIDA: Duration = Duration::from_secs(2);

// Bits de `Porta::flags`.
const OPERANDO_EM_3X: u32 = 1;
const CAPAZ_DE_3X: u32 = 2;

#[derive(Clone, Debug, PartialEq)]
pub struct Evento {
    pub horario: SystemTime,
    /// `Porta::local`
    pub porta: String,
    pub dispositivo: Dispositivo,
    pub tipo: Tipo,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Dispositivo {
    /// Zero quando a falha impediu o Windows de ler a identificação.
    pub vid: u16,
    pub pid: u16,
    pub nome: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Tipo {
    /// `reduzida`: o dispositivo é 3.x, mas ligou em velocidade 2.0.
    Conectou { reduzida: bool },
    /// Status 2 a 5.
    Falhou { status: i32 },
    Desconectou,
    /// O mesmo dispositivo sumiu e voltou em até 2 s. Vem logo antes do `Conectou` da volta.
    QuedaRapida,
}

#[derive(Default)]
enum Estado {
    #[default]
    Vazia,
    Conectado(Dispositivo),
    Falha,
}

#[derive(Default)]
struct Acompanhada {
    estado: Estado,
    /// Último dispositivo que saiu, e quando.
    saiu: Option<(SystemTime, Dispositivo)>,
}

#[derive(Default)]
pub struct Motor {
    portas: BTreeMap<String, Acompanhada>,
    iniciado: bool,
}

impl Motor {
    /// A primeira leitura é só o ponto de partida: não gera eventos.
    pub fn comparar(&mut self, horario: SystemTime, portas: &[Porta]) -> Vec<Evento> {
        let mut eventos = Vec::new();

        // Porta que sumiu junto com o hub: o que estava nela desconectou.
        for (local, acompanhada) in &mut self.portas {
            if !portas.iter().any(|p| p.local == *local) {
                acompanhada.mudar(horario, local, Estado::Vazia, false, &mut eventos);
            }
        }

        for porta in portas {
            let acompanhada = self.portas.entry(porta.local.clone()).or_default();
            // Sem leitura não dá para saber: vale o último estado.
            let Ok(conexao) = &porta.conexao else { continue };
            let dispositivo = Dispositivo { vid: conexao.vid, pid: conexao.pid, nome: porta.dispositivo.clone() };
            let reduzida = porta.flags.is_some_and(|f| f & CAPAZ_DE_3X != 0 && f & OPERANDO_EM_3X == 0);
            match conexao.status {
                0 => acompanhada.mudar(horario, &porta.local, Estado::Vazia, false, &mut eventos),
                1 => acompanhada.mudar(horario, &porta.local, Estado::Conectado(dispositivo), reduzida, &mut eventos),
                status @ 2..=5 => {
                    let ja_falhava = matches!(acompanhada.estado, Estado::Falha);
                    acompanhada.mudar(horario, &porta.local, Estado::Falha, false, &mut eventos);
                    // Uma falha que continua, mesmo trocando de status, conta uma vez.
                    if !ja_falhava {
                        eventos.push(Evento {
                            horario,
                            porta: porta.local.clone(),
                            dispositivo,
                            tipo: Tipo::Falhou { status },
                        });
                    }
                }
                // 9 e 10 são passageiros; 6 a 8 não são defeito da entrada. Vale o último estado.
                _ => {}
            }
        }

        if !self.iniciado {
            self.iniciado = true;
            eventos.clear();
        }
        eventos
    }
}

impl Acompanhada {
    /// Troca o estado e registra a saída do dispositivo anterior e a chegada do novo.
    fn mudar(&mut self, horario: SystemTime, porta: &str, novo: Estado, reduzida: bool, eventos: &mut Vec<Evento>) {
        let mut registrar = |dispositivo: &Dispositivo, tipo| {
            eventos.push(Evento { horario, porta: porta.to_string(), dispositivo: dispositivo.clone(), tipo });
        };
        let anterior = std::mem::replace(&mut self.estado, novo);
        let mesmo = |a: &Dispositivo, b: &Dispositivo| (a.vid, a.pid) == (b.vid, b.pid);

        if let (Estado::Conectado(antes), Estado::Conectado(agora)) = (&anterior, &mut self.estado)
            && mesmo(antes, agora)
        {
            // O nome pode chegar depois da conexão, ou faltar em uma leitura.
            if agora.nome.is_none() {
                agora.nome = antes.nome.clone();
            }
            return;
        }
        if let Estado::Conectado(antes) = anterior {
            registrar(&antes, Tipo::Desconectou);
            self.saiu = Some((horario, antes));
        }
        if let Estado::Conectado(agora) = &self.estado {
            // Se o relógio do Windows andou para trás, `duration_since` dá erro e não conta.
            if let Some((quando, antes)) = self.saiu.take()
                && mesmo(&antes, agora)
                && horario.duration_since(quando).is_ok_and(|t| t <= LIMITE_QUEDA_RAPIDA)
            {
                registrar(agora, Tipo::QuedaRapida);
            }
            registrar(agora, Tipo::Conectou { reduzida });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::portas::{Conector, Conexao};

    const PENDRIVE: (u16, u16) = (0x0781, 0x5581);
    const MOUSE: (u16, u16) = (0x046D, 0xC077);
    const NADA: (u16, u16) = (0, 0);
    const CONECTOU: Tipo = Tipo::Conectou { reduzida: false };

    fn porta(status: i32, (vid, pid): (u16, u16), flags: u32) -> Porta {
        Porta {
            hub: "raiz".into(),
            numero: 1,
            local: "RAIZ#USB(1)".into(),
            conexao: Ok(Conexao { status, vid, pid }),
            protocolos: Ok(3),
            flags: Some(flags),
            conector: Ok(Conector { propriedades: 1, companheiras: vec![] }),
            dispositivo: None,
            bruto: vec![],
        }
    }

    /// Uma leitura por item: (milissegundos, portas). Devolve (milissegundos, tipo).
    fn rodar(leituras: Vec<(u64, Vec<Porta>)>) -> Vec<(u64, Tipo)> {
        let mut motor = Motor::default();
        let zero = SystemTime::UNIX_EPOCH;
        leituras
            .iter()
            .flat_map(|(ms, portas)| motor.comparar(zero + Duration::from_millis(*ms), portas))
            .map(|e| (e.horario.duration_since(zero).unwrap().as_millis() as u64, e.tipo))
            .collect()
    }

    fn uma(leituras: &[(u64, i32, (u16, u16))]) -> Vec<(u64, Tipo)> {
        rodar(leituras.iter().map(|(ms, status, id)| (*ms, vec![porta(*status, *id, 0)])).collect())
    }

    #[test]
    fn queda_rapida_vista_no_pc_de_mesa() {
        // Milissegundos a partir de 15:16:00.
        let eventos = uma(&[
            (7_500, 1, PENDRIVE),
            (7_787, 0, NADA),
            (8_300, 9, NADA),
            (8_585, 1, PENDRIVE),
            (8_836, 0, NADA),
            (12_000, 0, NADA),
        ]);
        assert_eq!(
            eventos,
            [
                (7_787, Tipo::Desconectou),
                (8_585, Tipo::QuedaRapida),
                (8_585, CONECTOU),
                (8_836, Tipo::Desconectou),
            ]
        );
    }

    #[test]
    fn queda_rapida_so_em_ate_2_s_e_com_o_mesmo_dispositivo() {
        let quedas = |volta: u64, id| {
            uma(&[(0, 1, PENDRIVE), (1_000, 0, NADA), (volta, 1, id)])
                .iter()
                .filter(|(_, t)| *t == Tipo::QuedaRapida)
                .count()
        };
        assert_eq!(quedas(3_000, PENDRIVE), 1);
        assert_eq!(quedas(3_001, PENDRIVE), 0);
        assert_eq!(quedas(2_000, MOUSE), 0);
    }

    #[test]
    fn falha_com_status_2_conta_uma_vez() {
        let eventos = uma(&[
            (0, 0, NADA),
            (250, 9, NADA),
            (500, 2, NADA),
            (750, 9, NADA),
            (1_000, 2, NADA),
            (1_250, 0, NADA),
            (1_500, 2, NADA),
        ]);
        assert_eq!(eventos, [(500, Tipo::Falhou { status: 2 }), (1_500, Tipo::Falhou { status: 2 })]);
    }

    #[test]
    fn dispositivo_3x_em_velocidade_2_0() {
        let conectar = |flags| rodar(vec![(0, vec![porta(0, NADA, 0)]), (250, vec![porta(1, PENDRIVE, flags)])]);
        assert_eq!(conectar(2), [(250, Tipo::Conectou { reduzida: true })]);
        assert_eq!(conectar(3), [(250, CONECTOU)]);
        assert_eq!(conectar(0), [(250, CONECTOU)]);
    }

    #[test]
    fn reconhecendo_e_primeira_leitura_nao_geram_evento() {
        assert_eq!(uma(&[(0, 1, PENDRIVE), (250, 9, NADA), (500, 1, PENDRIVE)]), []);
        // Plugado durante a primeira leitura: conecta quando o reconhecimento termina.
        assert_eq!(uma(&[(0, 9, NADA), (250, 1, PENDRIVE)]), [(250, CONECTOU)]);
    }

    #[test]
    fn troca_de_dispositivo_entre_duas_leituras() {
        let eventos = uma(&[(0, 1, PENDRIVE), (250, 1, MOUSE)]);
        assert_eq!(eventos, [(250, Tipo::Desconectou), (250, CONECTOU)]);
    }

    #[test]
    fn erro_de_leitura_nao_e_desconexao_mas_hub_removido_e() {
        let mut com_erro = porta(1, PENDRIVE, 0);
        com_erro.conexao = Err("acesso negado".into());
        let eventos = rodar(vec![
            (0, vec![porta(1, PENDRIVE, 0)]),
            (250, vec![com_erro]),
            (500, vec![porta(1, PENDRIVE, 0)]),
            (750, vec![]),
            (1_000, vec![]),
        ]);
        assert_eq!(eventos, [(750, Tipo::Desconectou)]);
    }

    #[test]
    fn nome_que_chega_depois_aparece_na_desconexao() {
        let mut motor = Motor::default();
        let mut com_nome = porta(1, PENDRIVE, 0);
        com_nome.dispositivo = Some("Pendrive".into());
        let leituras = [porta(1, PENDRIVE, 0), com_nome, porta(1, PENDRIVE, 0), porta(0, NADA, 0)];
        let eventos: Vec<_> =
            leituras.into_iter().flat_map(|p| motor.comparar(SystemTime::UNIX_EPOCH, &[p])).collect();
        assert_eq!(eventos.len(), 1);
        assert_eq!(eventos[0].dispositivo.nome.as_deref(), Some("Pendrive"));
    }
}
