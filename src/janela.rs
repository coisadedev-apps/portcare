//! Janela principal e cadastro guiado.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant, SystemTime};

use usb_portas::dados::{Entrada, Local, gravar_entradas, ler_entradas, novo_id};
use usb_portas::leitura::{self, Leitura};
use usb_portas::motor::{Motor, Tipo};
use usb_portas::portas::{self, Porta, juntar};
use windows::Win32::Foundation::*;
use windows::Win32::Globalization::GetUserDefaultUILanguage;
use windows::Win32::Graphics::Gdi::{COLOR_BTNFACE, GetSysColorBrush, InvalidateRect};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::*;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::EnableWindow;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, PCWSTR, PWSTR, Result, w};

const WM_LEITURA: u32 = WM_APP + 1; // a outra thread terminou uma leitura

// IDs de usb-portas.rc.
const JANELA: u16 = 100;
const ID_AVISO: i32 = 101;
const ID_LISTA: i32 = 102;
const ID_CADASTRAR: i32 = 103;
const ID_TESTAR: i32 = 104;
const FORMULARIO: u16 = 200;
const ID_DETALHE: i32 = 201;
const ID_ROTULO_NOME: i32 = 202;
const ID_NOME: i32 = 203;
const ID_ROTULO_LOCAL: i32 = 204;
const ID_LOCAL: i32 = 205;
const ID_USB_C: i32 = 206;

/// Na ordem de `Textos::locais`. O índice também é o ID do grupo na lista.
const LOCAIS: [Local; 4] = [Local::Frente, Local::Atras, Local::Lateral, Local::Outro];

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
    cadastro: Option<Cadastro>,
    tela: Tela,
}

/// Cadastro guiado em andamento.
#[derive(Default)]
struct Cadastro {
    motor: Motor,
    /// Portas que mudaram e ainda não foram mostradas à pessoa.
    fila: VecDeque<String>,
    /// Porta da pergunta aberta agora.
    atual: Option<String>,
}

/// O que a janela mostra. Só o que mudou é redesenhado, para o leitor de tela não repetir tudo.
#[derive(Clone, Default, PartialEq)]
struct Tela {
    aviso: String,
    botao: &'static str,
    linhas: Vec<Linha>,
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
    // Linha acima da lista.
    convite: &'static str,
    normal: &'static str,
    plugue: &'static str,
    bloqueado: &'static str,
    erro_usb: &'static str,
    erro_hub: &'static str,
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
    // Mensagens.
    falta_nome: &'static str,
    ja_cadastrada: &'static str,
    ja_cadastrada_texto: &'static str,
    erro_gravar: &'static str,
    linha_invalida: &'static str,
    linha_invalida_texto: &'static str,
    erro_cadastro: &'static str,
    erro_cadastro_texto: &'static str,
    erro_iniciar: &'static str,
}

const PT: Textos = Textos {
    titulo: "Entradas USB",
    colunas: ["Entrada", "Tipo", "Agora", "Último resultado"],
    locais: ["Frente", "Atrás", "Lateral", "Outro"],
    cadastrar: "&Cadastrar entradas",
    concluir: "&Concluir cadastro",
    testar: "&Testar entrada",
    convite: "Nenhuma entrada cadastrada ainda. Clique em \"Cadastrar entradas\" para dar um nome a cada entrada USB do \
        computador. Você só precisa de um pendrive.",
    normal: "Aqui aparecem só as entradas que você cadastrou.",
    plugue: "Plugue um pendrive em uma entrada e espere o app encontrar. Repita em cada uma. No fim, clique em \
        \"Concluir cadastro\".",
    bloqueado: "O cadastro não pôde ser lido. Para não perder o que já existe, nada será gravado. Feche o app e tente de novo.",
    erro_usb: "O Windows não deixou ler as entradas USB agora.",
    erro_hub: "Uma parte das entradas USB não pôde ser lida agora.",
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
    falta_nome: "Digite um nome para a entrada.",
    ja_cadastrada: "Esta entrada já está cadastrada",
    ja_cadastrada_texto: "Ela se chama {nome}. Plugue o pendrive em outra entrada para continuar.",
    erro_gravar: "Não foi possível salvar a entrada",
    linha_invalida: "Uma parte do cadastro estava danificada",
    linha_invalida_texto: "O que deu para ler está na lista. Uma cópia do arquivo original foi guardada em:\n{arquivo}",
    erro_cadastro: "Não foi possível ler o cadastro",
    erro_cadastro_texto: "Para não perder o que já existe, nada será gravado. Feche o app e tente de novo.",
    erro_iniciar: "O app não conseguiu iniciar.",
};

