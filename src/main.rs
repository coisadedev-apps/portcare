#![cfg_attr(not(windows), allow(dead_code))]

#[cfg(windows)]
mod comandos;
#[cfg(windows)]
mod leitura;
mod portas;

#[cfg(windows)]
fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let bruto = args.iter().any(|a| a == "--bruto");
    let resto: Vec<&str> = args.iter().map(String::as_str).filter(|a| *a != "--bruto").collect();
    let resultado = match resto[..] {
        ["listar"] => comandos::listar(bruto),
        ["vigiar"] => comandos::vigiar(bruto),
        _ => {
            eprintln!("Uso: usb-portas listar [--bruto]\n     usb-portas vigiar [--bruto]");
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
