@echo off
chcp 65001 >nul
setlocal
title Aposentar Gerenciador de Tarefas da Microsoft (Usar RustTaskMgr)

net session >nul 2>&1
if %errorlevel% neq 0 (
    echo Solicitando permissao de Administrador...
    powershell -NoProfile -Command "Start-Process -FilePath '%~f0' -Verb RunAs"
    exit /b
)

set "EXE=%~dp0GerenciadorDeTarefas.exe"
if not exist "%EXE%" (
    echo ERRO: Nao encontrei "%EXE%"
    pause
    exit /b 1
)

reg add "HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Image File Execution Options\taskmgr.exe" /v "Debugger" /t REG_SZ /d "\"%EXE%\"" /f >nul
if errorlevel 1 (
    echo ERRO ao gravar registro IFEO.
    pause
    exit /b 1
)

echo.
echo PRONTO! Agora Ctrl+Shift+Esc, Menu Iniciar e clique direito na Barra de Tarefas
echo vao abrir o Gerenciador de Tarefas em Rust (~10-27 MB RAM)!
echo Para voltar ao da Microsoft quando quiser, execute Restaurar_TaskMgr_Windows.bat.
echo.
pause
