# PortCare

O crate e o binário se chamam `portcare`. A pasta do repositório continua `usb-portas`, o nome provisório.

## Objetivo
App pequeno para Windows, para o usuário comum: mostra as entradas USB do computador e o tipo de cada uma (2.0, 3.x, USB-C) e ajuda a descobrir quais falham. Problema real de origem: entradas na frente e atrás do PC, algumas falhando, e a pessoa trocando os dispositivos de lugar até funcionar.

## Estado
Protótipo testado em um PC de mesa e um notebook (23/12/2026). Agora: versão 1.0, em `Claude outputs/versao-1.0.md`, uma tarefa por vez.

## Stack
- Rust, crate `windows` (Win32 API). Nada de framework de UI.
- Desenvolvido no Fedora com cross-compile: `cargo build --target x86_64-pc-windows-gnu`.
- Pacote da loja: `packaging/make-layout.sh` monta a pasta do MSIX e `packaging/pack.cmd` gera o `.msix` no Windows. Para testar sem o `.msix`, antes de registrar, copiar `portcare-layout`, no Windows, para uma pasta nova dentro de `C:\Users\igorg`: registrado direto da pasta copiada pelo Linux, o app não abre (erro 0x80070057), por causa das permissões. A versão fica em três lugares: `Cargo.toml`, `portcare.rc` e `packaging/AppxManifest.xml`.
- Teste no Windows do dual boot, em PC real. A VM mostra portas virtuais, não as do computador.
- Pasta compartilhada com o Windows: `/home/faker/Área de trabalho/Linux_windows/Linux_Windows/`. Ao terminar um build de release, copiar o `.exe` para lá. Se a pasta não existir, a partição do Windows não está montada: avisar o Igor, não criar a pasta.

## Fases (proposta)
1. **Protótipo:** linha de comando, somente leitura.
2. **1.0:** cadastro guiado das entradas com nomes dados pelo usuário ("frente, esquerda"), mapa, teste e histórico de falhas.
3. **2.0, só se a Microsoft aceitar `allowElevation`:** bloqueio com senha, começando por armazenamento. Teclado, mouse e os hubs que os alimentam nunca são bloqueados.

## Regras
- Protótipo e 1.0: não pedir administrador, não instalar serviço nem driver.
- Nunca alterar nada no USB: somente leitura. O app só grava os próprios dados.
- A lista do Windows traz entradas que não existem e a marca de USB-C pode estar errada. Só confiar no que a pessoa cadastrou.
- USB-C no cadastro: só a pessoa marca. A opção "É USB-C (oval)" começa sempre desmarcada em uma entrada nova, e o Editar mantém o valor salvo. O conector informado pela placa nunca é mostrado nem gravado no cadastro (numa placa testada, entradas USB-A aparecem como USB-C). Só o diagnóstico mostra o valor bruto.
- O Windows não sabe se uma entrada vazia está boa ou queimada. Nunca mostrar "funcionando" sem ter visto um dispositivo conectar nela.
- "Provável defeito" só quando o mesmo dispositivo falha nela e funciona em outra. Nada de nota ou porcentagem de saúde.
- Uma tarefa por vez, com o menor diff possível. Sem abstrações antecipadas.
- Não fazer commit. O Igor faz os commits.
