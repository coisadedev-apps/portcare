#![windows_subsystem = "windows"]

#[cfg(windows)]
mod janela;

fn main() {
    #[cfg(windows)]
    janela::main();
    #[cfg(not(windows))]
    eprintln!("Este programa só funciona no Windows.");
}
