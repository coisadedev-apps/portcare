# Protótipo: listar e vigiar as entradas USB

23/12/2026. Status: planejado.

Programa de linha de comando em Rust, só para Windows, que prova se as entradas do PC aparecem corretamente. Sem interface gráfica, sem administrador e somente leitura.

## Tarefa

Leia o `CLAUDE.md` e crie o projeto Rust `usb-portas` na raiz desta pasta, usando o crate `windows`.

1. Enumere os hubs USB (`GUID_DEVINTERFACE_USB_HUB`), incluindo os hubs raiz.
2. Para cada porta de cada hub, leia:
   - `IOCTL_USB_GET_NODE_CONNECTION_INFORMATION_EX`: status da conexão
   - `IOCTL_USB_GET_NODE_CONNECTION_INFORMATION_EX_V2`: protocolos suportados
   - `IOCTL_USB_GET_PORT_CONNECTOR_PROPERTIES`: acessível ao usuário, USB-C e porta companheira
3. Junte as portas companheiras (metade 2.0 e metade 3.x) em uma entrada só. A companheira pode estar no mesmo hub ou em outro. Esconda as portas não acessíveis ao usuário, mas mostre quantas foram escondidas.
4. Comando `listar`: uma linha por entrada, com identificador estável entre reinícios, tipo, status e nome do dispositivo conectado.
5. Comando `vigiar`: imprima, com horário, cada mudança de status por entrada. Destaque falha ao reconhecer, excesso de corrente e falta de energia.
6. Opção `--bruto`: mostre os valores originais de cada leitura, para comparar com o USB Device Tree Viewer.
7. Se uma leitura falhar, mostre o erro daquela porta e continue.

Inclua um teste para a junção das portas companheiras com dados de exemplo. Essa lógica deve compilar também no Linux, para o `cargo test` rodar no Fedora.

Ao terminar, rode `cargo test` e `cargo build --release --target x86_64-pc-windows-gnu`, e copie o `.exe` para a pasta compartilhada com o Windows:

```sh
cp target/x86_64-pc-windows-gnu/release/usb-portas.exe "/home/faker/Área de trabalho/Linux_windows/Linux_Windows/"
```

Se a pasta não existir ou a cópia falhar, a partição do Windows não está montada para escrita: avise e não crie a pasta. Não faça commit.

## Como testar

O teste é no Windows do dual boot. O `.exe` já estará na pasta compartilhada: reinicie no Windows e abra o Terminal nela. Os arquivos de resultado ficam na mesma pasta e podem ser lidos depois no Fedora.

1. Conte as entradas do PC à mão.
2. Rode `.\usb-portas.exe listar` e compare a contagem e os tipos.
3. Rode `.\usb-portas.exe listar --bruto > listar.txt`.
4. Rode `.\usb-portas.exe vigiar | Tee-Object vigiar.txt` e plugue o mesmo pendrive em cada entrada, uma por vez. Anote a ordem.
5. Repita com um teclado ou mouse nas entradas que costumam falhar.
6. Mande o `listar.txt`, o `vigiar.txt` e a ordem das entradas no projeto.

## Quando seguir para a versão 1.0

- [ ] O número de entradas listadas bate com a contagem feita à mão
- [ ] Cada entrada 3.x aparece uma vez, não duas
- [ ] O tipo está certo na maioria das entradas
- [ ] Tudo funciona sem administrador
- [ ] Uma entrada que falha gera um sinal, ou o teste guiado consegue apontá-la
- [ ] O resultado se repete em pelo menos um segundo computador
