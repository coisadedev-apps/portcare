<p align="center">
  <img src="assets/portcare_512.png" width="128" alt="Ícone do PortCare">
</p>

<h1 align="center">PortCare</h1>

<p align="center">
  <a href="README.md">English</a> · <b>Português</b>
</p>

<p align="center">
  <a href="https://apps.microsoft.com/detail/9PPB6R9W4VZR">
    <img src="https://get.microsoft.com/images/pt-br%20dark.svg" width="200" alt="Baixar na Microsoft Store">
  </a>
</p>

App pequeno para Windows que ajuda a descobrir quais entradas USB falham.

Você dá um nome a cada entrada USB, como "frente, esquerda". O app guarda o que funcionou e o que falhou em cada uma. A versão da Microsoft Store tem teste grátis de 7 dias.

- **Cadastro guiado:** plugue um pendrive em uma entrada de cada vez. O app encontra a entrada e pede um nome para ela.
- **Teste passo a passo:** escolha uma entrada, plugue algo e veja o resultado.
- **Histórico:** veja quando cada entrada funcionou, falhou ou perdeu a conexão.
- **Aviso de falha:** o app fica ao lado do relógio e avisa se uma entrada cadastrada falhar.
- **Dica de velocidade:** se um dispositivo USB 3 ligar em velocidade USB 2, o app mostra quais entradas mais rápidas estão livres.
- O menu e as mensagens aparecem em português quando o Windows está em português, e em inglês nos outros idiomas.

## O que ele não promete

O Windows não sabe se uma entrada vazia está boa ou queimada. O PortCare só diz que uma entrada funcionou depois de ver um dispositivo conectar nela. E só aponta provável defeito quando o mesmo dispositivo falha em uma entrada e funciona em outra.

## Privacidade

Os nomes e o histórico ficam só no seu computador, e nada é enviado. O acesso ao USB é só de leitura: o app não altera seus dispositivos, não abre seus arquivos e não precisa de administrador. Veja a [política de privacidade](PRIVACY.pt-BR.md).

## Compilar

Precisa de Rust e do target do Windows. No Fedora:

```bash
sudo dnf install mingw64-rust   # já instala o mingw64-gcc
cargo test
cargo build --release --target x86_64-pc-windows-gnu
```

O executável fica em `target/x86_64-pc-windows-gnu/release/portcare.exe` e precisa do Windows 10 ou mais novo. A receita do pacote da loja fica em `packaging/`.

## Suporte

Dúvidas ou achou um bug? Abra uma [issue](https://github.com/coisadedev-apps/portcare/issues) ou escreva para igorgphotoarte@gmail.com.

## Licença

Código sob [GPL-3.0](LICENSE).

O nome "PortCare" e o ícone do app **não** estão cobertos pela licença. Forks devem usar outro nome e outro ícone.
