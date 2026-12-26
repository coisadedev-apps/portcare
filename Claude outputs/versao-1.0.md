# Versão 1.0: cadastro guiado, mapa e histórico

23/12/2026. Status: planejado. O protótipo foi testado em dois computadores.

O app mostra só as entradas USB que a pessoa cadastrou, com o nome que ela deu, diz o que já funcionou em cada uma e guarda as falhas. Funciona sem administrador, em português e inglês. Bloqueio com senha fica fora desta versão.

São 6 tarefas, nesta ordem. Cole uma por vez no Claude Code. Cada uma compila, pode ser testada sozinha e termina sem commit.

## O que o protótipo provou

| | PC de mesa | Notebook |
| --- | --- | --- |
| Entradas reais | 9 | 3, segundo o Igor |
| `listar` mostrou | 16 | 6 |
| Entradas identificadas ao plugar | 9 de 9 | 3 de 3 |
| Par 2.0/3.x informado pela placa | Falta em uma entrada | Completo |
| Marca de USB-C | Errada: o PC não tem nenhuma | Presente em duas portas |

- A lista do Windows traz entradas que não existem. Só vale o que a pessoa plugou ou nomeou.
- Uma entrada 3.x pode vir dividida em duas portas sem ligação entre elas. No PC de mesa, as portas 1 e 4 da controladora `PCI(0201)` são a mesma entrada.
- Dispositivos internos podem aparecer como entrada (controle RGB `048D:5702` no PC de mesa).
- `Flags` da leitura `EX_V2`: `3` = dispositivo 3.x ligado em 3.x; `2` = dispositivo 3.x ligado em velocidade 2.0.
- Quando o Windows não reconhece o dispositivo, o VID:PID vem zerado: ele não diz qual aparelho falhou.
- Ainda não vimos uma falha real (status 2 a 5). As regras de falha são testadas com dados simulados.

## Decisões de design

| Ponto | Decisão | Por quê |
| --- | --- | --- |
| Quem falhou | VID zero é "não identificado" e nunca é comparado com outro. No teste guiado, depois de uma falha ou de não reagir, o app pergunta qual dispositivo foi plugado | Dois aparelhos diferentes não podem parecer o mesmo, e uma entrada morta não gera nenhum evento |
| Interface | Win32 puro: janela com ListView agrupada por local, TaskDialog para perguntas | Mesma regra do KeyPause, e leitor de tela e teclado já funcionam |
| Entrada | Um conjunto de portas (identificador do protótipo), com nome e local dados pela pessoa | Resolve a entrada dividida e as fantasmas |
| Tipo | 2.0 ou 3.x vem da leitura. USB-C é uma caixa que a pessoa confirma, já marcada conforme a placa | A marca da placa errou no PC de mesa |
| Regras | Em `src/motor.rs`, sem nada do Windows. Recebe leituras com horário e devolve eventos | `cargo test` roda no Fedora |
| Leitura | Ao receber `WM_DEVICECHANGE`, ler a cada 250 ms por 5 s. Durante cadastro e teste, ler a cada 250 ms o tempo todo. Fora disso, não ler | Pega quedas rápidas sem consultar o USB o dia inteiro |
| Segundo plano | Fechar a janela deixa o app na bandeja. "Sair" fica no menu | Falha que vai e volta só aparece se o app estiver aberto |
| Dados | Dois arquivos de texto com campos separados por tabulação em `%LOCALAPPDATA%\Coisa de Dev Apps\UsbPortas\` | Sem dependência nova. Nada sai do computador |
| Dependências | Só o crate `windows` e o `embed-resource`, como no KeyPause | |

## Textos que o app pode usar

| Situação | Texto |
| --- | --- |
| Conectou | Funcionou com {dispositivo}, {data} |
| Status 2 a 5, dispositivo não identificado | Algo falhou nesta entrada, {data}. O Windows não reconheceu o dispositivo |
| Status 2 a 5, dispositivo informado pela pessoa | Falhou com {dispositivo}, {data}. Pode ser a entrada, o cabo ou o dispositivo |
| Teste sem reação em 15 s | Não reagiu. Alguns aparelhos só usam a energia e nunca aparecem aqui, como certas caixas de som |
| Cadastrada, sem registro | Ainda não testada |
| 2 ou mais falhas em 30 dias, sem cumprir a regra de defeito | Instável: falhou {n} vezes em 30 dias, mas também funcionou |
| Regra de defeito cumprida | Provável defeito nesta entrada |

Nunca usar "funcionando" para uma entrada vazia, nem nota ou porcentagem de saúde.

## Tarefa 1: separar o motor

Feita em 23/12/2026. Falta conferir `diagnostico.exe listar` no Windows, junto com a Tarefa 3.

```text
Leia o CLAUDE.md e "Claude outputs/versao-1.0.md". Faça só a Tarefa 1.

