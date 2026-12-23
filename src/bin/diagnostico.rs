//! Comandos `listar` e `vigiar`, para diagnóstico no terminal.

#[cfg(windows)]
fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let bruto = args.iter().any(|a| a == "--bruto");
    let resto: Vec<&str> = args.iter().map(String::as_str).filter(|a| *a != "--bruto").collect();
    let resultado = match resto[..] {
        ["listar"] => comandos::listar(bruto),
        ["vigiar"] => comandos::vigiar(bruto),
        _ => {
            eprintln!("Uso: diagnostico listar [--bruto]\n     diagnostico vigiar [--bruto]");
            std::process::exit(2);
        }
    };
    if let Err(erro) = resultado {
        eprintln!("ERRO: {erro}");
        std::process::exit(1);
    }
}

#[cfg(not(windows))]
fn main() {
    eprintln!("Este programa só funciona no Windows.");
    std::process::exit(1);
}

#[cfg(windows)]
mod comandos {
    use std::io::{IsTerminal, Write};
    use std::time::Duration;

    use windows::Win32::Globalization::WideCharToMultiByte;
    use windows::Win32::System::Console::GetConsoleOutputCP;
    use windows::Win32::System::SystemInformation::GetLocalTime;

    use usb_portas::leitura::ler;
    use usb_portas::portas::{Entrada, Porta, juntar};

    pub fn listar(bruto: bool) -> Result<(), String> {
        let leitura = ler()?;
        let entradas = juntar(&leitura.portas);
        let (visiveis, escondidas): (Vec<_>, Vec<_>) = entradas.iter().partition(|e| e.acessivel());

        mostrar(&visiveis);
        let portas_escondidas: usize = escondidas.iter().map(|e| e.portas.len()).sum();
        imprimir("");
        imprimir(&format!("{} entradas. {portas_escondidas} portas internas escondidas.", visiveis.len()));
        leitura.erros.iter().for_each(|e| imprimir(e));

        if bruto {
            imprimir("\nHUBS");
            leitura.hubs.iter().for_each(|h| imprimir(h));
            imprimir("\nPORTAS (inclui as escondidas)");
            for porta in &leitura.portas {
                mostrar_bruto(porta);
            }
        }
        Ok(())
    }

    /// Identificador e situação de uma entrada na última consulta.
    type Estado = (String, String);

    pub fn vigiar(bruto: bool) -> Result<(), String> {
        let leitura = ler()?;
        let mut erros = leitura.erros;
        let entradas = juntar(&leitura.portas);
        // Com --bruto, vigia também as escondidas: a BIOS pode marcar uma entrada como interna por engano.
        let vigiada = |e: &&Entrada| bruto || e.acessivel();
        let estado = |e: &Entrada| -> Estado { (e.id().to_string(), e.situacao()) };
        let visiveis: Vec<_> = entradas.iter().filter(vigiada).collect();
        mostrar(&visiveis);
        erros.iter().for_each(|e| imprimir(e));
        let mut anterior: Vec<Estado> = visiveis.iter().map(|e| estado(e)).collect();
        imprimir(&format!("\n{} Vigiando {} entradas. Ctrl+C para sair.", horario(), visiveis.len()));

        let mut erro_geral = String::new();
        loop {
            std::thread::sleep(Duration::from_millis(250));
            let leitura = match ler() {
                Ok(leitura) => leitura,
                Err(erro) => {
                    if erro != erro_geral {
                        imprimir(&format!("{} ERRO: {erro}", horario()));
                        erro_geral = erro;
                    }
                    continue;
                }
            };
            erro_geral.clear();
            for erro in leitura.erros.iter().filter(|e| !erros.contains(e)) {
                imprimir(&format!("{} {erro}", horario()));
            }
            erros = leitura.erros;

            let entradas = juntar(&leitura.portas);
            let visiveis: Vec<_> = entradas.iter().filter(vigiada).collect();
            let atual: Vec<Estado> = visiveis.iter().map(|e| estado(e)).collect();
            for (entrada, (id, situacao)) in visiveis.iter().zip(&atual) {
                let antes = anterior.iter().find(|(i, _)| i == id);
                if antes.is_some_and(|(_, s)| s == situacao) {
                    continue;
                }
                let nova = if antes.is_none() { "nova entrada: " } else { "" };
                let alerta = if entrada.em_alerta() { "!!! " } else { "" };
                let situacao = if entrada.em_alerta() { destacar(situacao) } else { situacao.clone() };
                imprimir(&format!("{} {alerta}{id}  {}  {nova}{situacao}", horario(), entrada.tipo()));
                if bruto {
                    entrada.portas.iter().for_each(|p| mostrar_bruto(p));
                }
            }
            for (id, _) in anterior.iter().filter(|(i, _)| !atual.iter().any(|(j, _)| i == j)) {
                imprimir(&format!("{} {id}  entrada sumiu (hub desconectado?)", horario()));
            }
            anterior = atual;
        }
    }

    /// Status em maiúsculas; o nome do dispositivo fica como está.
    fn destacar(situacao: &str) -> String {
        match situacao.split_once(" | ") {
            Some((status, resto)) => format!("{} | {resto}", status.to_uppercase()),
            None => situacao.to_uppercase(),
        }
    }

    fn mostrar(entradas: &[&Entrada]) {
        let largura_id = entradas.iter().map(|e| e.id().len()).max().unwrap_or(0);
        let largura_tipo = entradas.iter().map(|e| e.tipo().len()).max().unwrap_or(0);
        for e in entradas {
            imprimir(&format!("{:largura_id$}  {:largura_tipo$}  {}", e.id(), e.tipo(), e.situacao()));
        }
    }

    fn mostrar_bruto(porta: &Porta) {
        imprimir(&format!("{}  (porta {} de {})", porta.local, porta.numero, porta.hub));
        porta.bruto.iter().for_each(|l| imprimir(&format!("    {l}")));
    }

    fn horario() -> String {
        let t = unsafe { GetLocalTime() };
        format!("{:02}:{:02}:{:02}.{:03}", t.wHour, t.wMinute, t.wSecond, t.wMilliseconds)
    }

    /// Com `>` ou `| Tee-Object`, o PowerShell lê a saída na página de código do console,
    /// e o UTF-8 do Rust viraria acento quebrado.
    fn imprimir(texto: &str) {
        let mut saida = std::io::stdout();
        let texto = format!("{texto}\n");
        let pagina = unsafe { GetConsoleOutputCP() };
        let r = if saida.is_terminal() || pagina == 0 {
            saida.write_all(texto.as_bytes())
        } else {
            let largo: Vec<u16> = texto.encode_utf16().collect();
            // Nenhuma página de código passa de 4 bytes por unidade UTF-16.
            let mut bytes = vec![0u8; largo.len() * 4];
            let n = unsafe { WideCharToMultiByte(pagina, 0, &largo, Some(&mut bytes), None, None) };
            saida.write_all(&bytes[..n as usize])
        };
        if r.and_then(|_| saida.flush()).is_err() {
            // Quem lia a saída fechou.
            std::process::exit(0);
        }
    }
}