const EN: Textos = Textos {
    titulo: "USB ports",
    colunas: ["Port", "Type", "Now", "Last result"],
    locais: ["Front", "Back", "Side", "Other"],
    cadastrar: "&Add ports",
    concluir: "&Finish adding",
    testar: "&Test port",
    convite: "No ports added yet. Click \"Add ports\" to name each USB port on your computer. All you need is a flash drive.",
    normal: "Only the ports you added are shown here.",
    plugue: "Plug a flash drive into a port and wait for the app to find it. Repeat for each port. When you're done, click \
        \"Finish adding\".",
    bloqueado: "Your saved ports couldn't be read. To protect them, nothing will be saved. Close the app and try again.",
    erro_usb: "Windows couldn't read the USB ports just now.",
    erro_hub: "Some USB ports couldn't be read just now.",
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
    falta_nome: "Type a name for the port.",
    ja_cadastrada: "This port was already added",
    ja_cadastrada_texto: "It's called {nome}. Plug the flash drive into another port to continue.",
    erro_gravar: "Couldn't save the port",
    linha_invalida: "Some of your saved ports were damaged",
    linha_invalida_texto: "Everything that could be read is in the list. A copy of the original file was saved to:\n{arquivo}",
    erro_cadastro: "Couldn't read your saved ports",
    erro_cadastro_texto: "To protect them, nothing will be saved. Close the app and try again.",
    erro_iniciar: "The app couldn't start.",
};

// Português (idioma primário 0x16) se a interface do Windows estiver em português.
fn textos() -> &'static Textos {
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

unsafe fn rodar() -> Result<()> {
    unsafe {
        // Já está aberto? Traz a janela, ou a pergunta aberta sobre ela, para a frente.
        // ponytail: sem mutex; abrir duas vezes no mesmo milissegundo ainda cria duas cópias.
        if let Ok(outra) = FindWindowW(w!("UsbPortas"), PCWSTR::null()) {
            if IsIconic(outra).as_bool() {
                _ = ShowWindow(outra, SW_RESTORE);
            }
            _ = SetForegroundWindow(GetLastActivePopup(outra));
            return Ok(());
        }

        let t = textos();
        let local = std::env::var_os("LOCALAPPDATA").ok_or_else(|| windows::core::Error::new(E_FAIL, "LOCALAPPDATA"))?;
        let pasta = PathBuf::from(local).join("Coisa de Dev Apps").join("UsbPortas");
        let cadastro = ler_entradas(&pasta);

        let controles =
            INITCOMMONCONTROLSEX { dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32, dwICC: ICC_LISTVIEW_CLASSES };
        _ = InitCommonControlsEx(&controles);
        let instancia: HINSTANCE = GetModuleHandleW(None)?.into();
        // Classe própria só para a instância única achar a janela; o resto é de um diálogo comum.
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(proc_classe),
            cbWndExtra: DLGWINDOWEXTRA as i32,
            hInstance: instancia,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            hbrBackground: GetSysColorBrush(COLOR_BTNFACE),
            lpszClassName: w!("UsbPortas"),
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
        let vazio = entradas.is_empty();
        APP.set(Some(App {
            pasta,
            entradas,
            bloqueado: erro.is_some(),
            pedidos,
            resultados,
            leitura: None,
            erro_de_leitura: false,
            cadastro: None,
            tela: Tela::default(),
        }));
        atualizar(hwnd);
        _ = ShowWindow(hwnd, SW_SHOWNORMAL);
        if let Some(erro) = erro {
            if let Ok(botao) = GetDlgItem(Some(hwnd), ID_CADASTRAR) {
                _ = EnableWindow(botao, false);
            }
            let texto = format!("{}\n\n{erro}", t.erro_cadastro_texto);
            perguntar(hwnd, TD_ERROR_ICON, t.erro_cadastro, &texto, &[]);
        } else {
            if vazio && let Ok(botao) = GetDlgItem(Some(hwnd), ID_CADASTRAR) {
                SendMessageW(hwnd, WM_NEXTDLGCTL, Some(WPARAM(botao.0 as usize)), Some(LPARAM(1)));
            }
            if invalida {
                let texto = t.linha_invalida_texto.replace("{arquivo}", &bak.to_string_lossy());
                perguntar(hwnd, TD_WARNING_ICON, t.linha_invalida, &texto, &[]);
            }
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
            WM_SIZE => arrumar(hwnd),
            WM_GETMINMAXINFO => {
                let dpi = GetDpiForWindow(hwnd) as i32;
                (*(lparam.0 as *mut MINMAXINFO)).ptMinTrackSize = POINT { x: 480 * dpi / 96, y: 320 * dpi / 96 };
            }
            WM_DEVICECHANGE => {
                com_app(|app| app.pedidos.send(Pedido::Mudou));
                return 0; // a resposta padrão deixa o Windows seguir
            }
            WM_LEITURA => chegou_leitura(hwnd),
            WM_COMMAND if (wparam.0 & 0xFFFF) as i32 == ID_CADASTRAR => {
                if com_app(|app| app.cadastro.is_some()) == Some(true) {
                    concluir_cadastro(hwnd);
                } else {
                    iniciar_cadastro(hwnd);
                }
            }
            WM_CLOSE => _ = DestroyWindow(hwnd),
            WM_DESTROY => PostQuitMessage(0),
            _ => return 0,
        }
    }
    1
}

