@echo off
rem Copie este arquivo para a pasta compartilhada, ao lado de portcare-layout, e abra no Windows.
rem ponytail: caminho do SDK fixo na versao 10.0.26100.0; ajustar se instalar outra versao.
"C:\Program Files (x86)\Windows Kits\10\bin\10.0.26100.0\x64\makeappx.exe" pack /o /d "%~dp0portcare-layout" /p "%~dp0PortCare.msix"
pause
