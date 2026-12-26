//! Quando avisar e quando ficar quieto. Não depende do Windows.

use std::collections::BTreeMap;
use std::time::{Duration, SystemTime};

const ENTRE_BALOES: Duration = Duration::from_secs(10 * 60);
const DEPOIS_DA_SUSPENSAO: Duration = Duration::from_secs(10);

/// Último balão de falha de cada entrada (`dados::Entrada::id`).
#[derive(Default)]
pub struct Baloes(BTreeMap<u64, SystemTime>);

impl Baloes {
    /// No máximo um por entrada a cada 10 minutos. Se devolver verdadeiro, já conta como mostrado.
    pub fn pode_mostrar(&mut self, entrada: u64, agora: SystemTime) -> bool {
        // Se o relógio do Windows andou para trás, `duration_since` dá erro e o balão aparece.
        let recente = |antes: &SystemTime| agora.duration_since(*antes).is_ok_and(|t| t < ENTRE_BALOES);
        if self.0.get(&entrada).is_some_and(recente) {
            return false;
        }
        self.0.insert(entrada, agora);
        true
    }
}

/// Ao voltar da suspensão, o Windows reconecta tudo sozinho: não foi a pessoa nem a entrada.
#[derive(Default)]
pub struct Suspensao {
    suspenso: bool,
    voltou: Option<SystemTime>,
}

impl Suspensao {
    pub fn suspender(&mut self) {
        self.suspenso = true;
    }

    pub fn voltar(&mut self, agora: SystemTime) {
        *self = Suspensao { suspenso: false, voltou: Some(agora) };
    }

    /// O que esta leitura mostrar só atualiza o estado das portas.
    pub fn ignorar(&self, leitura: SystemTime) -> bool {
        // Uma leitura pode terminar logo antes de o Windows avisar que voltou.
        let distancia = |v: SystemTime| leitura.duration_since(v).unwrap_or_else(|e| e.duration());
        self.suspenso || self.voltou.is_some_and(|v| distancia(v) < DEPOIS_DA_SUSPENSAO)
    }
}

/// O que a pessoa fica sabendo quando uma entrada cadastrada falha.
#[derive(Default)]
pub struct Avisos {
    baloes: Baloes,
    pub suspensao: Suspensao,
    /// Falharam desde que a janela foi vista, da falha mais antiga para a mais recente.
    alerta: Vec<u64>,
}

impl Avisos {
    /// `None` se for hora de ficar quieto. Se não, põe a entrada no alerta e diz se cabe também um
    /// balão. O alerta não depende do limite de 10 minutos: com "Não incomodar", só ele aparece.
    pub fn falhou(&mut self, entrada: u64, agora: SystemTime, na_frente: bool, em_teste: bool) -> Option<bool> {
        if na_frente || em_teste || self.suspensao.ignorar(agora) {
            return None;
        }
        self.alerta.retain(|e| *e != entrada);
        self.alerta.push(entrada);
        Some(self.baloes.pode_mostrar(entrada, agora))
    }

    /// Entradas que falharam. A última é a da falha mais recente.
    pub fn alerta(&self) -> &[u64] {
        &self.alerta
    }

    /// A janela foi mostrada. Falso se não havia alerta.
    pub fn viu(&mut self) -> bool {
        !std::mem::take(&mut self.alerta).is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn em(ms: u64) -> SystemTime {
        SystemTime::UNIX_EPOCH + Duration::from_millis(1_000_000_000 + ms)
    }

    #[test]
    fn um_balao_por_entrada_a_cada_10_minutos() {
        let mut baloes = Baloes::default();
        assert!(baloes.pode_mostrar(1, em(0)));
        assert!(!baloes.pode_mostrar(1, em(599_999)));
        assert!(baloes.pode_mostrar(2, em(599_999)));
        // A tentativa recusada não adia o próximo.
        assert!(baloes.pode_mostrar(1, em(600_000)));
        assert!(!baloes.pode_mostrar(1, em(700_000)));
        // Relógio para trás.
        assert!(baloes.pode_mostrar(1, em(500_000)));
        assert!(!baloes.pode_mostrar(1, em(500_001)));
    }

    #[test]
    fn quieto_ate_10_s_depois_da_suspensao() {
        let mut suspensao = Suspensao::default();
        assert!(!suspensao.ignorar(em(0)));
        suspensao.suspender();
        assert!(suspensao.ignorar(em(50_000_000)));
        suspensao.voltar(em(60_000_000));
        assert!(suspensao.ignorar(em(59_999_900)));
        assert!(suspensao.ignorar(em(60_000_000)));
        assert!(suspensao.ignorar(em(60_009_999)));
        assert!(!suspensao.ignorar(em(60_010_000)));
        // O relógio andou muito para trás: não fica quieto para sempre.
        assert!(!suspensao.ignorar(em(0)));
    }

    #[test]
    fn alerta_vale_mesmo_sem_balao_e_sai_ao_ver_a_janela() {
        let mut avisos = Avisos::default();
        assert!(!avisos.viu());
        assert_eq!(avisos.falhou(1, em(0), false, false), Some(true));
        assert_eq!(avisos.falhou(2, em(1000), false, false), Some(true));
        assert_eq!(avisos.alerta(), [1, 2]);
        // Sem balão, mas conta uma vez só e passa a ser a última.
        assert_eq!(avisos.falhou(1, em(2000), false, false), Some(false));
        assert_eq!(avisos.alerta(), [2, 1]);
        assert!(avisos.viu());
        assert!(avisos.alerta().is_empty());
        // Ver a janela não libera outro balão, mas uma falha nova traz o alerta de volta.
        assert_eq!(avisos.falhou(1, em(3000), false, false), Some(false));
        assert_eq!(avisos.alerta(), [1]);
    }

    #[test]
    fn sem_alerta_na_frente_em_teste_ou_depois_da_suspensao() {
        let mut avisos = Avisos::default();
        assert_eq!(avisos.falhou(1, em(0), true, false), None);
        assert_eq!(avisos.falhou(1, em(0), false, true), None);
        avisos.suspensao.voltar(em(1000));
        assert_eq!(avisos.falhou(1, em(10_999), false, false), None);
        assert!(avisos.alerta().is_empty());
        // Nada disso gastou o balão da entrada.
        assert_eq!(avisos.falhou(1, em(11_000), false, false), Some(true));
        assert_eq!(avisos.alerta(), [1]);
    }
}
