//! Cadastro das entradas e histórico, em arquivos de texto na pasta recebida. Não depende do Windows.

use std::fs::{self, File, OpenOptions};
use std::io::{self, ErrorKind, Read, Seek, SeekFrom, Write};
use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::motor::{Dispositivo, Tipo};

const ENTRADAS: &str = "entradas.tsv";
const HISTORICO: &str = "historico.tsv";
const IGNORADAS: &str = "ignoradas.tsv";

#[derive(Clone, Debug, PartialEq)]
pub struct Entrada {
    pub id: u64,
    pub nome: String,
    pub local: Local,
    pub usb_c: bool,
    /// `Porta::local` de cada porta. Uma porta pertence a no máximo uma entrada.
    pub portas: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Local {
    Frente,
    Atras,
    Lateral,
    Outro,
}

/// Uma linha do histórico.
#[derive(Clone, Debug, PartialEq)]
pub struct Registro {
    pub horario: SystemTime,
    /// `Entrada::id`
    pub entrada: u64,
    pub tipo: Tipo,
    pub dispositivo: Dispositivo,
    pub origem: Origem,
}

/// Quem disse qual era o dispositivo.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Origem {
    Lido,
    Informado,
}

/// Vem do horário para nunca repetir o id de uma entrada removida, que ainda tem histórico.
pub fn novo_id(agora: SystemTime, entradas: &[Entrada]) -> u64 {
    let maior = entradas.iter().map(|e| e.id).max().unwrap_or(0);
    milissegundos(agora).max(maior + 1)
}

/// Devolve também se havia linha inválida. Ela sumiria na próxima gravação, então o arquivo é
/// copiado antes para `entradas.bak`. Arquivo que ainda não existe é cadastro vazio.
/// Em caso de erro, inclusive na cópia, não grave por cima.
pub fn ler_entradas(pasta: &Path) -> io::Result<(Vec<Entrada>, bool)> {
    let texto = ler_arquivo(&pasta.join(ENTRADAS))?;
    let mut entradas = Vec::new();
    // Byte estragado dentro de um nome: a linha ainda serve, mas o original se perderia.
    let mut invalida = texto.contains(char::REPLACEMENT_CHARACTER);
    for linha in texto.lines().filter(|l| !l.is_empty()) {
        match Entrada::da_linha(linha) {
            Some(entrada) if cabe(&entradas, &entrada) => entradas.push(entrada),
            _ => invalida = true,
        }
    }
    if invalida {
        fs::copy(pasta.join(ENTRADAS), pasta.join("entradas.bak"))?;
    }
    Ok((entradas, invalida))
}

pub fn gravar_entradas(pasta: &Path, entradas: &[Entrada]) -> io::Result<()> {
    if let Some(i) = (0..entradas.len()).find(|&i| !cabe(&entradas[..i], &entradas[i])) {
        let erro = format!("entrada {}: id ou porta repetida, ou nenhuma porta", entradas[i].id);
        return Err(io::Error::new(ErrorKind::InvalidInput, erro));
    }
    trocar_arquivo(pasta, ENTRADAS, &entradas.iter().map(Entrada::linha).collect::<String>())
}

/// Portas (`Porta::local`) em que a pessoa escolheu "Agora não", uma por linha. Linha danificada é
/// ignorada: no pior caso, o app pergunta de novo.
pub fn ler_ignoradas(pasta: &Path) -> io::Result<Vec<String>> {
    let texto = ler_arquivo(&pasta.join(IGNORADAS))?;
    let boa = |l: &&str| !l.trim().is_empty() && !l.contains(|c: char| c == char::REPLACEMENT_CHARACTER || c.is_control());
    Ok(texto.lines().filter(boa).map(String::from).collect())
}

/// Se o arquivo que já existe não puder ser lido, dá erro e não grava por cima.
pub fn gravar_ignoradas(pasta: &Path, portas: &[String]) -> io::Result<()> {
    ler_ignoradas(pasta)?;
    trocar_arquivo(pasta, IGNORADAS, &portas.iter().map(|p| montar_linha(&[p])).collect::<String>())
}

/// Grava em um arquivo temporário e renomeia: se o app fechar no meio, o antigo continua inteiro.
fn trocar_arquivo(pasta: &Path, nome: &str, texto: &str) -> io::Result<()> {
    fs::create_dir_all(pasta)?;
    let destino = pasta.join(nome);
    let temporario = destino.with_extension("tmp");
    let mut arquivo = File::create(&temporario)?;
    arquivo.write_all(texto.as_bytes())?;
    arquivo.sync_all()?;
    drop(arquivo);
    fs::rename(temporario, destino)
}

pub fn ler_historico(pasta: &Path) -> io::Result<Vec<Registro>> {
    Ok(ler_arquivo(&pasta.join(HISTORICO))?.lines().filter_map(Registro::da_linha).collect())
}

