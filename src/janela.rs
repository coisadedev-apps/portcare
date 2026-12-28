//! Janela principal, bandeja, cadastro guiado, teste e histórico.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use portcare::avisos::Avisos;
use portcare::dados::{
    Entrada, Local, Origem, Registro, acrescentar_historico, apagar_historico, gravar_entradas,
    gravar_ignoradas, ler_entradas, ler_historico, ler_ignoradas, novo_id,
};
use portcare::leitura::{self, Leitura};
use portcare::motor::{
    Dispositivo, Motor, Tipo, dica, instavel, ja_funcionaram, provavel_defeito, quedas_rapidas, reduzida_de_novo,
    ultima_conexao,
};
use portcare::portas::{self, Porta, atras_de, candidatas, juntar};
use portcare::teste::{PRAZO, Resposta, Resultado as ResultadoDoTeste, Teste, responder};
use windows::Services::Store::StoreContext;
use windows::Win32::Foundation::*;
use windows::Win32::Globalization::{
    CompareStringEx, DATE_SHORTDATE, GetDateFormatEx, GetTimeFormatEx, GetUserDefaultUILanguage, NORM_IGNORECASE,
    SORT_DIGITSASNUMBERS, TIME_NOSECONDS,
};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Storage::Packaging::Appx::GetCurrentPackageFamilyName;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Accessibility::{
    CAccPropServices, HCF_HIGHCONTRASTON, HIGHCONTRASTW, IAccPropServices, LiveSetting_Property_GUID, NotifyWinEvent, Polite,
};
use windows::Win32::UI::Controls::*;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::{EnableWindow, GetFocus, IsWindowEnabled, VK_DELETE, VK_F2};
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HRESULT, HSTRING, PCWSTR, PWSTR, Result, w};

const WM_LEITURA: u32 = WM_APP + 1; // a outra thread terminou uma leitura
const WM_ARRUMAR: u32 = WM_APP + 2; // o Windows terminou de trocar a escala
const WM_FOCO: u32 = WM_APP + 3; // a janela, ou um diálogo dela, voltou a ser a ativa
const WM_MOSTRAR: u32 = WM_APP + 4; // a pessoa abriu o app de novo
const WM_BANDEJA: u32 = WM_APP + 5; // clique no ícone ou no balão

/// Enter ou Espaço no ícone. O crate `windows` não traz esta constante.
const NIN_KEYSELECT: u32 = NIN_SELECT | 1;

/// O Explorer reiniciou e perdeu os ícones da bandeja.
static BARRA_CRIADA: AtomicU32 = AtomicU32::new(0);

/// Falha simulada, só para testar os avisos.
#[cfg(debug_assertions)]
const RELOGIO_SIMULAR: usize = 1;

// Menu da bandeja.
const MENU_ABRIR: usize = 1;
const MENU_AJUDA: usize = 2;
const MENU_SAIR: usize = 3;

// IDs de portcare.rc.
const JANELA: u16 = 100;
const ID_AVISO: i32 = 101;
const ID_LISTA: i32 = 102;
const ID_CADASTRAR: i32 = 103;
const ID_TESTAR: i32 = 104;
const ID_EDITAR: i32 = 105;
const ID_REMOVER: i32 = 106;
const ID_APAGAR: i32 = 107;
/// Sem botão: Enter ou duplo clique na lista.
const ID_HISTORICO: i32 = 108;
const ID_CAIXA_TITULO: i32 = 109;
const ID_CAIXA_TEXTO: i32 = 110;
const ID_ENTENDI: i32 = 111;
const FORMULARIO: u16 = 200;
const ID_DETALHE: i32 = 201;
const ID_ROTULO_NOME: i32 = 202;
const ID_NOME: i32 = 203;
const ID_ROTULO_LOCAL: i32 = 204;
const ID_LOCAL: i32 = 205;
const ID_USB_C: i32 = 206;
const ESCOLHA: u16 = 300;
const ID_TEXTO: i32 = 301;
const ID_ITENS: i32 = 302;

const DWLP_MSGRESULT: WINDOW_LONG_PTR_INDEX = WINDOW_LONG_PTR_INDEX(0);
// Em 64 bits, o DWLP_USER do diálogo fica depois de dois ponteiros.
const DWLP_USER: WINDOW_LONG_PTR_INDEX = WINDOW_LONG_PTR_INDEX(2 * size_of::<isize>() as i32);

/// Na ordem de `Textos::locais`. O índice também é o ID do grupo na lista.
const LOCAIS: [Local; 4] = [Local::Frente, Local::Atras, Local::Lateral, Local::Outro];

// Botões de `perguntar_qual`: o primeiro é a entrada nova, os seguintes são as candidatas.
const ENTRADA_NOVA: i32 = 1000;

/// Tempo para o que já estava em um hub externo aparecer depois de ele ser plugado.
const ESPERA_DO_HUB: Duration = Duration::from_secs(10);

/// Pedidos para a thread de leitura.
enum Pedido {
    /// Algo mudou no USB: ler por 5 s.
    Mudou,
    /// Ler o tempo todo, ou parar.
    Continuo(bool),
}

type Resultado = (SystemTime, std::result::Result<Leitura, String>);

