//! Leitura dos hubs e portas USB pela API do Windows. Somente leitura.

use std::ffi::c_void;
use std::mem::size_of;

use windows::Win32::Devices::DeviceAndDriverInstallation::*;
use windows::Win32::Devices::Properties::*;
use windows::Win32::Devices::Usb::*;
use windows::Win32::Foundation::{CloseHandle, DEVPROPKEY, HANDLE};
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::IO::DeviceIoControl;
use windows::core::PCWSTR;

use crate::portas::{Conector, Conexao, Porta, VARIAS_COMPANHEIRAS, normalizar_hub, texto_status};

pub struct Leitura {
    pub portas: Vec<Porta>,
    /// Valores originais de cada hub, para `--bruto`.
    pub hubs: Vec<String>,
    /// Hubs que não puderam ser lidos.
    pub erros: Vec<String>,
}

// Estruturas da API com espaço para a parte de tamanho variável.
#[repr(C, packed(1))]
#[derive(Clone, Copy)]
struct ConexaoEx {
    info: USB_NODE_CONNECTION_INFORMATION_EX,
    pipes: [USB_PIPE_INFO; 30],
}

#[repr(C, packed(1))]
#[derive(Clone, Copy)]
struct ConectorEx {
    info: USB_PORT_CONNECTOR_PROPERTIES,
    resto_do_nome: [u16; 511],
}

struct Hub(HANDLE);

impl Drop for Hub {
    fn drop(&mut self) {
        unsafe { _ = CloseHandle(self.0) };
    }
}

impl Hub {
    fn abrir(link: &str) -> Result<Hub, String> {
        let link = utf16(link);
        // Acesso 0: basta para as consultas e não exige administrador.
        unsafe {
            CreateFileW(
                PCWSTR(link.as_ptr()),
                0,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                None,
                OPEN_EXISTING,
                FILE_FLAGS_AND_ATTRIBUTES(0),
                None,
            )
        }
        .map(Hub)
        .map_err(|e| e.to_string())
    }

    /// `T` deve ser uma das estruturas USB da API: `repr(C)` e válida com qualquer resposta do driver.
    fn consultar<T>(&self, codigo: u32, dados: &mut T) -> Result<(), String> {
        let ponteiro = dados as *mut T as *mut c_void;
        let tamanho = size_of::<T>() as u32;
        let mut lidos = 0;
        unsafe {
            DeviceIoControl(self.0, codigo, Some(ponteiro), tamanho, Some(ponteiro), tamanho, Some(&mut lidos), None)
        }
        .map_err(|e| e.to_string())
    }
}

pub fn ler() -> Result<Leitura, String> {
    let mut leitura = Leitura { portas: vec![], hubs: vec![], erros: vec![] };
    for link in listar_hubs()? {
        if let Err(erro) = ler_hub(&link, &mut leitura) {
            leitura.erros.push(format!("ERRO ao ler o hub {link}: {erro}"));
        }
    }
    Ok(leitura)
}

fn listar_hubs() -> Result<Vec<String>, String> {
    let classe = &GUID_DEVINTERFACE_USB_HUB;
    let presentes = CM_GET_DEVICE_INTERFACE_LIST_PRESENT;
    let mut tamanho = 0;
    let r = unsafe { CM_Get_Device_Interface_List_SizeW(&mut tamanho, classe, PCWSTR::null(), presentes) };
    if r != CR_SUCCESS {
        return Err(format!("não foi possível listar os hubs USB (CONFIGRET {})", r.0));
    }
    let mut lista = vec![0u16; tamanho as usize];
    let r = unsafe { CM_Get_Device_Interface_ListW(classe, PCWSTR::null(), &mut lista, presentes) };
    if r != CR_SUCCESS {
        return Err(format!("não foi possível listar os hubs USB (CONFIGRET {})", r.0));
    }
    Ok(textos(&lista))
}

fn ler_hub(link: &str, leitura: &mut Leitura) -> Result<(), String> {
    let hub = Hub::abrir(link)?;
    let mut no = USB_NODE_INFORMATION::default();
    hub.consultar(IOCTL_USB_GET_NODE_INFORMATION, &mut no)?;
    let info = unsafe { no.u.HubInformation };
    let total = info.HubDescriptor.bNumberOfPorts;

    let devnode = devnode_do_hub(link);
    // Sem o caminho físico, o link do hub é o melhor identificador que resta.
    let local = devnode
        .and_then(|d| propriedade(d, &DEVPKEY_Device_LocationPaths))
        .and_then(|p| textos(&p).into_iter().next())
        .unwrap_or_else(|| link.to_string());
    let filhos = devnode.map(dispositivos_do_hub).unwrap_or_default();

    leitura.hubs.push(format!("{link}\n    local={local} portas={total}"));

    for numero in 1..=u32::from(total) {
        let mut bruto = Vec::new();
        let conexao = ler_conexao(&hub, numero, &mut bruto);
        let (protocolos, flags) = match ler_protocolos(&hub, numero, &mut bruto) {
            Ok((protocolos, flags)) => (Ok(protocolos), Some(flags)),
            Err(erro) => (Err(erro), None),
        };
        let conector = ler_conector(&hub, link, numero, &mut bruto);
        let devnode = match &conexao {
            Ok(c) if c.status != 0 => filhos.iter().find(|(p, _)| *p == numero).map(|(_, d)| *d),
            _ => None,
        };
        let dispositivo = devnode.and_then(nome);
        // O que está atrás de um hub aparece nas portas do hub.
        let (teclado, mouse) = match (devnode, &conexao) {
            (Some(d), Ok(c)) if !c.hub => teclado_e_mouse(d),
            _ => (false, false),
        };
        leitura.portas.push(Porta {
            hub: normalizar_hub(link),
            numero,
            local: format!("{local}#USB({numero})"),
            conexao,
            protocolos,
            flags,
            conector,
            dispositivo,
            teclado,
            mouse,
            bruto,
        });
    }
    Ok(())
}