/// Textos, ícone, colunas e grupos: o que não muda depois de aberta.
unsafe fn montar(hwnd: HWND) {
    unsafe {
        let t = textos();
        _ = SetWindowTextW(hwnd, &HSTRING::from(t.titulo));
        _ = SetDlgItemTextW(hwnd, ID_TESTAR, &HSTRING::from(t.testar));
        for (tipo, cx, cy) in [(ICON_SMALL, SM_CXSMICON, SM_CYSMICON), (ICON_BIG, SM_CXICON, SM_CYICON)] {
            let instancia = GetModuleHandleW(None).map(Into::into).ok();
            let (cx, cy) = (GetSystemMetrics(cx), GetSystemMetrics(cy));
            if let Ok(icone) = LoadImageW(instancia, recurso(1), IMAGE_ICON, cx, cy, LR_SHARED) {
                SendMessageW(hwnd, WM_SETICON, Some(WPARAM(tipo as usize)), Some(LPARAM(icone.0 as isize)));
            }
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
        let (margem, aviso, botao) = (px(12), px(68), px(30));
        let largura = area.right - 2 * margem;
        let topo = margem + aviso;
        let base = area.bottom - margem - botao;
        let mover = |id, x, y, w, h| {
            if let Ok(controle) = GetDlgItem(Some(hwnd), id) {
                _ = SetWindowPos(controle, None, x, y, w, h, SWP_NOZORDER | SWP_NOACTIVATE);
                _ = InvalidateRect(Some(controle), None, true);
            }
        };
        mover(ID_AVISO, margem, margem, largura, aviso);
        mover(ID_LISTA, margem, topo, largura, (base - margem - topo).max(0));
        mover(ID_CADASTRAR, margem, base, px(160), botao);
        mover(ID_TESTAR, margem + px(168), base, px(130), botao);
        // Espaço para a barra de rolagem vertical.
        let util = largura - GetSystemMetrics(SM_CXVSCROLL) - px(6);
        for (i, parte) in [32, 14, 30, 24].into_iter().enumerate() {
            lista(hwnd, LVM_SETCOLUMNWIDTH, i, (util * parte / 100) as isize);
        }
    }
}

unsafe fn chegou_leitura(hwnd: HWND) {
    com_app(|app| {
        while let Ok((horario, resultado)) = app.resultados.try_recv() {
            app.erro_de_leitura = resultado.is_err();
            let Ok(leitura) = resultado else { continue };
            if let Some(cadastro) = &mut app.cadastro {
                for evento in cadastro.motor.comparar(horario, &leitura.portas, &app.entradas) {
                    // Uma falha também mostra qual é a entrada.
                    if matches!(evento.tipo, Tipo::Conectou { .. } | Tipo::Falhou { .. })
                        && cadastro.atual.as_ref() != Some(&evento.porta)
                        && !cadastro.fila.contains(&evento.porta)
                    {
                        cadastro.fila.push_back(evento.porta);
                    }
                }
            }
            app.leitura = Some(leitura);
        }
    });
    unsafe { atualizar(hwnd) };

    // As leituras continuam chegando com a pergunta aberta: só uma por vez.
    let proxima = || {
        com_app(|app| {
            let cadastro = app.cadastro.as_mut().filter(|c| c.atual.is_none())?;
            cadastro.atual = cadastro.fila.pop_front();
            cadastro.atual.clone()
        })
        .flatten()
    };
    while let Some(porta) = proxima() {
        unsafe { cadastrar_porta(hwnd, &porta, None) };
        com_app(|app| {
            let (Some(cadastro), Some(leitura)) = (&mut app.cadastro, &app.leitura) else { return };
            cadastro.atual = None;
            // A outra metade da mesma entrada pode ter entrado na fila: já foi respondida.
            for fisica in juntar(&leitura.portas) {
                if fisica.portas.iter().any(|p| p.local == porta) {
                    cadastro.fila.retain(|f| !fisica.portas.iter().any(|p| p.local == *f));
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
        app.cadastro = Some(Cadastro::default());
        app.pedidos.send(Pedido::Continuo(true))
    });
    unsafe { atualizar(hwnd) };
}

unsafe fn concluir_cadastro(hwnd: HWND) {
    let fixas = com_app(|app| {
        app.cadastro = None;
        _ = app.pedidos.send(Pedido::Continuo(false));
        let Some(leitura) = &app.leitura else { return vec![] };
        // Teclado e mouse ficaram plugados: oferece a entrada deles, sem desconectar nada.
        juntar(&leitura.portas)
            .iter()
            .filter(|e| dona(&app.entradas, e).is_none())
            .filter_map(|e| {
                let fixo = match (e.portas.iter().any(|p| p.teclado), e.portas.iter().any(|p| p.mouse)) {
                    (true, true) => 2,
                    (false, true) => 1,
                    (true, false) => 0,
                    (false, false) => return None,
                };
                Some((e.id().to_string(), fixo))
            })
            .collect()
    });
    unsafe { atualizar(hwnd) };
    for (porta, fixo) in fixas.unwrap_or_default() {
        unsafe { cadastrar_porta(hwnd, &porta, Some(fixo)) };
    }
}

/// A entrada cadastrada que já tem alguma destas portas.
fn dona<'a>(entradas: &'a [Entrada], fisica: &portas::Entrada) -> Option<&'a Entrada> {
    entradas.iter().find(|e| fisica.portas.iter().any(|p| e.portas.contains(&p.local)))
}

/// Pede nome, local e USB-C da entrada desta porta e salva. `fixo` é o índice em `Textos::fixo`.
unsafe fn cadastrar_porta(hwnd: HWND, porta: &str, fixo: Option<usize>) {
    enum Achada {
        JaCadastrada(String),
        Nova(Formulario, Vec<String>),
    }
    let t = textos();
    let achada = com_app(|app| {
        // `None` se a porta sumiu, por exemplo com o hub dela.
        let fisicas = juntar(&app.leitura.as_ref()?.portas);
        let fisica = fisicas.iter().find(|e| e.portas.iter().any(|p| p.local == porta))?;
        if let Some(e) = dona(&app.entradas, fisica) {
            return Some(Achada::JaCadastrada(format!("\"{}\" ({})", e.nome, t.locais[e.local as usize])));
        }
        let mut detalhe = match fixo {
            Some(_) => t.fixo_texto,
            None => t.achei_texto,
        }
        .to_string();
        detalhe += &format!("\n\n{}{}", t.tipo, texto_tipo(fisica.versao(), false));
        if let Some(nome) = fisica.portas.iter().find_map(|p| p.dispositivo.as_ref()) {
            detalhe += &format!("\n{}{nome}", t.dispositivo);
        }
        let formulario = Formulario {
            titulo: fixo.map_or(t.achei, |i| t.fixo[i]),
            detalhe,
            nome: String::new(),
            local: 0,
            usb_c: fisica.usb_c(),
        };
        Some(Achada::Nova(formulario, fisica.portas.iter().map(|p| p.local.clone()).collect()))
    });
    match achada.flatten() {
        None => {}
        Some(Achada::JaCadastrada(nome)) => {
            let texto = t.ja_cadastrada_texto.replace("{nome}", &nome);
            unsafe { perguntar(hwnd, TD_INFORMATION_ICON, t.ja_cadastrada, &texto, &[]) };
        }
        Some(Achada::Nova(mut formulario, portas)) => {
            // Se a gravação falhar, o formulário volta com o que a pessoa digitou.
            while unsafe { formulario.abrir(hwnd) } {
                let gravou = com_app(|app| {
                    let mut entradas = app.entradas.clone();
                    entradas.push(Entrada {
                        id: novo_id(SystemTime::now(), &entradas),
                        nome: formulario.nome.clone(),
                        local: LOCAIS[formulario.local],
                        usb_c: formulario.usb_c,
                        portas: portas.clone(),
                    });
                    gravar_entradas(&app.pasta, &entradas).map(|_| app.entradas = entradas)
                });
                match gravou {
                    Some(Err(erro)) => unsafe {
                        perguntar(hwnd, TD_ERROR_ICON, t.erro_gravar, &erro.to_string(), &[]);
                    },
                    _ => break,
                }
            }
            unsafe { atualizar(hwnd) };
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
}

impl Formulario {
    /// Falso se a pessoa pulou.
    unsafe fn abrir(&mut self, dono: HWND) -> bool {
        unsafe {
            let instancia = GetModuleHandleW(None).map(Into::into).ok();
            let dados = LPARAM(self as *mut Formulario as isize);
            DialogBoxParamW(instancia, recurso(FORMULARIO), Some(dono), Some(proc_formulario), dados) == IDOK.0 as isize
        }
    }
}

unsafe extern "system" fn proc_formulario(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> isize {
    // Em 64 bits, o DWLP_USER do diálogo fica depois de dois ponteiros.
    const DWLP_USER: WINDOW_LONG_PTR_INDEX = WINDOW_LONG_PTR_INDEX(2 * size_of::<isize>() as i32);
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
                    (IDCANCEL.0, t.pular),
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
            // Pular, Esc e o X.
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
        }
        if tela.botao != antes.botao {
            _ = SetDlgItemTextW(hwnd, ID_CADASTRAR, &HSTRING::from(tela.botao));
        }
        let chaves = |t: &Tela| t.linhas.iter().map(|l| (l.id, l.grupo)).collect::<Vec<_>>();
        let refazer = chaves(&tela) != chaves(&antes);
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
    }
}

fn montar_tela(app: &App) -> Tela {
    let t = textos();
    let mut aviso = if app.bloqueado {
        t.bloqueado
    } else if app.cadastro.is_some() {
        t.plugue
    } else if app.entradas.is_empty() {
        t.convite
    } else {
        t.normal
    }
    .to_string();
    if app.erro_de_leitura {
        aviso += &format!("\n{}", t.erro_usb);
    } else if app.leitura.as_ref().is_some_and(|l| !l.erros.is_empty()) {
        aviso += &format!("\n{}", t.erro_hub);
    }
    let linhas = app.entradas.iter().map(|e| {
        let portas: Vec<&Porta> =
            app.leitura.iter().flat_map(|l| &l.portas).filter(|p| e.portas.contains(&p.local)).collect();
        let fisica = portas::Entrada { portas };
        let agora = if app.leitura.is_none() { t.lendo.to_string() } else { texto_agora(&fisica) };
        Linha {
            id: e.id,
            grupo: e.local as usize,
            // O histórico só começa a ser gravado na Tarefa 4.
            colunas: [e.nome.clone(), texto_tipo(fisica.versao(), e.usb_c), agora, t.sem_teste.to_string()],
        }
    });
    Tela { aviso, botao: if app.cadastro.is_some() { t.concluir } else { t.cadastrar }, linhas: linhas.collect() }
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
        dwFlags: TDF_ALLOW_DIALOG_CANCELLATION | TDF_POSITION_RELATIVE_TO_WINDOW,
        pszWindowTitle: PCWSTR(janela.as_ptr()),
        Anonymous1: TASKDIALOGCONFIG_0 { pszMainIcon: icone },
        pszMainInstruction: PCWSTR(titulo.as_ptr()),
        pszContent: PCWSTR(texto.as_ptr()),
        cButtons: botoes.len() as u32,
        pButtons: botoes.as_ptr(),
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
