# Dados de exemplo para as capturas da loja. O cadastro real fica guardado e volta com "restaurar".
# Uso: powershell -ExecutionPolicy Bypass -File capturas.ps1 pt | en | restaurar
param([Parameter(Mandatory)][ValidateSet('pt', 'en', 'restaurar')][string]$modo)
$ErrorActionPreference = 'Stop'
$base = "$env:LOCALAPPDATA\Coisa de Dev Apps"
$real = "$base\PortCare-real"
$dados = "$base\PortCare"

if (Get-Process portcare* -ErrorAction SilentlyContinue) { throw 'Use "Sair" no icone do PortCare antes.' }

if ($modo -eq 'restaurar') {
    if (-not (Test-Path $real)) { throw 'Nao ha cadastro guardado. Nada foi alterado.' }
    # Só chega aqui com o cadastro real guardado: a pasta atual é a de exemplo.
    if (Test-Path $dados) { Remove-Item $dados -Recurse }
    Rename-Item $real 'PortCare'
    'Cadastro real de volta.'
    return
}

if (-not (Test-Path $real)) {
    if (Test-Path $dados) { Rename-Item $dados 'PortCare-real' } else { New-Item $real -ItemType Directory | Out-Null }
}
New-Item $dados -ItemType Directory -Force | Out-Null

$a = 'PCIROOT(0)#PCI(0201)#PCI(0000)#USBROOT(0)#USB'
$b = 'PCIROOT(0)#PCI(0801)#PCI(0003)#USBROOT(0)#USB'
$c = 'PCIROOT(0)#PCI(0801)#PCI(0004)#USBROOT(0)#USB'
if ($modo -eq 'pt') {
    $n = 'Esquerda', 'Centro', 'Perto do monitor', 'Embaixo do monitor', 'Ao lado do cabo de rede', 'Embaixo do cabo de rede', 'Teclado', 'Mouse'
    $pen, $hd, $cam = 'Pendrive', 'HD externo', 'Webcam'
} else {
    $n = 'Left', 'Center', 'Near the monitor', 'Below the monitor', 'Next to the network cable', 'Below the network cable', 'Keyboard', 'Mouse'
    $pen, $hd, $cam = 'Flash drive', 'External drive', 'Webcam'
}
# A porta 6 da frente fica sem cadastro, para a captura "Achei esta entrada".
$entradas = @(
    "1`t$($n[0])`tfrente`tfalse`t$a(1)`t$a(4)", "2`t$($n[1])`tfrente`tfalse`t$a(7)",
    "3`t$($n[2])`tatras`tfalse`t$b(1)`t$b(5)", "4`t$($n[3])`tatras`tfalse`t$b(2)`t$b(6)",
    "5`t$($n[4])`tatras`tfalse`t$c(2)`t$c(6)", "6`t$($n[5])`tatras`tfalse`t$c(1)`t$c(5)",
    "7`t$($n[6])`tatras`tfalse`t$a(10)", "8`t$($n[7])`tatras`tfalse`t$a(11)")
$agora = [DateTimeOffset]::UtcNow
function Linha($dias, $entrada, $evento, $id, $nome, $origem = 'lido') {
    "$($agora.AddDays(-$dias).ToUnixTimeMilliseconds())`t$entrada`t$evento`t$id`t$nome`t$origem"
}
$historico = @(
    (Linha 12.2 5 'Conectou' '1234:0003' $cam), (Linha 9.1 2 'Conectou' '1234:0001' $pen),
    (Linha 8.3 5 'Falhou2' '0000:0000' ''), (Linha 6.4 2 'Falhou2' '1234:0001' $pen 'informado'),
    (Linha 5.2 5 'NaoReagiu' '0000:0000' ''), (Linha 4.1 3 'Conectou' '1234:0002' $hd),
    (Linha 3.3 5 'Conectou' '1234:0003' $cam), (Linha 2.2 2 'Falhou2' '1234:0001' $pen 'informado'),
    (Linha 2.1 1 'Conectou' '1234:0001' $pen), (Linha 1.2 4 'Conectou' '1234:0001' $pen))
$utf8 = New-Object Text.UTF8Encoding $false
[IO.File]::WriteAllText("$dados\entradas.tsv", ($entradas -join "`n") + "`n", $utf8)
[IO.File]::WriteAllText("$dados\historico.tsv", ($historico -join "`n") + "`n", $utf8)
[IO.File]::WriteAllText("$dados\avisou-fechar", '', $utf8)
"Exemplo em '$modo' pronto. No fim, rode com 'restaurar'."