fn ler_conexao(hub: &Hub, numero: u32, bruto: &mut Vec<String>) -> Result<Conexao, String> {
    let mut dados: ConexaoEx = unsafe { std::mem::zeroed() };
    dados.info.ConnectionIndex = numero;
    let r = hub.consultar(IOCTL_USB_GET_NODE_CONNECTION_INFORMATION_EX, &mut dados);
    if let Err(erro) = r {
        bruto.push(format!("CONNECTION_INFORMATION_EX: ERRO {erro}"));
        return Err(erro);
    }
    let i = dados.info;
    let d = i.DeviceDescriptor;
    let status = i.ConnectionStatus.0;
    bruto.push(format!(
        "CONNECTION_INFORMATION_EX: ConnectionStatus={status} ({}) Speed={} DeviceIsHub={} DeviceAddress={} \
         NumberOfOpenPipes={} CurrentConfigurationValue={}",
        texto_status(status),
        i.Speed,
        i.DeviceIsHub,
        { i.DeviceAddress },
        { i.NumberOfOpenPipes },
        i.CurrentConfigurationValue,
    ));
    bruto.push(format!(
        "  DeviceDescriptor: bcdUSB=0x{:04X} idVendor=0x{:04X} idProduct=0x{:04X} bcdDevice=0x{:04X} \
         bDeviceClass=0x{:02X} bDeviceSubClass=0x{:02X} bDeviceProtocol=0x{:02X}",
        { d.bcdUSB },
        { d.idVendor },
        { d.idProduct },
        { d.bcdDevice },
        d.bDeviceClass,
        d.bDeviceSubClass,
        d.bDeviceProtocol,
    ));
    Ok(Conexao { status, vid: d.idVendor, pid: d.idProduct, hub: i.DeviceIsHub })
}

/// Protocolos da porta e `Flags`.
fn ler_protocolos(hub: &Hub, numero: u32, bruto: &mut Vec<String>) -> Result<(u32, u32), String> {
    let mut dados = USB_NODE_CONNECTION_INFORMATION_EX_V2 {
        ConnectionIndex: numero,
        Length: size_of::<USB_NODE_CONNECTION_INFORMATION_EX_V2>() as u32,
        // Na ida, diz que este programa conhece USB 3.0. Na volta, traz os protocolos da porta.
        SupportedUsbProtocols: USB_PROTOCOLS { ul: 4 },
        ..Default::default()
    };
    let r = hub.consultar(IOCTL_USB_GET_NODE_CONNECTION_INFORMATION_EX_V2, &mut dados);
    if let Err(erro) = r {
        bruto.push(format!("CONNECTION_INFORMATION_EX_V2: ERRO {erro}"));
        return Err(erro);
    }
    let (protocolos, flags) = unsafe { (dados.SupportedUsbProtocols.ul, dados.Flags.ul) };
    bruto.push(format!(
        "CONNECTION_INFORMATION_EX_V2: SupportedUsbProtocols=0x{protocolos:08X} Flags=0x{flags:08X}"
    ));
    Ok((protocolos, flags))
}

