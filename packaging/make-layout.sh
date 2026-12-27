#!/usr/bin/env bash
# Monta a pasta do pacote MSIX (target/msix-layout/) e copia para portcare-layout, na pasta
# compartilhada com o Windows. Ao lado dela vão portcare-debug.exe e capturas.ps1, para as capturas
# da loja.
#
# Antes de registrar o pacote, copie portcare-layout, no Windows, para uma pasta nova dentro de
# C:\Users\igorg. Registrado direto da pasta copiada pelo Linux, o app não abre (erro 0x80070057),
# por causa das permissões dos arquivos.
set -euo pipefail
cd "$(dirname "$0")/.."

cargo build --release --target x86_64-pc-windows-gnu
cargo build --target x86_64-pc-windows-gnu

layout=target/msix-layout
compartilhada="/home/faker/Área de trabalho/Linux_windows/Linux_Windows"

rm -rf "$layout"
mkdir -p "$layout"
cp target/x86_64-pc-windows-gnu/release/portcare.exe packaging/AppxManifest.xml "$layout/"
cp -r packaging/Assets "$layout/"
echo "Layout: $layout"

if [ ! -d "$compartilhada" ]; then
    echo "AVISO: a partição do Windows não está montada. Nada foi copiado para: $compartilhada" >&2
    exit 0
fi
rm -rf "$compartilhada/portcare-layout"
cp -r "$layout" "$compartilhada/portcare-layout"
cp target/x86_64-pc-windows-gnu/debug/portcare.exe "$compartilhada/portcare-debug.exe"
cp packaging/capturas.ps1 "$compartilhada/"
echo "Cópia:  $compartilhada (portcare-layout, portcare-debug.exe e capturas.ps1)"