1. Crie src/lib.rs com os módulos portas, leitura (só Windows) e motor. Mova
   os comandos listar e vigiar para src/bin/diagnostico.rs, com o mesmo
   comportamento de hoje.
2. Acrescente a Porta os Flags da leitura EX_V2.
3. Em src/motor.rs, sem nada do Windows, compare leituras seguidas (horário +
   portas) e devolva eventos: Conectou, Falhou, Desconectou e QuedaRapida.
   QuedaRapida: o mesmo VID:PID some e volta na mesma porta em até 2 s.
   O status 9 (reconhecendo) é passageiro e não gera evento.
4. Em Conectou, informe se o dispositivo é 3.x ligado em velocidade 2.0.
5. Testes com dados simulados, incluindo: a queda rápida vista no PC de mesa
   (some às 15:16:07.787, volta às 15:16:08.585, some às 15:16:08.836), uma
   falha com status 2 e um dispositivo 3.0 em porta 2.0.

Rode cargo test e o build de release para Windows. Não faça commit.
```

**Conferir:** `diagnostico.exe listar` mostra a mesma saída de antes.

## Tarefa 2: guardar entradas e histórico

Feita em 23/12/2026.

```text
Leia o CLAUDE.md e "Claude outputs/versao-1.0.md". Faça só a Tarefa 2.

1. Crie src/dados.rs. A pasta entra como parâmetro, para testar no Linux.
2. entradas.tsv: uma linha por entrada, com id próprio, nome, local (frente,
   atrás, lateral, outro), se é USB-C e a lista de portas. Uma porta pertence
   a no máximo uma entrada.
3. historico.tsv: só acrescenta linhas, com data e hora, id da entrada, evento,
   VID:PID, nome do dispositivo e origem (lido pelo Windows ou informado pela
   pessoa). Além dos eventos do motor, existe o evento NaoReagiu, que só o
   teste guiado grava.
4. Troque tabulação e quebra de linha por espaço em todo texto gravado.
5. Grave entradas.tsv em arquivo temporário e renomeie, para não perder o
   cadastro se o app fechar no meio.
6. Linha inválida é ignorada na leitura, sem apagar o arquivo.
7. Regra de provável defeito, sobre o histórico: o mesmo VID:PID teve 2 ou mais
   Falhou ou NaoReagiu nesta entrada nos últimos 30 dias, não funcionou nela
   depois do último e funcionou em outra entrada no mesmo período. Linhas com
   VID zero são guardadas, mas não entram na regra.
8. Queda rápida entre as duas metades: se a entrada tem duas portas e o mesmo
   VID:PID sai de uma e conecta na outra em até 2 s, também é QuedaRapida. É o
   caso do dispositivo 3.x que cai para 2.0.

Testes para gravar e ler, linha inválida, cada condição da regra de defeito
(inclusive VID zero) e a queda entre as duas metades.
Não faça commit.
```

## Tarefa 3: janela e cadastro guiado

```text
Leia o CLAUDE.md e "Claude outputs/versao-1.0.md". Faça só a Tarefa 3. Use
../keyboard_lock/src/win.rs como referência de estilo: textos PT/EN, DPI,
ícones e instância única.

