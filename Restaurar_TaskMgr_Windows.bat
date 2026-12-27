@echo off
chcp 65001 >nul
setlocal
title Restaurar Gerenciador de Tarefas da Microsoft

net session >nul 2>&1
if %errorlevel% neq 0 (
    echo Solicitando permissao de Administrador...
    powershell -NoProfile -Command "Start-Process -FilePath '%~f0' -Verb RunAs"
    exit /b
)

reg delete "HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Image File Execution Options\taskmgr.exe" /v "Debugger" /f >nul 2>&1
echo.
echo Gerenciador de Tarefas original da Microsoft restaurado com sucesso!
echo.
pause