struct App {
    pasta: PathBuf,
    entradas: Vec<Entrada>,
    /// O cadastro existe mas não pôde ser lido: nada pode ser gravado.
    bloqueado: bool,
    pedidos: Sender<Pedido>,
    resultados: Receiver<Resultado>,
    leitura: Option<Leitura>,
    erro_de_leitura: bool,
    /// Cadastro guiado em andamento.
    cadastrando: bool,
    motor: Motor,
    /// Última conexão vista em cada porta, para reconhecer o que veio junto com um hub.
    conexoes: BTreeMap<String, SystemTime>,
    /// Dicas em que a pessoa escolheu "Entendi" (veja `motor::dica`).
    dispensadas: BTreeMap<u64, Option<SystemTime>>,
    /// Portas que mudaram e ainda não foram mostradas à pessoa.
    fila: VecDeque<String>,
    /// Porta da pergunta aberta agora.
    atual: Option<String>,
    /// "Agora não" fora do cadastro: não perguntar de novo. Fica guardado em arquivo.
    ignoradas: Vec<String>,
    avisos: Avisos,
    /// Entrada do último balão, para o clique nele.
    balao: Option<u64>,
    /// Problema no cadastro ao abrir: título, texto e ícone. Espera a janela aparecer.
    /// O último item é o caminho da cópia do cadastro danificado, para o botão "Abrir a pasta".
    ao_mostrar: Option<(&'static str, String, PCWSTR, Option<String>)>,
    /// Na ordem do arquivo.
    historico: Vec<Registro>,
    /// O arquivo do histórico não pôde ser lido ou gravado alguma vez.
    erro_historico: bool,
    /// Teste guiado, até a pessoa fechar o resultado.
    teste: Option<Teste>,
    /// Falha do teste, que espera a pessoa dizer qual era o dispositivo, e o que aconteceu depois
    /// dela: o arquivo fica na ordem dos fatos.
    espera: Option<Vec<Registro>>,
    tela: Tela,
}

/// O que a janela mostra. Só o que mudou é redesenhado, para o leitor de tela não repetir tudo.
#[derive(Clone, Default, PartialEq)]
struct Tela {
    aviso: String,
    caixa: Option<Caixa>,
    botao: &'static str,
    linhas: Vec<Linha>,
}

/// Destaque acima da lista.
#[derive(Clone, PartialEq)]
struct Caixa {
    titulo: &'static str,
    texto: String,
    /// A entrada da dica, que tem o botão "Entendi". `None` se for um erro.
    dica: Option<u64>,
}

/// O que `arrumar` calcula e `pintar_fundo` usa.
#[derive(Clone, Copy, Default)]
struct Pintura {
    /// Vazia se não há caixa.
    caixa: RECT,
    /// `lfHeight` da fonte da janela, que muda com a escala.
    altura: i32,
    titulo: HFONT,
    icone: HFONT,
}

#[derive(Clone, PartialEq)]
struct Linha {
    id: u64,
    grupo: usize,
    colunas: [String; 4],
}

thread_local! {
    // Os diálogos rodam o próprio laço de mensagens e voltam a entrar em `proc_janela`:
    // nunca abrir um deles, nem mandar mensagem a um controle, de dentro de `com_app`.
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
    static PINTURA: Cell<Pintura> = Cell::new(Pintura::default());
}

fn com_app<T>(f: impl FnOnce(&mut App) -> T) -> Option<T> {
    APP.with_borrow_mut(|app| app.as_mut().map(f))
}

// Todos os textos visíveis, em português e inglês.
struct Textos {
    titulo: &'static str,
    colunas: [&'static str; 4],
    locais: [&'static str; 4],
    cadastrar: &'static str,
    concluir: &'static str,
    testar: &'static str,
    editar: &'static str,
    remover: &'static str,
    // Linha acima da lista.
    convite: &'static str,
    normal: &'static str,
    plugue: &'static str,
    // Caixa acima da lista. Os erros têm título e texto.
    entendi: &'static str,
    dica_titulo: &'static str,
    dica: &'static str,
    dica_trocar: &'static str,
    erro_leitura: [&'static str; 2],
    erro_hub: [&'static str; 2],
    erro_historico: [&'static str; 2],
    // Colunas da lista.
    sem_teste: &'static str,
    lendo: &'static str,
    nao_encontrada: &'static str,
    /// Indexado pelo status da conexão. O 1 só aparece quando o dispositivo não tem nome.
    status: [&'static str; 11],
    // Início do cadastro.
    preparar: &'static str,
    preparar_texto: &'static str,
    continuar: &'static str,
    cancelar: &'static str,
    // Formulário.
    achei: &'static str,
    achei_texto: &'static str,
    /// Teclado, mouse, os dois.
    fixo: [&'static str; 3],
    fixo_texto: &'static str,
    tipo: &'static str,
    dispositivo: &'static str,
    nome: &'static str,
    nome_exemplo: &'static str,
    local: &'static str,
    usb_c: &'static str,
    salvar: &'static str,
    pular: &'static str,
    // Porta sem cadastro, com a janela aberta.
    sem_cadastro: &'static str,
    sem_cadastro_texto: &'static str,
    agora_nao: &'static str,
    qual: &'static str,
    qual_texto: &'static str,
    entrada_nova: &'static str,
    // Editar e remover.
    editar_titulo: &'static str,
    editar_texto: &'static str,
    remover_titulo: &'static str,
    remover_texto: &'static str,
    erro_remover: &'static str,
    // Histórico.
    apagar: &'static str,
    apagar_titulo: &'static str,
    apagar_texto: &'static str,
    erro_apagar: &'static str,
    historico_de: &'static str,
    quedas: &'static str,
    funcionou: &'static str,
    funcionou_reduzida: &'static str,
    falhou: &'static str,
    falhou_sem_nome: &'static str,
    pode_ser: &'static str,
    nao_reagiu: &'static str,
    nao_reagiu_com: &'static str,
    desconectou: &'static str,
    queda: &'static str,
    sem_identificacao: &'static str,
    instavel: &'static str,
    defeito: &'static str,
    fechar: &'static str,
    // Dispositivo 3.x em velocidade 2.0.
    reduzida: &'static str,
    replugar: &'static str,
    trocar: &'static str,
    sem_livre: &'static str,
    // Teste.
    nao_encontrada_texto: &'static str,
    tirar: &'static str,
    tirar_texto: &'static str,
    tirar_fixo: &'static str,
    erro_usb: &'static str,
    plugar: &'static str,
    plugar_texto: &'static str,
    qual_dispositivo: &'static str,
    qual_dispositivo_texto: &'static str,
    algo_plugado: &'static str,
    algo_plugado_texto: &'static str,
    nao_pluguei: &'static str,
    nao_testada: &'static str,
    nao_testada_texto: &'static str,
    nao_sei: &'static str,
    outro: &'static str,
    nao_reagiu_titulo: &'static str,
    nao_reagiu_texto: &'static str,
    impedida_texto: &'static str,
    outra_entrada: &'static str,
    outra_entrada_texto: &'static str,
    porta_sem_cadastro: &'static str,
    porta_sem_cadastro_texto: &'static str,
    // Mensagens.
    falta_nome: &'static str,
    ja_cadastrada: &'static str,
    ja_cadastrada_texto: &'static str,
    erro_gravar: &'static str,
    linha_invalida: &'static str,
    linha_invalida_texto: &'static str,
    abrir_pasta: &'static str,
    erro_cadastro: &'static str,
    erro_cadastro_texto: &'static str,
    erro_iniciar: &'static str,
    teste_vencido: &'static str,
    erro_agora_nao: &'static str,
    // Bandeja.
    menu_abrir: &'static str,
    menu_ajuda: &'static str,
    menu_sair: &'static str,
    na_bandeja: [&'static str; 2],
    /// O balão corta o título em 63 letras e o texto em 255.
    falha: [&'static str; 2],
    /// Dica do ícone, com uma entrada ou com várias. Corta em 127 letras.
    alerta: [&'static str; 2],
    ajuda: &'static str,
}

const PT: Textos = Textos {
    titulo: "PortCare",
    colunas: ["Entrada", "Tipo", "Agora", "Último resultado"],
    locais: ["Frente", "Atrás", "Lateral", "Outro"],
    cadastrar: "&Cadastrar entradas",
    concluir: "&Concluir cadastro",
    testar: "&Testar entrada",
    editar: "&Editar",
    remover: "&Remover",
    convite: "Nenhuma entrada cadastrada ainda. Clique em \"Cadastrar entradas\" para dar um nome a cada entrada USB do \
        computador. Você só precisa de um pendrive.",
    normal: "Aqui aparecem só as entradas que você cadastrou. Para ver o histórico de uma delas, selecione e aperte Enter, ou \
        clique duas vezes.",
    plugue: "Plugue um pendrive em uma entrada e espere o app encontrar. Repita em cada uma. No fim, clique em \
        \"Concluir cadastro\".",
    entendi: "E&ntendi",
    dica_titulo: "Este dispositivo pode ficar mais rápido",
    dica: "Ele é USB 3.x, mas ligou em velocidade USB 2.0 em {nome}. ",
    dica_trocar: "Plugue em uma entrada 3.x livre: {livres}.",
    erro_leitura: [
        "Não foi possível ler as entradas USB",
        "A lista pode estar desatualizada. Se o aviso continuar, use \"Sair\" no ícone ao lado do relógio e abra o app de novo.",
    ],
    erro_hub: [
        "Uma parte das entradas USB não pôde ser lida",
        "Algumas podem aparecer como \"Não encontrada agora\". Se o aviso continuar, use \"Sair\" no ícone ao lado do relógio e abra o app de novo.",
    ],
    erro_historico: [
        "Uma parte do histórico não pôde ser lida ou salva",
        "Os últimos resultados podem se perder ao sair do app.",
    ],
    sem_teste: "Ainda não testada",
    lendo: "Lendo...",
    nao_encontrada: "Não encontrada agora",
    status: [
        "Vazia",
        "Dispositivo conectado",
        "Falha ao reconhecer o dispositivo",
        "Falha geral do dispositivo",
        "Excesso de corrente",
        "Falta de energia",
        "Falta de banda USB",
        "Hubs demais em sequência",
        "Dispositivo em hub antigo incompatível",
        "Reconhecendo o dispositivo",
        "Reiniciando o dispositivo",
    ],
    preparar: "Antes de começar, desconecte tudo do USB, menos o teclado e o mouse",
    preparar_texto: "Se houver um HD externo ou pendrive, use \"Ejetar\" no Windows antes de tirar, para não perder arquivos.\n\n\
        Depois de continuar, plugue um pendrive em uma entrada. O app vai encontrar a entrada e pedir um nome para ela. \
        Faça isso em todas, uma por vez.",
    continuar: "Continuar",
    cancelar: "Cancelar",
    achei: "Achei esta entrada",
    achei_texto: "Dê um nome que ajude você a reconhecer a entrada depois. Se já deu nome a ela, escolha Pular.",
    fixo: ["O teclado está nesta entrada", "O mouse está nesta entrada", "O teclado e o mouse estão nesta entrada"],
    fixo_texto: "Não precisa desconectar nada. Quer dar um nome a ela? Se for uma peça interna, como o teclado de um \
        notebook, escolha Pular.",
    tipo: "Tipo: ",
    dispositivo: "Dispositivo: ",
    nome: "&Nome:",
    nome_exemplo: "Exemplo: esquerda, em cima",
    local: "&Local:",
    usb_c: "É &USB-C (oval)",
    salvar: "&Salvar",
    pular: "&Pular",
    sem_cadastro: "Esta entrada ainda não está cadastrada",
    sem_cadastro_texto: "Dê um nome que ajude você a reconhecer a entrada depois. Se escolher Agora não, o app não pergunta \
        mais sobre ela. Para dar um nome depois, use \"Cadastrar entradas\".",
    agora_nao: "&Agora não",
    qual: "É uma entrada nova ou uma já cadastrada?",
    qual_texto: "Em alguns computadores, o Windows mostra a mesma entrada como duas: uma para USB 2.0 e outra para USB 3.x. \
        Se você já deu nome à entrada em que plugou agora, escolha esse nome.",
    entrada_nova: "É uma entrada &nova",
    editar_titulo: "Editar entrada",
    editar_texto: "Mude o que precisar e escolha Salvar.",
    remover_titulo: "Remover {nome}?",
    remover_texto: "Ela sai da lista. Se quiser, você pode cadastrar a entrada de novo depois.",
    erro_remover: "Não foi possível remover a entrada",
    apagar: "&Apagar histórico",
    apagar_titulo: "Apagar o histórico de todas as entradas?",
    apagar_texto: "Os testes, as falhas e as conexões guardados serão apagados, e não dá para desfazer. Os nomes das entradas \
        continuam.",
    erro_apagar: "Não foi possível apagar o histórico",
    historico_de: "Histórico de {nome}",
    quedas: "Quedas rápidas em 7 dias: {n}. Tirar o dispositivo devagar também pode causar uma queda rápida.",
    funcionou: "Funcionou com {dispositivo}, {data}",
    funcionou_reduzida: "Funcionou com {dispositivo}, em velocidade USB 2.0, {data}",
    falhou: "Falhou com {dispositivo}, {data}",
    falhou_sem_nome: "Algo falhou nesta entrada, {data}. O Windows não reconheceu o dispositivo",
    pode_ser: "Pode ser a entrada, o cabo ou o dispositivo.",
    nao_reagiu: "Não reagiu, {data}",
    nao_reagiu_com: "Não reagiu com {dispositivo}, {data}",
    desconectou: "Desconectou: {dispositivo}, {data}",
    queda: "Queda rápida: {dispositivo} sumiu e voltou, {data}",
    sem_identificacao: "dispositivo não identificado",
    instavel: "Instável: falhou {n} vezes em 30 dias, mas também funcionou",
    defeito: "Provável defeito nesta entrada",
    fechar: "&Fechar",
    reduzida: "Em {nome}, um dispositivo USB 3.x ligou em velocidade USB 2.0, que é mais lenta. ",
    replugar: "Tire e plugue de novo, até o fim. Se for um HD ou pendrive, use \"Ejetar\" no Windows antes de tirar.",
    trocar: "Para usar a velocidade toda, plugue em uma entrada 3.x livre: {livres}.",
    sem_livre: "Nenhuma outra entrada 3.x cadastrada está livre agora.",
    nao_encontrada_texto: "O Windows não mostra {nome} agora, então não dá para testar. Se ela fica em um hub, ligue o hub e tente \
        de novo.",
    tirar: "Tire o que está ligado em {nome}",
    tirar_texto: "Se for um HD externo ou pendrive, use \"Ejetar\" no Windows antes de tirar, para não perder arquivos.\n\n\
        O teste continua sozinho quando a entrada ficar vazia.",
    tirar_fixo: "{fixo}. O que você tirar para de responder até ser plugado de novo. Se não quiser fazer isso agora, escolha \
        Cancelar.",
    erro_usb: "O Windows não deixou ler as entradas USB agora.",
    plugar: "Plugue algo em {nome}",
    plugar_texto: "Você tem 15 segundos. Use de preferência um dispositivo que já funcionou em outra entrada.",
    qual_dispositivo: "Qual dispositivo você plugou?",
    qual_dispositivo_texto: "O Windows não disse qual dispositivo você plugou em {nome}. Escolha na lista. Se não tiver certeza, \
        deixe em \"Não sei\".\n\nIsso ajuda a descobrir se o problema é da entrada ou do dispositivo.",
    algo_plugado: "Você plugou alguma coisa?",
    algo_plugado_texto: "Nada apareceu em {nome} em 15 segundos. Se você plugou um dispositivo, escolha qual foi. Se ele não está \
        na lista, escolha \"Outro\" ou \"Não sei\".",
    nao_pluguei: "Não pluguei nada",
    nao_testada: "{nome} não foi testada",
    nao_testada_texto: "O teste não foi gravado no histórico. Para tentar de novo, escolha \"Testar entrada\".",
    nao_sei: "Não sei",
    outro: "Outro",
    nao_reagiu_titulo: "Não reagiu",
    nao_reagiu_texto: "Alguns aparelhos só usam a energia e nunca aparecem aqui, como certas caixas de som.",
    impedida_texto: "O Windows viu o dispositivo, mas não conseguiu ligá-lo. Esse aviso não indica defeito na entrada.",
    outra_entrada: "Você plugou em outra entrada",
    outra_entrada_texto: "Foi em {outra}. {nome} ainda não foi testada: escolha \"Testar entrada\" para tentar de novo.",
    porta_sem_cadastro: "Você plugou em uma porta sem cadastro",
    porta_sem_cadastro_texto: "Nada foi gravado no histórico de {nome}.\n\nEm seguida, o app vai perguntar sobre essa porta. Se \
        você plugou mesmo em {nome} e ela aparecer entre as opções, escolha esse nome e teste de novo.",
    falta_nome: "Digite um nome para a entrada.",
    ja_cadastrada: "Esta entrada já está cadastrada",
    ja_cadastrada_texto: "Ela se chama {nome}. Plugue o pendrive em outra entrada para continuar.",
    erro_gravar: "Não foi possível salvar a entrada",
    linha_invalida: "Uma parte do cadastro estava danificada",
    linha_invalida_texto: "O que deu para ler está na lista. Uma cópia do arquivo original foi guardada na pasta de dados do app.",
    abrir_pasta: "Abrir a pasta",
    erro_cadastro: "Não foi possível ler o cadastro",
    erro_cadastro_texto: "Para não perder o que já existe, nada será gravado. Use \"Sair\" no ícone ao lado do relógio e abra o app de \
        novo.",
    erro_iniciar: "O app não conseguiu iniciar.",
    teste_vencido: "O período de teste do PortCare terminou.\n\nA Microsoft Store vai abrir para você comprar a versão completa.",
    erro_agora_nao: "Não foi possível guardar sua escolha. O app pode perguntar de novo quando for reaberto",
    menu_abrir: "&Abrir",
    menu_ajuda: "A&juda e sobre",
    menu_sair: "&Sair",
    na_bandeja: [
        "O app continua aberto",
        "Ele fica ao lado do relógio e avisa se uma entrada cadastrada falhar. Para encerrar, use \"Sair\" no menu do ícone.",
    ],
    falha: ["Uma entrada USB falhou", "Algo falhou em {nome}. Clique aqui para abrir o app e testar a entrada."],
    alerta: ["{nome} falhou", "{n} entradas falharam"],
    ajuda: "Para cadastrar, escolha \"Cadastrar entradas\" e plugue um pendrive em uma entrada de cada vez. O app encontra a \
        entrada e pede um nome para ela.\n\n\
        Para testar, selecione uma entrada, escolha \"Testar entrada\" e siga as instruções.\n\n\
        Ao fechar a janela, o app continua ao lado do relógio e avisa se uma entrada cadastrada falhar.\n\n\
        Para abrir o PortCare junto com o Windows, ligue o PortCare em Configurações > Aplicativos > Inicialização.\n\n\
        Os nomes e o histórico ficam só neste computador. Nada é enviado.",
};

const EN: Textos = Textos {
    titulo: "PortCare",
    colunas: ["Port", "Type", "Now", "Last result"],
    locais: ["Front", "Back", "Side", "Other"],
    cadastrar: "&Add ports",
    concluir: "&Finish adding",
    testar: "&Test port",
    editar: "&Edit",
    remover: "&Remove",
    convite: "No ports added yet. Click \"Add ports\" to name each USB port on your computer. All you need is a flash drive.",
    normal: "Only the ports you added are shown here. To see a port's history, select it and press Enter, or double-click it.",
    plugue: "Plug a flash drive into a port and wait for the app to find it. Repeat for each port. When you're done, click \
        \"Finish adding\".",
    entendi: "&Got it",
    dica_titulo: "This device could be faster",
    dica: "It's a USB 3.x device, but it connected at USB 2.0 speed in {nome}. ",
    dica_trocar: "Plug it into a free 3.x port: {livres}.",
    erro_leitura: [
        "Couldn't read the USB ports",
        "The list may be out of date. If this message stays, choose \"Exit\" in the icon next to the clock and open the app again.",
    ],
    erro_hub: [
        "Some USB ports couldn't be read",
        "Some may show as \"Not found right now\". If this message stays, choose \"Exit\" in the icon next to the clock and open the app again.",
    ],
    erro_historico: [
        "Some of the history couldn't be read or saved",
        "Recent results may be lost when you exit the app.",
    ],
    sem_teste: "Not tested yet",
    lendo: "Reading...",
    nao_encontrada: "Not found right now",
    status: [
        "Empty",
        "Device connected",
        "Device not recognized",
        "General device failure",
        "Too much current",
        "Not enough power",
        "Not enough USB bandwidth",
        "Too many hubs in a row",
        "Device on an incompatible older hub",
        "Recognizing the device",
        "Restarting the device",
    ],
    preparar: "Before you start, unplug everything from USB except the keyboard and mouse",
    preparar_texto: "If you have an external drive or flash drive, use \"Eject\" in Windows before unplugging it, so you don't \
        lose files.\n\nAfter you continue, plug a flash drive into a port. The app will find the port and ask you to name it. \
        Do this for every port, one at a time.",
    continuar: "Continue",
    cancelar: "Cancel",
    achei: "Found this port",
    achei_texto: "Choose a name that will help you recognize the port later. If you already named it, choose Skip.",
    fixo: ["The keyboard is in this port", "The mouse is in this port", "The keyboard and mouse are in this port"],
    fixo_texto: "You don't need to unplug anything. Do you want to name it? If it's a built-in part, like a laptop keyboard, \
        choose Skip.",
    tipo: "Type: ",
    dispositivo: "Device: ",
    nome: "&Name:",
    nome_exemplo: "Example: left, top",
    local: "&Location:",
    usb_c: "It's &USB-C (oval)",
    salvar: "&Save",
    pular: "S&kip",
    sem_cadastro: "This port hasn't been added yet",
    sem_cadastro_texto: "Choose a name that will help you recognize the port later. If you choose Not now, the app won't ask \
        about it again. To name it later, use \"Add ports\".",
    agora_nao: "N&ot now",
    qual: "Is this a new port or one you already added?",
    qual_texto: "On some computers, Windows shows the same port as two: one for USB 2.0 and one for USB 3.x. If you already \
        named the port you just used, choose that name.",
    entrada_nova: "It's a &new port",
    editar_titulo: "Edit port",
    editar_texto: "Change what you need, then choose Save.",
    remover_titulo: "Remove {nome}?",
    remover_texto: "It will be removed from the list. You can add the port again later if you want.",
    erro_remover: "Couldn't remove the port",
    apagar: "&Clear history",
    apagar_titulo: "Clear the history of all ports?",
    apagar_texto: "All saved tests, failures and connections will be deleted. This can't be undone. Your port names will stay.",
    erro_apagar: "Couldn't clear the history",
    historico_de: "History of {nome}",
    quedas: "Quick drops in 7 days: {n}. Unplugging a device slowly can also cause a quick drop.",
    funcionou: "Worked with {dispositivo}, {data}",
    funcionou_reduzida: "Worked with {dispositivo}, at USB 2.0 speed, {data}",
    falhou: "Failed with {dispositivo}, {data}",
    falhou_sem_nome: "Something failed in this port, {data}. Windows didn't recognize the device",
    pode_ser: "It could be the port, the cable or the device.",
    nao_reagiu: "No response, {data}",
    nao_reagiu_com: "No response with {dispositivo}, {data}",
    desconectou: "Disconnected: {dispositivo}, {data}",
    queda: "Quick drop: {dispositivo} disappeared and came back, {data}",
    sem_identificacao: "unidentified device",
    instavel: "Unstable: failed {n} times in 30 days, but also worked",
    defeito: "This port is probably faulty",
    fechar: "&Close",
    reduzida: "In {nome}, a USB 3.x device connected at USB 2.0 speed, which is slower. ",
    replugar: "Unplug it and plug it in again, all the way. If it's an external drive or flash drive, use \"Eject\" in Windows first.",
    trocar: "For full speed, use a free 3.x port: {livres}.",
    sem_livre: "No other 3.x port you added is free right now.",
    nao_encontrada_texto: "Windows isn't showing {nome} right now, so it can't be tested. If it's on a hub, connect the hub and try \
        again.",
    tirar: "Unplug what's in {nome}",
    tirar_texto: "If it's an external drive or flash drive, use \"Eject\" in Windows before unplugging it, so you don't lose \
        files.\n\nThe test continues on its own once the port is empty.",
    tirar_fixo: "{fixo}. Whatever you unplug stops responding until you plug it in again. If you don't want to do this now, choose \
        Cancel.",
    erro_usb: "Windows couldn't read the USB ports just now.",
    plugar: "Plug something into {nome}",
    plugar_texto: "You have 15 seconds. If you can, use a device that already worked in another port.",
    qual_dispositivo: "Which device did you plug in?",
    qual_dispositivo_texto: "Windows didn't say which device you plugged into {nome}. Choose it from the list. If you aren't sure, \
        leave \"I don't know\" selected.\n\nThis helps find out whether the problem is the port or the device.",
    algo_plugado: "Did you plug anything in?",
    algo_plugado_texto: "Nothing showed up in {nome} within 15 seconds. If you plugged in a device, choose which one. If it isn't \
        in the list, choose \"Other\" or \"I don't know\".",
    nao_pluguei: "I didn't plug anything in",
    nao_testada: "{nome} wasn't tested",
    nao_testada_texto: "This test wasn't saved to the history. To try again, choose \"Test port\".",
    nao_sei: "I don't know",
    outro: "Other",
    nao_reagiu_titulo: "No response",
    nao_reagiu_texto: "Some devices only use power and never show up here, such as certain speakers.",
    impedida_texto: "Windows saw the device but couldn't turn it on. This message doesn't mean the port is faulty.",
    outra_entrada: "You used a different port",
    outra_entrada_texto: "It was {outra}. {nome} hasn't been tested yet: choose \"Test port\" to try again.",
    porta_sem_cadastro: "You used a port that hasn't been added",
    porta_sem_cadastro_texto: "Nothing was saved to the history of {nome}.\n\nNext, the app will ask about that port. If you really \
        used {nome} and it's one of the options, choose that name and test again.",
    falta_nome: "Type a name for the port.",
    ja_cadastrada: "This port was already added",
    ja_cadastrada_texto: "It's called {nome}. Plug the flash drive into another port to continue.",
    erro_gravar: "Couldn't save the port",
    linha_invalida: "Some of your saved ports were damaged",
    linha_invalida_texto: "Everything that could be read is in the list. A copy of the original file was saved in the app's data folder.",
    abrir_pasta: "Open folder",
    erro_cadastro: "Couldn't read your saved ports",
    erro_cadastro_texto: "To protect them, nothing will be saved. Choose \"Exit\" in the icon next to the clock and open the app \
        again.",
    erro_iniciar: "The app couldn't start.",
    teste_vencido: "Your PortCare trial has ended.\n\nThe Microsoft Store will open so you can buy the full version.",
    erro_agora_nao: "Couldn't save your choice. The app may ask again the next time it's opened",
    menu_abrir: "&Open",
    menu_ajuda: "&Help and about",
    menu_sair: "E&xit",
    na_bandeja: [
        "The app is still running",
        "It stays next to the clock and tells you if a port you added fails. To close it, choose \"Exit\" in the icon's menu.",
    ],
    falha: ["A USB port failed", "Something failed in {nome}. Click here to open the app and test the port."],
    alerta: ["{nome} failed", "{n} ports failed"],
    ajuda: "To add ports, choose \"Add ports\" and plug a flash drive into one port at a time. The app finds the port and asks \
        you to name it.\n\n\
        To test, select a port, choose \"Test port\" and follow the instructions.\n\n\
        When you close the window, the app stays next to the clock and tells you if a port you added fails.\n\n\
        To open PortCare when Windows starts, turn on PortCare in Settings > Apps > Startup.\n\n\
        Your port names and history stay on this computer. Nothing is sent.",
};

// Português (idioma primário 0x16) se a interface do Windows estiver em português.
fn textos() -> &'static Textos {
    // Para as capturas da loja.
    #[cfg(debug_assertions)]
    if std::env::args_os().any(|a| a == "--ingles") {
        return &EN;
    }
    if (unsafe { GetUserDefaultUILanguage() } & 0x3ff) == 0x16 { &PT } else { &EN }
}

pub fn main() {
    if let Err(e) = unsafe { rodar() } {
        // Sem console, a MessageBox é o único jeito de avisar a pessoa.
        let texto = HSTRING::from(format!("{}\n\n{}", textos().erro_iniciar, e.message()));
        unsafe { MessageBoxW(None, &texto, &HSTRING::from(textos().titulo), MB_ICONERROR) };
        std::process::exit(1);
    }
}

/// Devolve o nome da família do pacote se o teste da loja venceu. Fora de pacote não há licença.
// ponytail: falha na consulta dentro do pacote também libera, para não punir quem comprou.
unsafe fn teste_vencido() -> Option<String> {
    let mut familia = [0u16; 256];
    let mut tamanho = familia.len() as u32;
    if unsafe { GetCurrentPackageFamilyName(&mut tamanho, Some(PWSTR(familia.as_mut_ptr()))) } != ERROR_SUCCESS {
        return None;
    }
    let licenca = StoreContext::GetDefault().ok()?.GetAppLicenseAsync().ok()?.join().ok()?;
    // SkuStoreId vazio: pacote instalado fora da loja, roda como versão completa.
    let da_loja = !licenca.SkuStoreId().ok()?.is_empty();
    let vencido = da_loja && licenca.IsTrial().ok()? && !licenca.IsActive().ok()?;
    vencido.then(|| String::from_utf16_lossy(&familia[..tamanho as usize - 1])) // o tamanho inclui o \0
}

unsafe fn rodar() -> Result<()> {
    unsafe {
        // Aberto com o Windows: só o ícone na bandeja.
        let na_bandeja = std::env::args_os().any(|a| a == "--bandeja");
        // Já está aberto? Pede para a outra cópia mostrar a janela, mesmo escondida.
        // ponytail: sem mutex; abrir duas vezes no mesmo milissegundo ainda cria duas cópias.
        if let Ok(outra) = FindWindowW(w!("PortCare"), PCWSTR::null()) {
            if !na_bandeja {
                _ = AllowSetForegroundWindow(ASFW_ANY);
                _ = PostMessageW(Some(outra), WM_MOSTRAR, WPARAM(0), LPARAM(0));
            }
            return Ok(());
        }

        let t = textos();
        if let Some(familia) = teste_vencido() {
            // Aberto com o Windows, sai em silêncio: a loja não pode abrir sozinha toda vez.
            if !na_bandeja {
                MessageBoxW(None, &HSTRING::from(t.teste_vencido), &HSTRING::from(t.titulo), MB_ICONINFORMATION);
                let loja = HSTRING::from(format!("ms-windows-store://pdp/?PFN={familia}"));
                ShellExecuteW(None, w!("open"), &loja, PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL);
            }
            return Ok(());
        }
        let local = std::env::var_os("LOCALAPPDATA").ok_or_else(|| windows::core::Error::new(E_FAIL, "LOCALAPPDATA"))?;
        let pasta = PathBuf::from(local).join("Coisa de Dev Apps").join("PortCare");
        let cadastro = ler_entradas(&pasta);

        let controles =
            INITCOMMONCONTROLSEX { dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32, dwICC: ICC_LISTVIEW_CLASSES };
        _ = InitCommonControlsEx(&controles);
        BARRA_CRIADA.store(RegisterWindowMessageW(w!("TaskbarCreated")), Relaxed);
        let instancia: HINSTANCE = GetModuleHandleW(None)?.into();
        // Classe própria só para a instância única achar a janela; o resto é de um diálogo comum.
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(proc_classe),
            cbWndExtra: DLGWINDOWEXTRA as i32,
            hInstance: instancia,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            hbrBackground: GetSysColorBrush(COLOR_BTNFACE),
            lpszClassName: w!("PortCare"),
            ..Default::default()
        });
        let hwnd = CreateDialogParamW(Some(instancia), recurso(JANELA), None, Some(proc_janela), LPARAM(0))?;
        montar(hwnd);

        let (pedidos, recebe_pedidos) = channel();
        let (envia_resultados, resultados) = channel();
        let destino = hwnd.0 as isize;
        std::thread::spawn(move || ler_sempre(recebe_pedidos, envia_resultados, destino));

        let bak = pasta.join("entradas.bak");
        let (entradas, invalida, erro) = match cadastro {
            Ok((entradas, invalida)) => (entradas, invalida, None),
            Err(erro) => (vec![], false, Some(erro)),
        };
        let bloqueado = erro.is_some();
        let ao_mostrar = if let Some(erro) = erro {
            Some((t.erro_cadastro, format!("{}\n\n{erro}", t.erro_cadastro_texto), TD_ERROR_ICON, None))
        } else if invalida {
            // No app instalado como pacote, o Windows guarda o arquivo em outra pasta: abre a real.
            let real = std::fs::canonicalize(&bak).unwrap_or_else(|_| bak.clone());
            let real = real.to_string_lossy();
            // Em pasta de rede, o prefixo é \\?\UNC\ e tirar só o começo estragaria o caminho.
            let arquivo = match real.strip_prefix(r"\\?\") {
                Some(resto) if resto.starts_with(r"UNC\") => bak.to_string_lossy(),
                Some(resto) => resto.into(),
                None => real,
            };
            Some((t.linha_invalida, t.linha_invalida_texto.to_string(), TD_WARNING_ICON, Some(arquivo.into_owned())))
        } else {
            None
        };
        // Se não der para ler, o app só pergunta de novo.
        let ignoradas = ler_ignoradas(&pasta).unwrap_or_default();
        let historico = ler_historico(&pasta);
        APP.set(Some(App {
            pasta,
            entradas,
            bloqueado,
            pedidos,
            resultados,
            leitura: None,
            erro_de_leitura: false,
            cadastrando: false,
            motor: Motor::default(),
            conexoes: BTreeMap::new(),
            dispensadas: BTreeMap::new(),
            fila: VecDeque::new(),
            atual: None,
            ignoradas,
            avisos: Avisos::default(),
            balao: None,
            ao_mostrar,
            erro_historico: historico.is_err(),
            historico: historico.unwrap_or_default(),
            teste: None,
            espera: None,
            tela: Tela::default(),
        }));
        atualizar(hwnd);
        if bloqueado && let Ok(botao) = GetDlgItem(Some(hwnd), ID_CADASTRAR) {
            _ = EnableWindow(botao, false);
        }
        // Sem ícone, a janela aparece mesmo com --bandeja: o app nunca fica escondido sem saída.
        // ponytail: se o Explorer demorar ao iniciar o Windows, a janela aparece; esperar o
        // TaskbarCreated se isso acontecer na prática.
        if !criar_icone(hwnd) || !na_bandeja {
            mostrar(hwnd);
        }

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            // Cuida de Tab, setas, Enter e das letras sublinhadas dos botões.
            if !IsDialogMessageW(hwnd, &msg).as_bool() {
                _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }
    Ok(())
}

/// Roda em outra thread: com um dispositivo ruim, uma leitura pode demorar segundos.
fn ler_sempre(pedidos: Receiver<Pedido>, resultados: Sender<Resultado>, janela: isize) {
    let mut ate = Instant::now(); // a primeira leitura, ao abrir, é uma só
    let mut continuo = false;
    loop {
        let resultado = leitura::ler();
        if resultados.send((SystemTime::now(), resultado)).is_err() {
            return;
        }
        _ = unsafe { PostMessageW(Some(HWND(janela as *mut _)), WM_LEITURA, WPARAM(0), LPARAM(0)) };

        let pedido = if continuo || Instant::now() < ate {
            pedidos.recv_timeout(Duration::from_millis(250))
        } else {
            pedidos.recv().map_err(|_| RecvTimeoutError::Disconnected)
        };
        match pedido {
            Ok(Pedido::Mudou) => ate = Instant::now() + Duration::from_secs(5),
            Ok(Pedido::Continuo(ligado)) => continuo = ligado,
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}

unsafe extern "system" fn proc_classe(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe { DefDlgProcW(hwnd, msg, wparam, lparam) }
}

unsafe extern "system" fn proc_janela(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> isize {
    unsafe {
        match msg {
            WM_SIZE => {
                arrumar(hwnd);
                // Restaurada: pode haver pergunta esperando.
                _ = PostMessageW(Some(hwnd), WM_LEITURA, WPARAM(0), LPARAM(0));
            }
            // Depois desta mensagem, o Windows ainda troca as fontes e o tamanho dos controles.
            WM_DPICHANGED => {
                _ = PostMessageW(Some(hwnd), WM_ARRUMAR, WPARAM(0), LPARAM(0));
                return 0;
            }
            WM_ARRUMAR => arrumar(hwnd),
            // O Windows devolve o foco a quem o tinha, e "Entendi" pode ter sumido nesse meio-tempo.
            WM_ACTIVATE => {
                _ = PostMessageW(Some(hwnd), WM_FOCO, WPARAM(0), LPARAM(0));
                return 0;
            }
            WM_FOCO => {
                if !tem_entendi(hwnd) {
                    tirar_foco(hwnd, ID_ENTENDI);
                }
                // Estava atrás de outra janela, ou minimizada, e a pessoa voltou a ela.
                if na_frente(hwnd) {
                    tirar_alerta(hwnd);
                }
            }
            // Com um diálogo aberto, o WM_ACTIVATE vai só para ele.
            WM_ACTIVATEAPP => {
                _ = PostMessageW(Some(hwnd), WM_FOCO, WPARAM(0), LPARAM(0));
                return 0;
            }
            // O alto contraste foi ligado ou desligado.
            WM_SYSCOLORCHANGE | WM_THEMECHANGED => {
                _ = RedrawWindow(Some(hwnd), None, None, RDW_INVALIDATE | RDW_ERASE | RDW_ALLCHILDREN);
                return 0;
            }
            WM_ERASEBKGND => {
                pintar_fundo(hwnd, HDC(wparam.0 as *mut _));
                SetWindowLongPtrW(hwnd, DWLP_MSGRESULT, 1);
            }
            WM_CTLCOLORSTATIC | WM_CTLCOLORBTN
                if [ID_CAIXA_TITULO, ID_CAIXA_TEXTO, ID_ENTENDI].contains(&GetDlgCtrlID(HWND(lparam.0 as *mut _))) =>
            {
                let hdc = HDC(wparam.0 as *mut _);
                let cores = cores(tem_entendi(hwnd));
                SetTextColor(hdc, cores.texto);
                SetBkColor(hdc, cores.fundo);
                return pincel(hdc, cores.fundo).0 as isize;
            }
            // Um diálogo fechou: pode haver pergunta esperando.
            WM_ENABLE if wparam.0 != 0 => _ = PostMessageW(Some(hwnd), WM_LEITURA, WPARAM(0), LPARAM(0)),
            WM_GETMINMAXINFO => {
                let dpi = GetDpiForWindow(hwnd) as i32;
                (*(lparam.0 as *mut MINMAXINFO)).ptMinTrackSize = POINT { x: 690 * dpi / 96, y: 320 * dpi / 96 };
            }
            WM_DEVICECHANGE => {
                com_app(|app| app.pedidos.send(Pedido::Mudou));
                return 0; // a resposta padrão deixa o Windows seguir
            }
            WM_LEITURA => chegou_leitura(hwnd),
            WM_MOSTRAR => mostrar(hwnd),
            WM_BANDEJA => match lparam.0 as u32 & 0xFFFF {
                NIN_SELECT | NIN_KEYSELECT => mostrar_entrada(hwnd, ultima_falha()),
                // Sem alerta, a pessoa já viu a janela: vale a entrada do balão.
                NIN_BALLOONUSERCLICK => {
                    mostrar_entrada(hwnd, ultima_falha().or(com_app(|app| app.balao).flatten()))
                }
                // A posição vem em duas metades de 16 bits com sinal.
                WM_CONTEXTMENU => menu(hwnd, wparam.0 as i16 as i32, (wparam.0 >> 16) as i16 as i32),
                _ => {}
            },
            _ if msg == BARRA_CRIADA.load(Relaxed) => {
                if !criar_icone(hwnd) && !IsWindowVisible(hwnd).as_bool() {
                    mostrar(hwnd);
                }
            }
            WM_POWERBROADCAST => {
                match wparam.0 as u32 {
                    PBT_APMSUSPEND => _ = com_app(|app| {
                        app.avisos.suspensao.suspender();
                        // O prazo passaria com o computador dormindo.
                        app.teste.as_mut().map(Teste::cancelar)
                    }),
                    // O que mudou durante a suspensão é visto logo, enquanto ainda é ignorado.
                    PBT_APMRESUMEAUTOMATIC => _ = com_app(|app| {
                        app.avisos.suspensao.voltar(SystemTime::now());
                        app.pedidos.send(Pedido::Mudou)
                    }),
                    _ => {}
                }
                return 0;
            }
            WM_COMMAND if (wparam.0 & 0xFFFF) as i32 == ID_CADASTRAR => {
                if com_app(|app| app.cadastrando) == Some(true) {
                    concluir_cadastro(hwnd);
                } else {
                    iniciar_cadastro(hwnd);
                }
            }
            WM_COMMAND if (wparam.0 & 0xFFFF) as i32 == ID_ENTENDI => {
                com_app(|app| {
                    let id = app.tela.caixa.as_ref()?.dica?;
                    let entrada = app.entradas.iter().find(|e| e.id == id)?;
                    app.dispensadas.insert(id, ultima_conexao(entrada, &app.conexoes))
                });
                atualizar(hwnd);
            }
            WM_COMMAND if (wparam.0 & 0xFFFF) as i32 == ID_TESTAR => testar(hwnd),
            WM_COMMAND if (wparam.0 & 0xFFFF) as i32 == ID_APAGAR => apagar(hwnd),
            WM_COMMAND if (wparam.0 & 0xFFFF) as i32 == ID_HISTORICO => abrir_historico(hwnd),
            // Enter fora de um botão chega como IDOK.
            WM_COMMAND
                if (wparam.0 & 0xFFFF) as i32 == IDOK.0
                    && GetDlgItem(Some(hwnd), ID_LISTA).is_ok_and(|lista| GetFocus() == lista) =>
            {
                abrir_historico(hwnd)
            }
            WM_COMMAND if (wparam.0 & 0xFFFF) as i32 == ID_EDITAR => editar(hwnd),
            WM_COMMAND if (wparam.0 & 0xFFFF) as i32 == ID_REMOVER => remover(hwnd),
            WM_NOTIFY if (*(lparam.0 as *const NMHDR)).idFrom == ID_LISTA as usize => {
                match (*(lparam.0 as *const NMHDR)).code {
                    LVN_ITEMCHANGED => ligar_botoes(hwnd),
                    // Duplo clique.
                    LVN_ITEMACTIVATE => {
                        _ = PostMessageW(Some(hwnd), WM_COMMAND, WPARAM(ID_HISTORICO as usize), LPARAM(0));
                    }
                    LVN_KEYDOWN => {
                        let tecla = (*(lparam.0 as *const NMLVKEYDOWN)).wVKey;
                        let botao = match tecla {
                            t if t == VK_F2.0 => ID_EDITAR,
                            t if t == VK_DELETE.0 => ID_REMOVER,
                            _ => return 0,
                        };
                        _ = PostMessageW(Some(hwnd), WM_COMMAND, WPARAM(botao as usize), LPARAM(0));
                    }
                    _ => {}
                }
                return 0;
            }
            #[cfg(debug_assertions)]
            WM_TIMER if wparam.0 == RELOGIO_SIMULAR => {
                _ = KillTimer(Some(hwnd), RELOGIO_SIMULAR);
                let na_frente = na_frente(hwnd);
                let avisar = com_app(|app| {
                    let entrada = app.entradas.first()?.id;
                    falhou(app, entrada, SystemTime::now(), na_frente)
                });
                avisar_falhas(hwnd, avisar.flatten().as_slice());
            }
            WM_CLOSE => fechar(hwnd),
            WM_ENDSESSION if wparam.0 != 0 => sair(hwnd),
            WM_DESTROY => sair(hwnd),
            _ => return 0,
        }
    }
    1
}

/// `id` é o do ícone em portcare.rc.
unsafe fn icone_do_app(id: u16, pequeno: bool) -> HICON {
    unsafe {
        let (cx, cy) = if pequeno { (SM_CXSMICON, SM_CYSMICON) } else { (SM_CXICON, SM_CYICON) };
        let (cx, cy) = (GetSystemMetrics(cx), GetSystemMetrics(cy));
        let instancia = GetModuleHandleW(None).map(Into::into).ok();
        LoadImageW(instancia, recurso(id), IMAGE_ICON, cx, cy, LR_SHARED).map(|i| HICON(i.0)).unwrap_or_default()
    }
}

/// Base para todas as chamadas da bandeja.
fn na_bandeja(hwnd: HWND) -> NOTIFYICONDATAW {
    NOTIFYICONDATAW { cbSize: size_of::<NOTIFYICONDATAW>() as u32, hWnd: hwnd, uID: 1, ..Default::default() }
}

/// Copia o que couber e deixa o zero do fim.
fn copiar(texto: &str, destino: &mut [u16]) {
    let cabe = destino.len() - 1;
    for (para, de) in destino[..cabe].iter_mut().zip(texto.encode_utf16()) {
        *para = de;
    }
}

/// Cria o ícone ou atualiza o que já existe, com ou sem alerta. Falso se a bandeja não aceitou.
unsafe fn criar_icone(hwnd: HWND) -> bool {
    let t = textos();
    let alerta = com_app(|app| match app.avisos.alerta() {
        [] => None,
        [id] => {
            let nome = app.entradas.iter().find(|e| e.id == *id).map(nome_e_local);
            Some(t.alerta[0].replace("{nome}", &nome.unwrap_or_default()))
        }
        varias => Some(t.alerta[1].replace("{n}", &varias.len().to_string())),
    })
    .flatten();
    unsafe {
        let mut dados = na_bandeja(hwnd);
        dados.uFlags = NIF_ICON | NIF_TIP | NIF_SHOWTIP | NIF_MESSAGE;
        dados.uCallbackMessage = WM_BANDEJA;
        dados.hIcon = icone_do_app(if alerta.is_some() { 2 } else { 1 }, true);
        copiar(alerta.as_deref().unwrap_or(t.titulo), &mut dados.szTip);
        // O TaskbarCreated também chega ao mudar a escala, com o ícone ainda lá: NIM_ADD falharia.
        let criou = Shell_NotifyIconW(NIM_MODIFY, &dados).as_bool() || Shell_NotifyIconW(NIM_ADD, &dados).as_bool();
        // Versão 4: avisa também a escolha pelo teclado e a posição do menu.
        dados.Anonymous.uVersion = NOTIFYICON_VERSION_4;
        _ = Shell_NotifyIconW(NIM_SETVERSION, &dados);
        criou
    }
}

/// `entrada` é a que o clique no balão seleciona.
unsafe fn mostrar_balao(hwnd: HWND, titulo: &str, texto: &str, entrada: u64) {
    com_app(|app| app.balao = Some(entrada));
    unsafe {
        let mut dados = na_bandeja(hwnd);
        dados.uFlags = NIF_INFO;
        dados.dwInfoFlags = NIIF_WARNING;
        copiar(titulo, &mut dados.szInfoTitle);
        copiar(texto, &mut dados.szInfo);
        _ = Shell_NotifyIconW(NIM_MODIFY, &dados);
    }
}

/// Uma entrada cadastrada falhou. O que devolver vai para `avisar_falhas`, fora de `com_app`.
fn falhou(app: &mut App, entrada: u64, horario: SystemTime, na_frente: bool) -> Option<(u64, bool)> {
    let em_teste = app.teste.as_ref().is_some_and(|t| t.entrada == entrada);
    app.avisos.falhou(entrada, horario, na_frente, em_teste).map(|balao| (entrada, balao))
}

/// Põe o alerta no ícone e mostra os balões que couberem: entrada e se cabe um balão.
unsafe fn avisar_falhas(hwnd: HWND, falhas: &[(u64, bool)]) {
    unsafe {
        if !falhas.is_empty() {
            criar_icone(hwnd);
        }
        for &(id, _) in falhas.iter().filter(|(_, balao)| *balao) {
            let nome = com_app(|app| app.entradas.iter().find(|e| e.id == id).map(nome_e_local)).flatten();
            let [titulo, texto] = textos().falha;
            mostrar_balao(hwnd, titulo, &texto.replace("{nome}", &nome.unwrap_or_default()), id);
        }
    }
}

/// A última entrada do alerta.
fn ultima_falha() -> Option<u64> {
    com_app(|app| app.avisos.alerta().last().copied()).flatten()
}

unsafe fn tirar_alerta(hwnd: HWND) {
    if com_app(|app| app.avisos.viu()) == Some(true) {
        unsafe { criar_icone(hwnd) };
    }
}

unsafe fn menu(hwnd: HWND, x: i32, y: i32) {
    let t = textos();
    // Abrir o menu pode trazer a janela para a frente, e isso tira o alerta.
    let falha = ultima_falha();
    unsafe {
        let Ok(menu) = CreatePopupMenu() else { return };
        // Com um diálogo aberto, fechar a ajuda religaria a janela por baixo dele.
        let ajuda = if IsWindowEnabled(hwnd).as_bool() { MF_STRING } else { MF_GRAYED };
        for (id, estilo, texto) in
            [(MENU_ABRIR, MF_STRING, t.menu_abrir), (MENU_AJUDA, ajuda, t.menu_ajuda), (MENU_SAIR, MF_STRING, t.menu_sair)]
        {
            _ = AppendMenuW(menu, estilo, id, &HSTRING::from(texto));
        }
        // Sem isto, o menu não fecha ao clicar fora.
        _ = SetForegroundWindow(GetLastActivePopup(hwnd));
        let escolha = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_NONOTIFY, x, y, None, hwnd, None).0 as usize;
        _ = DestroyMenu(menu);
        match escolha {
            MENU_ABRIR => mostrar_entrada(hwnd, ultima_falha().or(falha)),
            // Um diálogo pode ter aberto com o menu na tela.
            MENU_AJUDA if IsWindowEnabled(hwnd).as_bool() => {
                let titulo = format!("{} {}", t.titulo, env!("CARGO_PKG_VERSION"));
                perguntar(hwnd, TD_INFORMATION_ICON, &titulo, t.ajuda, &[]);
            }
            MENU_SAIR => sair(hwnd),
            _ => {}
        }
    }
}

/// Mostra a janela com a entrada que falhou selecionada, se houver uma.
unsafe fn mostrar_entrada(hwnd: HWND, entrada: Option<u64>) {
    unsafe {
        mostrar(hwnd);
        if let Some(entrada) = entrada {
            selecionar(hwnd, entrada);
        }
    }
}

/// Mostra a janela, ou o diálogo aberto sobre ela, na frente.
unsafe fn mostrar(hwnd: HWND) {
    unsafe {
        if !IsWindowVisible(hwnd).as_bool() {
            // O que foi plugado com a janela escondida só vira pergunta se ainda estiver lá.
            com_app(|app| {
                let portas = app.leitura.iter().flat_map(|l| &l.portas);
                let ocupadas: Vec<&String> =
                    portas.filter(|p| p.conexao.as_ref().is_ok_and(|c| c.status != 0)).map(|p| &p.local).collect();
                app.fila.retain(|f| ocupadas.contains(&f));
            });
        }
        _ = ShowWindow(hwnd, if IsIconic(hwnd).as_bool() { SW_RESTORE } else { SW_SHOW });
        _ = SetForegroundWindow(GetLastActivePopup(hwnd));
        tirar_alerta(hwnd);
        if !IsWindowEnabled(hwnd).as_bool() {
            return;
        }
        if com_app(|app| app.entradas.is_empty() && !app.bloqueado) == Some(true)
            && let Ok(botao) = GetDlgItem(Some(hwnd), ID_CADASTRAR)
        {
            SendMessageW(hwnd, WM_NEXTDLGCTL, Some(WPARAM(botao.0 as usize)), Some(LPARAM(1)));
        }
        if let Some((titulo, texto, icone, copia)) = com_app(|app| app.ao_mostrar.take()).flatten() {
            if let Some(copia) = copia {
                // O primeiro botão é o padrão.
                let botoes = [(IDOK, "OK"), (IDYES, textos().abrir_pasta)];
                if perguntar(hwnd, icone, titulo, &texto, &botoes) == IDYES {
                    let selecionar = HSTRING::from(format!("/select,\"{copia}\""));
                    ShellExecuteW(Some(hwnd), w!("open"), w!("explorer.exe"), &selecionar, PCWSTR::null(), SW_SHOWNORMAL);
                }
            } else {
                perguntar(hwnd, icone, titulo, &texto, &[]);
            }
        }
        // Pode haver pergunta esperando.
        _ = PostMessageW(Some(hwnd), WM_LEITURA, WPARAM(0), LPARAM(0));
    }
}

/// O X só esconde a janela, se houver ícone na bandeja para trazê-la de volta.
unsafe fn fechar(hwnd: HWND) {
    let t = textos();
    unsafe {
        if !IsWindowEnabled(hwnd).as_bool() {
            _ = SetForegroundWindow(GetLastActivePopup(hwnd));
            return;
        }
        if !criar_icone(hwnd) {
            sair(hwnd);
        }
        // Só na primeira vez neste computador. Um balão não serve: com "Não incomodar" ligado, ele não
        // aparece. Se a marca não puder ser gravada, avisa de novo.
        let Some(pasta) = com_app(|app| app.pasta.clone()) else { return };
        let marca = pasta.join("avisou-fechar");
        if !marca.exists() {
            _ = std::fs::create_dir_all(&pasta).and_then(|_| std::fs::write(marca, ""));
            // Fechada pela barra de tarefas, a janela pode estar minimizada, e o diálogo ficaria escondido.
            mostrar(hwnd);
            perguntar(hwnd, TD_INFORMATION_ICON, t.na_bandeja[0], t.na_bandeja[1], &[]);
        }
        com_app(|app| {
            if app.cadastrando {
                parar_cadastro(app);
            }
        });
        _ = ShowWindow(hwnd, SW_HIDE);
        atualizar(hwnd);
        #[cfg(debug_assertions)]
        if std::env::args_os().any(|a| a == "--simular-falha") {
            SetTimer(Some(hwnd), RELOGIO_SIMULAR, 10_000, None);
        }
    }
}

/// Encerra na hora, mesmo com um diálogo aberto: tudo já está gravado, menos a falha de teste que
/// ainda espera resposta. Ela é gravada como se a pessoa tivesse apertado Esc na pergunta.
unsafe fn sair(hwnd: HWND) -> ! {
    com_app(|app| {
        let Some(espera) = app.espera.take() else { return };
        let nao_reagiu = espera.first().is_some_and(|r| r.tipo == Tipo::NaoReagiu);
        let resposta = if nao_reagiu { Resposta::NaoPluguei } else { Resposta::NaoSei };
        responder(espera, resposta).1.into_iter().for_each(|r| registrar(app, r));
    });
    _ = unsafe { Shell_NotifyIconW(NIM_DELETE, &na_bandeja(hwnd)) };
    std::process::exit(0)
}

/// A janela, ou um diálogo dela, está visível e em uso.
unsafe fn na_frente(hwnd: HWND) -> bool {
    unsafe {
        IsWindowVisible(hwnd).as_bool()
            && !IsIconic(hwnd).as_bool()
            && GetAncestor(GetForegroundWindow(), GA_ROOTOWNER) == hwnd
    }
}

/// Seleciona a entrada na lista, se ela ainda existe, e leva o foco para lá.
unsafe fn selecionar(hwnd: HWND, entrada: u64) {
    let linha = com_app(|app| app.tela.linhas.iter().position(|l| l.id == entrada)).flatten();
    unsafe {
        if let Some(linha) = linha {
            marcar_linha(hwnd, linha);
            // Com um diálogo aberto, o foco é dele.
            if IsWindowEnabled(hwnd).as_bool()
                && let Ok(lista) = GetDlgItem(Some(hwnd), ID_LISTA)
            {
                SendMessageW(hwnd, WM_NEXTDLGCTL, Some(WPARAM(lista.0 as usize)), Some(LPARAM(1)));
            }
        }
    }
}

unsafe fn marcar_linha(hwnd: HWND, linha: usize) {
    unsafe {
        let estado = LIST_VIEW_ITEM_STATE_FLAGS(LVIS_SELECTED.0 | LVIS_FOCUSED.0);
        let item = LVITEMW { state: estado, stateMask: estado, ..Default::default() };
        lista(hwnd, LVM_SETITEMSTATE, linha, &raw const item as isize);
        lista(hwnd, LVM_ENSUREVISIBLE, linha, 0);
    }
}

/// Textos, ícone, colunas e grupos: o que não muda depois de aberta.
unsafe fn montar(hwnd: HWND) {
    unsafe {
        let t = textos();
        _ = SetWindowTextW(hwnd, &HSTRING::from(t.titulo));
        let botoes = [
            (ID_ENTENDI, t.entendi),
            (ID_TESTAR, t.testar),
            (ID_EDITAR, t.editar),
            (ID_REMOVER, t.remover),
            (ID_APAGAR, t.apagar),
        ];
        for (id, texto) in botoes {
            _ = SetDlgItemTextW(hwnd, id, &HSTRING::from(texto));
        }
        for tipo in [ICON_SMALL, ICON_BIG] {
            let icone = icone_do_app(1, tipo == ICON_SMALL);
            SendMessageW(hwnd, WM_SETICON, Some(WPARAM(tipo as usize)), Some(LPARAM(icone.0 as isize)));
        }

        let estilo = LVS_EX_FULLROWSELECT | LVS_EX_DOUBLEBUFFER;
        lista(hwnd, LVM_SETEXTENDEDLISTVIEWSTYLE, estilo as usize, estilo as isize);
        for (i, titulo) in t.colunas.iter().enumerate() {
            let titulo = HSTRING::from(*titulo);
            let coluna = LVCOLUMNW { mask: LVCF_TEXT, pszText: PWSTR(titulo.as_ptr() as *mut _), ..Default::default() };
            lista(hwnd, LVM_INSERTCOLUMNW, i, &raw const coluna as isize);
        }
        lista(hwnd, LVM_ENABLEGROUPVIEW, 1, 0);
        for (i, titulo) in t.locais.iter().enumerate() {
            let titulo = HSTRING::from(*titulo);
            let grupo = LVGROUP {
                cbSize: size_of::<LVGROUP>() as u32,
                mask: LVGF_HEADER | LVGF_GROUPID,
                pszHeader: PWSTR(titulo.as_ptr() as *mut _),
                iGroupId: i as i32,
                ..Default::default()
            };
            lista(hwnd, LVM_INSERTGROUP, usize::MAX, &raw const grupo as isize);
        }
        // Sem isto, o leitor de tela só leria a caixa se a pessoa fosse até ela.
        _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        if let Ok(servico) = CoCreateInstance::<_, IAccPropServices>(&CAccPropServices, None, CLSCTX_INPROC_SERVER) {
            for id in [ID_CAIXA_TITULO, ID_CAIXA_TEXTO] {
                let Ok(controle) = GetDlgItem(Some(hwnd), id) else { continue };
                let educado = VARIANT::from(Polite.0);
                _ = servico.SetHwndProp(controle, OBJID_CLIENT.0 as u32, CHILDID_SELF, LiveSetting_Property_GUID, &educado);
            }
        }
        arrumar(hwnd);
    }
}

/// Posição dos controles e largura das colunas, conforme o tamanho e o DPI da janela.
unsafe fn arrumar(hwnd: HWND) {
    unsafe {
        let dpi = GetDpiForWindow(hwnd) as i32;
        let px = |n: i32| n * dpi / 96;
        let mut area = RECT::default();
        if GetClientRect(hwnd, &mut area).is_err() || area.bottom == 0 {
            return; // minimizada
        }
        let (margem, espaco, botao) = (px(12), px(10), px(30));
        let largura = area.right - 2 * margem;
        let base = area.bottom - margem - botao;
        let mover = |id, x, y, w, h| {
            if let Ok(controle) = GetDlgItem(Some(hwnd), id) {
                _ = SetWindowPos(controle, None, x, y, w, h, SWP_NOZORDER | SWP_NOACTIVATE);
                _ = InvalidateRect(Some(controle), None, true);
            }
        };

        let mut topo = margem;
        let aviso = altura_do_texto(hwnd, ID_AVISO, largura);
        mover(ID_AVISO, margem, topo, largura, aviso);
        if aviso > 0 {
            topo += aviso + espaco;
        }

        let mut pintura = fontes(hwnd);
        // Faixa, espaço, ícone, espaço, textos, espaço e, na dica, "Entendi" e outro espaço.
        let x = margem + px(4) + espaco + px(16) + px(8);
        let entendi = if tem_entendi(hwnd) { px(90) + espaco } else { 0 };
        let util = largura + margem - x - espaco - entendi;
        let titulo = altura_do_texto(hwnd, ID_CAIXA_TITULO, util);
        pintura.caixa = RECT::default();
        if titulo > 0 {
            let texto = altura_do_texto(hwnd, ID_CAIXA_TEXTO, util);
            let textos = titulo + px(2) + texto;
            let altura = if entendi > 0 { textos.max(botao) } else { textos } + 2 * espaco;
            mover(ID_CAIXA_TITULO, x, topo + espaco, util, titulo);
            mover(ID_CAIXA_TEXTO, x, topo + espaco + titulo + px(2), util, texto);
            mover(ID_ENTENDI, x + util + espaco, topo + (altura - botao) / 2, px(90), botao);
            pintura.caixa = RECT { left: margem, top: topo, right: margem + largura, bottom: topo + altura };
            topo += altura + espaco;
        }
        PINTURA.set(pintura);
        _ = InvalidateRect(Some(hwnd), None, true);

        let mut antes = RECT::default();
        if let Ok(controle) = GetDlgItem(Some(hwnd), ID_LISTA) {
            _ = GetWindowRect(controle, &mut antes);
        }
        mover(ID_LISTA, margem, topo, largura, (base - margem - topo).max(0));
        mover(ID_CADASTRAR, margem, base, px(160), botao);
        mover(ID_TESTAR, margem + px(168), base, px(130), botao);
        mover(ID_EDITAR, margem + px(306), base, px(90), botao);
        mover(ID_REMOVER, margem + px(404), base, px(90), botao);
        mover(ID_APAGAR, margem + px(502), base, px(140), botao);
        // A caixa que aparece ou some não desfaz a largura que a pessoa deu às colunas.
        if antes.right - antes.left != largura {
            // Espaço para a barra de rolagem vertical.
            let util = largura - GetSystemMetrics(SM_CXVSCROLL) - px(6);
            for (i, parte) in [22, 13, 25, 40].into_iter().enumerate() {
                lista(hwnd, LVM_SETCOLUMNWIDTH, i, (util * parte / 100) as isize);
            }
        }
    }
}

/// Altura do texto do controle, com quebra de linha. 0 se não há texto.
unsafe fn altura_do_texto(hwnd: HWND, id: i32, largura: i32) -> i32 {
    unsafe {
        let Ok(controle) = GetDlgItem(Some(hwnd), id) else { return 0 };
        let mut texto = vec![0u16; GetWindowTextLengthW(controle) as usize + 1];
        let n = GetWindowTextW(controle, &mut texto) as usize;
        if n == 0 {
            return 0;
        }
        let mut area = RECT { right: largura, ..Default::default() };
        let hdc = GetDC(Some(controle));
        let antes = SelectObject(hdc, HGDIOBJ(SendMessageW(controle, WM_GETFONT, None, None).0 as *mut _));
        DrawTextW(hdc, &mut texto[..n], &mut area, DT_CALCRECT | DT_WORDBREAK | DT_EDITCONTROL | DT_NOPREFIX);
        SelectObject(hdc, antes);
        ReleaseDC(Some(controle), hdc);
        area.bottom
    }
}

/// Título em negrito e ícone, a partir da fonte da janela, que o Windows troca com a escala.
unsafe fn fontes(hwnd: HWND) -> Pintura {
    let mut pintura = PINTURA.get();
    unsafe {
        let normal = SendDlgItemMessageW(hwnd, ID_AVISO, WM_GETFONT, WPARAM(0), LPARAM(0)).0;
        let mut fonte = LOGFONTW::default();
        let lida = GetObjectW(HGDIOBJ(normal as *mut _), size_of::<LOGFONTW>() as i32, Some(&raw mut fonte as *mut _));
        let velhas = [pintura.titulo, pintura.icone];
        let mudou = lida != 0 && fonte.lfHeight != pintura.altura;
        if mudou {
            pintura.altura = fonte.lfHeight;
            fonte.lfWeight = FW_BOLD.0 as i32;
            pintura.titulo = CreateFontIndirectW(&fonte);
            // Vem com o Windows 10 e o 11. O ícone é um caractere, então aceita qualquer cor e escala.
            let mut icone = LOGFONTW { lfHeight: fonte.lfHeight * 4 / 3, lfCharSet: DEFAULT_CHARSET, ..Default::default() };
            for (de, para) in "Segoe MDL2 Assets".encode_utf16().zip(&mut icone.lfFaceName) {
                *para = de;
            }
            pintura.icone = CreateFontIndirectW(&icone);
        }
        // Sempre: ao trocar a escala, o Windows põe a fonte normal em todos os controles.
        SendDlgItemMessageW(hwnd, ID_CAIXA_TITULO, WM_SETFONT, WPARAM(pintura.titulo.0 as usize), LPARAM(0));
        if mudou {
            for velha in velhas.into_iter().filter(|f| !f.is_invalid()) {
                _ = DeleteObject(velha.into());
            }
        }
    }
    pintura
}

struct Cores {
    fundo: COLORREF,
    texto: COLORREF,
    /// Borda, faixa e ícone.
    destaque: COLORREF,
}

/// Azul na dica, amarelo no erro. O texto passa de 15:1 nos dois, e o destaque, de 4,5:1.
fn cores(dica: bool) -> Cores {
    // COLORREF é 0x00BBGGRR.
    let rgb = |cor: u32| COLORREF(cor.swap_bytes() >> 8);
    let mut contraste = HIGHCONTRASTW { cbSize: size_of::<HIGHCONTRASTW>() as u32, ..Default::default() };
    let dados = Some(&raw mut contraste as *mut _);
    unsafe {
        let lido = SystemParametersInfoW(SPI_GETHIGHCONTRAST, contraste.cbSize, dados, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0));
        if lido.is_ok() && contraste.dwFlags.contains(HCF_HIGHCONTRASTON) {
            let texto = COLORREF(GetSysColor(COLOR_WINDOWTEXT));
            return Cores { fundo: COLORREF(GetSysColor(COLOR_WINDOW)), texto, destaque: texto };
        }
    }
    let (fundo, destaque) = if dica { (0xEBF3FC, 0x0F5CA8) } else { (0xFFF6D6, 0x8A5300) };
    Cores { fundo: rgb(fundo), texto: rgb(0x1A1A1A), destaque: rgb(destaque) }
}

/// O pincel é do próprio HDC: não precisa ser apagado.
unsafe fn pincel(hdc: HDC, cor: COLORREF) -> HBRUSH {
    unsafe {
        SetDCBrushColor(hdc, cor);
        HBRUSH(GetStockObject(DC_BRUSH).0)
    }
}

/// Fundo da janela e, se houver, a caixa: borda, faixa à esquerda e ícone.
unsafe fn pintar_fundo(hwnd: HWND, hdc: HDC) {
    unsafe {
        let mut area = RECT::default();
        _ = GetClientRect(hwnd, &mut area);
        FillRect(hdc, &area, GetSysColorBrush(COLOR_BTNFACE));
        let Pintura { caixa, icone, .. } = PINTURA.get();
        if caixa.bottom == 0 {
            return;
        }
        let px = |n: i32| n * GetDpiForWindow(hwnd) as i32 / 96;
        let dica = tem_entendi(hwnd);
        let cores = cores(dica);
        FillRect(hdc, &caixa, pincel(hdc, cores.destaque));
        let borda = px(1);
        let dentro = RECT {
            left: caixa.left + px(4),
            top: caixa.top + borda,
            right: caixa.right - borda,
            bottom: caixa.bottom - borda,
        };
        FillRect(hdc, &dentro, pincel(hdc, cores.fundo));

        let antes = SelectObject(hdc, icone.into());
        SetBkMode(hdc, TRANSPARENT);
        SetTextColor(hdc, cores.destaque);
        // "Info" e "Warning" da Segoe MDL2 Assets.
        let mut desenho = [if dica { 0xE946 } else { 0xE7BA }];
        let mut lugar = RECT { left: dentro.left + px(10), top: caixa.top + px(10), ..dentro };
        DrawTextW(hdc, &mut desenho, &mut lugar, DT_SINGLELINE | DT_NOPREFIX);
        SelectObject(hdc, antes);
    }
}

/// A caixa é uma dica. Vale também com a janela ainda escondida.
unsafe fn tem_entendi(hwnd: HWND) -> bool {
    unsafe { GetDlgItem(Some(hwnd), ID_ENTENDI) }
        .is_ok_and(|botao| unsafe { GetWindowLongW(botao, GWL_STYLE) } as u32 & WS_VISIBLE.0 != 0)
}

/// Se o foco está neste controle, vai para a lista.
unsafe fn tirar_foco(hwnd: HWND, id: i32) {
    unsafe {
        if let (Ok(controle), Ok(lista)) = (GetDlgItem(Some(hwnd), id), GetDlgItem(Some(hwnd), ID_LISTA))
            && GetFocus() == controle
        {
            SendMessageW(hwnd, WM_NEXTDLGCTL, Some(WPARAM(lista.0 as usize)), Some(LPARAM(1)));
        }
    }
}

unsafe fn mostrar_caixa(hwnd: HWND, antes: Option<&Caixa>, caixa: Option<&Caixa>) {
    let partes = |c: Option<&Caixa>| c.map_or(Default::default(), |c| [c.titulo.to_string(), c.texto.clone()]);
    let (antes, agora) = (partes(antes), partes(caixa));
    let dica = caixa.is_some_and(|c| c.dica.is_some());
    let visivel = |ligado| if ligado { SW_SHOWNA } else { SW_HIDE };
    unsafe {
        if !dica {
            tirar_foco(hwnd, ID_ENTENDI);
        }
        if let Ok(botao) = GetDlgItem(Some(hwnd), ID_ENTENDI) {
            _ = ShowWindow(botao, visivel(dica));
        }
        let ids = [ID_CAIXA_TITULO, ID_CAIXA_TEXTO];
        for (id, texto) in ids.into_iter().zip(&agora) {
            _ = SetDlgItemTextW(hwnd, id, &HSTRING::from(texto));
            if let Ok(controle) = GetDlgItem(Some(hwnd), id) {
                _ = ShowWindow(controle, visivel(!texto.is_empty()));
            }
        }
        arrumar(hwnd);
        for (i, id) in ids.into_iter().enumerate() {
            // Na bandeja, o leitor de tela não fala de uma janela escondida.
            if IsWindowVisible(hwnd).as_bool()
                && agora[i] != antes[i]
                && !agora[i].is_empty()
                && let Ok(controle) = GetDlgItem(Some(hwnd), id)
            {
                NotifyWinEvent(EVENT_OBJECT_LIVEREGIONCHANGED, controle, OBJID_CLIENT.0, CHILDID_SELF as i32);
            }
        }
    }
}

unsafe fn chegou_leitura(hwnd: HWND) {
    let na_frente = unsafe { na_frente(hwnd) };
    let mut avisar = vec![];
    com_app(|app| {
        while let Ok((horario, resultado)) = app.resultados.try_recv() {
            app.erro_de_leitura = resultado.is_err();
            let Ok(leitura) = resultado else { continue };
            let mut eventos = app.motor.comparar(horario, &leitura.portas, &app.entradas);
            if app.avisos.suspensao.ignorar(horario) {
                app.leitura = Some(leitura);
                continue;
            }
            for evento in &eventos {
                if matches!(evento.tipo, Tipo::Conectou { .. }) {
                    app.conexoes.insert(evento.porta.clone(), horario);
                }
            }
            let mut falha = None;
            if let Some(teste) = &mut app.teste
                && teste.resultado.is_none()
                && let Some(entrada) = app.entradas.iter().find(|e| e.id == teste.entrada)
            {
                let status = da_entrada(entrada, Some(&leitura)).status();
                eventos = teste.acompanhar(horario, status, eventos, &app.entradas);
                falha = teste.pendente();
            }
            for evento in &eventos {
                if let Some(entrada) = app.entradas.iter().find(|e| e.portas.contains(&evento.porta)).map(|e| e.id) {
                    if matches!(evento.tipo, Tipo::Falhou { .. }) {
                        avisar.extend(falhou(app, entrada, horario, na_frente));
                    }
                    let (tipo, dispositivo) = (evento.tipo, evento.dispositivo.clone());
                    registrar(app, Registro { horario, entrada, tipo, dispositivo, origem: Origem::Lido });
                }
            }
            if let Some(falha) = falha {
                app.espera = Some(vec![falha]);
            }
            for evento in eventos {
                let veio_com_hub = app.conexoes.iter().any(|(porta, quando)| {
                    atras_de(&evento.porta, porta) && horario.duration_since(*quando).is_ok_and(|t| t <= ESPERA_DO_HUB)
                });
                // Uma falha também mostra qual é a entrada.
                if matches!(evento.tipo, Tipo::Conectou { .. } | Tipo::Falhou { .. })
                    && !app.bloqueado
                    && !veio_com_hub
                    && app.atual.as_ref() != Some(&evento.porta)
                    && !app.fila.contains(&evento.porta)
                {
                    app.fila.push_back(evento.porta);
                }
            }
            app.leitura = Some(leitura);
        }
    });
    unsafe { atualizar(hwnd) };
    unsafe { avisar_falhas(hwnd, &avisar) };

    // As leituras continuam chegando com a pergunta aberta: só uma por vez.
    let proxima = || {
        let minimizada = unsafe { IsIconic(hwnd) }.as_bool();
        if !unsafe { IsWindowVisible(hwnd) }.as_bool() {
            return None;
        }
        com_app(|app| {
            if app.atual.is_some() || app.teste.is_some() || minimizada && !app.cadastrando {
                return None;
            }
            if !app.cadastrando {
                let App { fila, ignoradas, entradas, .. } = app;
                fila.retain(|f| !ignoradas.contains(f) && !entradas.iter().any(|e| e.portas.contains(f)));
            }
            app.atual = app.fila.pop_front();
            app.atual.clone()
        })
        .flatten()
    };
    // Com qualquer diálogo aberto, a janela fica desligada. O WM_ENABLE retoma a fila.
    while unsafe { IsWindowEnabled(hwnd) }.as_bool()
        && let Some(porta) = proxima()
    {
        unsafe { cadastrar_porta(hwnd, &porta, None) };
        com_app(|app| {
            app.atual = None;
            let Some(leitura) = &app.leitura else { return };
            // A outra metade da mesma entrada pode ter entrado na fila: já foi respondida.
            for fisica in juntar(&leitura.portas) {
                if fisica.portas.iter().any(|p| p.local == porta) {
                    app.fila.retain(|f| !fisica.portas.iter().any(|p| p.local == *f));
                }
            }
        });
    }
}

unsafe fn iniciar_cadastro(hwnd: HWND) {
    let t = textos();
    let botoes = [(IDOK, t.continuar), (IDCANCEL, t.cancelar)];
    if unsafe { perguntar(hwnd, TD_INFORMATION_ICON, t.preparar, t.preparar_texto, &botoes) } != IDOK {
        return;
    }
    com_app(|app| {
        // O ponto de partida é uma leitura feita depois de a pessoa desconectar tudo.
        while app.resultados.try_recv().is_ok() {}
        app.motor = Motor::default();
        app.fila.clear();
        app.cadastrando = true;
        app.pedidos.send(Pedido::Continuo(true))
    });
    unsafe { atualizar(hwnd) };
}

fn parar_cadastro(app: &mut App) {
    app.cadastrando = false;
    app.fila.clear();
    _ = app.pedidos.send(Pedido::Continuo(false));
}

unsafe fn concluir_cadastro(hwnd: HWND) {
    let fixas = com_app(|app| {
        parar_cadastro(app);
        let Some(leitura) = &app.leitura else { return vec![] };
        // Teclado e mouse ficaram plugados: oferece a entrada deles, sem desconectar nada.
        juntar(&leitura.portas)
            .iter()
            .filter(|e| dona(&app.entradas, e).is_none())
            .filter_map(|e| {
                let fixo = teclado_ou_mouse(e.portas.iter().copied())?;
                Some((e.id().to_string(), fixo))
            })
            .collect()
    });
    unsafe { atualizar(hwnd) };
    for (porta, fixo) in fixas.unwrap_or_default() {
        unsafe { cadastrar_porta(hwnd, &porta, Some(fixo)) };
    }
}

/// Índice em `Textos::fixo`.
fn teclado_ou_mouse<'a>(portas: impl Iterator<Item = &'a Porta>) -> Option<usize> {
    match portas.fold((false, false), |(teclado, mouse), p| (teclado || p.teclado, mouse || p.mouse)) {
        (true, true) => Some(2),
        (false, true) => Some(1),
        (true, false) => Some(0),
        (false, false) => None,
    }
}

/// As portas lidas de uma entrada cadastrada.
fn da_entrada<'a>(e: &Entrada, leitura: Option<&'a Leitura>) -> portas::Entrada<'a> {
    let portas = leitura.into_iter().flat_map(|l| &l.portas).filter(|p| e.portas.contains(&p.local)).collect();
    portas::Entrada { portas }
}

/// A entrada cadastrada que já tem alguma destas portas.
fn dona<'a>(entradas: &'a [Entrada], fisica: &portas::Entrada) -> Option<&'a Entrada> {
    entradas.iter().find(|e| fisica.portas.iter().any(|p| e.portas.contains(&p.local)))
}

/// Nome e local, como a pessoa cadastrou.
fn nome_e_local(e: &Entrada) -> String {
    format!("\"{}\" ({})", e.nome, textos().locais[e.local as usize])
}

/// Grava a lista mudada. Se falhar, avisa, mantém a lista como estava e devolve falso.
unsafe fn gravar(hwnd: HWND, titulo_do_erro: &str, mudar: impl FnOnce(&mut Vec<Entrada>)) -> bool {
    let gravou = com_app(|app| {
        let mut entradas = app.entradas.clone();
        mudar(&mut entradas);
        gravar_entradas(&app.pasta, &entradas)?;
        // A porta ganhou um nome: "Agora não" não vale mais, nem se ela for removida depois.
        let antes = app.ignoradas.len();
        app.ignoradas.retain(|i| !entradas.iter().any(|e| e.portas.contains(i)));
        if app.ignoradas.len() != antes {
            _ = gravar_ignoradas(&app.pasta, &app.ignoradas);
        }
        app.entradas = entradas;
        Ok::<_, std::io::Error>(())
    });
    unsafe {
        if let Some(Err(erro)) = gravou {
            perguntar(hwnd, TD_ERROR_ICON, titulo_do_erro, &erro.to_string(), &[]);
            return false;
        }
        atualizar(hwnd);
    }
    true
}

/// Junta a porta a uma entrada cadastrada ou pede nome, local e USB-C de uma nova.
/// `fixo` é o índice em `Textos::fixo`.
unsafe fn cadastrar_porta(hwnd: HWND, porta: &str, fixo: Option<usize>) {
    enum Achada {
        JaCadastrada(String),
        /// Formulário, portas, detalhes e candidatas para juntar (id, nome e local).
        Nova(Formulario, Vec<String>, String, Vec<(u64, String)>),
    }
    let t = textos();
    let achada = com_app(|app| {
        // `None` se a porta sumiu, por exemplo com o hub dela.
        let portas = &app.leitura.as_ref()?.portas;
        let fisicas = juntar(portas);
        let fisica = fisicas.iter().find(|e| e.portas.iter().any(|p| p.local == porta))?;
        if let Some(e) = dona(&app.entradas, fisica) {
            // Fora do cadastro, plugar algo em uma entrada conhecida não pede aviso.
            return app.cadastrando.then(|| Achada::JaCadastrada(nome_e_local(e)));
        }
        let (titulo, texto, cancelar) = match fixo {
            Some(i) => (t.fixo[i], t.fixo_texto, t.pular),
            None if app.cadastrando => (t.achei, t.achei_texto, t.pular),
            None => (t.sem_cadastro, t.sem_cadastro_texto, t.agora_nao),
        };
        let mut leitura = format!("{}{}", t.tipo, texto_tipo(fisica.versao(), false));
        if let Some(nome) = fisica.portas.iter().find_map(|p| p.dispositivo.as_ref()) {
            leitura += &format!("\n{}{nome}", t.dispositivo);
        }
        let formulario = Formulario {
            titulo,
            detalhe: format!("{texto}\n\n{leitura}"),
            nome: String::new(),
            local: 0,
            // A placa erra: só a pessoa marca.
            usb_c: false,
            cancelar,
        };
        let locais = fisica.portas.iter().map(|p| p.local.clone()).collect();
        let outras = candidatas(fisica, &app.entradas, portas).iter().map(|e| (e.id, nome_e_local(e))).collect();
        Some(Achada::Nova(formulario, locais, leitura, outras))
    });
    match achada.flatten() {
        None => {}
        Some(Achada::JaCadastrada(nome)) => {
            let texto = t.ja_cadastrada_texto.replace("{nome}", &nome);
            unsafe { perguntar(hwnd, TD_INFORMATION_ICON, t.ja_cadastrada, &texto, &[]) };
        }
        Some(Achada::Nova(mut formulario, portas, leitura, outras)) => {
            let mut nova = outras.is_empty();
            // Se a gravação falhar, a pergunta volta, com o que a pessoa digitou.
            loop {
                if !nova {
                    let texto = match fixo {
                        Some(i) => format!("{}. {}\n\n{leitura}", t.fixo[i], t.qual_texto),
                        None => format!("{}\n\n{leitura}", t.qual_texto),
                    };
                    match unsafe { perguntar_qual(hwnd, &texto, &outras, formulario.cancelar) } {
                        None => break,
                        Some(ENTRADA_NOVA) => nova = true,
                        Some(botao) => {
                            let id = outras[(botao - ENTRADA_NOVA - 1) as usize].0;
                            let juntou = unsafe {
                                gravar(hwnd, t.erro_gravar, |entradas| {
                                    if let Some(e) = entradas.iter_mut().find(|e| e.id == id) {
                                        e.portas.extend(portas.iter().cloned());
                                    }
                                })
                            };
                            if juntou {
                                return;
                            }
                            continue;
                        }
                    }
                }
                if !unsafe { formulario.abrir(hwnd) } {
                    break;
                }
                let gravou = unsafe {
                    gravar(hwnd, t.erro_gravar, |entradas| {
                        entradas.push(Entrada {
                            id: novo_id(SystemTime::now(), entradas),
                            nome: formulario.nome.clone(),
                            local: LOCAIS[formulario.local],
                            usb_c: formulario.usb_c,
                            portas: portas.clone(),
                        })
                    })
                };
                if gravou {
                    return;
                }
            }
            // A pessoa pulou.
            let guardou = com_app(|app| {
                if app.cadastrando {
                    return Ok(());
                }
                app.ignoradas.extend(portas);
                gravar_ignoradas(&app.pasta, &app.ignoradas)
            });
            if let Some(Err(erro)) = guardou {
                unsafe { perguntar(hwnd, TD_WARNING_ICON, t.erro_agora_nao, &erro.to_string(), &[]) };
            }
        }
    }
}

/// Entrada nova ou uma das candidatas? Devolve o botão, ou `None` se a pessoa pulou.
// ponytail: um botão por candidata; com mais de umas 12 o diálogo não cabe em tela pequena.
unsafe fn perguntar_qual(hwnd: HWND, texto: &str, outras: &[(u64, String)], pular: &str) -> Option<i32> {
    let t = textos();
    // "&" em um botão sublinha a letra seguinte.
    let nomes: Vec<String> = outras.iter().map(|(_, nome)| nome.replace('&', "&&")).collect();
    let mut botoes = vec![(MESSAGEBOX_RESULT(ENTRADA_NOVA), t.entrada_nova)];
    botoes.extend((ENTRADA_NOVA + 1..).map(MESSAGEBOX_RESULT).zip(nomes.iter().map(String::as_str)));
    botoes.push((IDCANCEL, pular));
    let escolha = unsafe {
        // Plugar o pendrive pode ter aberto o Explorer por cima.
        _ = SetForegroundWindow(hwnd);
        perguntar_com(hwnd, TD_INFORMATION_ICON, t.qual, texto, &botoes, ENTRADA_NOVA, TDF_USE_COMMAND_LINKS)
    };
    (escolha != IDCANCEL).then_some(escolha.0)
}

/// `None` também durante o cadastro, quando não dá para editar nem remover.
unsafe fn selecionada(hwnd: HWND) -> Option<Entrada> {
    let linha = usize::try_from(unsafe { linha_selecionada(hwnd) }).ok()?;
    com_app(|app| {
        let id = app.tela.linhas.get(linha).filter(|_| !app.cadastrando)?.id;
        app.entradas.iter().find(|e| e.id == id).cloned()
    })
    .flatten()
}

/// -1 se não há seleção.
unsafe fn linha_selecionada(hwnd: HWND) -> isize {
    unsafe { lista(hwnd, LVM_GETNEXTITEM, usize::MAX, LVNI_SELECTED as isize) }.0
}

unsafe fn ligar_botoes(hwnd: HWND) {
    unsafe {
        let ligar = selecionada(hwnd).is_some();
        let tem_historico = com_app(|app| {
            !app.cadastrando && !app.bloqueado && (!app.historico.is_empty() || app.erro_historico)
        });
        let botoes =
            [(ID_TESTAR, ligar), (ID_EDITAR, ligar), (ID_REMOVER, ligar), (ID_APAGAR, tem_historico == Some(true))];
        for (id, ligar) in botoes {
            let Ok(botao) = GetDlgItem(Some(hwnd), id) else { continue };
            // Um botão desligado com o foco deixaria o teclado sem resposta.
            if !ligar {
                tirar_foco(hwnd, id);
            }
            _ = EnableWindow(botao, ligar);
        }
    }
}

unsafe fn editar(hwnd: HWND) {
    let t = textos();
    unsafe {
        let Some(entrada) = selecionada(hwnd) else { return };
        let mut formulario = Formulario {
            titulo: t.editar_titulo,
            detalhe: t.editar_texto.to_string(),
            nome: entrada.nome,
            local: entrada.local as usize,
            usb_c: entrada.usb_c,
            cancelar: t.cancelar,
        };
        // Se a gravação falhar, o formulário volta com o que a pessoa digitou.
        while formulario.abrir(hwnd) {
            let gravou = gravar(hwnd, t.erro_gravar, |entradas| {
                if let Some(e) = entradas.iter_mut().find(|e| e.id == entrada.id) {
                    e.nome = formulario.nome.clone();
                    e.local = LOCAIS[formulario.local];
                    e.usb_c = formulario.usb_c;
                }
            });
            if gravou {
                break;
            }
        }
    }
}

/// O histórico da entrada continua no arquivo.
unsafe fn remover(hwnd: HWND) {
    let t = textos();
    unsafe {
        let Some(entrada) = selecionada(hwnd) else { return };
        let titulo = t.remover_titulo.replace("{nome}", &nome_e_local(&entrada));
        let botoes = [(IDOK, t.remover), (IDCANCEL, t.cancelar)];
        let sem_opcoes = TASKDIALOG_FLAGS::default();
        if perguntar_com(hwnd, TD_WARNING_ICON, &titulo, t.remover_texto, &botoes, IDCANCEL.0, sem_opcoes) == IDOK {
            gravar(hwnd, t.erro_remover, |entradas| entradas.retain(|e| e.id != entrada.id));
        }
    }
}

/// Grava no histórico, ou guarda para depois da resposta do teste. O que não pôde ser gravado
/// ainda vale até fechar o app.
fn registrar(app: &mut App, registro: Registro) {
    if let Some(espera) = &mut app.espera {
        espera.push(registro);
        return;
    }
    app.erro_historico |= acrescentar_historico(&app.pasta, &registro).is_err();
    app.historico.push(registro);
}

unsafe fn apagar(hwnd: HWND) {
    let t = textos();
    let botoes = [(IDOK, t.apagar), (IDCANCEL, t.cancelar)];
    let sem_opcoes = TASKDIALOG_FLAGS::default();
    unsafe {
        if perguntar_com(hwnd, TD_WARNING_ICON, t.apagar_titulo, t.apagar_texto, &botoes, IDCANCEL.0, sem_opcoes) != IDOK {
            return;
        }
        let apagou = com_app(|app| {
            apagar_historico(&app.pasta).map(|_| {
                app.historico.clear();
                app.erro_historico = false;
            })
        });
        if let Some(Err(erro)) = apagou {
            perguntar(hwnd, TD_ERROR_ICON, t.erro_apagar, &erro.to_string(), &[]);
        }
        atualizar(hwnd);
    }
}

unsafe fn abrir_historico(hwnd: HWND) {
    let t = textos();
    let Some(entrada) = (unsafe { selecionada(hwnd) }) else { return };
    let escolha = com_app(|app| {
        let quedas = quedas_rapidas(entrada.id, &app.historico, SystemTime::now());
        let ultimas = app.historico.iter().rev().filter(|r| r.entrada == entrada.id).take(20);
        let mut itens: Vec<String> = ultimas.map(|r| texto_registro(app, r)).collect();
        if itens.is_empty() {
            itens.push(t.sem_teste.to_string());
        }
        let mut partes: Vec<String> = veredito(app, entrada.id).into_iter().collect();
        partes.push(t.quedas.replace("{n}", &quedas.to_string()));
        let titulo = t.historico_de.replace("{nome}", &nome_e_local(&entrada));
        Escolha { titulo, texto: partes.join("\n\n"), itens, escolhido: 0, botao: t.fechar }
    });
    if let Some(mut escolha) = escolha {
        unsafe { escolha.abrir(hwnd) };
    }
}

unsafe fn testar(hwnd: HWND) {
    let t = textos();
    let Some(entrada) = (unsafe { selecionada(hwnd) }) else { return };
    let nome = nome_e_local(&entrada);
    let comecou = com_app(|app| {
        let achada = da_entrada(&entrada, app.leitura.as_ref()).status().is_some();
        if achada {
            app.teste = Some(Teste::novo(entrada.id));
            _ = app.pedidos.send(Pedido::Continuo(true));
        }
        achada
    });
    unsafe {
        if comecou != Some(true) {
            let texto = t.nao_encontrada_texto.replace("{nome}", &nome);
            perguntar(hwnd, TD_INFORMATION_ICON, t.nao_encontrada, &texto, &[]);
            return;
        }
        esperar_teste(hwnd);
        let resultado = com_app(|app| {
            _ = app.pedidos.send(Pedido::Continuo(false));
            let teste = app.teste.as_mut()?;
            teste.cancelar();
            teste.resultado.clone()
        });
        if let Some(resultado) = resultado.flatten() {
            mostrar_resultado(hwnd, &entrada, resultado);
        }
        com_app(|app| app.teste = None);
        // Uma porta sem cadastro pode estar esperando a pergunta.
        _ = PostMessageW(Some(hwnd), WM_LEITURA, WPARAM(0), LPARAM(0));
    }
}

/// Título, texto e quanto do prazo passou, de 0 a 100. `None` se o teste acabou.
fn andamento(app: &mut App) -> Option<(String, String, usize)> {
    let t = textos();
    let teste = app.teste.as_ref().filter(|teste| teste.resultado.is_none())?;
    let entrada = app.entradas.iter().find(|e| e.id == teste.entrada)?;
    let nome = nome_e_local(entrada);
    let (titulo, mut texto, passou) = match teste.desde {
        Some(desde) => {
            let passou = SystemTime::now().duration_since(desde).unwrap_or_default();
            let parte = (passou.as_millis() * 100 / PRAZO.as_millis()).min(100) as usize;
            (t.plugar, t.plugar_texto.to_string(), parte)
        }
        None => {
            // O teclado pode estar em um hub ligado nesta entrada.
            let portas = app.leitura.iter().flat_map(|l| &l.portas);
            let fixo = teclado_ou_mouse(
                portas.filter(|p| entrada.portas.iter().any(|e| *e == p.local || atras_de(&p.local, e))),
            );
            let texto = match fixo {
                Some(i) => format!("{}\n\n{}", t.tirar_fixo.replace("{fixo}", t.fixo[i]), t.tirar_texto),
                None => t.tirar_texto.to_string(),
            };
            (t.tirar, texto, 0)
        }
    };
    if app.erro_de_leitura || da_entrada(entrada, app.leitura.as_ref()).status().is_none() {
        texto += &format!("\n\n{}", t.erro_usb);
    }
    Some((titulo.replace("{nome}", &nome), texto, passou))
}

/// Fica aberto até sair o resultado ou a pessoa cancelar.
unsafe fn esperar_teste(hwnd: HWND) {
    let t = textos();
    let Some((titulo, texto, _)) = com_app(andamento).flatten() else { return };
    let (janela, cancelar) = (HSTRING::from(t.titulo), HSTRING::from(t.cancelar));
    let (titulo_w, texto_w) = (HSTRING::from(&titulo), HSTRING::from(&texto));
    let mostrado = RefCell::new((titulo, texto));
    let botao = TASKDIALOG_BUTTON { nButtonID: IDCANCEL.0, pszButtonText: PCWSTR(cancelar.as_ptr()) };
    let config = TASKDIALOGCONFIG {
        cbSize: size_of::<TASKDIALOGCONFIG>() as u32,
        hwndParent: hwnd,
        dwFlags: TDF_ALLOW_DIALOG_CANCELLATION
            | TDF_POSITION_RELATIVE_TO_WINDOW
            | TDF_CALLBACK_TIMER
            | TDF_SHOW_PROGRESS_BAR,
        pszWindowTitle: PCWSTR(janela.as_ptr()),
        pszMainInstruction: PCWSTR(titulo_w.as_ptr()),
        pszContent: PCWSTR(texto_w.as_ptr()),
        cButtons: 1,
        pButtons: &botao,
        pfCallback: Some(proc_teste),
        lpCallbackData: &raw const mostrado as isize,
        ..Default::default()
    };
    _ = unsafe { TaskDialogIndirect(&config, None, None, None) };
}

/// O TaskDialog chama a cada 200 ms. `mostrado` é o título e o texto que já estão na tela.
unsafe extern "system" fn proc_teste(
    hwnd: HWND,
    aviso: TASKDIALOG_NOTIFICATIONS,
    _: WPARAM,
    _: LPARAM,
    mostrado: isize,
) -> HRESULT {
    if aviso != TDN_TIMER {
        return S_OK;
    }
    unsafe {
        let mandar = |msg: TASKDIALOG_MESSAGES, wparam: usize, lparam: isize| {
            SendMessageW(hwnd, msg.0 as u32, Some(WPARAM(wparam)), Some(LPARAM(lparam)));
        };
        let Some((titulo, texto, passou)) = com_app(andamento).flatten() else {
            mandar(TDM_CLICK_BUTTON, IDCANCEL.0 as usize, 0);
            return S_OK;
        };
        mandar(TDM_SET_PROGRESS_BAR_POS, passou, 0);
        let mostrado = &*(mostrado as *const RefCell<(String, String)>);
        let antes = mostrado.replace((titulo.clone(), texto.clone()));
        for (elemento, antes, novo) in [(TDE_MAIN_INSTRUCTION, antes.0, titulo), (TDE_CONTENT, antes.1, texto)] {
            if antes != novo {
                let novo = HSTRING::from(novo);
                mandar(TDM_SET_ELEMENT_TEXT, elemento.0 as usize, novo.as_ptr() as isize);
            }
        }
    }
    S_OK
}

unsafe fn mostrar_resultado(hwnd: HWND, entrada: &Entrada, resultado: ResultadoDoTeste) {
    let t = textos();
    let nome = nome_e_local(entrada);
    let mut partes: Vec<String> = vec![];
    let (icone, titulo) = match resultado {
        ResultadoDoTeste::Cancelou => return,
        ResultadoDoTeste::Funcionou { dispositivo, reduzida } => {
            let registro = Registro {
                horario: SystemTime::now(),
                entrada: entrada.id,
                tipo: Tipo::Conectou { reduzida },
                dispositivo,
                origem: Origem::Lido,
            };
            let titulo = com_app(|app| {
                if reduzida {
                    partes.push(conselho(app, entrada, t.reduzida, t.trocar));
                }
                texto_registro(app, &registro)
            });
            (TD_INFORMATION_ICON, titulo.unwrap_or_default())
        }
        ResultadoDoTeste::Falhou(_) | ResultadoDoTeste::NaoReagiu(_) => {
            let resposta = unsafe { perguntar_dispositivo(hwnd, &nome) };
            let falha = com_app(|app| {
                let (falha, gravar) = responder(app.espera.take()?, resposta);
                gravar.into_iter().for_each(|r| registrar(app, r));
                falha.map(|r| (texto_registro(app, &r), r))
            });
            unsafe { atualizar(hwnd) };
            match falha.flatten() {
                None => {
                    partes.push(t.nao_testada_texto.to_string());
                    (TD_INFORMATION_ICON, t.nao_testada.replace("{nome}", &nome))
                }
                Some((texto, falha)) if falha.tipo == Tipo::NaoReagiu => {
                    partes.push(t.nao_reagiu_texto.to_string());
                    (TD_WARNING_ICON, if falha.dispositivo.vid == 0 { t.nao_reagiu_titulo.to_string() } else { texto })
                }
                Some((texto, falha)) => {
                    if falha.dispositivo.vid != 0 {
                        partes.push(t.pode_ser.to_string());
                    }
                    (TD_WARNING_ICON, texto)
                }
            }
        }
        ResultadoDoTeste::Impedida(status) => {
            partes.push(t.impedida_texto.to_string());
            (TD_WARNING_ICON, t.status[status as usize].to_string())
        }
        ResultadoDoTeste::OutraEntrada(id) => {
            let outra = com_app(|app| app.entradas.iter().find(|e| e.id == id).map(nome_e_local)).flatten();
            let texto = t.outra_entrada_texto.replace("{nome}", &nome).replace("{outra}", &outra.unwrap_or_default());
            partes.push(texto);
            (TD_INFORMATION_ICON, t.outra_entrada.to_string())
        }
        ResultadoDoTeste::SemCadastro(porta) => {
            // O resultado promete a pergunta, mesmo que a pessoa já tenha dito "Agora não".
            com_app(|app| {
                app.ignoradas.retain(|i| *i != porta);
                if !app.fila.contains(&porta) {
                    app.fila.push_back(porta);
                }
            });
            partes.push(t.porta_sem_cadastro_texto.replace("{nome}", &nome));
            (TD_INFORMATION_ICON, t.porta_sem_cadastro.to_string())
        }
    };
    partes.extend(com_app(|app| veredito(app, entrada.id)).flatten());
    unsafe {
        // Plugar o pendrive pode ter aberto o Explorer por cima.
        _ = SetForegroundWindow(hwnd);
        perguntar(hwnd, icone, &titulo, &partes.join("\n\n"), &[]);
    }
}

/// Qual dispositivo foi plugado no teste? Se nada reagiu, pergunta sempre, e Esc é "Não pluguei
/// nada". Se falhou, Esc é "Não sei", e não pergunta se o Windows já identificou o dispositivo,
/// nem se ainda não há dispositivo para listar.
unsafe fn perguntar_dispositivo(hwnd: HWND, entrada: &str) -> Resposta {
    let t = textos();
    let pergunta = com_app(|app| {
        let pendente = app.espera.as_ref()?.first()?;
        let nao_reagiu = pendente.tipo == Tipo::NaoReagiu;
        if pendente.dispositivo.vid != 0 {
            return None;
        }
        let mut dispositivos = ja_funcionaram(&app.historico);
        for d in &mut dispositivos {
            d.nome = Some(nome_dispositivo(app, d));
        }
        let mesmo_nome = |d: &Dispositivo| dispositivos.iter().filter(|o| o.nome == d.nome).count() > 1;
        let nomes: Vec<String> = dispositivos
            .iter()
            .map(|d| {
                let nome = d.nome.clone().unwrap_or_default();
                if mesmo_nome(d) { format!("{nome} [{:04X}:{:04X}]", d.vid, d.pid) } else { nome }
            })
            .collect();
        (nao_reagiu || !dispositivos.is_empty()).then_some((nao_reagiu, dispositivos, nomes))
    });
    let Some((nao_reagiu, dispositivos, nomes)) = pergunta.flatten() else { return Resposta::NaoSei };
    // A primeira opção já vem marcada e vale também para o Esc.
    let mut opcoes = vec![(t.nao_sei.to_string(), Resposta::NaoSei), (t.outro.to_string(), Resposta::NaoSei)];
    if nao_reagiu {
        opcoes.insert(0, (t.nao_pluguei.to_string(), Resposta::NaoPluguei));
    }
    opcoes.extend(nomes.into_iter().zip(dispositivos.into_iter().map(Resposta::Dispositivo)));
    let (itens, mut respostas): (Vec<String>, Vec<Resposta>) = opcoes.into_iter().unzip();
    let (titulo, texto) = if nao_reagiu {
        (t.algo_plugado, t.algo_plugado_texto)
    } else {
        (t.qual_dispositivo, t.qual_dispositivo_texto)
    };
    let mut escolha = Escolha {
        titulo: titulo.to_string(),
        texto: texto.replace("{nome}", entrada),
        itens,
        escolhido: 0,
        botao: t.continuar,
    };
    let escolhido = if unsafe { escolha.abrir(hwnd) } { escolha.escolhido } else { 0 };
    respostas.swap_remove(escolhido)
}

/// Texto, lista e um botão.
struct Escolha {
    titulo: String,
    texto: String,
    itens: Vec<String>,
    escolhido: usize,
    botao: &'static str,
}

impl Escolha {
    /// Falso se a pessoa fechou com Esc ou o X.
    unsafe fn abrir(&mut self, dono: HWND) -> bool {
        unsafe {
            let instancia = GetModuleHandleW(None).map(Into::into).ok();
            let dados = LPARAM(self as *mut Escolha as isize);
            DialogBoxParamW(instancia, recurso(ESCOLHA), Some(dono), Some(proc_escolha), dados) == IDOK.0 as isize
        }
    }
}

unsafe extern "system" fn proc_escolha(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> isize {
    unsafe {
        match msg {
            WM_INITDIALOG => {
                SetWindowLongPtrW(hwnd, DWLP_USER, lparam.0);
                let e = &*(lparam.0 as *const Escolha);
                _ = SetWindowTextW(hwnd, &HSTRING::from(&e.titulo));
                _ = SetDlgItemTextW(hwnd, ID_TEXTO, &HSTRING::from(&e.texto));
                _ = SetDlgItemTextW(hwnd, IDOK.0, &HSTRING::from(e.botao));
                for item in &e.itens {
                    let item = HSTRING::from(item);
                    SendDlgItemMessageW(hwnd, ID_ITENS, LB_ADDSTRING, WPARAM(0), LPARAM(item.as_ptr() as isize));
                }
                SendDlgItemMessageW(hwnd, ID_ITENS, LB_SETCURSEL, WPARAM(e.escolhido), LPARAM(0));
                // ponytail: 7 px por letra, em média; medir o texto se a rolagem lateral sobrar demais.
                let letras = e.itens.iter().map(|i| i.chars().count()).max().unwrap_or(0);
                let largura = letras * 7 * GetDpiForWindow(hwnd) as usize / 96;
                SendDlgItemMessageW(hwnd, ID_ITENS, LB_SETHORIZONTALEXTENT, WPARAM(largura), LPARAM(0));
                _ = SetForegroundWindow(hwnd);
                1
            }
            WM_COMMAND if (wparam.0 & 0xFFFF) as i32 == IDOK.0 => {
                let e = &mut *(GetWindowLongPtrW(hwnd, DWLP_USER) as *mut Escolha);
                let escolhido = SendDlgItemMessageW(hwnd, ID_ITENS, LB_GETCURSEL, WPARAM(0), LPARAM(0)).0;
                e.escolhido = usize::try_from(escolhido).unwrap_or(0);
                _ = EndDialog(hwnd, IDOK.0 as isize);
                1
            }
            WM_COMMAND if (wparam.0 & 0xFFFF) as i32 == IDCANCEL.0 => {
                _ = EndDialog(hwnd, IDCANCEL.0 as isize);
                1
            }
            _ => 0,
        }
    }
}

struct Formulario {
    titulo: &'static str,
    detalhe: String,
    nome: String,
    /// Índice em `LOCAIS`.
    local: usize,
    usb_c: bool,
    /// Texto do botão que fecha sem salvar.
    cancelar: &'static str,
}

impl Formulario {
    /// Falso se a pessoa fechou sem salvar.
    unsafe fn abrir(&mut self, dono: HWND) -> bool {
        unsafe {
            let instancia = GetModuleHandleW(None).map(Into::into).ok();
            let dados = LPARAM(self as *mut Formulario as isize);
            DialogBoxParamW(instancia, recurso(FORMULARIO), Some(dono), Some(proc_formulario), dados) == IDOK.0 as isize
        }
    }
}

unsafe extern "system" fn proc_formulario(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> isize {
    unsafe {
        let t = textos();
        match msg {
            WM_INITDIALOG => {
                SetWindowLongPtrW(hwnd, DWLP_USER, lparam.0);
                let f = &*(lparam.0 as *const Formulario);
                _ = SetWindowTextW(hwnd, &HSTRING::from(f.titulo));
                for (id, texto) in [
                    (ID_DETALHE, f.detalhe.as_str()),
                    (ID_ROTULO_NOME, t.nome),
                    (ID_NOME, &f.nome),
                    (ID_ROTULO_LOCAL, t.local),
                    (ID_USB_C, t.usb_c),
                    (IDOK.0, t.salvar),
                    (IDCANCEL.0, f.cancelar),
                ] {
                    _ = SetDlgItemTextW(hwnd, id, &HSTRING::from(texto));
                }
                let exemplo = HSTRING::from(t.nome_exemplo);
                SendDlgItemMessageW(hwnd, ID_NOME, EM_SETCUEBANNER, WPARAM(1), LPARAM(exemplo.as_ptr() as isize));
                SendDlgItemMessageW(hwnd, ID_NOME, EM_LIMITTEXT, WPARAM(60), LPARAM(0));
                for local in t.locais {
                    let local = HSTRING::from(local);
                    SendDlgItemMessageW(hwnd, ID_LOCAL, CB_ADDSTRING, WPARAM(0), LPARAM(local.as_ptr() as isize));
                }
                SendDlgItemMessageW(hwnd, ID_LOCAL, CB_SETCURSEL, WPARAM(f.local), LPARAM(0));
                _ = CheckDlgButton(hwnd, ID_USB_C, if f.usb_c { BST_CHECKED } else { BST_UNCHECKED });
                // Plugar o pendrive pode ter aberto o Explorer por cima.
                _ = SetForegroundWindow(hwnd);
                1
            }
            WM_COMMAND if (wparam.0 & 0xFFFF) as i32 == IDOK.0 => {
                let mut nome = [0u16; 64];
                let n = GetDlgItemTextW(hwnd, ID_NOME, &mut nome) as usize;
                let nome = String::from_utf16_lossy(&nome[..n]).trim().to_string();
                if nome.is_empty() {
                    perguntar(hwnd, TD_INFORMATION_ICON, t.falta_nome, "", &[]);
                    if let Ok(campo) = GetDlgItem(Some(hwnd), ID_NOME) {
                        SendMessageW(hwnd, WM_NEXTDLGCTL, Some(WPARAM(campo.0 as usize)), Some(LPARAM(1)));
                    }
                    return 1;
                }
                let f = &mut *(GetWindowLongPtrW(hwnd, DWLP_USER) as *mut Formulario);
                f.nome = nome;
                let local = SendDlgItemMessageW(hwnd, ID_LOCAL, CB_GETCURSEL, WPARAM(0), LPARAM(0)).0;
                f.local = usize::try_from(local).unwrap_or(0).min(LOCAIS.len() - 1);
                f.usb_c = IsDlgButtonChecked(hwnd, ID_USB_C) == BST_CHECKED.0;
                _ = EndDialog(hwnd, IDOK.0 as isize);
                1
            }
            // Pular, Agora não, Cancelar, Esc e o X.
            WM_COMMAND if (wparam.0 & 0xFFFF) as i32 == IDCANCEL.0 => {
                _ = EndDialog(hwnd, IDCANCEL.0 as isize);
                1
            }
            _ => 0,
        }
    }
}

unsafe fn atualizar(hwnd: HWND) {
    let Some((antes, tela)) = com_app(|app| {
        let tela = montar_tela(app);
        (std::mem::replace(&mut app.tela, tela.clone()), tela)
    }) else {
        return;
    };
    unsafe {
        if tela.aviso != antes.aviso {
            _ = SetDlgItemTextW(hwnd, ID_AVISO, &HSTRING::from(&tela.aviso));
            arrumar(hwnd);
        }
        if tela.caixa != antes.caixa {
            mostrar_caixa(hwnd, antes.caixa.as_ref(), tela.caixa.as_ref());
        }
        if tela.botao != antes.botao {
            _ = SetDlgItemTextW(hwnd, ID_CADASTRAR, &HSTRING::from(tela.botao));
        }
        let chaves = |t: &Tela| t.linhas.iter().map(|l| (l.id, l.grupo)).collect::<Vec<_>>();
        let refazer = chaves(&tela) != chaves(&antes);
        let marcada = usize::try_from(linha_selecionada(hwnd)).ok().and_then(|i| antes.linhas.get(i)).map(|l| l.id);
        if refazer {
            lista(hwnd, LVM_DELETEALLITEMS, 0, 0);
        }
        for (i, linha) in tela.linhas.iter().enumerate() {
            if refazer {
                let item =
                    LVITEMW { mask: LVIF_GROUPID, iItem: i as i32, iGroupId: linha.grupo as i32, ..Default::default() };
                lista(hwnd, LVM_INSERTITEMW, 0, &raw const item as isize);
            }
            for (j, texto) in linha.colunas.iter().enumerate() {
                if refazer || *texto != antes.linhas[i].colunas[j] {
                    let texto = HSTRING::from(texto);
                    let item =
                        LVITEMW { iSubItem: j as i32, pszText: PWSTR(texto.as_ptr() as *mut _), ..Default::default() };
                    lista(hwnd, LVM_SETITEMTEXTW, i, &raw const item as isize);
                }
            }
        }
        // Refazer a lista perde a seleção.
        if refazer && let Some(i) = tela.linhas.iter().position(|l| Some(l.id) == marcada) {
            marcar_linha(hwnd, i);
        }
        ligar_botoes(hwnd);
    }
}

fn montar_tela(app: &App) -> Tela {
    let t = textos();
    let aviso = if app.bloqueado {
        "" // a caixa já diz tudo, e o convite não vale
    } else if app.cadastrando {
        t.plugue
    } else if app.entradas.is_empty() {
        t.convite
    } else {
        t.normal
    }
    .to_string();
    let mut erros = vec![];
    if app.bloqueado {
        erros.push([t.erro_cadastro, t.erro_cadastro_texto]);
    }
    if app.erro_de_leitura {
        erros.push(t.erro_leitura);
    } else if app.leitura.as_ref().is_some_and(|l| !l.erros.is_empty()) {
        erros.push(t.erro_hub);
    }
    if app.erro_historico {
        erros.push(t.erro_historico);
    }
    let caixa = if let [[titulo, texto], outros @ ..] = &erros[..] {
        let outros: String = outros.iter().map(|[titulo, texto]| format!("\n{titulo}. {texto}")).collect();
        Some(Caixa { titulo, texto: format!("{texto}{outros}"), dica: None })
    } else {
        let reduzida = |e: &Entrada| !app.cadastrando && da_entrada(e, app.leitura.as_ref()).reduzida();
        dica(&app.entradas, reduzida, &app.conexoes, &app.dispensadas).map(|e| Caixa {
            titulo: t.dica_titulo,
            texto: conselho(app, e, t.dica, t.dica_trocar),
            dica: Some(e.id),
        })
    };
    let linhas = app.entradas.iter().map(|e| {
        let fisica = da_entrada(e, app.leitura.as_ref());
        let agora = if app.leitura.is_none() { t.lendo.to_string() } else { texto_agora(&fisica) };
        Linha {
            id: e.id,
            grupo: e.local as usize,
            colunas: [e.nome.clone(), texto_tipo(fisica.versao(), e.usb_c), agora, ultimo_resultado(app, e.id)],
        }
    });
    let mut linhas: Vec<Linha> = linhas.collect();
    linhas.sort_by(|a, b| a.grupo.cmp(&b.grupo).then_with(|| comparar_nomes(&a.colunas[0], &b.colunas[0])));
    Tela { aviso, caixa, botao: if app.cadastrando { t.concluir } else { t.cadastrar }, linhas }
}

/// Na ordem do idioma da pessoa, com "2" antes de "10".
fn comparar_nomes(a: &str, b: &str) -> std::cmp::Ordering {
    let (a, b) = (HSTRING::from(a), HSTRING::from(b));
    let regras = NORM_IGNORECASE | SORT_DIGITSASNUMBERS;
    // 1, 2 e 3: antes, igual e depois.
    unsafe { CompareStringEx(PCWSTR::null(), regras, &a, &b, None, None, None) }.0.cmp(&2)
}

/// Provável defeito ou instável, se for o caso.
fn veredito(app: &App, entrada: u64) -> Option<String> {
    let (t, agora) = (textos(), SystemTime::now());
    if provavel_defeito(entrada, &app.historico, agora) {
        return Some(t.defeito.to_string());
    }
    instavel(entrada, &app.historico, agora).map(|n| t.instavel.replace("{n}", &n.to_string()))
}

fn ultimo_resultado(app: &App, entrada: u64) -> String {
    veredito(app, entrada).unwrap_or_else(|| {
        let e_resultado = |r: &&Registro| {
            r.entrada == entrada && matches!(r.tipo, Tipo::Conectou { .. } | Tipo::Falhou { .. } | Tipo::NaoReagiu)
        };
        let ultimo = app.historico.iter().rev().find(e_resultado);
        ultimo.map_or(textos().sem_teste.to_string(), |r| texto_registro(app, r))
    })
}

fn texto_registro(app: &App, r: &Registro) -> String {
    let t = textos();
    let identificado = r.dispositivo.vid != 0;
    let modelo = match r.tipo {
        Tipo::Conectou { reduzida: false } => t.funcionou,
        Tipo::Conectou { reduzida: true } => t.funcionou_reduzida,
        Tipo::Falhou { .. } if identificado => t.falhou,
        Tipo::Falhou { .. } => t.falhou_sem_nome,
        Tipo::NaoReagiu if identificado => t.nao_reagiu_com,
        Tipo::NaoReagiu => t.nao_reagiu,
        Tipo::Desconectou => t.desconectou,
        Tipo::QuedaRapida => t.queda,
    };
    modelo.replace("{data}", &data(r.horario)).replace("{dispositivo}", &nome_dispositivo(app, &r.dispositivo))
}

/// O nome pode chegar ao Windows depois da conexão: procura também na leitura e no histórico.
fn nome_dispositivo(app: &App, d: &Dispositivo) -> String {
    if d.vid == 0 {
        return d.nome.clone().unwrap_or(textos().sem_identificacao.to_string());
    }
    let na_leitura = || {
        let mut portas = app.leitura.iter().flat_map(|l| &l.portas);
        portas.find_map(|p| match &p.conexao {
            Ok(c) if (c.vid, c.pid) == (d.vid, d.pid) => p.dispositivo.clone(),
            _ => None,
        })
    };
    let no_historico =
        || app.historico.iter().rev().filter(|r| r.dispositivo.mesmo(d)).find_map(|r| r.dispositivo.nome.clone());
    d.nome.clone().or_else(na_leitura).or_else(no_historico).unwrap_or_else(|| format!("{:04X}:{:04X}", d.vid, d.pid))
}

/// Data curta e hora, no fuso e no formato do Windows.
fn data(horario: SystemTime) -> String {
    // FILETIME: intervalos de 100 ns desde 1601.
    let desde_1970 = horario.duration_since(UNIX_EPOCH).unwrap_or_default().as_millis() as u64;
    let desde_1601 = desde_1970 * 10_000 + 116_444_736_000_000_000;
    let arquivo = FILETIME { dwLowDateTime: desde_1601 as u32, dwHighDateTime: (desde_1601 >> 32) as u32 };
    let (mut utc, mut local) = (SYSTEMTIME::default(), SYSTEMTIME::default());
    let (mut dia, mut hora) = ([0u16; 80], [0u16; 80]);
    unsafe {
        _ = FileTimeToSystemTime(&arquivo, &mut utc);
        _ = SystemTimeToTzSpecificLocalTime(None, &utc, &mut local);
        let usuario = PCWSTR::null();
        GetDateFormatEx(usuario, DATE_SHORTDATE, Some(&local), PCWSTR::null(), Some(&mut dia), PCWSTR::null());
        GetTimeFormatEx(usuario, TIME_NOSECONDS, Some(&local), PCWSTR::null(), Some(&mut hora));
    }
    let texto = |t: &[u16]| String::from_utf16_lossy(t.split(|c| *c == 0).next().unwrap_or_default());
    format!("{} {}", texto(&dia), texto(&hora))
}

/// O que fazer com um dispositivo 3.x ligado em velocidade 2.0 nesta entrada.
fn conselho(app: &App, entrada: &Entrada, inicio: &str, trocar: &str) -> String {
    let t = textos();
    let fisica = |e: &Entrada| da_entrada(e, app.leitura.as_ref());
    let inicio = inicio.replace("{nome}", &nome_e_local(entrada));
    if fisica(entrada).versao() == Some("3.x") && !reduzida_de_novo(entrada.id, &app.historico) {
        return inicio + t.replugar;
    }
    let agora = SystemTime::now();
    let livre = |e: &&Entrada| {
        let outra = fisica(e);
        e.id != entrada.id
            && outra.versao() == Some("3.x")
            && outra.status() == Some(0)
            && !provavel_defeito(e.id, &app.historico, agora)
    };
    // Três bastam, e cabem na caixa acima da lista.
    let livres: Vec<String> = app.entradas.iter().filter(livre).take(3).map(nome_e_local).collect();
    if livres.is_empty() { inicio + t.sem_livre } else { inicio + &trocar.replace("{livres}", &livres.join(", ")) }
}

fn texto_tipo(versao: Option<&str>, usb_c: bool) -> String {
    let conector = if usb_c { "USB-C" } else { "USB" };
    versao.map_or(conector.to_string(), |v| format!("{conector} {v}"))
}

fn texto_agora(fisica: &portas::Entrada) -> String {
    let t = textos();
    let Some(status) = fisica.status() else { return t.nao_encontrada.to_string() };
    let nome = fisica.portas.iter().find_map(|p| p.dispositivo.clone());
    match (status, nome) {
        (1, Some(nome)) => nome,
        _ => usize::try_from(status).ok().and_then(|s| t.status.get(s)).map_or(format!("Status {status}"), |s| s.to_string()),
    }
}

/// Sem botões, mostra só o OK. Esc e o X devolvem IDCANCEL.
unsafe fn perguntar(
    dono: HWND,
    icone: PCWSTR,
    titulo: &str,
    texto: &str,
    botoes: &[(MESSAGEBOX_RESULT, &str)],
) -> MESSAGEBOX_RESULT {
    unsafe { perguntar_com(dono, icone, titulo, texto, botoes, 0, TASKDIALOG_FLAGS::default()) }
}

/// `padrao` é o ID do botão que responde ao Enter; 0 é o primeiro.
unsafe fn perguntar_com(
    dono: HWND,
    icone: PCWSTR,
    titulo: &str,
    texto: &str,
    botoes: &[(MESSAGEBOX_RESULT, &str)],
    padrao: i32,
    opcoes: TASKDIALOG_FLAGS,
) -> MESSAGEBOX_RESULT {
    let (janela, titulo, texto) = (HSTRING::from(textos().titulo), HSTRING::from(titulo), HSTRING::from(texto));
    let rotulos: Vec<HSTRING> = botoes.iter().map(|(_, r)| HSTRING::from(*r)).collect();
    let botoes: Vec<TASKDIALOG_BUTTON> = botoes
        .iter()
        .zip(&rotulos)
        .map(|((id, _), r)| TASKDIALOG_BUTTON { nButtonID: id.0, pszButtonText: PCWSTR(r.as_ptr()) })
        .collect();
    let config = TASKDIALOGCONFIG {
        cbSize: size_of::<TASKDIALOGCONFIG>() as u32,
        hwndParent: dono,
        dwFlags: TDF_ALLOW_DIALOG_CANCELLATION | TDF_POSITION_RELATIVE_TO_WINDOW | opcoes,
        pszWindowTitle: PCWSTR(janela.as_ptr()),
        Anonymous1: TASKDIALOGCONFIG_0 { pszMainIcon: icone },
        pszMainInstruction: PCWSTR(titulo.as_ptr()),
        pszContent: PCWSTR(texto.as_ptr()),
        cButtons: botoes.len() as u32,
        pButtons: botoes.as_ptr(),
        nDefaultButton: padrao,
        ..Default::default()
    };
    let mut escolha = IDCANCEL.0;
    _ = unsafe { TaskDialogIndirect(&config, Some(&mut escolha), None, None) };
    MESSAGEBOX_RESULT(escolha)
}

fn recurso(id: u16) -> PCWSTR {
    PCWSTR(id as usize as *const u16)
}

unsafe fn lista(hwnd: HWND, msg: u32, wparam: usize, lparam: isize) -> LRESULT {
    unsafe { SendDlgItemMessageW(hwnd, ID_LISTA, msg, WPARAM(wparam), LPARAM(lparam)) }
}