pub fn acrescentar_historico(pasta: &Path, registro: &Registro) -> io::Result<()> {
    fs::create_dir_all(pasta)?;
    let mut arquivo = OpenOptions::new().read(true).append(true).create(true).open(pasta.join(HISTORICO))?;
    let mut linha = registro.linha();
    // Se o app fechou no meio de uma linha, a nova não pode grudar nela.
    if arquivo.seek(SeekFrom::End(0))? > 0 {
        let mut ultimo = [0];
        arquivo.seek(SeekFrom::End(-1))?;
        arquivo.read_exact(&mut ultimo)?;
        if ultimo != *b"\n" {
            linha.insert(0, '\n');
        }
    }
    arquivo.write_all(linha.as_bytes())
}

pub fn apagar_historico(pasta: &Path) -> io::Result<()> {
    match fs::remove_file(pasta.join(HISTORICO)) {
        Err(erro) if erro.kind() != ErrorKind::NotFound => Err(erro),
        _ => Ok(()),
    }
}

/// Um byte estragado invalida só a linha dele, não o arquivo.
fn ler_arquivo(caminho: &Path) -> io::Result<String> {
    match fs::read(caminho) {
        Ok(bytes) => Ok(String::from_utf8_lossy(&bytes).into_owned()),
        Err(erro) if erro.kind() == ErrorKind::NotFound => Ok(String::new()),
        Err(erro) => Err(erro),
    }
}

/// A entrada tem porta, e nem o id nem as portas se repetem.
fn cabe(outras: &[Entrada], nova: &Entrada) -> bool {
    !nova.portas.is_empty()
        && outras.iter().all(|e| e.id != nova.id)
        && nova.portas.iter().enumerate().all(|(i, porta)| {
            !nova.portas[..i].contains(porta) && !outras.iter().any(|e| e.portas.contains(porta))
        })
}

fn milissegundos(horario: SystemTime) -> u64 {
    horario.duration_since(UNIX_EPOCH).unwrap_or_default().as_millis() as u64
}

fn montar_linha(campos: &[&str]) -> String {
    let limpos: Vec<_> = campos.iter().map(|c| c.replace(['\t', '\n', '\r'], " ")).collect();
    limpos.join("\t") + "\n"
}

impl Entrada {
    /// id, nome, local, USB-C e uma coluna por porta.
    fn linha(&self) -> String {
        let local = match self.local {
            Local::Frente => "frente",
            Local::Atras => "atras",
            Local::Lateral => "lateral",
            Local::Outro => "outro",
        };
        let (id, usb_c) = (self.id.to_string(), self.usb_c.to_string());
        let mut campos = vec![id.as_str(), &self.nome, local, &usb_c];
        campos.extend(self.portas.iter().map(String::as_str));
        montar_linha(&campos)
    }

    fn da_linha(linha: &str) -> Option<Entrada> {
        let campos: Vec<&str> = linha.split('\t').collect();
        let [id, nome, local, usb_c, ref portas @ ..] = campos[..] else { return None };
        if portas.iter().any(|p| p.is_empty()) {
            return None;
        }
        Some(Entrada {
            id: id.parse().ok()?,
            nome: nome.to_string(),
            local: match local {
                "frente" => Local::Frente,
                "atras" => Local::Atras,
                "lateral" => Local::Lateral,
                "outro" => Local::Outro,
                _ => return None,
            },
            usb_c: usb_c.parse().ok()?,
            portas: portas.iter().map(|p| p.to_string()).collect(),
        })
    }
}

impl Registro {
    /// Horário (milissegundos desde 1970, UTC), id da entrada, evento, VID:PID, nome e origem.
    fn linha(&self) -> String {
        let evento = match self.tipo {
            Tipo::Conectou { reduzida: false } => "Conectou".to_string(),
            Tipo::Conectou { reduzida: true } => "ConectouReduzida".to_string(),
            Tipo::Falhou { status } => format!("Falhou{status}"),
            Tipo::Desconectou => "Desconectou".to_string(),
            Tipo::QuedaRapida => "QuedaRapida".to_string(),
            Tipo::NaoReagiu => "NaoReagiu".to_string(),
        };
        let d = &self.dispositivo;
        montar_linha(&[
            &milissegundos(self.horario).to_string(),
            &self.entrada.to_string(),
            &evento,
            &format!("{:04X}:{:04X}", d.vid, d.pid),
            d.nome.as_deref().unwrap_or(""),
            match self.origem {
                Origem::Lido => "lido",
                Origem::Informado => "informado",
            },
        ])
    }