1. src/main.rs vira o app com janela, sem console. A janela tem uma ListView
   agrupada por local, com colunas Entrada, Tipo, Agora e Último resultado, e
   os botões "Cadastrar entradas" e "Testar entrada".
2. Sem cadastro, a janela abre no convite para cadastrar.
3. Cadastro: peça para desconectar tudo, menos teclado e mouse, e ejetar HDs
   antes. Depois peça para plugar um pendrive em uma entrada. Quando uma porta
   mudar, mostre "Achei esta entrada" e peça nome, local e se é USB-C. Repita
   até a pessoa concluir.
4. Vigie também as portas marcadas como internas: a placa pode errar.
5. Se a porta já pertence a uma entrada, avise qual é e não crie outra.
6. No fim, para teclado e mouse, ofereça nomear a entrada em que estão, sem
   desconectar nada. Não ofereça os outros dispositivos já conectados.
7. Fora do cadastro, se algo for plugado em uma porta sem cadastro, pergunte:
   "É uma entrada nova ou uma já cadastrada?". Se for já cadastrada, acrescente
   a porta a ela. É assim que a entrada dividida do PC de mesa se completa.
8. Permita renomear e remover uma entrada.
9. Faça a leitura USB em outra thread. A janela nunca pode travar.
10. Ao abrir, se entradas.tsv tiver linha inválida, copie o arquivo para
    entradas.bak antes de qualquer gravação. Se a leitura do arquivo der erro,
    avise e não grave por cima.

Tudo deve funcionar pelo teclado. Não faça commit.
```

Itens 1 a 6, 9 e 10 testados no Windows em 23/12/2026 (9 de 9 entradas). Detalhe dos itens 7 e 8:

```text
Leia o CLAUDE.md e "Claude outputs/versao-1.0.md". Os itens 1 a 6, 9 e 10 da
Tarefa 3 foram testados no Windows e aprovados. Faça só os itens 7 e 8, assim:

Item 7, porta sem cadastro:
1. Vale durante o cadastro e com a janela aberta fora dele. Só pergunte sobre
   porta que mudou (Conectou ou Falhou), nunca sobre o que já estava ligado.
   Uma pergunta por vez, com a mesma fila do cadastro.
2. Candidatas para juntar: entradas com uma porta só, da mesma controladora,
   em que uma metade é só 3.x e a outra é só 2.0 ou menor.
3. Com candidatas, pergunte "É uma entrada nova ou uma já cadastrada?" e liste
   as candidatas por nome e local. Se a pessoa escolher uma, acrescente a porta
   a ela e grave. Sem candidatas, abra direto o formulário de entrada nova.
4. Fora do cadastro, "Agora não" vale para aquela porta até fechar o app.
5. Não pergunte sobre portas de um hub externo que acabou de ser plugado, só
   sobre a porta em que o hub entrou.
6. Fora do cadastro, a primeira leitura é só o ponto de partida.

Item 8, editar e remover:
7. Botões "Editar" e "Remover", ligados só com uma entrada selecionada e fora
   do cadastro. F2 e Delete na lista fazem o mesmo.
8. Editar usa o formulário atual, com nome, local e USB-C preenchidos. O id e
   as portas não mudam.
9. Remover pede confirmação, com "Cancelar" como padrão. Não apague linhas do
   historico.tsv.
10. Se a gravação falhar, avise e mantenha a lista como estava.

A regra das candidatas fica em código sem Windows, com testes: portas 1 (só
3.x) e 4 (só 2.0) da mesma controladora se juntam; controladoras diferentes,
duas metades 2.0 e entrada que já tem duas portas não se juntam.
Textos em PT e EN, tudo pelo teclado. Rode cargo test e o build de release
para Windows, e copie os .exe para a pasta compartilhada. Não faça commit.
```

**Conferir no PC de mesa:** as 9 entradas cadastradas, sem fantasmas. Ao plugar o mouse na azul da frente, o app pergunta se ela já existe e junta as duas portas.

## Tarefa 4: teste e histórico

```text
Leia o CLAUDE.md e "Claude outputs/versao-1.0.md". Faça só a Tarefa 4.

