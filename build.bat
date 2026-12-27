@echo off
setlocal
cd /d "%~dp0"
cargo build --release -j 2 --offline
if errorlevel 1 exit /b %errorlevel%
copy /Y "target\release\GerenciadorDeTarefas.exe" "GerenciadorDeTarefas.exe" >nul
echo Build concluido: GerenciadorDeTarefas.exe
