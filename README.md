# Gerenciador de tarefas em Rust — rust-taskmgr

Gerenciador de tarefas em Rust: gerenciador de tarefas leve para Windows, escrito em Rust puro, com visual inspirado no Windows 11. Alternativa rápida ao Gerenciador de Tarefas da Microsoft para quem quer monitorar processos, CPU, memória, disco, rede e GPU sem Electron, sem WebView2 e com consumo baixo de RAM.

**Palavras-chave:** Gerenciador de tarefas em Rust, gerenciador de tarefas Rust, Windows, Microsoft Windows, Windows 11, Windows 10, gerenciador de tarefas, task manager, Rust, otimização, desempenho, performance, monitoramento, processos, CPU, memória RAM, GPU, widget, leve, notebook, computador.

![Processos no tema escuro](docs/imagens/processos-escuro.png)

*Print real da janela do programa, tema escuro, aba Processos.*

## Recursos

- Processos agrupados e expansíveis, com pesquisa por nome, PID ou nota, ícones reais de programas Win32 e apps da Microsoft Store, sombreamento de intensidade de CPU, memória e GPU.
- Ações por processo: finalizar, suspender e retomar, modo de eficiência (EcoQoS), prioridade, afinidade de CPU, abrir local do arquivo, propriedades, copiar nome, PID, caminho e linha de comando, preferência de GPU.
- Desempenho: CPU geral e por núcleo lógico, memória com barra de composição, discos, rede e GPUs via WDDM, sem NVML.
- Conexões TCP e UDP ao vivo, IPv4 e IPv6, com filtros e opção de fechar conexão TCP.
- Histórico de aplicativos, aplicativos de inicialização, usuários, detalhes e serviços.
- Widget flutuante fixável na barra de tarefas, temas claro e escuro, fixar no topo, notas por processo, regras automáticas e painel de detalhes do processo.
- Substituição opcional do Gerenciador de Tarefas do Windows, com botão para restaurar o original da Microsoft.
- Atalhos: Ctrl+N nova tarefa, Ctrl+F pesquisa, Ctrl+W widget, Ctrl+D tema, Del finalizar processo, F5 atualizar, Esc fechar ou minimizar.

## Baixar

Na aba **Releases** deste repositório, cada versão tem dois arquivos:

- `rust-taskmgr-vX.zip` — executável pronto para usar no Windows, é só extrair e abrir `GerenciadorDeTarefas.exe`.
- `rust-taskmgr-vX-fonte.zip` — código-fonte completo da mesma versão.

## Compilar

Requer Rust estável no Windows:

```bat
build.bat
```

ou

```powershell
cargo build --release
```

O executável sai em `target\release\GerenciadorDeTarefas.exe`.

## Versões

As versões publicadas aqui foram renumeradas em sequência a partir de 0.01. O mapeamento para a numeração interna original está no [CHANGELOG](CHANGELOG.md).

## Licença

Licença ainda não definida pelo autor.