1. "Testar entrada": a pessoa escolhe a entrada e pluga algo em até 15 s. Use
   os textos da tabela do plano. Se plugar em outra entrada, diga em qual foi.
   Se falhar ou não reagir, pergunte qual dispositivo foi plugado: os que já
   funcionaram neste computador, "Outro" ou "Não sei". Só grave o VID:PID se a
   pessoa escolher um da lista, com origem "informado". Cada tentativa vira uma
   linha só no histórico: espere a resposta antes de gravar a falha.
2. Grave no histórico os eventos de entradas cadastradas, dentro e fora do teste.
3. Ao abrir uma entrada, mostre as últimas 20 linhas do histórico e quantas
   quedas rápidas houve em 7 dias. Explique que tirar o dispositivo devagar
   também pode causar uma queda rápida.
4. Aplique a regra de provável defeito da Tarefa 2. Se ela não valer, mas a
   entrada tiver 2 ou mais Falhou ou NaoReagiu em 30 dias e algum Conectou no
   mesmo período, mostre "Instável". Aqui as falhas sem identificação contam.
   Se não houver Conectou no período, mostre só o último resultado. Faça a
   regra em src/motor.rs, com teste.
5. Se um dispositivo 3.x ligar em velocidade 2.0, avise na janela e sugira as
   entradas 3.x cadastradas que estão livres.
6. Botão para apagar o histórico, com confirmação.

Não faça commit.
```

**Conferir:** plugar o pendrive azul numa entrada preta da frente mostra a sugestão de entrada mais rápida.

## Tarefa 5: bandeja

```text
Leia o CLAUDE.md e "Claude outputs/versao-1.0.md". Faça só a Tarefa 5. Siga a
bandeja do KeyPause em ../keyboard_lock/src/win.rs.

1. Fechar a janela mantém o app na bandeja. Na primeira vez, avise com um balão.
2. Menu: Abrir, Ajuda e sobre, Sair. O ícone volta se o Explorer reiniciar.
3. Faça uma leitura assim que o app abrir: a primeira é só o ponto de partida
   e não gera eventos. Depois, na bandeja, leia só após WM_DEVICECHANGE, a cada
   250 ms por 5 s.
4. Avise com um balão quando uma entrada cadastrada falhar, no máximo uma vez
   por entrada a cada 10 minutos. O balão convida a testar a entrada.
5. Ao voltar da suspensão, ignore quedas rápidas e falhas por 10 s, e não
   pergunte sobre portas sem cadastro: o Windows reconecta tudo sozinho.
6. Com o app só na bandeja, nunca abra a pergunta de porta sem cadastro. Ela
   só aparece com a janela aberta.
7. Guarde em arquivo as portas em que a pessoa escolheu "Agora não" e não
   pergunte de novo depois de reabrir. Uma peça interna, como a webcam, faria
   a pergunta voltar sempre. O cadastro guiado continua oferecendo todas.

Não faça commit.
```

**Conferir:** com o app parado na bandeja, o uso de CPU fica em 0% no Gerenciador de Tarefas.

## Tarefa 6: nome e loja

O nome é **PortCare**, reservado no Partner Center em 24/12/2026. Só comece depois que o ajuste do "Não incomodar" estiver testado e com commit.

| Campo | Valor |
| --- | --- |
| Package/Identity/Name | `CoisadeDevApps.PortCare` |
| Package/Identity/Publisher | `CN=0FDA07E2-F9C2-4392-B8D1-8839B0F49B1A` |
| PublisherDisplayName | `Coisa de Dev Apps` |
| Package Family Name | `CoisadeDevApps.PortCare_afwqyy0ayes54` |
| ID da Store | `9PPB6R9W4VZR` |

```text
Leia o CLAUDE.md e "Claude outputs/versao-1.0.md". Faça só a Tarefa 6. Use
../keyboard_lock como referência, sem alterar nada lá.