    fn da_linha(linha: &str) -> Option<Registro> {
        let campos: Vec<&str> = linha.split('\t').collect();
        let [horario, entrada, evento, ids, nome, origem] = campos[..] else { return None };
        let (vid, pid) = ids.split_once(':')?;
        Some(Registro {
            horario: UNIX_EPOCH.checked_add(Duration::from_millis(horario.parse().ok()?))?,
            entrada: entrada.parse().ok()?,
            tipo: match evento {
                "Conectou" => Tipo::Conectou { reduzida: false },
                "ConectouReduzida" => Tipo::Conectou { reduzida: true },
                "Desconectou" => Tipo::Desconectou,
                "QuedaRapida" => Tipo::QuedaRapida,
                "NaoReagiu" => Tipo::NaoReagiu,
                _ => Tipo::Falhou { status: evento.strip_prefix("Falhou")?.parse().ok()? },
            },
            dispositivo: Dispositivo {
                vid: u16::from_str_radix(vid, 16).ok()?,
                pid: u16::from_str_radix(pid, 16).ok()?,
                nome: (!nome.is_empty()).then(|| nome.to_string()),
            },
            origem: match origem {
                "lido" => Origem::Lido,
                "informado" => Origem::Informado,
                _ => return None,
            },
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    /// Pasta que ainda não existe, uma por teste.
    fn pasta(teste: &str) -> PathBuf {
        let pasta = std::env::temp_dir().join(format!("usb-portas-{}-{teste}", std::process::id()));
        _ = fs::remove_dir_all(&pasta);
        pasta
    }

    fn entrada(id: u64, nome: &str, portas: &[&str]) -> Entrada {
        let portas = portas.iter().map(|p| p.to_string()).collect();
        Entrada { id, nome: nome.into(), local: Local::Atras, usb_c: true, portas }
    }

    fn registro(tipo: Tipo, nome: Option<&str>, origem: Origem) -> Registro {
        Registro {
            horario: UNIX_EPOCH + Duration::from_millis(1_766_500_000_123),
            entrada: 7,
            tipo,
            dispositivo: Dispositivo { vid: 0x0781, pid: 0x5581, nome: nome.map(String::from) },
            origem,
        }
    }

    #[test]
    fn grava_e_le_entradas() {
        let p = pasta("entradas");
        assert_eq!(ler_entradas(&p).unwrap(), (vec![], false));
        gravar_entradas(&p, &[entrada(9, "velha", &["X"])]).unwrap();

        let mut entradas = vec![entrada(1, "azul\tda\r\nfrente", &["A#USB(1)", "A#USB(4)"])];
        for (id, local) in [(2, Local::Frente), (3, Local::Lateral), (4, Local::Outro)] {
            entradas.push(Entrada { local, usb_c: false, ..entrada(id, "ação", &[&format!("B#USB({id})")]) });
        }
        gravar_entradas(&p, &entradas).unwrap();
        entradas[0].nome = "azul da  frente".into();
        assert_eq!(ler_entradas(&p).unwrap(), (entradas, false));
        assert!(!p.join("entradas.bak").exists());
        assert!(!p.join("entradas.tmp").exists());
        fs::remove_dir_all(p).unwrap();
    }

    #[test]
    fn porta_repetida_nao_e_gravada_nem_estraga_o_cadastro() {
        let p = pasta("repetida");
        let boa = [entrada(1, "a", &["X"])];
        gravar_entradas(&p, &boa).unwrap();
        for ruim in [entrada(2, "b", &["Y", "X"]), entrada(2, "b", &["Y", "Y"]), entrada(1, "b", &["Y"]), entrada(2, "b", &[])]
        {
            assert!(gravar_entradas(&p, &[boa[0].clone(), ruim]).is_err());
        }
        assert_eq!(ler_entradas(&p).unwrap().0, boa);
        fs::remove_dir_all(p).unwrap();
    }

    #[test]
    fn linha_invalida_e_ignorada_sem_mudar_o_arquivo() {
        let p = pasta("invalida");
        fs::create_dir_all(&p).unwrap();
        let texto = b"lixo\n\n1\ta\tatras\ttrue\tX\nx\tb\tatras\ttrue\tY\n2\tb\tteto\ttrue\tY\n2\tb\tatras\ttrue\n\
            2\tb\tatras\ttrue\t\n3\t\xFF\tatras\ttalvez\tY\n4\tporta repetida\tatras\ttrue\tX\n5\tc\tatras\ttrue\tZ\r\n";
        fs::write(p.join(ENTRADAS), texto).unwrap();
        let (entradas, invalida) = ler_entradas(&p).unwrap();
        assert_eq!(entradas, [entrada(1, "a", &["X"]), entrada(5, "c", &["Z"])]);
        assert!(invalida);
        assert_eq!(fs::read(p.join(ENTRADAS)).unwrap(), texto);
        // A cópia sobrevive à gravação que descarta as linhas ruins.
        gravar_entradas(&p, &entradas).unwrap();
        assert_eq!(fs::read(p.join("entradas.bak")).unwrap(), texto);
        assert!(!ler_entradas(&p).unwrap().1);

        let bom = registro(Tipo::Desconectou, None, Origem::Lido);
        // Horário inválido, evento desconhecido e uma linha cortada, sem quebra no fim.
        let texto = "ontem\t7\tConectou\t0781:5581\t\tlido\n1\t7\tExplodiu\t0781:5581\t\tlido\n1\t7\tConec";
        fs::write(p.join(HISTORICO), texto).unwrap();
        acrescentar_historico(&p, &bom).unwrap();
        assert_eq!(ler_historico(&p).unwrap(), [bom]);
        assert!(fs::read_to_string(p.join(HISTORICO)).unwrap().starts_with(texto));
        fs::remove_dir_all(p).unwrap();
    }

    #[test]
    fn erro_de_leitura_ou_de_copia_nao_vira_cadastro_vazio() {
        let p = pasta("erro");
        fs::create_dir_all(p.join(ENTRADAS)).unwrap();
        assert!(ler_entradas(&p).is_err());
        fs::remove_dir(p.join(ENTRADAS)).unwrap();
        fs::write(p.join(ENTRADAS), "lixo").unwrap();
        fs::create_dir(p.join("entradas.bak")).unwrap();
        assert!(ler_entradas(&p).is_err());
        fs::remove_dir_all(p).unwrap();
    }

    #[test]
    fn grava_e_le_historico() {
        let p = pasta("historico");
        assert_eq!(ler_historico(&p).unwrap(), []);
        let mut registros = vec![
            registro(Tipo::Conectou { reduzida: false }, Some("Pen\tdrive\nazul"), Origem::Lido),
            registro(Tipo::Conectou { reduzida: true }, None, Origem::Lido),
            registro(Tipo::Falhou { status: 2 }, None, Origem::Informado),
            registro(Tipo::Desconectou, None, Origem::Lido),
            registro(Tipo::QuedaRapida, None, Origem::Lido),
            registro(Tipo::NaoReagiu, Some("Mouse"), Origem::Informado),
        ];
        registros[3].dispositivo = Dispositivo { vid: 0, pid: 0, nome: None };
        registros.iter().for_each(|r| acrescentar_historico(&p, r).unwrap());
        registros[0].dispositivo.nome = Some("Pen drive azul".into());
        assert_eq!(ler_historico(&p).unwrap(), registros);

        gravar_entradas(&p, &[entrada(7, "a", &["X"])]).unwrap();
        apagar_historico(&p).unwrap();
        assert_eq!(ler_historico(&p).unwrap(), []);
        assert_eq!(ler_entradas(&p).unwrap().0.len(), 1);
        // Já apagado: não é erro.
        apagar_historico(&p).unwrap();
        fs::remove_dir_all(p).unwrap();
    }

    #[test]
    fn grava_e_le_ignoradas_mesmo_com_arquivo_danificado() {
        let p = pasta("ignoradas");
        assert_eq!(ler_ignoradas(&p).unwrap(), [""; 0]);
        let portas = ["PCIROOT(0)#PCI(1400)#USBROOT(0)#USB(7)".to_string(), "B#USB(2)".to_string()];
        gravar_ignoradas(&p, &portas).unwrap();
        assert_eq!(ler_ignoradas(&p).unwrap(), portas);
        assert!(!p.join("ignoradas.tmp").exists());

        fs::write(p.join(IGNORADAS), b"A#USB(1)\r\n\n  \nA#U\xFFB(2)\nA#\0USB(3)\nA\tB\nB#USB(2)").unwrap();
        assert_eq!(ler_ignoradas(&p).unwrap(), ["A#USB(1)", "B#USB(2)"]);
        gravar_ignoradas(&p, &portas[..1]).unwrap();
        assert_eq!(ler_ignoradas(&p).unwrap(), portas[..1]);

        // Não dá para ler: erro, sem gravar por cima.
        fs::remove_file(p.join(IGNORADAS)).unwrap();
        fs::create_dir(p.join(IGNORADAS)).unwrap();
        assert!(ler_ignoradas(&p).is_err());
        assert!(gravar_ignoradas(&p, &portas).is_err());
        assert!(!p.join("ignoradas.tmp").exists());
        fs::remove_dir_all(p).unwrap();
    }

    #[test]
    fn id_novo_nao_repete() {
        let agora = UNIX_EPOCH + Duration::from_millis(1_000);
        assert_eq!(novo_id(agora, &[]), 1_000);
        assert_eq!(novo_id(agora, &[entrada(1_000, "a", &["X"])]), 1_001);
    }
}