fn ler_conector(hub: &Hub, link: &str, numero: u32, bruto: &mut Vec<String>) -> Result<Conector, String> {
    let mut conector = Conector { propriedades: 0, companheiras: vec![] };
    // O limite só evita repetir para sempre se o driver responder errado.
    for indice in 0..8 {
        let mut dados: ConectorEx = unsafe { std::mem::zeroed() };
        dados.info.ConnectionIndex = numero;
        dados.info.CompanionIndex = indice;
        let r = hub.consultar(IOCTL_USB_GET_PORT_CONNECTOR_PROPERTIES, &mut dados);
        if let Err(erro) = r {
            bruto.push(format!("PORT_CONNECTOR_PROPERTIES[{indice}]: ERRO {erro}"));
            // Erro só depois da primeira resposta: acabaram as companheiras.
            if indice > 0 {
                break;
            }
            return Err(erro);
        }
        let propriedades = unsafe { dados.info.UsbPortProperties.ul };
        let companheira = u32::from(dados.info.CompanionPortNumber);
        let mut nome = { dados.info.CompanionHubSymbolicLinkName }.to_vec();
        nome.extend({ dados.resto_do_nome });
        let nome = textos(&nome).into_iter().next().unwrap_or_default();
        bruto.push(format!(
            "PORT_CONNECTOR_PROPERTIES[{indice}]: UsbPortProperties=0x{propriedades:08X} \
             CompanionPortNumber={companheira} CompanionHubSymbolicLinkName=\"{nome}\""
        ));
        conector.propriedades |= propriedades;
        if companheira == 0 {
            break;
        }
        // Sem nome de hub, a companheira está no mesmo hub.
        let hub_dela = if nome.is_empty() { link } else { &nome };
        conector.companheiras.push((normalizar_hub(hub_dela), companheira));
        if propriedades & VARIAS_COMPANHEIRAS == 0 {
            break;
        }
    }
    Ok(conector)
}

fn devnode_do_hub(link: &str) -> Option<u32> {
    let link = utf16(link);
    let mut tipo = DEVPROPTYPE::default();
    let mut id = vec![0u16; 512];
    let mut bytes = (id.len() * 2) as u32;
    let r = unsafe {
        CM_Get_Device_Interface_PropertyW(
            PCWSTR(link.as_ptr()),
            &DEVPKEY_Device_InstanceId,
            &mut tipo,
            Some(id.as_mut_ptr().cast()),
            &mut bytes,
            0,
        )
    };
    if r != CR_SUCCESS {
        return None;
    }
    let mut devnode = 0;
    let r = unsafe { CM_Locate_DevNodeW(&mut devnode, PCWSTR(id.as_ptr()), CM_LOCATE_DEVNODE_NORMAL) };
    (r == CR_SUCCESS).then_some(devnode)
}

/// Dispositivos ligados ao hub: (número da porta, devnode).
fn dispositivos_do_hub(hub: u32) -> Vec<(u32, u32)> {
    let com_porta = |d: u32| {
        // Em dispositivos USB, o endereço no barramento é o número da porta.
        let e = propriedade(d, &DEVPKEY_Device_Address).filter(|e| e.len() >= 2)?;
        Some((u32::from(e[0]) | u32::from(e[1]) << 16, d))
    };
    filhos(hub).into_iter().filter_map(com_porta).collect()
}

/// Procura teclado e mouse no dispositivo e em tudo que ele cria.
fn teclado_e_mouse(devnode: u32) -> (bool, bool) {
    let (mut teclado, mut mouse) = (false, false);
    let mut pilha = vec![devnode];
    while let Some(d) = pilha.pop() {
        // O nome da classe não muda com o idioma do Windows.
        let classe = propriedade(d, &DEVPKEY_Device_Class).and_then(|p| textos(&p).into_iter().next());
        match classe.as_deref() {
            Some("Keyboard") => teclado = true,
            Some("Mouse") => mouse = true,
            // Um teclado Bluetooth não está plugado na entrada.
            Some("Bluetooth") => continue,
            _ => {}
        }
        pilha.extend(filhos(d));
    }
    (teclado, mouse)
}

fn filhos(devnode: u32) -> Vec<u32> {
    let mut lista = Vec::new();
    let mut atual = 0;
    let mut r = unsafe { CM_Get_Child(&mut atual, devnode, 0) };
    while r == CR_SUCCESS {
        lista.push(atual);
        let mut proximo = 0;
        r = unsafe { CM_Get_Sibling(&mut proximo, atual, 0) };
        atual = proximo;
    }
    lista
}

fn nome(devnode: u32) -> Option<String> {
    [&DEVPKEY_Device_BusReportedDeviceDesc, &DEVPKEY_Device_FriendlyName, &DEVPKEY_Device_DeviceDesc]
        .into_iter()
        .filter_map(|chave| propriedade(devnode, chave))
        .filter_map(|p| textos(&p).into_iter().next())
        .map(|n| n.trim().to_string())
        .find(|n| !n.is_empty())
}

fn propriedade(devnode: u32, chave: &DEVPROPKEY) -> Option<Vec<u16>> {
    let mut tipo = DEVPROPTYPE::default();
    let mut dados = vec![0u16; 2048];
    let mut bytes = (dados.len() * 2) as u32;
    let r = unsafe {
        CM_Get_DevNode_PropertyW(devnode, chave, &mut tipo, Some(dados.as_mut_ptr().cast()), &mut bytes, 0)
    };
    dados.truncate(bytes as usize / 2);
    (r == CR_SUCCESS).then_some(dados)
}

fn utf16(texto: &str) -> Vec<u16> {
    texto.encode_utf16().chain([0]).collect()
}

/// Separa textos terminados em zero, até o primeiro vazio.
fn textos(dados: &[u16]) -> Vec<String> {
    dados.split(|c| *c == 0).take_while(|t| !t.is_empty()).map(String::from_utf16_lossy).collect()
}