Nome:
1. O app agora se chama PortCare. Troque o crate, a biblioteca e o executável
   para portcare, os nomes dos arquivos .rc, .manifest e .ico, a classe da
   janela, o título em PT e EN e a pasta de dados, que passa a ser
   %LOCALAPPDATA%\Coisa de Dev Apps\PortCare. Não escreva migração: nenhum
   cliente usa a pasta antiga. Não renomeie a pasta do repositório. Atualize
   o CLAUDE.md.
2. Versão 1.0.0. Acrescente VERSIONINFO ao .rc, com FileDescription e
   ProductName "PortCare" e CompanyName "Coisa de Dev Apps". Hoje o balão
   mostra "usb-portas.exe" como nome do app.

Licença de teste:
3. Copie trial_expired do KeyPause e o aviso que abre a loja, com textos em PT
   e EN. Verifique depois da checagem de cópia já aberta e antes de criar a
   janela. Com --bandeja e o teste vencido, saia em silêncio: a loja não pode
   abrir sozinha toda vez que o Windows inicia.

Pacote:
4. Crie packaging/ com AppxManifest.xml, make-layout.sh, pack.cmd e Assets.
   Use os valores da tabela, versão 1.0.0.0 e MinVersion 10.0.19041.0. A única
   capacidade é runFullTrust. Sem allowElevation e sem serviço. O pacote leva
   só portcare.exe, sem o diagnostico.exe.
5. Declare windows.startupTask com desktop:Extension, TaskId "PortCare" e
   Enabled="false". Passe --bandeja com uap10:Parameters. É esse atributo que
   exige o Windows 10 2004 (19041).
6. Na Ajuda, explique em PT e EN que, para abrir junto com o Windows, a pessoa
   liga o PortCare em Configurações > Aplicativos > Inicialização.
7. Gere os PNGs de Assets a partir do ícone atual. Ele ainda é provisório.
8. make-layout.sh monta target/msix-layout e copia para a subpasta
   portcare-layout da pasta compartilhada. Se a pasta compartilhada não
   existir, avise e não crie. Não apague nada fora de target e dessa subpasta.

Privacidade:
9. Escreva PRIVACY.md e PRIVACY.pt-BR.md no modelo do KeyPause. Confira em
   src/dados.rs tudo o que o app grava e liste: nomes das entradas, histórico
   com data e dispositivo, portas ignoradas. Fica só no computador e nada é
   enviado. A versão da loja só consulta a licença pelo serviço da Microsoft.
   O repositório é privado: não diga que o código é aberto nem aponte para
   issues. Contato: o mesmo e-mail do KeyPause.

Rode cargo test, o build de release e o make-layout.sh. Confira que
"usb-portas", "usb_portas" e "UsbPortas" só restam onde se fala da pasta do
repositório ou do histórico do projeto. Não faça commit.
```

**Conferir no Windows:** instalar a pasta `portcare-layout` com o Modo de desenvolvedor, ligar a inicialização nas Configurações e reiniciar: o PortCare deve aparecer só na bandeja. Fora da loja, a licença de teste não é verificada.

**Antes de enviar à loja:** ícone definitivo, endereço público para a política de privacidade (o repositório é privado), capturas e textos da página.

## Quando a 1.0 está pronta

- [ ] PC de mesa: 9 entradas cadastradas, sem fantasmas
- [ ] Notebook: todas as entradas cadastradas
- [ ] O cadastro continua certo depois de reiniciar
- [ ] Uma pessoa que não é da área faz o cadastro sem ajuda
- [ ] Funciona sem administrador
- [ ] Aprovada na Microsoft Store
