//! Compara leituras seguidas, devolve o que aconteceu em cada porta e aplica a regra de
//! provável defeito. Não depende do Windows.

use std::collections::BTreeMap;
use std::time::{Duration, SystemTime};

use crate::dados::{Entrada, Registro};
use crate::portas::Porta;

const LIMITE_QUEDA_RAPIDA: Duration = Duration::from_secs(2);
const PERIODO_DO_DEFEITO: Duration = Duration::from_secs(30 * 24 * 60 * 60);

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

impl Dispositivo {
    /// VID zero é "não identificado": nunca é o mesmo que outro.
    fn mesmo(&self, outro: &Dispositivo) -> bool {
        self.vid != 0 && (self.vid, self.pid) == (outro.vid, outro.pid)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Tipo {
    /// `reduzida`: o dispositivo é 3.x, mas ligou em velocidade 2.0.
    Conectou { reduzida: bool },
    /// Status 2 a 5.
    Falhou { status: i32 },
    Desconectou,
    /// O mesmo dispositivo sumiu e voltou à mesma entrada em até 2 s. Vem logo antes do
    /// `Conectou` da volta.
    QuedaRapida,
    /// Nada aconteceu no teste guiado. Só o teste grava; o motor nunca devolve.
    NaoReagiu,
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
    /// `entradas` diz quais portas são metades da mesma entrada.
    pub fn comparar(&mut self, horario: SystemTime, portas: &[Porta], entradas: &[Entrada]) -> Vec<Evento> {
        let mut eventos = Vec::new();
        let mut registrar = |porta: &str, dispositivo: &Dispositivo, tipo| {
            eventos.push(Evento { horario, porta: porta.to_string(), dispositivo: dispositivo.clone(), tipo });
        };

        // Primeiro as saídas: o dispositivo pode trocar de metade entre duas leituras.
        for (local, acompanhada) in &mut self.portas {
            let (status, ids) = match portas.iter().find(|p| p.local == *local).map(|p| &p.conexao) {
                Some(Ok(c)) => (c.status, (c.vid, c.pid)),
                // Sem leitura não dá para saber: vale o último estado.
                Some(Err(_)) => continue,
                // Porta que sumiu junto com o hub: o que estava nela desconectou.
                None => (0, (0, 0)),
            };
            // 9 e 10 são passageiros; 6 a 8 não são defeito da entrada. Vale o último estado.
            let saiu = match &acompanhada.estado {
                Estado::Vazia => false,
                Estado::Conectado(d) => matches!(status, 0 | 2..=5) || status == 1 && (d.vid, d.pid) != ids,
                Estado::Falha => matches!(status, 0 | 1),
            };
            if saiu && let Estado::Conectado(d) = std::mem::take(&mut acompanhada.estado) {
                registrar(local, &d, Tipo::Desconectou);
                acompanhada.saiu = Some((horario, d));
            }
        }

        for porta in portas {
            let local = &porta.local;
            let estado = &mut self.portas.entry(local.clone()).or_default().estado;
            let Ok(conexao) = &porta.conexao else { continue };
            let dispositivo = Dispositivo { vid: conexao.vid, pid: conexao.pid, nome: porta.dispositivo.clone() };
            match (conexao.status, &mut *estado) {
                // Continua conectado. O nome pode chegar depois da conexão, ou faltar em uma leitura.
                (1, Estado::Conectado(antes)) => antes.nome = dispositivo.nome.or(antes.nome.take()),
                (1, _) => {
                    *estado = Estado::Conectado(dispositivo.clone());
                    let entrada = entradas.iter().find(|e| e.portas.contains(local));
                    let metades = entrada.map_or(std::slice::from_ref(local), |e| &e.portas);
                    let mut queda = false;
                    for metade in metades {
                        // Se o relógio do Windows andou para trás, `duration_since` dá erro e não conta.
                        if let Some((quando, antes)) = self.portas.get_mut(metade).and_then(|a| a.saiu.take())
                            && antes.mesmo(&dispositivo)
                            && horario.duration_since(quando).is_ok_and(|t| t <= LIMITE_QUEDA_RAPIDA)
                        {
                            queda = true;
                        }
                    }
                    if queda {
                        registrar(local, &dispositivo, Tipo::QuedaRapida);
                    }
                    let reduzida = porta.flags.is_some_and(|f| f & CAPAZ_DE_3X != 0 && f & OPERANDO_EM_3X == 0);
                    registrar(local, &dispositivo, Tipo::Conectou { reduzida });
                }
                // Uma falha que continua, mesmo trocando de status, conta uma vez.
                (2..=5, Estado::Falha) => {}
                (status @ 2..=5, _) => {
                    *estado = Estado::Falha;
                    registrar(local, &dispositivo, Tipo::Falhou { status });
                }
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

/// O mesmo dispositivo falhou ou não reagiu 2 vezes ou mais nesta entrada em 30 dias, não
/// funcionou nela depois disso e funcionou em outra no mesmo período.
/// `historico` na ordem do arquivo.
pub fn provavel_defeito(entrada: u64, historico: &[Registro], agora: SystemTime) -> bool {
    let recentes: Vec<_> = historico
        .iter()
        .filter(|r| agora.duration_since(r.horario).is_ok_and(|t| t <= PERIODO_DO_DEFEITO))
        .collect();
    let falha_aqui = |r: &&Registro| r.entrada == entrada && matches!(r.tipo, Tipo::Falhou { .. } | Tipo::NaoReagiu);
    let funcionou = |r: &Registro| matches!(r.tipo, Tipo::Conectou { .. });

    recentes.iter().enumerate().any(|(i, ultima)| {
        let do_mesmo = |r: &&&Registro| r.dispositivo.mesmo(&ultima.dispositivo);
        falha_aqui(ultima)
            && recentes[..i].iter().filter(do_mesmo).any(falha_aqui)
            && !recentes[i..].iter().filter(do_mesmo).any(|r| r.entrada == entrada && funcionou(r))
            && recentes.iter().filter(do_mesmo).any(|r| r.entrada != entrada && funcionou(r))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dados::{Local, Origem};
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
            conexao: Ok(Conexao { status, vid, pid, hub: false }),
            protocolos: Ok(3),
            flags: Some(flags),
            conector: Ok(Conector { propriedades: 1, companheiras: vec![] }),
            dispositivo: None,
            teclado: false,
            mouse: false,
            bruto: vec![],
        }
    }

    /// Uma leitura por item: (milissegundos, portas). Devolve (milissegundos, tipo).
    fn rodar(leituras: Vec<(u64, Vec<Porta>)>) -> Vec<(u64, Tipo)> {
        let mut motor = Motor::default();
        let zero = SystemTime::UNIX_EPOCH;
        leituras
            .iter()
            .flat_map(|(ms, portas)| motor.comparar(zero + Duration::from_millis(*ms), portas, &[]))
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
            leituras.into_iter().flat_map(|p| motor.comparar(SystemTime::UNIX_EPOCH, &[p], &[])).collect();
        assert_eq!(eventos.len(), 1);
        assert_eq!(eventos[0].dispositivo.nome.as_deref(), Some("Pendrive"));
    }

    #[test]
    fn queda_entre_as_duas_metades() {
        let entrada = |id, portas: &[&str]| Entrada {
            id,
            nome: String::new(),
            local: Local::Frente,
            usb_c: false,
            portas: portas.iter().map(|p| p.to_string()).collect(),
        };
        // A metade 2.0 vem antes na leitura: a saída da 3.x tem que ser vista primeiro.
        let leitura = |na_20: bool, na_3x: bool| {
            let montar = |local: &str, ligado, flags| {
                let (status, ids) = if ligado { (1, PENDRIVE) } else { (0, NADA) };
                Porta { local: local.into(), ..porta(status, ids, flags) }
            };
            [montar("P1", na_20, 2), montar("P4", na_3x, 3)]
        };
        let trocar = |volta: u64, entradas: &[Entrada]| -> Vec<(String, Tipo)> {
            let mut motor = Motor::default();
            let em = |ms| SystemTime::UNIX_EPOCH + Duration::from_millis(ms);
            motor.comparar(em(0), &leitura(false, true), entradas);
            let mut eventos = Vec::new();
            if volta > 250 {
                eventos = motor.comparar(em(250), &leitura(false, false), entradas);
            }
            eventos.extend(motor.comparar(em(volta), &leitura(true, false), entradas));
            eventos.into_iter().map(|e| (e.porta, e.tipo)).collect()
        };
        let sem_queda = [
            ("P4".to_string(), Tipo::Desconectou),
            ("P1".to_string(), Tipo::Conectou { reduzida: true }),
        ];
        let mut com_queda = sem_queda.to_vec();
        com_queda.insert(1, ("P1".to_string(), Tipo::QuedaRapida));

        let juntas = [entrada(1, &["P1", "P4"])];
        assert_eq!(trocar(250, &juntas), com_queda);
        assert_eq!(trocar(2_250, &juntas), com_queda);
        assert_eq!(trocar(2_251, &juntas), sem_queda);
        // Mudou de uma entrada para outra: a pessoa trocou de lugar.
        assert_eq!(trocar(500, &[entrada(1, &["P1"]), entrada(2, &["P4"])]), sem_queda);
        assert_eq!(trocar(500, &[]), sem_queda);
    }

    #[test]
    fn dispositivo_nao_identificado_nao_gera_queda_nem_repete_conexao() {
        let eventos = uma(&[(0, 0, NADA), (250, 1, NADA), (500, 1, NADA), (750, 0, NADA), (1_000, 1, NADA)]);
        assert_eq!(eventos, [(250, CONECTOU), (750, Tipo::Desconectou), (1_000, CONECTOU)]);
    }

    #[test]
    fn provavel_defeito_exige_todas_as_condicoes() {
        const FALHOU: Tipo = Tipo::Falhou { status: 2 };
        // (dia, entrada, evento, dispositivo). Hoje é o dia 100 e a entrada avaliada é a 1.
        let defeito = |linhas: &[(u64, u64, Tipo, (u16, u16))]| {
            let dia = |d: u64| SystemTime::UNIX_EPOCH + Duration::from_secs(d * 24 * 60 * 60);
            let historico: Vec<_> = linhas
                .iter()
                .map(|&(d, entrada, tipo, (vid, pid))| Registro {
                    horario: dia(d),
                    entrada,
                    tipo,
                    dispositivo: Dispositivo { vid, pid, nome: None },
                    origem: Origem::Informado,
                })
                .collect();
            provavel_defeito(1, &historico, dia(100))
        };
        let fora = (95, 2, CONECTOU, PENDRIVE);

        assert!(defeito(&[(90, 1, FALHOU, PENDRIVE), fora, (96, 1, Tipo::NaoReagiu, PENDRIVE)]));
        // Funcionou aqui antes da última falha: ainda é defeito.
        assert!(defeito(&[(90, 1, FALHOU, PENDRIVE), (91, 1, CONECTOU, PENDRIVE), fora, (96, 1, FALHOU, PENDRIVE)]));
        // Limite de 30 dias, inclusive.
        assert!(defeito(&[(70, 1, FALHOU, PENDRIVE), (90, 1, FALHOU, PENDRIVE), fora]));

        // Uma falha só, ou a outra é antiga.
        assert!(!defeito(&[fora, (96, 1, FALHOU, PENDRIVE)]));
        assert!(!defeito(&[(69, 1, FALHOU, PENDRIVE), (90, 1, FALHOU, PENDRIVE), fora]));
        // Falhas de dispositivos diferentes, ou em entradas diferentes.
        assert!(!defeito(&[(90, 1, FALHOU, MOUSE), fora, (96, 1, FALHOU, PENDRIVE)]));
        assert!(!defeito(&[(90, 3, FALHOU, PENDRIVE), fora, (96, 1, FALHOU, PENDRIVE)]));
        // Funcionou aqui depois da última falha.
        assert!(!defeito(&[(90, 1, FALHOU, PENDRIVE), (91, 1, FALHOU, PENDRIVE), fora, (96, 1, CONECTOU, PENDRIVE)]));
        // Não funcionou em outra: nunca, há muito tempo, ou foi outro dispositivo.
        let duas = [(90, 1, FALHOU, PENDRIVE), (96, 1, FALHOU, PENDRIVE)];
        assert!(!defeito(&duas));
        assert!(!defeito(&[(60, 2, CONECTOU, PENDRIVE), duas[0], duas[1]]));
        assert!(!defeito(&[duas[0], (95, 2, CONECTOU, MOUSE), duas[1]]));
        // VID zero não entra na regra.
        assert!(!defeito(&[(90, 1, FALHOU, NADA), (95, 2, CONECTOU, NADA), (96, 1, FALHOU, NADA)]));
        assert!(!defeito(&[(90, 1, FALHOU, NADA), fora, (96, 1, FALHOU, PENDRIVE)]));
    }
}
